use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::{
    App, Context, Div, Entity, IntoElement, Render, Window, WindowOptions, div, prelude::*, px,
    relative, rgb,
};
use meivm2::{SimulationVM, VMAccessPriv, opcode::Opcode};
use waveasm::{AssembledProgram, assemble};

const SAMPLE: &str = "; C6 starts with the vector [11, 5, 0, 0]\n\
mov r0, c6\n\
add.w r0, r0, c6\n\
halt\n";
const USER_ID: u64 = 0;
const CODE_START: u16 = 0x0040;

struct WaveApp {
    editor: Entity<EditorState>,
    vm: Box<SimulationVM>,
    program: Option<AssembledProgram>,
    status: String,
}

impl WaveApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("plaintext")
                .default_value(SAMPLE)
        });

        Self {
            editor,
            vm: SimulationVM::new(),
            program: None,
            status: "Edit the sample, then assemble and load it.".to_owned(),
        }
    }

    fn compile_and_load(&mut self, cx: &mut Context<Self>) {
        let source = self.editor.read(cx).text().to_string();
        match assemble(&source) {
            Ok(program) => {
                if program.code.len() > (0x0100 - CODE_START) as usize {
                    self.status = "Program exceeds the 192-word private code region.".to_owned();
                } else {
                    self.load_program(&program);
                    self.status = format!(
                        "Assembled and loaded {} code words and {} memory words.",
                        program.code.len(),
                        program.memory.len()
                    );
                    self.program = Some(program);
                }
            }
            Err(message) => self.status = message,
        }
        cx.notify();
    }

    fn load_program(&mut self, program: &AssembledProgram) {
        self.vm.user_reset(USER_ID);
        for (address, word) in program.memory.iter().copied().enumerate() {
            self.vm
                .make_user(USER_ID)
                .write_priv(0, address as u16, word);
        }
        for (offset, word) in program.code.iter().copied().enumerate() {
            self.vm
                .make_user(USER_ID)
                .write_priv(0, CODE_START + offset as u16, word);
        }
        self.vm.user_restart(USER_ID);
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        self.vm.user_run(USER_ID);
        self.vm.tick(1);
        self.status = "Executed one Wave2 tick.".to_owned();
        cx.notify();
    }

    fn run_batch(&mut self, cx: &mut Context<Self>) {
        self.vm.user_run(USER_ID);
        self.vm.tick(100);
        self.status = "Executed up to 100 Wave2 ticks.".to_owned();
        cx.notify();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(program) = self.program.clone() {
            self.load_program(&program);
            self.status = "CPU reset and program restarted.".to_owned();
        } else {
            self.status = "Assemble a program before restarting.".to_owned();
        }
        cx.notify();
    }

    fn halt(&mut self, cx: &mut Context<Self>) {
        self.vm.user_halt(USER_ID);
        self.status = "CPU halted.".to_owned();
        cx.notify();
    }

    fn register_rows(&self) -> Vec<String> {
        let Some(user) = self.vm.find_user(USER_ID) else {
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

    fn render_debugger(&self) -> impl IntoElement {
        let (running, pc, current_word, instruction) =
            if let Some(user) = self.vm.find_user(USER_ID) {
                let proc = &user.proc;
                let pc = proc.ins_ptr.x;
                let word = user.read_priv(0, pc);
                (proc.is_running, pc, word, Opcode::parse(word).to_string())
            } else {
                (false, CODE_START, 0, "Halt:CatchFire".to_owned())
            };
        let state_rows = self.register_rows();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .w(px(370.))
            .child(
                panel("CPU")
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(label("STATE", true))
                            .child(label(if running { "RUNNING" } else { "HALTED" }, false)),
                    )
                    .child(label(&format!("PC  0x{pc:04X}"), false))
                    .child(label(
                        &format!("NEXT  0x{current_word:04X}  {instruction}"),
                        false,
                    )),
            )
            .child(
                panel("REGISTERS").child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(state_rows.into_iter().map(|row| mono_label(&row))),
                ),
            )
            .child(
                panel("PROGRAM").child(
                    div().flex().flex_col().gap_1().children(
                        self.program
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
}

impl Render for WaveApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.clone();
        div()
            .flex()
            .flex_col()
            .w_full()
            .h_full()
            .gap_4()
            .p_4()
            .bg(rgb(0x0b1020))
            .text_color(rgb(0xe5e7eb))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .child("WAVE2 STUDIO"),
                            )
                            .child(label("Assembly editor | emulator debugger", false)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                button("Assemble").id("assemble").on_click(
                                    cx.listener(|this, _, _, cx| this.compile_and_load(cx)),
                                ),
                            )
                            .child(
                                button("Step")
                                    .id("step")
                                    .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
                            )
                            .child(
                                button("Run 100")
                                    .id("run")
                                    .on_click(cx.listener(|this, _, _, cx| this.run_batch(cx))),
                            )
                            .child(
                                button("Halt")
                                    .id("halt")
                                    .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
                            )
                            .child(
                                button("Restart")
                                    .id("restart")
                                    .on_click(cx.listener(|this, _, _, cx| this.restart(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_2()
                            .child(label("PROGRAM.S", true))
                            .child(
                                div().flex_1().bg(rgb(0x111827)).rounded_md().child(
                                    Editor::new(&self.editor).h(relative(1.)).bordered(false),
                                ),
                            )
                            .child(label(&status, false)),
                    )
                    .child(self.render_debugger()),
            )
    }
}

fn panel(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(rgb(0x111827))
        .rounded_md()
        .child(label(title, true))
}

fn label(text: &str, emphasized: bool) -> Div {
    let element = div().text_size(px(12.)).child(text.to_owned());
    if emphasized {
        element
            .text_color(rgb(0x93c5fd))
            .font_weight(gpui_kit::FontWeight::BOLD)
    } else {
        element.text_color(rgb(0x9ca3af))
    }
}

fn mono_label(text: &str) -> Div {
    div()
        .text_size(px(11.))
        .font_family("monospace")
        .child(text.to_owned())
}

fn button(text: &'static str) -> Div {
    div()
        .px_3()
        .py_2()
        .bg(rgb(0x1d4ed8))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .child(text)
}

fn main() {
    gpui_kit::application().run(|cx: &mut App| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| WaveApp::new(window, cx))
        })
        .expect("failed to open Wave2 Studio window");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_upstream_syntax_and_memory_section() {
        let program =
            assemble(".memory\n000b 0005\n.code\nmov r0, c6\nadd.w r0, r0, c6\nhalt\n").unwrap();

        assert_eq!(program.memory, [0x000b, 0x0005]);
        assert_eq!(program.code, [0x8604, 0x8609, 0x0000]);
    }

    #[test]
    fn reports_upstream_parser_diagnostics() {
        let error = assemble("mov r0, unknown").unwrap_err();
        assert!(error.contains("program.w2s:1:"));
    }

    #[test]
    fn assembles_upstream_labels() {
        let program = assemble(".code\n:start\nnop\njmp :start\n").unwrap();
        assert!(!program.code.is_empty());
    }

    #[test]
    fn assembled_code_runs_in_meivm2() {
        let program = assemble("mov r0, c6\nadd.w r0, r0, c6\nhalt").unwrap();
        let mut vm = SimulationVM::new();
        vm.user_reset(USER_ID);
        for (offset, word) in program.code.into_iter().enumerate() {
            vm.make_user(USER_ID)
                .write_priv(0, CODE_START + offset as u16, word);
        }
        vm.user_restart(USER_ID);
        vm.user_run(USER_ID);
        vm.tick(3);

        let user = vm.find_user(USER_ID).unwrap();
        assert_eq!((user.proc.reg[0].x, user.proc.reg[0].y), (22, 10));
        assert!(!user.proc.is_running);
    }

    #[test]
    fn upstream_memory_section_loads_into_the_vm() {
        let program = assemble(".memory\n1234\n.code\nmov r0, c0\nhalt").unwrap();
        let mut vm = SimulationVM::new();
        vm.user_reset(USER_ID);
        for (address, word) in program.memory.into_iter().enumerate() {
            vm.make_user(USER_ID).write_priv(0, address as u16, word);
        }
        for (offset, word) in program.code.into_iter().enumerate() {
            vm.make_user(USER_ID)
                .write_priv(0, CODE_START + offset as u16, word);
        }
        vm.user_restart(USER_ID);
        vm.user_run(USER_ID);
        vm.tick(2);

        assert_eq!(vm.find_user(USER_ID).unwrap().proc.reg[0].x, 0x1234);
    }
}
