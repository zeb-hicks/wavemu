use gpui_kit::{Div, IntoElement, div, prelude::*, px};
use meivm2::{FlightModule, NavModule, PhysicsEntity, SimulationVM, VMAccessPriv};

use crate::app::{CODE_START, WaveApp, theme::Palette};

use super::components::{label, mono_label, panel, vector_register};

pub(super) fn render(app: &mut WaveApp, palette: &Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_4()
        .w(px(420.))
        .child(cpu_panel(app, palette))
        .child(register_panel(app, palette))
        .child(ship_panel(app, palette))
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
        vector_register(&format!("C{index}"), [reg.x, reg.y, reg.z, reg.w], palette)
    }));
    registers.extend(proc.reg.iter().enumerate().map(|(index, reg)| {
        vector_register(&format!("R{index}"), [reg.x, reg.y, reg.z, reg.w], palette)
    }));
    registers.push(vector_register(
        "RI",
        [
            proc.ins_ptr.x,
            proc.ins_ptr.y,
            proc.ins_ptr.z,
            proc.ins_ptr.w,
        ],
        palette,
    ));
    registers
}

fn ship_panel(app: &mut WaveApp, palette: &Palette) -> Div {
    let Some(user) = app.vm.find_user(crate::app::USER_ID) else {
        return panel("SHIP", palette).child(label("No ship state yet", false, palette));
    };

    let ship = &user.ship;
    let flight = &ship.flight;
    let nav = &ship.nav;
    let heading = (ship.phy.heading * 360.0).rem_euclid(360.0);

    panel("SHIP", palette)
        .child(physics_details(&ship.phy, heading, palette))
        .child(flight_details(flight, palette))
        .child(navigation_details(nav, palette))
}

fn physics_details(physics: &PhysicsEntity, heading: f32, palette: &Palette) -> Div {
    div()
        .child(label("PHYSICS", true, palette))
        .child(mono_label(&format!(
            "POS  X {:8.2}  Y {:8.2}  HDG {heading:6.2} deg",
            physics.pos.x, physics.pos.y
        )))
}

fn flight_details(flight: &FlightModule, palette: &Palette) -> Div {
    let engine = flight.engine;

    div()
        .child(label("FLIGHT CONTROL  0x4000", true, palette))
        .child(mono_label(&format!(
            "RRV  X {:>7.2}  Y {:>7.2}",
            fixed_8_8(flight.req_vel_x),
            fixed_8_8(flight.req_vel_y)
        )))
        .child(mono_label(&format!(
            "CRV  X {:>7.2}  Y {:>7.2}",
            fixed_8_8(flight.current_vel_x),
            fixed_8_8(flight.current_vel_y)
        )))
        .child(mono_label(&format!(
            "RH   0x{:04X}       CAH  0x{:04X} ({:.2} deg)",
            flight.req_heading,
            flight.current_compass,
            heading_from_register(flight.current_compass)
        )))
        .child(mono_label(&format!(
            "EEN  0x{engine:04X}  Y+{} Y-{} X+{} X-{} GYRO{} {}",
            enabled(engine & 0x01),
            enabled(engine & 0x02),
            enabled(engine & 0x04),
            enabled(engine & 0x08),
            enabled(engine & 0x10),
            if engine & 0x20 != 0 { "ABS" } else { "REL" }
        )))
        .child(mono_label(&format!(
            "SHCC 0x{:04X}       SHCM 0x{:04X}",
            flight.color, flight.color_mix
        )))
}

fn navigation_details(nav: &NavModule, palette: &Palette) -> Div {
    div()
        .child(label("NAV MODULE  0x4050", true, palette))
        .child(mono_label(&format!(
            "NAS  X {:>5}  Y {:>5}",
            nav.current_ship_x, nav.current_ship_y
        )))
        .child(mono_label(&format!(
            "NTS  X {:>5}  Y {:>5}  Z {:>5}  W {:>5}",
            nav.target_screen_x, nav.target_screen_y, nav.target_screen_z, nav.target_screen_w
        )))
}

fn next_instruction(vm: &mut SimulationVM) -> Option<String> {
    vm.threads()
        .next()?
        .rsplit_once(": ")
        .map(|(_, instruction)| instruction.to_owned())
}

fn fixed_8_8(value: u16) -> f32 {
    f32::from(value as i16) / 256.0
}

fn heading_from_register(value: u16) -> f32 {
    f32::from(value & 0x7fff) * 360.0 / 32768.0
}

fn enabled(bit: u16) -> &'static str {
    if bit != 0 { "+" } else { "-" }
}
