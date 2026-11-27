use gpui_kit::{
    Context, Div, Hsla, IntoElement, MouseButton, PathBuilder, Window, canvas, div, point,
    prelude::*, px,
};
use meivm2::{RadModule, SimulationVM, VMAccessPriv};

use crate::app::{CODE_START, WaveApp, theme::Palette};

use super::components::{VectorGrouping, label, panel, vector_register};
use super::overlay::rgb565_overlay_color;

const RADAR_DISPLAY_RANGE: f32 = 1200.;
const RADAR_SCALE_STEP: f32 = 100.;
const PHYSICS_SPACE_WIDTH: f32 = 1920.;
const PHYSICS_SPACE_HEIGHT: f32 = 1080.;
const MIN_ROTATION_SWEEP: f32 = std::f32::consts::TAU / 48.;
const MAX_ROTATION_SWEEP: f32 = std::f32::consts::TAU * 0.8;
const ROTATION_SPEED_HALVING_STEP: f32 = 256.;

pub(super) fn render(
    app: &mut WaveApp,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .w(px(420.))
        .child(cpu_panel(app, palette))
        .child(register_panel(app, palette))
        .child(ship_panel(app, palette, cx))
}

fn cpu_panel(app: &mut WaveApp, palette: &Palette) -> Div {
    let instruction = next_instruction(&mut app.vm).unwrap_or_else(|| "unavailable".to_owned());
    let (pc, current_word) = if let Some(user) = app.vm.find_user(crate::app::USER_ID) {
        let proc = &user.proc;
        let pc = proc.ins_ptr.x;
        (pc, user.read_priv(0, pc))
    } else {
        (CODE_START, 0)
    };

    panel("CPU", palette)
        .child(label(&format!("PC  0x{pc:04X}"), false, palette))
        .child(label(
            &format!("NEXT  0x{current_word:04X}  {instruction}"),
            false,
            palette,
        ))
}

fn register_panel(app: &mut WaveApp, palette: &Palette) -> Div {
    panel("REGISTERS", palette).child(register_grid(app, palette))
}

fn register_grid(app: &mut WaveApp, palette: &Palette) -> Div {
    div()
        .grid()
        .grid_cols(2)
        .gap_1()
        .children(register_elements(app, palette))
}

fn register_elements(app: &mut WaveApp, palette: &Palette) -> Vec<Div> {
    let Some(user) = app.vm.find_user(crate::app::USER_ID) else {
        return vec![label("No CPU state yet", false, palette)];
    };
    let proc = &user.proc;
    let mut registers = Vec::with_capacity(16);
    registers.extend(proc.cval.iter().enumerate().map(|(index, reg)| {
        vector_register(
            Some(&format!("C{index}")),
            [reg.x, reg.y, reg.z, reg.w],
            VectorGrouping::Words,
            palette,
        )
    }));
    registers.extend(proc.reg.iter().enumerate().map(|(index, reg)| {
        vector_register(
            Some(&format!("R{index}")),
            [reg.x, reg.y, reg.z, reg.w],
            VectorGrouping::Words,
            palette,
        )
    }));
    registers.push(vector_register(
        Some("RI"),
        [
            proc.ins_ptr.x,
            proc.ins_ptr.y,
            proc.ins_ptr.z,
            proc.ins_ptr.w,
        ],
        VectorGrouping::Words,
        palette,
    ));
    registers
}

