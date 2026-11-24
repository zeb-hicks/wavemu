use gpui_kit::{Div, IntoElement, div, prelude::*, px};
use meivm2::{VMAccessPriv, opcode::Opcode};

use crate::app::{CODE_START, WaveApp, theme::Palette};

use super::components::{label, mono_label, panel, vector_register};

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
    let registers = register_elements(app, palette);

    div()
        .flex()
        .flex_col()
        .gap_4()
        .w(px(420.))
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
            panel("REGISTERS", palette)
                .child(div().grid().grid_cols(2).gap_1().children(registers)),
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

fn register_elements(app: &WaveApp, palette: &Palette) -> Vec<Div> {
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
