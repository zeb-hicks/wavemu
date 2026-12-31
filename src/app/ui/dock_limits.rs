//! Per-panel size limits for the dock, which has none of its own.
//!
//! Live sizes are checked after every frame, and corrected unless a drag is in
//! progress. A divider can therefore pass a limit while it is dragged, and returns
//! to it on release.

use gpui_kit::component::dock::{
    BasePanelView, DockArea, DockPlacement, NodeId, PaneNode, PaneRef, PanelInfo, PanelState,
};
use gpui_kit::{
    App, Axis, Entity, IntoElement, Pixels, Size, Window, canvas, prelude::*, px, size,
};

use super::dock::View;
use crate::app::WaveApp;

/// Differences up to this many pixels are left alone.
const TOLERANCE: f32 = 0.5;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Correction {
    Split(NodeId, Vec<Pixels>),
    Dock(DockPlacement, Pixels),
    CenterMinimum(Size<Pixels>),
}

impl Correction {
    pub(in crate::app) fn apply(
        &self,
        area: &mut DockArea,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) {
        match self {
            Self::Split(node, sizes) => area.set_split_sizes(*node, sizes.clone(), window, cx),
            Self::Dock(placement, size) => area.set_dock_size(*placement, *size, window, cx),
            Self::CenterMinimum(size) => area.set_center_min_size(*size, cx),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    minimum: Size<f32>,
    maximum: Size<f32>,
}

impl Limits {
    fn of(panel: &dyn BasePanelView, cx: &App) -> Self {
        let name = panel.panel_name(cx);
        let view = View::ALL.into_iter().find(|view| view.name() == name);
        view.map_or(
            Self {
                minimum: size(100., 100.),
                maximum: size(f32::INFINITY, f32::INFINITY),
            },
            |view| Self {
                minimum: view.minimum_size().map(f32::from),
                maximum: view.maximum_size().map(f32::from),
            },
        )
    }

    /// The limits of two panels which share the same space as tabs.
    fn stacked(self, other: Self) -> Self {
        Self {
            minimum: self.minimum.max(&other.minimum),
            maximum: self.maximum.max(&other.maximum),
        }
    }

    /// The limits of two panels laid out one after the other along `axis`.
    fn beside(self, other: Self, axis: Axis) -> Self {
        let join = |a: Size<f32>, b: Size<f32>| match axis {
            Axis::Horizontal => size(a.width + b.width, a.height.max(b.height)),
            Axis::Vertical => size(a.width.max(b.width), a.height + b.height),
        };
        Self {
            minimum: join(self.minimum, other.minimum),
            maximum: join(self.maximum, other.maximum),
        }
    }
}

fn along(size: Size<f32>, axis: Axis) -> f32 {
    match axis {
        Axis::Horizontal => size.width,
        Axis::Vertical => size.height,
    }
}

fn node_limits(area: &DockArea, node: &PaneNode, cx: &App) -> Option<Limits> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => panels
            .iter()
            .filter_map(|id| area.panel(*id))
            .map(|panel| Limits::of(panel.as_ref(), cx))
            .reduce(Limits::stacked),
        PaneRef::Split { axis, children, .. } => children
            .iter()
            .filter_map(|child| node_limits(area, child, cx))
            .reduce(|a, b| a.beside(b, axis)),
    }
}

/// Sizes with the same total as `sizes` which respect every limit, or `None` when
/// they already do. Minimums shrink together when they cannot all fit, and the last
/// slot exceeds its maximum when the space cannot otherwise be filled.
fn fit(sizes: &[f32], minimums: &[f32], maximums: &[f32]) -> Option<Vec<f32>> {
    let available: f32 = sizes.iter().sum();
    if available <= 0. {
        return None;
    }
    let required: f32 = minimums.iter().sum();
    let scale = (available / required).min(1.);
    let minimums: Vec<f32> = minimums.iter().map(|minimum| minimum * scale).collect();
    let mut maximums: Vec<f32> = maximums
        .iter()
        .zip(&minimums)
        .map(|(maximum, minimum)| maximum.max(*minimum))
        .collect();
    if maximums.iter().sum::<f32>() < available {
        *maximums.last_mut()? = f32::INFINITY;
    }

    let mut result: Vec<f32> = (0..sizes.len())
        .map(|ix| sizes[ix].clamp(minimums[ix], maximums[ix]))
        .collect();
    let change = |result: &[f32], ix: usize| (result[ix] - sizes[ix]).abs();
    let worst =
        (0..sizes.len()).max_by(|&a, &b| change(&result, a).total_cmp(&change(&result, b)))?;
    if change(&result, worst) <= TOLERANCE {
        return None;
    }

    // Neighbours of the corrected slot make up the difference first.
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|ix| ix.abs_diff(worst));
    let mut remaining = available - result.iter().sum::<f32>();
    for ix in order {
        let next = (result[ix] + remaining).clamp(minimums[ix], maximums[ix]);
        remaining -= next - result[ix];
        result[ix] = next;
    }
    Some(result)
}