fn ship_panel(app: &mut WaveApp, palette: &Palette, cx: &mut Context<WaveApp>) -> Div {
    let mut entity_positions = Vec::new();
    app.vm.users_apply(|candidate, _| {
        entity_positions.push((
            candidate.eid,
            (candidate.ship.phy.pos.x, candidate.ship.phy.pos.y),
        ));
    });

    let Some(user) = app.vm.find_user(crate::app::USER_ID) else {
        return panel("SHIP HUD", palette).child(label("No ship state yet", false, palette));
    };

    let ship = &user.ship;
    let radar_contacts = radar_contacts(
        &ship.rad,
        (ship.phy.pos.x, ship.phy.pos.y),
        &entity_positions,
    );

    panel("SHIP HUD", palette).child(ship_hud(
        ship.phy.heading,
        (ship.phy.vel.x, ship.phy.vel.y),
        (ship.phy.accel.x, ship.phy.accel.y),
        ship.flight.color,
        ship.flight.engine,
        ship.flight.req_heading,
        &radar_contacts,
        app.show_velocity_vector,
        app.show_heading_visualization,
        app.show_thrust_vectors,
        app.show_radar_contacts,
        app.show_primary_ship_identifier,
        palette,
        cx,
    ))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RadarContact {
    dx: f32,
    dy: f32,
    distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum HeadingCommand {
    Absolute(f32),
    Relative(i16),
}

fn radar_contacts(
    radar: &RadModule,
    ship_position: (f32, f32),
    entity_positions: &[(u32, (f32, f32))],
) -> Vec<RadarContact> {
    let scan_count = usize::from(radar.number_scan_returns).min(radar.scans.len());
    radar.scans[..scan_count]
        .iter()
        .filter_map(|(distance, _, entity_id)| {
            let (_, target_position) = entity_positions
                .iter()
                .find(|(candidate_id, _)| candidate_id == entity_id)?;
            Some(RadarContact {
                dx: wrapped_delta(target_position.0 - ship_position.0, PHYSICS_SPACE_WIDTH),
                dy: wrapped_delta(target_position.1 - ship_position.1, PHYSICS_SPACE_HEIGHT),
                distance: f32::from(*distance),
            })
        })
        .collect()
}

fn wrapped_delta(delta: f32, extent: f32) -> f32 {
    let margin = 16.;
    let period = extent + margin * 2.;
    (delta + period / 2.).rem_euclid(period) - period / 2.
}

fn ship_hud(
    heading_turns: f32,
    velocity: (f32, f32),
    acceleration: (f32, f32),
    color: u16,
    engine: u16,
    requested_heading: u16,
    contacts: &[RadarContact],
    show_velocity: bool,
    show_heading: bool,
    show_thrust: bool,
    show_radar: bool,
    show_identification: bool,
    palette: &Palette,
    cx: &mut Context<WaveApp>,
) -> Div {
    let flags = engine_flag_states(engine);
    let left_flags = [("Y+", flags[0]), ("Y-", flags[1]), ("X+", flags[2])];
    let right_flags = [("X-", flags[3]), ("GYRO", flags[4]), ("ABS", flags[5])];
    let heading_command = heading_command(engine, requested_heading);

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(engine_flag_column(&left_flags, palette))
                .child(ship_scope(
                    heading_turns,
                    velocity,
                    acceleration,
                    color,
                    heading_command,
                    contacts,
                    show_velocity,
                    show_heading,
                    show_thrust,
                    show_radar,
                    palette,
                ))
                .child(engine_flag_column(&right_flags, palette)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_4()
                .child(with_tooltip(
                    vector_legend("VEL", palette.foreground, show_velocity, palette).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.show_velocity_vector = !this.show_velocity_vector;
                            cx.notify();
                        }),
                    ),
                    "legend-velocity",
                    "Velocity",
                    palette,
                ))
                .child(with_tooltip(
                    vector_legend("RH", palette.accent_foreground, show_heading, palette)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_heading_visualization = !this.show_heading_visualization;
                                cx.notify();
                            }),
                        ),
                    "legend-heading",
                    "Relative Heading",
                    palette,
                ))
                .child(with_tooltip(
                    vector_legend("THR", palette.foreground, show_thrust, palette).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.show_thrust_vectors = !this.show_thrust_vectors;
                            cx.notify();
                        }),
                    ),
                    "legend-thrust",
                    "Thrust Vectors",
                    palette,
                ))
                .child(with_tooltip(
                    vector_legend(
                        &format!("RAD {}", contacts.len()),
                        palette.warning_foreground,
                        show_radar,
                        palette,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.show_radar_contacts = !this.show_radar_contacts;
                            cx.notify();
                        }),
                    ),
                    "legend-radar",
                    "Radar Contacts",
                    palette,
                ))
                .child(with_tooltip(
                    vector_legend(
                        "IDENT",
                        palette.accent_foreground,
                        show_identification,
                        palette,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.show_primary_ship_identifier = !this.show_primary_ship_identifier;
                            cx.notify();
                        }),
                    ),
                    "legend-identification",
                    "Identify My Ship",
                    palette,
                )),
        )
}

