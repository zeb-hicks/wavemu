use std::{cell::RefCell, rc::Rc};

#[cfg(test)]
use crate::meivm2::SimulationVM;
use gpui_kit::{
    Bounds, Context, DragMoveEvent, Empty, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathBuilder, Pixels, Point, Render, Window, canvas, div, point, prelude::*, px,
    relative, rgb,
};

use crate::app::{ActiveOverlayGrab, ShipState, WaveApp, theme::Palette};

const SHIP_LENGTH: f32 = 24.;
const SHIP_WIDTH: f32 = 14.;
const PHYSICS_SPACE_BUFFER: f32 = 16.;
const VISIBLE_SPACE_WIDTH: f32 = 1920.;
const VISIBLE_SPACE_HEIGHT: f32 = 1080.;
const GRAB_RADIUS_PIXELS: f32 = 32.;
const PRIMARY_SHIP_BRACKET_HALF_EXTENT: f32 = 20.;
const HOVER_BRACKET_HALF_EXTENT: f32 = 24.;

#[derive(Clone)]
struct ShipSnapshot {
    user_id: u64,
    pos_x: f32,
    pos_y: f32,
    heading: f32,
    color: u16,
}

#[derive(Clone, Copy)]
struct DragStart {
    pointer: Point<Pixels>,
    ship: Option<(u64, (f32, f32))>,
}

#[derive(Clone)]
struct OverlayDrag {
    start: Rc<RefCell<Option<DragStart>>>,
}

