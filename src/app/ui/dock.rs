use std::{collections::HashMap, sync::Arc};

use gpui_kit::component::button::Button;
use gpui_kit::component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, DockSkin, Panel, PanelControl, PanelEvent,
    PanelId, panel_handle, register_panel,
};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::{
    App, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, Global, IntoElement,
    Render, ScrollHandle, Subscription, WeakEntity, Window, div, prelude::*, px, size,
};
use gpui_kit_assets::IconName;

use super::{debugger, gutter, memory, overlay, waver};
use crate::app::{Document, WaveApp, theme::Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum View {
    Assembly,
    Waver,
    Memory,
    Overlay,
    Cpu,
    Registers,
    Ship,
    Status,
}

impl View {
    pub(in crate::app) const ALL: [Self; 8] = [
        Self::Assembly,
        Self::Waver,
        Self::Memory,
        Self::Overlay,
        Self::Cpu,
        Self::Registers,
        Self::Ship,
        Self::Status,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|view| *view == self).unwrap()
    }

    pub(in crate::app) fn title(self) -> &'static str {
        match self {
            Self::Assembly => "Assembly",
            Self::Waver => "Waver",
            Self::Memory => "Memory",
            Self::Overlay => "VM Stream Overlay",
            Self::Cpu => "CPU",
            Self::Registers => "Registers",
            Self::Ship => "Ship HUD",
            Self::Status => "Status",
        }
    }

    pub(in crate::app) fn name(self) -> &'static str {
        match self {
            // Saved layouts use the name this view had before there was a Waver view.
            Self::Assembly => "wave.code",
            Self::Waver => "wave.waver",
            Self::Memory => "wave.memory",
            Self::Overlay => "wave.overlay",
            Self::Cpu => "wave.cpu",
            Self::Registers => "wave.registers",
            Self::Ship => "wave.ship",
            Self::Status => "wave.status",
        }
    }

    pub(super) fn minimum_size(self) -> gpui_kit::Size<gpui_kit::Pixels> {
        let (width, height) = match self {
            Self::Assembly | Self::Waver => (320., 180.),
            Self::Memory => (236., 160.),
            Self::Overlay => (240., 160.),
            Self::Cpu => (280., 100.),
            Self::Registers => (400., 220.),
            Self::Ship => (400., 330.),
            Self::Status => (200., 100.),
        };
        size(px(width), px(height))
    }

    pub(super) fn maximum_size(self) -> gpui_kit::Size<gpui_kit::Pixels> {
        let (width, height) = match self {
            Self::Assembly | Self::Waver => (f32::INFINITY, f32::INFINITY),
            Self::Memory => (236., f32::INFINITY),
            Self::Overlay => (f32::INFINITY, f32::INFINITY),
            Self::Cpu => (f32::INFINITY, f32::INFINITY),
            Self::Registers => (f32::INFINITY, f32::INFINITY),
            Self::Ship => (f32::INFINITY, f32::INFINITY),
            Self::Status => (f32::INFINITY, f32::INFINITY),
        };
        size(px(width), px(height))
    }
}

pub(in crate::app) struct Workspace {
    pub(in crate::app) area: Entity<DockArea>,
    panels: Vec<Entity<WorkspacePanel>>,
}

struct WorkspaceRegistry {
    panels: HashMap<EntityId, Vec<WeakEntity<WorkspacePanel>>>,
}

impl Global for WorkspaceRegistry {}