fn with_tooltip(
    element: Div,
    id: &'static str,
    message: &'static str,
    palette: &Palette,
) -> impl IntoElement {
    let background = palette.surface;
    let foreground = palette.foreground;
    let border = palette.border;
    element.id(id).tooltip(move |_, cx| {
        cx.new(|_| TooltipContent {
            message,
            background,
            foreground,
            border,
        })
        .into()
    })
}

struct TooltipContent {
    message: &'static str,
    background: Hsla,
    foreground: Hsla,
    border: Hsla,
}

impl Render for TooltipContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .bg(self.background)
            .border_1()
            .border_color(self.border)
            .rounded_md()
            .text_color(self.foreground)
            .text_size(px(12.))
            .child(self.message)
    }
}

fn ship_scope(
    heading_turns: f32,
    velocity: (f32, f32),
    acceleration: (f32, f32),
    color: u16,
    heading_command: Option<HeadingCommand>,
    contacts: &[RadarContact],
    show_velocity: bool,
    show_heading: bool,
    show_thrust: bool,
    show_radar: bool,
    palette: &Palette,
) -> Div {
    let contacts = contacts.to_vec();
    let ship_color = rgb565_overlay_color(color);
    let outline = palette.accent_foreground;
    let velocity_color = palette.foreground;
    let x_thrust_color = palette.danger_foreground;
    let y_thrust_color = palette.success_foreground;
    let heading_color = palette.accent_foreground;
    let radar_color = palette.warning_foreground;
    let grid_color = palette.border;
    div()
        .w(px(240.))
        .h(px(240.))
        .flex_shrink_0()
        .bg(palette.background)
        .border_1()
        .border_color(palette.border)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let center = point(
                        bounds.origin.x + px(f32::from(bounds.size.width) / 2.),
                        bounds.origin.y + px(f32::from(bounds.size.height) / 2.),
                    );
                    let radar_radius =
                        f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.45;

                    for range in (RADAR_SCALE_STEP as usize..=RADAR_DISPLAY_RANGE as usize)
                        .step_by(RADAR_SCALE_STEP as usize)
                    {
                        let radius = exponential_scale(
                            range as f32,
                            RADAR_DISPLAY_RANGE,
                            radar_radius,
                            RADAR_SCALE_STEP,
                        );
                        paint_circle(window, center, radius, grid_color);
                    }
                    let mut crosshair = PathBuilder::stroke(px(1.));
                    crosshair.move_to(point(center.x - px(radar_radius), center.y));
                    crosshair.line_to(point(center.x + px(radar_radius), center.y));
                    crosshair.move_to(point(center.x, center.y - px(radar_radius)));
                    crosshair.line_to(point(center.x, center.y + px(radar_radius)));
                    window.paint_path(
                        crosshair
                            .build()
                            .expect("radar crosshair path should be valid"),
                        grid_color,
                    );

                    if show_radar {
                        for contact in contacts {
                            let relative_distance = contact.dx.hypot(contact.dy);
                            if relative_distance == 0. {
                                continue;
                            }
                            let radius = exponential_scale(
                                contact.distance,
                                RADAR_DISPLAY_RANGE,
                                radar_radius,
                                RADAR_SCALE_STEP,
                            );
                            let x = contact.dx / relative_distance * radius;
                            let y = contact.dy / relative_distance * radius;
                            let center = point(center.x + px(x), center.y + px(y));
                            let mut marker = PathBuilder::fill();
                            marker.move_to(point(center.x, center.y - px(4.)));
                            marker.line_to(point(center.x + px(4.), center.y));
                            marker.line_to(point(center.x, center.y + px(4.)));
                            marker.line_to(point(center.x - px(4.), center.y));
                            marker.line_to(point(center.x, center.y - px(4.)));
                            window.paint_path(
                                marker.build().expect("radar contact path should be valid"),
                                radar_color,
                            );
                        }
                    }

                    let (heading_sin, heading_cos) =
                        (heading_turns * std::f32::consts::TAU).sin_cos();
                    let speed = velocity.0.hypot(velocity.1);
                    if show_velocity && speed > 0. {
                        paint_arrow(
                            window,
                            center,
                            (velocity.0 / speed, velocity.1 / speed),
                            exponential_scale(speed, 1024., radar_radius * 0.78, RADAR_SCALE_STEP),
                            velocity_color,
                        );
                    }
                    let (x_thrust, y_thrust) = local_thrust_components(heading_turns, acceleration);
                    if show_thrust && x_thrust != 0. {
                        let direction = (heading_cos, heading_sin);
                        paint_arrow(
                            window,
                            center,
                            (
                                direction.0 * x_thrust.signum(),
                                direction.1 * x_thrust.signum(),
                            ),
                            exponential_scale(x_thrust.abs(), 0.25, radar_radius * 0.7, 0.25 / 8.),
                            x_thrust_color,
                        );
                    }
                    if show_thrust && y_thrust != 0. {
                        let max_thrust = if y_thrust < 0. { 0.25 } else { 7. };
                        let direction = (heading_sin, -heading_cos);
                        paint_arrow(
                            window,
                            center,
                            (
                                direction.0 * y_thrust.signum(),
                                direction.1 * y_thrust.signum(),
                            ),
                            exponential_scale(
                                y_thrust.abs(),
                                max_thrust,
                                radar_radius * 0.7,
                                max_thrust / 8.,
                            ),
                            y_thrust_color,
                        );
                    }
                    if show_heading {
                        match heading_command {
                            Some(HeadingCommand::Absolute(requested_heading)) => {
                                let (sin, cos) =
                                    (requested_heading * std::f32::consts::TAU).sin_cos();
                                paint_arrow(
                                    window,
                                    center,
                                    (sin, -cos),
                                    radar_radius * 0.82,
                                    heading_color,
                                );
                            }
                            Some(HeadingCommand::Relative(rotation_speed)) => {
                                paint_rotation_arc(
                                    window,
                                    center,
                                    heading_turns,
                                    rotation_speed,
                                    30.,
                                    heading_color,
                                );
                            }
                            None => {}
                        }
                    }

                    let vertices = [
                        (0., -24.),
                        (11., -8.),
                        (14., 18.),
                        (0., 12.),
                        (-14., 18.),
                        (-11., -8.),
                    ];
                    let points = vertices.map(|(x, y)| {
                        point(
                            center.x + px(x * heading_cos - y * heading_sin),
                            center.y + px(x * heading_sin + y * heading_cos),
                        )
                    });
                    let mut fill = PathBuilder::fill();
                    fill.move_to(points[0]);
                    for point in points.iter().skip(1) {
                        fill.line_to(*point);
                    }
                    fill.line_to(points[0]);
                    window.paint_path(
                        fill.build().expect("ship graphic path should be valid"),
                        ship_color,
                    );

                    let mut stroke = PathBuilder::stroke(px(1.5));
                    stroke.move_to(points[0]);
                    for point in points.iter().skip(1) {
                        stroke.line_to(*point);
                    }
                    stroke.line_to(points[0]);
                    window.paint_path(
                        stroke.build().expect("ship outline path should be valid"),
                        outline,
                    );
                },
            )
            .size_full(),
        )
}