impl Render for OverlayDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(super) fn render(
    app: &mut WaveApp,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> impl IntoElement {
    let ships = overlay_ship_snapshots(app.core.ship_snapshots());
    let drag = OverlayDrag {
        start: Rc::new(RefCell::new(None)),
    };
    let press_drag = drag.clone();
    let hover_bounds = Rc::new(RefCell::new(None));
    let paint_bounds = hover_bounds.clone();
    let hover_ships = ships.clone();
    let press_bounds = hover_bounds.clone();
    let press_ships = ships.clone();
    let fallback_bounds = hover_bounds.clone();
    let fallback_ships = ships.clone();
    let drag_bounds = hover_bounds.clone();
    let hover_color = palette.accent_foreground;
    let target_color = palette.accent_foreground;
    let show_primary_ship_identifier = app.show_primary_ship_identifier;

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
                        move |bounds, _, _| *paint_bounds.borrow_mut() = Some(bounds),
                        move |bounds, _, window, _| {
                            let scale = canvas_scale(f32::from(bounds.size.width));
                            for ship in &ships {
                                let center =
                                    screen_position_for_physics((ship.pos_x, ship.pos_y), bounds);
                                let (sin, cos) = ship.heading.sin_cos();
                                let half_width = SHIP_WIDTH * scale / 2.;
                                let half_length = SHIP_LENGTH * scale / 2.;
                                let vertices = [
                                    (0., -half_length),
                                    (half_width, half_length),
                                    (-half_width, half_length),
                                ];
                                let points = vertices.map(|(x, y)| {
                                    point(
                                        center.x + px(x * cos - y * sin),
                                        center.y + px(x * sin + y * cos),
                                    )
                                });
                                let mut path = PathBuilder::fill();
                                path.move_to(points[0]);
                                path.line_to(points[1]);
                                path.line_to(points[2]);
                                path.line_to(points[0]);
                                window.paint_path(
                                    path.build().expect("ship triangle path should be valid"),
                                    rgb565_overlay_color(ship.color),
                                );
                            }
                            if show_primary_ship_identifier
                                && let Some(ship) = debugged_ship(&ships)
                            {
                                let center =
                                    screen_position_for_physics((ship.pos_x, ship.pos_y), bounds);
                                paint_ship_brackets(
                                    window,
                                    center,
                                    scale,
                                    PRIMARY_SHIP_BRACKET_HALF_EXTENT,
                                    target_color,
                                );
                            }
                            let pointer = window.mouse_position();
                            let hovered_ship = if bounds.contains(&pointer) {
                                ship_under_pointer(pointer, bounds, &ships)
                                    .map(|(user_id, _)| user_id)
                            } else {
                                None
                            };
                            if let Some(ship) =
                                ships.iter().find(|ship| Some(ship.user_id) == hovered_ship)
                            {
                                let center =
                                    screen_position_for_physics((ship.pos_x, ship.pos_y), bounds);
                                paint_ship_brackets(
                                    window,
                                    center,
                                    scale,
                                    HOVER_BRACKET_HALF_EXTENT,
                                    hover_color,
                                );
                            }
                        },
                    )
                    .size_full(),
                )
                .id("stream-overlay-canvas")
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                    let Some(bounds) = *hover_bounds.borrow() else {
                        return;
                    };
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(pointer_position) = physics_position(event.position, bounds)
                        && let Some(grab) = this.overlay_grab.as_mut()
                    {
                        if this.core.move_grab(grab, pointer_position) {
                            cx.notify();
                        } else {
                            this.release_overlay_grab();
                            cx.notify();
                        }
                    }
                    let hovered_ship = ship_under_pointer(event.position, bounds, &hover_ships)
                        .map(|(user_id, _)| user_id);
                    if this.hovered_ship != hovered_ship {
                        this.hovered_ship = hovered_ship;
                        cx.notify();
                    }
                }))
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if !hovered && this.hovered_ship.take().is_some() {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        if this.overlay_grab.is_some() {
                            this.release_overlay_grab();
                        }
                        let bounds = *press_bounds.borrow();
                        let ship = bounds.and_then(|bounds| {
                            ship_under_pointer(event.position, bounds, &press_ships)
                        });
                        let start = DragStart {
                            pointer: event.position,
                            ship,
                        };
                        *press_drag.start.borrow_mut() = Some(start);
                        if let (Some((user_id, ship_position)), Some(pointer_position)) = (
                            ship,
                            bounds.and_then(|bounds| physics_position(event.position, bounds)),
                        ) {
                            this.overlay_grab = Some(ActiveOverlayGrab::new(
                                user_id,
                                ship_position,
                                pointer_position,
                            ));
                            this.start_overlay_spring_animation(cx);
                            cx.notify();
                        }
                    }),
                )
                .on_drag(drag, move |drag, start_pointer, _, cx| {
                    if drag.start.borrow().is_none() {
                        let ship = (*fallback_bounds.borrow()).and_then(|bounds| {
                            ship_under_pointer(start_pointer, bounds, &fallback_ships)
                        });
                        *drag.start.borrow_mut() = Some(DragStart {
                            pointer: start_pointer,
                            ship,
                        });
                    }
                    cx.new(|_| drag.clone())
                })
                .on_drag_move(cx.listener(
                    move |this, event: &DragMoveEvent<OverlayDrag>, _, cx| {
                        let drag = event.drag(cx).clone();
                        let Some(start) = *drag.start.borrow() else {
                            return;
                        };
                        let Some(bounds) = *drag_bounds.borrow() else {
                            return;
                        };
                        let Some(pointer_position) = physics_position(event.event.position, bounds)
                        else {
                            return;
                        };

                        if this.overlay_grab.is_none() {
                            let Some((user_id, ship_position)) = start.ship else {
                                return;
                            };
                            let Some(start_world) = physics_position(start.pointer, bounds) else {
                                return;
                            };
                            this.overlay_grab =
                                Some(ActiveOverlayGrab::new(user_id, ship_position, start_world));
                            this.start_overlay_spring_animation(cx);
                        }

                        let Some(grab) = this.overlay_grab.as_mut() else {
                            return;
                        };
                        if this.core.move_grab(grab, pointer_position) {
                            cx.notify();
                        } else {
                            this.overlay_grab = None;
                        }
                    },
                ))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.release_overlay_grab();
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.release_overlay_grab();
                        cx.notify();
                    }),
                ),
        )
}