impl Workspace {
    pub(in crate::app) fn new(
        app: WeakEntity<WaveApp>,
        window: &mut Window,
        cx: &mut Context<WaveApp>,
    ) -> Self {
        let (area, skin) = DockSkin::dock_area("workspace", Some(1), window, cx);
        skin.set_close_button_visible(true, cx);
        if cx.try_global::<WorkspaceRegistry>().is_none() {
            cx.set_global(WorkspaceRegistry {
                panels: HashMap::new(),
            });
            for view in View::ALL {
                register_panel(cx, view.name(), move |context, _, cx| {
                    let area = context.dock_area().upgrade().expect("dock area is alive");
                    let panel = cx.global::<WorkspaceRegistry>().panels[&area.entity_id()]
                        [view.index()]
                    .upgrade()
                    .expect("workspace panel is alive");
                    panel_handle(panel)
                });
            }
        }
        let panels = View::ALL
            .into_iter()
            .map(|view| {
                let app = app.clone();
                cx.new(|cx| WorkspacePanel::new(view, app, cx))
            })
            .collect::<Vec<_>>();
        cx.global_mut::<WorkspaceRegistry>().panels.insert(
            area.entity_id(),
            panels.iter().map(Entity::downgrade).collect(),
        );
        let workspace = Self { area, panels };
        workspace.reset(window, cx);
        workspace
    }

    pub(in crate::app) fn unregister(&self, cx: &mut App) {
        cx.global_mut::<WorkspaceRegistry>()
            .panels
            .remove(&self.area.entity_id());
    }

    fn handle(&self, view: View) -> Arc<dyn gpui_kit::component::dock::BasePanelView> {
        panel_handle(self.panels[view.index()].clone())
    }

    pub(in crate::app) fn reset(&self, window: &mut Window, cx: &mut App) {
        let tabs = |views: &[View], cx: &App| {
            views.iter().fold(DockLayout::tabs(), |layout, view| {
                layout.panel_view(self.handle(*view), cx)
            })
        };
        let layout = DockLayout::h_split()
            .child(
                DockLayout::v_split()
                    .child(
                        tabs(
                            &[View::Assembly, View::Waver, View::Memory, View::Overlay],
                            cx,
                        ),
                        None,
                    )
                    .child(tabs(&[View::Status], cx), Some(px(130.))),
                None,
            )
            .child(
                DockLayout::v_split()
                    .child(tabs(&[View::Cpu], cx), Some(px(100.)))
                    .child(tabs(&[View::Registers], cx), Some(px(300.)))
                    .child(tabs(&[View::Ship], cx), None),
                Some(px(420.)),
            );
        self.area.update(cx, |area, cx| {
            for placement in [
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ] {
                area.remove_dock(placement, window, cx);
            }
            area.set_center(layout, window, cx);
        });
    }

    fn id(&self, view: View) -> PanelId {
        PanelId::from(self.panels[view.index()].entity_id())
    }

    pub(in crate::app) fn contains(&self, view: View, cx: &App) -> bool {
        self.area.read(cx).panel(self.id(view)).is_some()
    }

    #[cfg(test)]
    pub(in crate::app) fn status_scroll(&self, cx: &App) -> ScrollHandle {
        self.panels[View::Status.index()]
            .read(cx)
            .status_scroll
            .clone()
    }

    pub(in crate::app) fn is_selected(&self, view: View, cx: &App) -> bool {
        use gpui_kit::component::dock::PaneRef;

        let area = self.area.read(cx);
        let id = self.id(view);
        [
            DockPlacement::Center,
            DockPlacement::Left,
            DockPlacement::Right,
            DockPlacement::Bottom,
        ]
        .into_iter()
        .any(|placement| {
            if placement != DockPlacement::Center && !area.is_dock_open(placement) {
                return false;
            }
            area.layout(placement)
                .and_then(|tree| {
                    tree.find_panel_node(id)
                        .and_then(|node| tree.find_node(node))
                })
                .is_some_and(|node| match node.kind() {
                    PaneRef::Tabs { panels, active_ix } => panels.get(active_ix) == Some(&id),
                    PaneRef::Split { .. } => false,
                })
        })
    }

    pub(in crate::app) fn source_views_visible(&self, cx: &App) -> bool {
        !self.area.read(cx).is_zoomed()
            && self.is_selected(View::Assembly, cx)
            && self.is_selected(View::Memory, cx)
    }