fn paint_circle(
    window: &mut Window,
    center: gpui_kit::Point<gpui_kit::Pixels>,
    radius: f32,
    color: Hsla,
) {
    let radius = px(radius);
    let radii = point(radius, radius);
    let mut path = PathBuilder::stroke(px(1.));
    path.move_to(point(center.x - radius, center.y));
    path.arc_to(
        radii,
        px(0.),
        false,
        true,
        point(center.x + radius, center.y),
    );
    path.arc_to(
        radii,
        px(0.),
        false,
        true,
        point(center.x - radius, center.y),
    );
    window.paint_path(
        path.build().expect("radar range path should be valid"),
        color,
    );
}

fn paint_arrow(
    window: &mut Window,
    origin: gpui_kit::Point<gpui_kit::Pixels>,
    direction: (f32, f32),
    length: f32,
    color: Hsla,
) {
    if length <= 0. {
        return;
    }
    let end = point(
        origin.x + px(direction.0 * length),
        origin.y + px(direction.1 * length),
    );
    let mut path = PathBuilder::stroke(px(2.));
    path.move_to(origin);
    path.line_to(end);
    window.paint_path(
        path.build().expect("ship vector path should be valid"),
        color,
    );
    paint_arrow_head(window, end, direction, color);
}

fn paint_rotation_arc(
    window: &mut Window,
    center: gpui_kit::Point<gpui_kit::Pixels>,
    forward_turns: f32,
    rotation_speed: i16,
    radius: f32,
    color: Hsla,
) {
    let sweep = rotation_sweep_radians(rotation_speed);
    if sweep == 0. {
        return;
    }

    let end_turns = forward_turns + sweep / std::f32::consts::TAU;
    let segments = ((sweep.abs() / std::f32::consts::TAU * 48.).ceil() as usize).max(1);
    let mut path = PathBuilder::stroke(px(2.));
    for step in 0..=segments {
        let turns = forward_turns + (end_turns - forward_turns) * step as f32 / segments as f32;
        let (sin, cos) = (turns * std::f32::consts::TAU).sin_cos();
        let point = point(center.x + px(sin * radius), center.y - px(cos * radius));
        if step == 0 {
            path.move_to(point);
        } else {
            path.line_to(point);
        }
    }
    window.paint_path(
        path.build()
            .expect("relative heading arc path should be valid"),
        color,
    );

    let (sin, cos) = (end_turns * std::f32::consts::TAU).sin_cos();
    let direction = sweep.signum();
    paint_arrow_head(
        window,
        point(center.x + px(sin * radius), center.y - px(cos * radius)),
        (cos * direction, sin * direction),
        color,
    );
}

