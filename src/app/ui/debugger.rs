use gpui_kit::{IntoElement, div, prelude::*, px};
use meivm2::{VMAccessPriv, opcode::Opcode};

use crate::app::{CODE_START, WaveApp, theme::Palette};

use super::components::{label, mono_label, panel};

pub(super) fn render(app: &WaveApp, palette: &Palette) -> impl IntoElement {
    let (pc, current_word, instruction) = if let Some(user) = app.vm.find_user(crate::app::USER_ID)
    {
        let proc = &user.proc;
        let pc = proc.ins_ptr.x;
        let word = user.read_priv(0, pc);
        (pc, word, Opcode::parse(word).to_string())
    } else {
        (CODE_START, 0, "Halt:CatchFire".to_owned())
    };
    let state_rows = register_rows(app);

    div()
        .flex()
        .flex_col()
        .gap_4()
        .w(px(370.))
        .child(
            panel("CPU", palette)
                .child(label(&format!("PC  0x{pc:04X}"), false, palette))
                .child(label(
                    &format!("NEXT  0x{current_word:04X}  {instruction}"),
                    false,
                    palette,
                )),
        )
        .child(
            panel("REGISTERS", palette).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(state_rows.into_iter().map(|row| mono_label(&row))),
            ),
        )
        .child(
            panel("PROGRAM", palette).child(
                div().flex().flex_col().gap_1().children(
                    app.program
                        .iter()
                        .flat_map(|program| program.code.iter().copied())
                        .enumerate()
                        .take(12)
                        .map(|(offset, word)| {
                            let address = CODE_START + offset as u16;
                            let active = address == pc;
                            mono_label(&format!(
                                "{}  {address:04X}: {word:04X}  {}",
                                if active { ">" } else { " " },
                                Opcode::parse(word)
                            ))
                        }),
                ),
            ),
        )
}

fn register_rows(app: &WaveApp) -> Vec<String> {
    let Some(user) = app.vm.find_user(crate::app::USER_ID) else {
        return vec!["No CPU state yet".to_owned()];
    };
    let proc = &user.proc;
    let mut rows = proc
        .cval
        .iter()
        .enumerate()
        .map(|(index, reg)| {
            format!(
                "C{index}  {:04X} {:04X} {:04X} {:04X}",
                reg.x, reg.y, reg.z, reg.w
            )
        })
        .collect::<Vec<_>>();
    rows.extend(proc.reg.iter().enumerate().map(|(index, reg)| {
        format!(
            "R{index}  {:04X} {:04X} {:04X} {:04X}",
            reg.x, reg.y, reg.z, reg.w
        )
    }));
    rows.push(format!(
        "RI  {:04X} {:04X} {:04X} {:04X}",
        proc.ins_ptr.x, proc.ins_ptr.y, proc.ins_ptr.z, proc.ins_ptr.w
    ));
    rows
}