    #[cfg(test)]
    pub(in crate::app) fn split_source_views(&self, window: &mut Window, cx: &mut App) {
        let layout = DockLayout::h_split()
            .child(
                DockLayout::tabs().panel_view(self.handle(View::Assembly), cx),
                None,
            )
            .child(
                DockLayout::tabs().panel_view(self.handle(View::Memory), cx),
                None,
            );
        self.area
            .update(cx, |area, cx| area.set_center(layout, window, cx));
    }

    #[cfg(test)]
    pub(in crate::app) fn zoom_view(&self, view: View, window: &mut Window, cx: &mut App) {
        let id = self.id(view);
        self.area.update(cx, |area, cx| {
            let node = area
                .layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(id))
                .expect("view is in center layout");
            area.set_zoomed_in(node, window, cx);
        });
    }

    pub(in crate::app) fn show(&self, view: View, window: &mut Window, cx: &mut App) {
        let id = self.id(view);
        let panel = self.handle(view);
        self.area.update(cx, |area, cx| {
            if area.panel(id).is_none() {
                area.add_panel_view(panel, DockPlacement::Center, None, window, cx);
            }
            for placement in [
                DockPlacement::Left,
                DockPlacement::Right,
                DockPlacement::Bottom,
            ] {
                if area
                    .layout(placement)
                    .is_some_and(|tree| tree.find_panel_node(id).is_some())
                    && !area.is_dock_open(placement)
                {
                    area.toggle_dock(placement, window, cx);
                }
            }
            area.select_panel(id, window, cx);
        });
    }

    pub(in crate::app) fn toggle(&self, view: View, window: &mut Window, cx: &mut App) {
        if self.contains(view, cx) {
            self.hide(view, window, cx);
        } else {
            self.show(view, window, cx);
        }
    }

    fn hide(&self, view: View, window: &mut Window, cx: &mut App) {
        let panel = self.panels[view.index()].clone();
        self.area
            .update(cx, |area, cx| area.remove_panel(panel, window, cx));
    }
}

struct WorkspacePanel {
    view: View,
    app: WeakEntity<WaveApp>,
    focus: FocusHandle,
    status_generation: u64,
    status_scroll: ScrollHandle,
    status_rendered_generation: u64,
    status_rendered_count: usize,
    _observation: Subscription,
}

impl WorkspacePanel {
    fn new(view: View, app: WeakEntity<WaveApp>, cx: &mut Context<Self>) -> Self {
        let observation = cx.observe(
            &app.upgrade().expect("workspace app exists"),
            |panel, app, cx| {
                if panel.view == View::Status {
                    let generation = app.read(cx).status_generation;
                    if panel.status_generation == generation {
                        return;
                    }
                    panel.status_generation = generation;
                }
                cx.notify();
            },
        );
        Self {
            view,
            app,
            focus: cx.focus_handle(),
            status_generation: 0,
            status_scroll: ScrollHandle::new(),
            status_rendered_generation: 0,
            status_rendered_count: 0,
            _observation: observation,
        }
    }

    fn update_status_scroll(&mut self, generation: u64, count: usize) {
        if self.status_rendered_generation == generation {
            return;
        }

        let offset = self.status_scroll.offset();
        if offset.y + self.status_scroll.max_offset().y <= px(1.) {
            self.status_scroll.scroll_to_bottom();
        } else {
            // Keep surviving rows anchored when the bounded history drops older entries.
            let added = usize::try_from(generation.wrapping_sub(self.status_rendered_generation))
                .unwrap_or(usize::MAX);
            let removed = self
                .status_rendered_count
                .saturating_add(added)
                .saturating_sub(count)
                .min(self.status_rendered_count);
            if removed == self.status_rendered_count && removed > 0 {
                self.status_scroll
                    .set_offset(gpui_kit::point(offset.x, px(0.)));
            } else if removed > 0
                && let (Some(first), Some(next)) = (
                    self.status_scroll.bounds_for_item(0),
                    self.status_scroll.bounds_for_item(removed),
                )
            {
                self.status_scroll.set_offset(gpui_kit::point(
                    offset.x,
                    (offset.y + next.top() - first.top()).min(px(0.)),
                ));
            }
        }
        self.status_rendered_generation = generation;
        self.status_rendered_count = count;
    }