fn split_corrections(
    area: &DockArea,
    node: &PaneNode,
    live: &PanelState,
    corrections: &mut Vec<Correction>,
    cx: &App,
) {
    let (PaneRef::Split { axis, children, .. }, PanelInfo::Stack { sizes, .. }) =
        (node.kind(), &live.info)
    else {
        return;
    };
    let limits: Option<Vec<Limits>> = children
        .iter()
        .map(|child| node_limits(area, child, cx))
        .collect();
    if let Some(limits) = limits.filter(|limits| limits.len() == sizes.len()) {
        let sizes: Vec<f32> = sizes.iter().map(|size| f32::from(*size)).collect();
        let minimums: Vec<f32> = limits.iter().map(|l| along(l.minimum, axis)).collect();
        let maximums: Vec<f32> = limits.iter().map(|l| along(l.maximum, axis)).collect();
        if let Some(fitted) = fit(&sizes, &minimums, &maximums) {
            corrections.push(Correction::Split(
                node.id(),
                fitted.into_iter().map(px).collect(),
            ));
        }
    }
    for (child, live) in children.iter().zip(&live.children) {
        split_corrections(area, child, live, corrections, cx);
    }
}

pub(in crate::app) fn corrections(area: &DockArea, cx: &App) -> Vec<Correction> {
    let mut corrections = Vec::new();
    // A zoomed panel hides the splits, so their recorded sizes may be out of date.
    if area.is_zoomed() || area.bounds().size.width <= px(0.) {
        return corrections;
    }
    let region_limits = |placement| {
        area.layout(placement)
            .and_then(|tree| node_limits(area, tree.root(), cx))
    };
    let center = region_limits(DockPlacement::Center).map_or(size(0., 0.), |limits| limits.minimum);
    let center_minimum = center.map(px);
    if area.center_min_size() != center_minimum {
        corrections.push(Correction::CenterMinimum(center_minimum));
    }

    let live = area.dump(cx);
    let mut regions = vec![(DockPlacement::Center, Some(&live.center))];
    for (placement, state, axis) in [
        (DockPlacement::Left, &live.left_dock, Axis::Horizontal),
        (DockPlacement::Right, &live.right_dock, Axis::Horizontal),
        (DockPlacement::Bottom, &live.bottom_dock, Axis::Vertical),
    ] {
        if !area.is_dock_open(placement) {
            continue;
        }
        regions.push((placement, state.as_ref().map(|state| state.panel())));
        let (Some(limits), Some(current)) = (region_limits(placement), area.dock_size(placement))
        else {
            continue;
        };
        let opposite = match placement {
            DockPlacement::Left => Some(DockPlacement::Right),
            DockPlacement::Right => Some(DockPlacement::Left),
            _ => None,
        }
        .filter(|opposite| area.is_dock_open(*opposite))
        .and_then(|opposite| area.dock_size(opposite))
        .map_or(0., f32::from);
        let room = along(area.bounds().size.map(f32::from), axis) - along(center, axis) - opposite;
        let current = f32::from(current);
        // The dock itself never goes below 100 pixels.
        let target = current
            .max(along(limits.minimum, axis))
            .min(along(limits.maximum, axis))
            .min(room)
            .max(100.);
        if (target - current).abs() > TOLERANCE {
            corrections.push(Correction::Dock(placement, px(target)));
        }
    }

    for (placement, live) in regions {
        if let (Some(tree), Some(live)) = (area.layout(placement), live) {
            split_corrections(area, tree.root(), live, &mut corrections, cx);
        }
    }
    corrections
}

/// Checks the sizes the frame was laid out with. It must follow the dock area.
pub(super) fn watch(app: Entity<WaveApp>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            if cx.has_active_drag() {
                return;
            }
            let state = app.read(cx);
            let corrections = corrections(state.workspace.area.read(cx), cx);
            if corrections == state.layout_corrections {
                return;
            }
            let app = app.downgrade();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.apply_layout_corrections(corrections, window, cx);
                });
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: f32 = f32::INFINITY;

    #[test]
    fn sizes_within_their_limits_are_left_alone() {
        assert_eq!(fit(&[300., 236.2], &[100., 236.], &[ANY, 236.]), None);
        assert_eq!(fit(&[0., 0.], &[100., 100.], &[ANY, ANY]), None);
    }

    #[test]
    fn a_neighbour_absorbs_the_correction() {
        assert_eq!(
            fit(&[500., 500., 400.], &[100.; 3], &[ANY, ANY, 236.]),
            Some(vec![500., 664., 236.])
        );
        assert_eq!(
            fit(&[50., 150., 400.], &[100.; 3], &[ANY; 3]),
            Some(vec![100., 100., 400.])
        );
        // The nearest neighbour reaches its own minimum, so the next one gives too.
        assert_eq!(
            fit(&[20., 130., 400.], &[100.; 3], &[ANY; 3]),
            Some(vec![100., 100., 350.])
        );
    }

    #[test]
    fn minimums_shrink_together_when_space_is_short() {
        assert_eq!(
            fit(&[100., 200.], &[400., 200.], &[ANY, ANY]),
            Some(vec![200., 100.])
        );
    }

    #[test]
    fn the_last_slot_fills_space_beyond_every_maximum() {
        assert_eq!(
            fit(&[500., 500.], &[100., 100.], &[300., 200.]),
            Some(vec![300., 700.])
        );
    }
}