fn overlay_ship_snapshots(ships: Vec<ShipState>) -> Vec<ShipSnapshot> {
    ships
        .into_iter()
        .map(|ship| ShipSnapshot {
            user_id: ship.user_id,
            pos_x: ship.position.0,
            pos_y: ship.position.1,
            heading: ship.heading * std::f32::consts::TAU,
            color: ship.color,
        })
        .collect()
}

#[cfg(test)]
fn ship_snapshots(vm: &mut SimulationVM) -> Vec<ShipSnapshot> {
    overlay_ship_snapshots(crate::app::ship_states(vm))
}

fn screen_position_for_physics(position: (f32, f32), bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        bounds.origin.x
            + px(f32::from(bounds.size.width)
                * visible_space_fraction(position.0, VISIBLE_SPACE_WIDTH)),
        bounds.origin.y
            + px(f32::from(bounds.size.height)
                * visible_space_fraction(position.1, VISIBLE_SPACE_HEIGHT)),
    )
}

fn physics_position(position: Point<Pixels>, bounds: Bounds<Pixels>) -> Option<(f32, f32)> {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if width <= 0. || height <= 0. {
        return None;
    }

    Some((
        PHYSICS_SPACE_BUFFER
            + f32::from(position.x - bounds.origin.x) / width * VISIBLE_SPACE_WIDTH,
        PHYSICS_SPACE_BUFFER
            + f32::from(position.y - bounds.origin.y) / height * VISIBLE_SPACE_HEIGHT,
    ))
}

fn ship_under_pointer(
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
    ships: &[ShipSnapshot],
) -> Option<(u64, (f32, f32))> {
    if f32::from(bounds.size.width) <= 0. || f32::from(bounds.size.height) <= 0. {
        return None;
    }

    ships
        .iter()
        .rev()
        .filter_map(|ship| {
            let center = screen_position_for_physics((ship.pos_x, ship.pos_y), bounds);
            let distance = f32::from(position.x - center.x).hypot(f32::from(position.y - center.y));

            (distance <= GRAB_RADIUS_PIXELS).then_some((ship, distance))
        })
        .min_by(|(_, distance_a), (_, distance_b)| distance_a.total_cmp(distance_b))
        .map(|(ship, _)| (ship.user_id, (ship.pos_x, ship.pos_y)))
}

fn debugged_ship(ships: &[ShipSnapshot]) -> Option<&ShipSnapshot> {
    ships
        .iter()
        .find(|ship| ship.user_id == crate::app::USER_ID)
}

fn paint_ship_brackets(
    window: &mut Window,
    center: Point<Pixels>,
    scale: f32,
    half_extent_pixels: f32,
    color: gpui_kit::Hsla,
) {
    let half_extent = px(half_extent_pixels * scale);
    let corner_length = px(half_extent_pixels * 0.4 * scale);
    let left = center.x - half_extent;
    let right = center.x + half_extent;
    let top = center.y - half_extent;
    let bottom = center.y + half_extent;
    let mut path = PathBuilder::stroke(px(1.5 * scale));
    for (start, end) in [
        (point(left, top + corner_length), point(left, top)),
        (point(left, top), point(left + corner_length, top)),
        (point(right - corner_length, top), point(right, top)),
        (point(right, top), point(right, top + corner_length)),
        (point(right, bottom - corner_length), point(right, bottom)),
        (point(right, bottom), point(right - corner_length, bottom)),
        (point(left + corner_length, bottom), point(left, bottom)),
        (point(left, bottom), point(left, bottom - corner_length)),
    ] {
        path.move_to(start);
        path.line_to(end);
    }
    window.paint_path(
        path.build().expect("ship bracket path should be valid"),
        color,
    );
}

fn visible_space_fraction(position: f32, visible_extent: f32) -> f32 {
    (position - PHYSICS_SPACE_BUFFER) / visible_extent
}

