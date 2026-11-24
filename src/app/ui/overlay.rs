use gpui_kit::{PathBuilder, canvas, div, point, prelude::*, px, relative, rgb};

use crate::app::{WaveApp, theme::Palette};

const SHIP_LENGTH: f32 = 24.;
const SHIP_WIDTH: f32 = 14.;
const PHYSICS_SPACE_BUFFER: f32 = 16.;
const VISIBLE_SPACE_WIDTH: f32 = 1920.;
const VISIBLE_SPACE_HEIGHT: f32 = 1080.;

pub(super) fn render(app: &mut WaveApp, palette: &Palette) -> impl IntoElement {
    let mut ships = Vec::new();
    app.vm.users_apply(|user, _| {
        ships.push((
            user.ship.phy.pos.x,
            user.ship.phy.pos.y,
            user.ship.phy.heading * std::f32::consts::TAU,
            user.ship.flight.color,
        ));
    });

    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .bg(palette.surface)
        .child(
            div()
                .w_full()
                .max_h(relative(1.))
                .aspect_ratio(16. / 9.)
                .flex_shrink_0()
                .overflow_hidden()
                .bg(palette.background)
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let scale = canvas_scale(f32::from(bounds.size.width));
                            for (pos_x, pos_y, heading, color) in ships {
                                let center_x = bounds.origin.x
                                    + px(f32::from(bounds.size.width)
                                        * visible_space_fraction(pos_x, VISIBLE_SPACE_WIDTH));
                                let center_y = bounds.origin.y
                                    + px(f32::from(bounds.size.height)
                                        * visible_space_fraction(pos_y, VISIBLE_SPACE_HEIGHT));
                                let (sin, cos) = heading.sin_cos();
                                let half_width = SHIP_WIDTH * scale / 2.;
                                let half_length = SHIP_LENGTH * scale / 2.;
                                let vertices = [
                                    (0., -half_length),
                                    (half_width, half_length),
                                    (-half_width, half_length),
                                ];
                                let points = vertices.map(|(x, y)| {
                                    point(
                                        center_x + px(x * cos - y * sin),
                                        center_y + px(x * sin + y * cos),
                                    )
                                });
                                let mut path = PathBuilder::fill();
                                path.move_to(points[0]);
                                path.line_to(points[1]);
                                path.line_to(points[2]);
                                path.line_to(points[0]);
                                window.paint_path(
                                    path.build().expect("ship triangle path should be valid"),
                                    rgb565_overlay_color(color),
                                );
                            }
                        },
                    )
                    .size_full(),
                ),
        )
}

fn visible_space_fraction(position: f32, visible_extent: f32) -> f32 {
    (position - PHYSICS_SPACE_BUFFER) / visible_extent
}

fn canvas_scale(canvas_width: f32) -> f32 {
    canvas_width / VISIBLE_SPACE_WIDTH
}

fn rgb565_overlay_color(value: u16) -> gpui_kit::Hsla {
    let red = u32::from((value >> 11) & 0x1f) * 255 / 32;
    let green = u32::from((value >> 5) & 0x3f) * 255 / 64;
    let blue = u32::from(value & 0x1f) * 255 / 32;

    rgb((red << 16) | (green << 8) | blue).into()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Hsla, rgb};

    use super::{canvas_scale, rgb565_overlay_color, visible_space_fraction};

    #[test]
    fn ship_scale_matches_preview_to_physics_space_ratio() {
        assert_eq!(canvas_scale(1920.), 1.);
        assert_eq!(canvas_scale(960.), 0.5);
    }

    #[test]
    fn physics_buffer_maps_outside_the_visible_overlay() {
        assert_eq!(visible_space_fraction(16., 1920.), 0.);
        assert_eq!(visible_space_fraction(976., 1920.), 0.5);
        assert_eq!(visible_space_fraction(1936., 1920.), 1.);
        assert_eq!(visible_space_fraction(0., 1080.), -16. / 1080.);
        assert_eq!(visible_space_fraction(1112., 1080.), 1. + 16. / 1080.);
    }

    #[test]
    fn rgb565_overlay_color_matches_stream_overlay_channels() {
        assert_eq!(rgb565_overlay_color(0x0000), Hsla::from(rgb(0x000000)));
        assert_eq!(rgb565_overlay_color(0xf800), Hsla::from(rgb(0xf70000)));
        assert_eq!(rgb565_overlay_color(0x07e0), Hsla::from(rgb(0x00fb00)));
        assert_eq!(rgb565_overlay_color(0x001f), Hsla::from(rgb(0x0000f7)));
    }
}
