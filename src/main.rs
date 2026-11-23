use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::Duration,
};

use gpui_kit::base::input::{GutterClickEvent, GutterDecorationShape};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::input::{
    GutterDecoration, GutterDecorationCollection, InputState, NumberInput,
};
use gpui_kit::{
    App, Context, Div, Entity, IntoElement, Render, Subscription, Window, WindowOptions, div,
    prelude::*, px, relative, rgb,
};
use meivm2::{SimulationVM, VMAccessPriv, opcode::Opcode};
use waveasm::{AssembledProgram, assemble};

const SAMPLE: &str = "; C6 starts with the vector [11, 5, 0, 0]\n\
mov r0, c6\n\
add.w r0, r0, c6\n\
halt\n";
const USER_ID: u64 = 0;
const CODE_START: u16 = 0x0040;
const DEFAULT_TICK_RATE: u32 = 60;
const TICK_RATE_STEP: u32 = 10;
const MIN_TICK_RATE: u32 = 1;
const MAX_TICK_RATE: u32 = 10_000;
const RUN_UPDATE_INTERVAL: Duration = Duration::from_millis(16);
const MAX_TICKS_PER_UPDATE: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VmRunState {
    Halted,
    Running,
    Breakpoint(u16),
}

impl VmRunState {
    fn label(self) -> String {
        match self {
            Self::Halted => "HALTED".to_owned(),
            Self::Running => "RUNNING".to_owned(),
            Self::Breakpoint(address) => format!("BREAKPOINT 0x{address:04X}"),
        }
    }
}

struct WaveApp {
    editor: Entity<EditorState>,
    breakpoint_decorations: GutterDecorationCollection,
    _breakpoint_subscription: Subscription,
    tick_rate_input: Entity<InputState>,
    tick_rate: u32,
    vm: Box<SimulationVM>,
    program: Option<AssembledProgram>,
    loaded_source: Option<String>,
    run_state: VmRunState,
    run_generation: u64,
    status: String,
}