fn canvas_scale(canvas_width: f32) -> f32 {
    canvas_width / VISIBLE_SPACE_WIDTH
}

pub(super) fn rgb565_overlay_color(value: u16) -> gpui_kit::Hsla {
    let red = u32::from((value >> 11) & 0x1f) * 255 / 32;
    let green = u32::from((value >> 5) & 0x3f) * 255 / 64;
    let blue = u32::from(value & 0x1f) * 255 / 32;

    rgb((red << 16) | (green << 8) | blue).into()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, Hsla, point, px, rgb, size};

    use super::{
        ShipSnapshot, canvas_scale, debugged_ship, physics_position, rgb565_overlay_color,
        screen_position_for_physics, ship_snapshots, ship_under_pointer, visible_space_fraction,
    };

    #[test]
    fn snapshots_include_only_spawned_ships_and_use_user_color() {
        let mut vm = crate::meivm2::SimulationVM::new();
        vm.make_user(7).set_color(0xff0000);
        assert!(ship_snapshots(&mut vm).is_empty());

        vm.tick(0);
        vm.make_user(8);
        let (_, phy, _) = vm.get_user_and_ship_mut(7).unwrap();
        phy.pos.x = 123.;
        phy.pos.y = 456.;
        phy.heading = 0.25;
        let ships = ship_snapshots(&mut vm);
        assert_eq!(ships.len(), 1);
        assert_eq!(ships[0].user_id, 7);
        assert_eq!((ships[0].pos_x, ships[0].pos_y), (123., 456.));
        assert_eq!(ships[0].heading, std::f32::consts::TAU * 0.25);
        assert_eq!(ships[0].color, 0xf800);
    }

    #[test]
    fn debugged_ship_selects_the_ui_core() {
        let ships = [
            ShipSnapshot {
                user_id: crate::app::USER_ID + 1,
                pos_x: 10.,
                pos_y: 20.,
                heading: 0.,
                color: 0xffff,
            },
            ShipSnapshot {
                user_id: crate::app::USER_ID,
                pos_x: 30.,
                pos_y: 40.,
                heading: 0.,
                color: 0xffff,
            },
        ];

        assert_eq!(
            debugged_ship(&ships).map(|ship| ship.user_id),
            Some(crate::app::USER_ID)
        );
    }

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

    #[test]
    fn pointer_coordinates_map_through_the_preview_bounds() {
        let bounds = Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(1920.), px(1080.)),
        };

        let screen_position = screen_position_for_physics((976., 556.), bounds);
        assert_eq!(screen_position, point(px(970.), px(560.)));
        assert_eq!(
            physics_position(screen_position, bounds),
            Some((976., 556.))
        );
    }

    #[test]
    fn ship_hit_testing_uses_the_32_pixel_grab_radius() {
        let bounds = Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(1920.), px(1080.)),
        };
        let ships = [ShipSnapshot {
            user_id: 7,
            pos_x: 976.,
            pos_y: 556.,
            heading: 0.,
            color: 0xffff,
        }];

        assert_eq!(
            ship_under_pointer(point(px(970.), px(528.)), bounds, &ships),
            Some((7, (976., 556.)))
        );
        assert_eq!(
            ship_under_pointer(point(px(970.), px(527.)), bounds, &ships),
            None
        );
    }

    #[test]
    fn ship_hit_testing_selects_the_nearest_candidate() {
        let bounds = Bounds {
            origin: point(px(10.), px(20.)),
            size: size(px(1920.), px(1080.)),
        };
        let ships = [
            ShipSnapshot {
                user_id: 7,
                pos_x: 976.,
                pos_y: 556.,
                heading: 0.,
                color: 0xffff,
            },
            ShipSnapshot {
                user_id: 8,
                pos_x: 996.,
                pos_y: 556.,
                heading: 0.,
                color: 0xffff,
            },
        ];

        assert_eq!(
            ship_under_pointer(point(px(975.), px(560.)), bounds, &ships),
            Some((7, (976., 556.)))
        );
    }
}