    fn release_overlay(&self, cx: &mut Context<Self>) {
        if self.view == View::Overlay {
            let app = self.app.clone();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    app.release_overlay_grab();
                    app.hovered_ship = None;
                    cx.notify();
                });
            });
        }
    }
}

impl EventEmitter<PanelEvent> for WorkspacePanel {}

impl Focusable for WorkspacePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for WorkspacePanel {
    fn panel_name(&self) -> &'static str {
        self.view.name()
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !active {
            self.release_overlay(cx);
            return;
        }
        // Save would otherwise apply to an editor hidden behind this one.
        let document = match self.view {
            View::Assembly => Document::Assembly,
            View::Waver => Document::Waver,
            _ => return,
        };
        let app = self.app.clone();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.set_active_document(document, cx));
        });
    }

    fn on_removed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.release_overlay(cx);
    }
}

impl Panel for WorkspacePanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.view.title()
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        Some(PanelControl::Toolbar)
    }

    fn toolbar_buttons(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<Vec<Button>> {
        let app = self.app.clone();
        let view = self.view;
        Some(vec![
            Button::new("close-panel")
                .icon(IconName::Close)
                .tooltip("Close")
                .debug_selector(|| "dock-tab-bar-close-control".into())
                .on_click(move |_, window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.workspace.hide(view, window, cx);
                        cx.notify();
                    });
                }),
        ])
    }
}

impl Render for WorkspacePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div().into_any_element();
        };
        let view = self.view;
        if view == View::Status {
            let app = app.read(cx);
            self.update_status_scroll(app.status_generation, app.status_history.len());
        }
        let status_scroll = self.status_scroll.clone();
        app.update(cx, |app, cx| {
            let palette = Palette::from_global(cx);
            match view {
                View::Assembly => gutter::render(app, cx).into_any_element(),
                View::Waver => waver::render(app, cx).into_any_element(),
                View::Memory => memory::render(app, &palette, window, cx).into_any_element(),
                View::Overlay => overlay::render(app, &palette, cx).into_any_element(),
                View::Cpu => div()
                    .size_full()
                    .child(
                        div()
                            .min_w(px(280.))
                            .child(debugger::cpu_panel(app, &palette)),
                    )
                    .overflow_scrollbar()
                    .id("cpu-scroll")
                    .into_any_element(),
                View::Registers => div()
                    .size_full()
                    .child(
                        div()
                            .min_w(px(400.))
                            .child(debugger::register_panel(app, &palette)),
                    )
                    .overflow_scrollbar()
                    .id("register-scroll")
                    .into_any_element(),
                View::Ship => div()
                    .size_full()
                    .child(
                        div()
                            .min_w(px(400.))
                            .child(debugger::ship_panel(app, &palette, cx)),
                    )
                    .overflow_scrollbar()
                    .id("ship-scroll")
                    .into_any_element(),
                View::Status => div()
                    .relative()
                    .size_full()
                    .child(
                        div()
                            .id("status-history")
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&status_scroll)
                            .p_2()
                            .children(app.status_history.iter().map(|entry| {
                                let row = div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .text_color(palette.muted_foreground);
                                #[cfg(test)]
                                let row = {
                                    let message = entry.message.clone();
                                    row.debug_selector(move || format!("status-entry-{message}"))
                                };
                                row.child(format!(
                                    "[{}] {}",
                                    entry.time.format("%H:%M:%S"),
                                    entry.message
                                ))
                            })),
                    )
                    .vertical_scrollbar(&status_scroll)
                    .into_any_element(),
            }
        })
    }
}