impl WaveApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("plaintext")
                .default_value(SAMPLE)
        });
        let breakpoint_decorations = editor.update(cx, |state, cx| {
            state.set_gutter_decorations_width(px(14.), cx);
            state.create_gutter_decorations_collection(Vec::new(), cx)
        });
        let click_decorations = breakpoint_decorations.clone();
        let breakpoint_subscription =
            cx.subscribe(&editor, move |_, _, event: &GutterClickEvent, cx| {
                let ranges = click_decorations.get_ranges(cx);
                let already_set = ranges.iter().any(|range| range.start == event.range.start);
                let decorations = ranges
                    .into_iter()
                    .filter(|range| range.start != event.range.start)
                    .map(|range| {
                        GutterDecoration::new(range)
                            .with_color(rgb(0xef4444).into())
                            .with_shape(GutterDecorationShape::Circle)
                    })
                    .chain((!already_set).then(|| {
                        GutterDecoration::new(event.range.clone())
                            .with_color(rgb(0xef4444).into())
                            .with_shape(GutterDecorationShape::Circle)
                    }))
                    .collect();
                click_decorations.set(decorations, cx);
            });
        let tick_rate_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(DEFAULT_TICK_RATE.to_string())
                .step(TICK_RATE_STEP as f64)
                .min(MIN_TICK_RATE as f64)
                .max(MAX_TICK_RATE as f64)
                .validate(|value, _| parse_tick_rate(value).is_some())
        });

        Self {
            editor,
            breakpoint_decorations,
            _breakpoint_subscription: breakpoint_subscription,
            tick_rate_input,
            tick_rate: DEFAULT_TICK_RATE,
            vm: SimulationVM::new(),
            program: None,
            loaded_source: None,
            run_state: VmRunState::Halted,
            run_generation: 0,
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
                    self.load_program(&program, &source);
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

    fn load_program(&mut self, program: &AssembledProgram, source: &str) {
        self.cancel_run();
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
        self.loaded_source = Some(source.to_owned());
        self.run_state = VmRunState::Halted;
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.vm.user_halt(USER_ID);
        self.vm.user_run(USER_ID);
        self.vm.tick(1);
        self.vm.user_halt(USER_ID);
        self.run_state = VmRunState::Halted;
        self.status = "Executed one Wave2 tick.".to_owned();
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.run_state == VmRunState::Running {
            return;
        }
        if self.program.is_none() {
            self.status = "Assemble a program before running it.".to_owned();
            cx.notify();
            return;
        }
        let source = self.editor.read(cx).text().to_string();
        if self.loaded_source.as_deref() != Some(source.as_str()) {
            self.status = "Assemble the current source before running it.".to_owned();
            cx.notify();
            return;
        }
        let Some(tick_rate) = parse_tick_rate(self.tick_rate_input.read(cx).value().as_ref())
        else {
            self.status = format!(
                "Tick rate must be a whole number from {MIN_TICK_RATE} to {MAX_TICK_RATE}."
            );
            cx.notify();
            return;
        };
        self.tick_rate = tick_rate;

        let breakpoint_addresses = self.breakpoint_addresses(cx);
        let pc = self.current_pc().unwrap_or(CODE_START);
        let resume_from_breakpoint = matches!(self.run_state, VmRunState::Breakpoint(_));
        if !resume_from_breakpoint && breakpoint_addresses.contains(&pc) {
            self.vm.user_halt(USER_ID);
            self.run_state = VmRunState::Breakpoint(pc);
            self.status = format!("Stopped at breakpoint 0x{pc:04X}.");
            cx.notify();
            return;
        }

        let ignored_pc = resume_from_breakpoint.then_some(pc);
        self.cancel_run();
        let run_generation = self.run_generation;
        self.vm.user_run(USER_ID);
        self.run_state = VmRunState::Running;
        self.status = format!("Running at {tick_rate} ticks per second.");
        cx.notify();

        cx.spawn(async move |this, cx| {
            let mut ignored_pc = ignored_pc;
            let mut tick_accumulator = 0.0;
            let mut last_update = cx.background_executor().now();

            loop {
                cx.background_executor().timer(RUN_UPDATE_INTERVAL).await;
                let now = cx.background_executor().now();
                let elapsed = now.duration_since(last_update).as_secs_f64();
                last_update = now;

                let Some(entity) = this.upgrade() else {
                    break;
                };
                let keep_running = entity.update(cx, |this, cx| {
                    if this.run_generation != run_generation
                        || this.run_state != VmRunState::Running
                    {
                        return false;
                    }

                    let current_source = this.editor.read(cx).text().to_string();
                    if this.loaded_source.as_deref() != Some(current_source.as_str()) {
                        this.vm.user_halt(USER_ID);
                        this.run_state = VmRunState::Halted;
                        this.status = "Source changed; assemble it before continuing.".to_owned();
                        cx.notify();
                        return false;
                    }

                    let rate_text = this.tick_rate_input.read(cx).value();
                    let rate_changed = parse_tick_rate(rate_text.as_ref()).is_some_and(|rate| {
                        let changed = rate != this.tick_rate;
                        this.tick_rate = rate;
                        changed
                    });
                    if rate_changed {
                        this.status = format!("Running at {} ticks per second.", this.tick_rate);
                    }

                    tick_accumulator = (tick_accumulator + elapsed * f64::from(this.tick_rate))
                        .min(MAX_TICKS_PER_UPDATE as f64);
                    let ticks_to_run = tick_accumulator.floor() as usize;
                    tick_accumulator -= ticks_to_run as f64;
                    let breakpoint_addresses = this.breakpoint_addresses(cx);

                    for _ in 0..ticks_to_run {
                        let pc = this.current_pc().unwrap_or(CODE_START);
                        if ignored_pc != Some(pc) && breakpoint_addresses.contains(&pc) {
                            this.vm.user_halt(USER_ID);
                            this.run_state = VmRunState::Breakpoint(pc);
                            this.status = format!("Stopped at breakpoint 0x{pc:04X}.");
                            cx.notify();
                            return false;
                        }

                        this.vm.tick(1);
                        if ignored_pc.is_some_and(|ignored| this.current_pc() != Some(ignored)) {
                            ignored_pc = None;
                        }
                        if !this
                            .vm
                            .find_user(USER_ID)
                            .is_some_and(|user| user.proc.is_running)
                        {
                            this.run_state = VmRunState::Halted;
                            this.status = "CPU halted.".to_owned();
                            cx.notify();
                            return false;
                        }
                    }

                    if rate_changed || ticks_to_run > 0 {
                        cx.notify();
                    }
                    true
                });
                if !keep_running {
                    break;
                }
            }
        })
        .detach();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if let Some(program) = self.program.clone() {
            if let Some(source) = self.loaded_source.clone() {
                self.load_program(&program, &source);
            }
            self.status = "CPU reset and program restarted.".to_owned();
        } else {
            self.cancel_run();
            self.vm.user_halt(USER_ID);
            self.run_state = VmRunState::Halted;
            self.status = "Assemble a program before restarting.".to_owned();
        }
        cx.notify();
    }

    fn halt(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.vm.user_halt(USER_ID);
        self.run_state = VmRunState::Halted;
        self.status = "CPU halted.".to_owned();
        cx.notify();
    }

    fn cancel_run(&mut self) {
        self.run_generation = self.run_generation.wrapping_add(1);
    }

    fn current_pc(&self) -> Option<u16> {
        self.vm.find_user(USER_ID).map(|user| user.proc.ins_ptr.x)
    }

    fn breakpoint_addresses(&self, cx: &App) -> BTreeSet<u16> {
        let (Some(program), Some(source)) = (&self.program, self.loaded_source.as_deref()) else {
            return BTreeSet::new();
        };

        let ranges = self.breakpoint_decorations.get_ranges(cx);
        breakpoint_addresses_for_ranges(source, &ranges, &program.source_map)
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
        let (pc, current_word, instruction) = if let Some(user) = self.vm.find_user(USER_ID) {
            let proc = &user.proc;
            let pc = proc.ins_ptr.x;
            let word = user.read_priv(0, pc);
            (pc, word, Opcode::parse(word).to_string())
        } else {
            (CODE_START, 0, "Halt:CatchFire".to_owned())
        };
        let state_rows = self.register_rows();

        div()
            .flex()
            .flex_col()
            .gap_4()
            .w(px(370.))
            .child(
                panel("CPU")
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
                            .flex_col()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(run_state_indicator(self.run_state))
                                    .child(
                                        button("Step")
                                            .id("step")
                                            .on_click(cx.listener(|this, _, _, cx| this.step(cx))),
                                    )
                                    .child(
                                        button("Run")
                                            .id("run")
                                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                                    )
                                    .child(
                                        button("Halt")
                                            .id("halt")
                                            .on_click(cx.listener(|this, _, _, cx| this.halt(cx))),
                                    )
                                    .child(
                                        button("Restart").id("restart").on_click(
                                            cx.listener(|this, _, _, cx| this.restart(cx)),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(label("TICKS / SEC", true))
                                    .child(
                                        div()
                                            .w(px(156.))
                                            .child(NumberInput::new(&self.tick_rate_input)),
                                    ),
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
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(label("PROGRAM.S", true))
                                    .child(button("Assemble").id("assemble").on_click(
                                        cx.listener(|this, _, _, cx| this.compile_and_load(cx)),
                                    )),
                            )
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

fn parse_tick_rate(value: &str) -> Option<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|rate| (MIN_TICK_RATE..=MAX_TICK_RATE).contains(rate))
}

fn breakpoint_addresses_for_ranges(
    source: &str,
    ranges: &[Range<usize>],
    source_map: &BTreeMap<usize, u16>,
) -> BTreeSet<u16> {
    ranges
        .iter()
        .filter_map(|range| {
            let offset = range.start.min(source.len());
            let line = source.as_bytes()[..offset]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count();
            source_map.get(&line).copied()
        })
        .collect()
}

fn run_state_indicator(state: VmRunState) -> Div {
    let (background, foreground) = match state {
        VmRunState::Halted => (0x374151, 0xd1d5db),
        VmRunState::Running => (0x14532d, 0x86efac),
        VmRunState::Breakpoint(_) => (0x7f1d1d, 0xfca5a5),
    };

    div()
        .px_2()
        .py_2()
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .rounded_md()
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .child(state.label())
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

    #[test]
    fn tick_rate_must_be_within_supported_bounds() {
        assert_eq!(parse_tick_rate("1"), Some(MIN_TICK_RATE));
        assert_eq!(parse_tick_rate("10000"), Some(MAX_TICK_RATE));
        assert_eq!(parse_tick_rate("0"), None);
        assert_eq!(parse_tick_rate("10001"), None);
        assert_eq!(parse_tick_rate("60.5"), None);
    }

    #[test]
    fn breakpoint_ranges_map_to_instruction_addresses() {
        let source = ".code\nnop\n; no instruction\nhalt\n";
        let program = assemble(source).unwrap();
        let halt_offset = source.find("halt").unwrap();
        let comment_offset = source.find("; no instruction").unwrap();

        assert_eq!(
            breakpoint_addresses_for_ranges(
                source,
                &[halt_offset..halt_offset + "halt".len()],
                &program.source_map
            ),
            BTreeSet::from([0x0041])
        );
        assert!(
            breakpoint_addresses_for_ranges(
                source,
                &[comment_offset..comment_offset + "; no instruction".len()],
                &program.source_map
            )
            .is_empty()
        );
    }
}