fn paint_arrow_head(
    window: &mut Window,
    tip: gpui_kit::Point<gpui_kit::Pixels>,
    direction: (f32, f32),
    color: Hsla,
) {
    let base = point(tip.x - px(direction.0 * 8.), tip.y - px(direction.1 * 8.));
    let left = point(
        base.x + px(-direction.1 * 4.),
        base.y + px(direction.0 * 4.),
    );
    let right = point(
        base.x - px(-direction.1 * 4.),
        base.y - px(direction.0 * 4.),
    );
    let mut path = PathBuilder::stroke(px(2.));
    path.move_to(left);
    path.line_to(tip);
    path.line_to(right);
    window.paint_path(path.build().expect("arrowhead path should be valid"), color);
}

fn engine_flag_column(flags: &[(&'static str, bool)], palette: &Palette) -> Div {
    div().flex().flex_col().justify_center().gap_3().children(
        flags
            .iter()
            .map(|(name, active)| status_indicator(name, *active, palette)),
    )
}

fn vector_legend(name: &str, color: Hsla, enabled: bool, palette: &Palette) -> Div {
    let legend_color = if enabled { color } else { palette.border };
    let text_color = if enabled {
        palette.muted_foreground
    } else {
        palette.border
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .bg(palette.surface)
        .border_1()
        .border_color(if enabled {
            palette.input_border
        } else {
            palette.border
        })
        .rounded(px(20.))
        .cursor_pointer()
        .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(legend_color))
        .child(
            div()
                .text_size(px(11.))
                .text_color(text_color)
                .child(name.to_owned()),
        )
}

fn status_indicator(name: &'static str, active: bool, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(10.))
        .text_color(if active {
            palette.success_foreground
        } else {
            palette.muted_foreground
        })
        .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(if active {
            palette.success_foreground
        } else {
            palette.border
        }))
        .child(name)
}

fn next_instruction(vm: &mut SimulationVM) -> Option<String> {
    vm.threads()
        .next()?
        .rsplit_once(": ")
        .map(|(_, instruction)| instruction.to_owned())
}

fn exponential_scale(value: f32, max_value: f32, max_radius: f32, input_step: f32) -> f32 {
    if value <= 0. || max_value <= 0. || input_step <= 0. {
        return 0.;
    }

    let remaining = 2_f32.powf(-value.clamp(0., max_value) / input_step);
    let max_remaining = 2_f32.powf(-max_value / input_step);
    (1. - remaining) / (1. - max_remaining) * max_radius
}

fn local_thrust_components(heading_turns: f32, acceleration: (f32, f32)) -> (f32, f32) {
    let (sin, cos) = (heading_turns * std::f32::consts::TAU).sin_cos();
    (
        acceleration.0 * cos + acceleration.1 * sin,
        acceleration.0 * sin - acceleration.1 * cos,
    )
}

fn engine_flag_states(engine: u16) -> [bool; 6] {
    [0x01, 0x02, 0x04, 0x08, 0x10, 0x20].map(|mask| engine & mask != 0)
}

fn heading_command(engine: u16, requested: u16) -> Option<HeadingCommand> {
    if engine & 0x20 != 0 {
        (requested < 0x8000).then(|| HeadingCommand::Absolute(f32::from(requested) / 32768.))
    } else {
        Some(HeadingCommand::Relative(requested as i16))
    }
}

fn rotation_sweep_radians(rotation_speed: i16) -> f32 {
    if rotation_speed == 0 {
        return 0.;
    }

    let magnitude = f32::from(rotation_speed.unsigned_abs());
    let sweep = MIN_ROTATION_SWEEP
        + (MAX_ROTATION_SWEEP - MIN_ROTATION_SWEEP)
            * (1. - 2_f32.powf(-magnitude / ROTATION_SPEED_HALVING_STEP));
    sweep.copysign(f32::from(rotation_speed))
}

#[cfg(test)]
mod tests {
    use meivm2::RadModule;

    use super::{
        HeadingCommand, MAX_ROTATION_SWEEP, MIN_ROTATION_SWEEP, RadarContact, engine_flag_states,
        exponential_scale, heading_command, local_thrust_components, radar_contacts,
        rotation_sweep_radians,
    };

    #[test]
    fn engine_flags_decode_each_enable_and_mode_bit() {
        assert_eq!(engine_flag_states(0), [false; 6]);
        assert_eq!(
            engine_flag_states(0b10_0101),
            [true, false, true, false, false, true]
        );
        assert_eq!(engine_flag_states(0x003f), [true; 6]);
    }

    #[test]
    fn exponential_scale_halves_each_equal_input_step_and_saturates_at_range() {
        let first = exponential_scale(100., 1200., 100., 100.);
        let second = exponential_scale(200., 1200., 100., 100.);
        let third = exponential_scale(300., 1200., 100., 100.);

        assert_eq!(exponential_scale(0., 1200., 100., 100.), 0.);
        assert!(((second - first) * 2. - first).abs() < 0.001);
        assert!(((third - second) * 2. - (second - first)).abs() < 0.001);
        assert_eq!(exponential_scale(1200., 1200., 100., 100.), 100.);
        assert_eq!(exponential_scale(2000., 1200., 100., 100.), 100.);
    }

    #[test]
    fn thrust_acceleration_is_resolved_along_ship_local_axes() {
        assert_eq!(local_thrust_components(0., (0.25, -7.)), (0.25, 7.));
        let (x, y) = local_thrust_components(0.25, (3., 2.));
        assert!((x - 2.).abs() < 0.001);
        assert!((y - 3.).abs() < 0.001);
    }

    #[test]
    fn relative_heading_command_preserves_signed_rotation_speed() {
        assert_eq!(
            heading_command(0, 0x0040),
            Some(HeadingCommand::Relative(64))
        );
        assert_eq!(
            heading_command(0, 0xffc0),
            Some(HeadingCommand::Relative(-64))
        );
    }

    #[test]
    fn absolute_heading_command_decodes_compass_and_rejects_invalid_values() {
        assert_eq!(
            heading_command(0x20, 0x4000),
            Some(HeadingCommand::Absolute(0.5))
        );
        assert_eq!(heading_command(0x20, 0x8000), None);
    }

    #[test]
    fn relative_rotation_arc_grows_exponentially_with_signed_16_bit_speed() {
        let slow = rotation_sweep_radians(1);
        let medium = rotation_sweep_radians(256);
        let fast = rotation_sweep_radians(512);

        assert_eq!(rotation_sweep_radians(0), 0.);
        assert!(slow < medium && medium < fast);
        assert_eq!(rotation_sweep_radians(-256), -medium);
        assert!(((MAX_ROTATION_SWEEP - medium) - 2. * (MAX_ROTATION_SWEEP - fast)).abs() < 0.001);
        assert!(rotation_sweep_radians(i16::MAX) >= MIN_ROTATION_SWEEP);
        assert!((rotation_sweep_radians(i16::MIN) + MAX_ROTATION_SWEEP).abs() < 0.001);
        assert!(slow < MAX_ROTATION_SWEEP);
    }

    #[test]
    fn radar_contacts_use_reported_ids_and_wrapped_ship_positions() {
        let radar = RadModule {
            number_scan_returns: 2,
            scans: [
                (32, 1, 42),
                (400, 1, 99),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
                (0, 0, 0),
            ],
            ..RadModule::default()
        };
        let contacts = radar_contacts(
            &radar,
            (1936., 556.),
            &[(42, (16., 556.)), (7, (1900., 556.))],
        );

        assert_eq!(
            contacts,
            [RadarContact {
                dx: 32.,
                dy: 0.,
                distance: 32.
            }]
        );
    }
}
