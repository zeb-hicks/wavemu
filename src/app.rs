use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use gpui_kit::base::input::{Diagnostic, DiagnosticSeverity, Position};
use gpui_kit::base::input::{
    GutterClickEvent, GutterDecoration, GutterDecorationCollection, GutterDecorationShape,
    InputEvent, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle,
};
use gpui_kit::component::Theme;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::{App, Context, Entity, Subscription, Window, prelude::*, px};
use meivm2::{SimulationVM, VMAccessPriv};
use waveasm::{AssembledProgram, AssemblyDiagnostic, assemble_with_diagnostics};

mod syntax;
mod theme;
mod ui;

const SAMPLE: &str = "; C6 starts with the vector [11, 5, 0, 0]\n\
mov r0, c6\n\
add.w r0, r0, c6\n\
halt\n";
const USER_ID: u64 = 0;
const CODE_START: u16 = 0x0040;
const DEFAULT_TICK_RATE: u32 = 1000;
const TICK_RATE_STEP: u32 = 10;
const MIN_TICK_RATE: u32 = 1;
const MAX_TICK_RATE: u32 = 10_000;
const RUN_UPDATE_INTERVAL: Duration = Duration::from_millis(16);
const AUTO_COMPILE_DEBOUNCE: Duration = Duration::from_millis(500);
const MAX_TICKS_PER_UPDATE: usize = 256;

pub(crate) fn install_theme(cx: &mut App) {
    theme::install(cx);
}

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

pub(crate) struct WaveApp {
    editor: Entity<EditorState>,
    breakpoint_decorations: GutterDecorationCollection,
    execution_line_decorations: RangeDecorationCollection,
    execution_gutter_decorations: GutterDecorationCollection,
    compiler_range_highlights: RangeDecorationCollection,
    compiler_underlines: RangeDecorationCollection,
    _breakpoint_subscription: Subscription,
    _editor_change_subscription: Subscription,
    tick_rate_input: Entity<InputState>,
    tick_rate: u32,
    vm: Box<SimulationVM>,
    executing_instruction: Option<u16>,
    program: Option<AssembledProgram>,
    pending_auto_program: Option<(AssembledProgram, String)>,
    loaded_source: Option<String>,
    run_state: VmRunState,
    run_generation: u64,
    compile_generation: u64,
    status: String,
}

impl WaveApp {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language("wave2")
                .default_value(SAMPLE);
            state.set_highlighter_factory(
                Rc::new(|language| {
                    (language == "wave2")
                        .then(|| Box::new(syntax::Wave2Highlighter::default()) as _)
                }),
                cx,
            );
            state
        });
        let (
            breakpoint_decorations,
            execution_line_decorations,
            execution_gutter_decorations,
            compiler_range_highlights,
            compiler_underlines,
        ) = editor.update(cx, |state, cx| {
            state.set_gutter_decorations_width(px(40.), cx);
            let execution_gutter = state.create_gutter_decorations_collection(Vec::new(), cx);
            let breakpoints = state.create_gutter_decorations_collection(Vec::new(), cx);
            let execution_line = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_highlights = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_underlines = state.create_range_decorations_collection(Vec::new(), cx);
            (
                breakpoints,
                execution_line,
                execution_gutter,
                compiler_highlights,
                compiler_underlines,
            )
        });
        let click_decorations = breakpoint_decorations.clone();
        let breakpoint_subscription =
            cx.subscribe(&editor, move |_, _, event: &GutterClickEvent, cx| {
                let breakpoint_color = gpui_kit::component::Theme::global(cx).danger;
                let ranges = click_decorations.get_ranges(cx);
                let already_set = ranges.iter().any(|range| range.start == event.range.start);
                let decorations = ranges
                    .into_iter()
                    .filter(|range| range.start != event.range.start)
                    .map(|range| {
                        GutterDecoration::new(range)
                            .with_color(breakpoint_color)
                            .with_shape(GutterDecorationShape::Circle)
                    })
                    .chain((!already_set).then(|| {
                        GutterDecoration::new(event.range.clone())
                            .with_color(breakpoint_color)
                            .with_shape(GutterDecorationShape::Circle)
                    }))
                    .collect();
                click_decorations.set(decorations, cx);
            });
        let changed_underlines = compiler_underlines.clone();
        let changed_highlights = compiler_range_highlights.clone();
        let editor_change_subscription =
            cx.subscribe(&editor, move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_execution_line(cx);
                    changed_underlines.clear(cx);
                    changed_highlights.clear(cx);
                    this.schedule_auto_compile(cx);
                }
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
            execution_line_decorations,
            execution_gutter_decorations,
            compiler_range_highlights,
            compiler_underlines,
            _breakpoint_subscription: breakpoint_subscription,
            _editor_change_subscription: editor_change_subscription,
            tick_rate_input,
            tick_rate: DEFAULT_TICK_RATE,
            vm: SimulationVM::new(),
            executing_instruction: None,
            program: None,
            pending_auto_program: None,
            loaded_source: None,
            run_state: VmRunState::Halted,
            run_generation: 0,
            compile_generation: 0,
            status: "Edit the sample, then assemble and load it.".to_owned(),
        }
    }

    fn compile_and_load(&mut self, cx: &mut Context<Self>) {
        self.compile_current_source(true, cx);
    }

    fn schedule_auto_compile(&mut self, cx: &mut Context<Self>) {
        self.compile_generation = self.compile_generation.wrapping_add(1);
        self.pending_auto_program = None;
        let compile_generation = self.compile_generation;

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTO_COMPILE_DEBOUNCE).await;

            let Some(entity) = this.upgrade() else {
                return;
            };
            entity.update(cx, |this, cx| {
                if this.compile_generation == compile_generation {
                    this.compile_current_source(false, cx);
                }
            });
        })
        .detach();
    }

    fn compile_current_source(&mut self, load_while_running: bool, cx: &mut Context<Self>) {
        let source = self.editor.read(cx).text().to_string();
        if load_while_running {
            self.pending_auto_program = None;
        }
        match assemble_with_diagnostics(&source) {
            Ok(program) => {
                self.update_compiler_diagnostics(&source, &[], cx);
                if program.code.len() > (0x0100 - CODE_START) as usize {
                    self.status = "Program exceeds the 192-word private code region.".to_owned();
                } else if load_while_running || self.run_state != VmRunState::Running {
                    self.load_compiled_program(program, source, cx);
                } else {
                    self.pending_auto_program = Some((program.clone(), source));
                    self.status = format!(
                        "Assembled {} code words and {} memory words; halt the CPU to load.",
                        program.code.len(),
                        program.memory.len()
                    );
                }
            }
            Err(diagnostics) => {
                self.update_compiler_diagnostics(&source, &diagnostics, cx);
                self.status = diagnostics
                    .iter()
                    .map(|diagnostic| diagnostic.formatted_message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
        cx.notify();
    }

    fn update_compiler_diagnostics(
        &mut self,
        source: &str,
        diagnostics: &[AssemblyDiagnostic],
        cx: &mut Context<Self>,
    ) {
        let diagnostics_to_apply = compiler_diagnostics(source, diagnostics);
        let underline_color = Theme::global(cx).danger_foreground;
        self.compiler_range_highlights.set(
            compiler_range_highlights(source, diagnostics, underline_color.alpha(0.18)),
            cx,
        );
        self.compiler_underlines.set(
            compiler_error_underlines(source, diagnostics, underline_color),
            cx,
        );
        self.editor.update(cx, |state, cx| {
            if let Some(diagnostic_set) = state.diagnostics_mut() {
                diagnostic_set.clear();
                diagnostic_set.extend(diagnostics_to_apply);
                cx.notify();
            }
        });
    }

    fn load_compiled_program(
        &mut self,
        program: AssembledProgram,
        source: String,
        cx: &mut Context<Self>,
    ) {
        self.load_program(&program, &source);
        self.status = format!(
            "Assembled and loaded {} code words and {} memory words.",
            program.code.len(),
            program.memory.len()
        );
        self.program = Some(program);
        self.update_execution_line(cx);
    }

    fn load_pending_program_if_halted(&mut self, cx: &mut Context<Self>) {
        if self.run_state == VmRunState::Running {
            return;
        }

        let Some((program, source)) = self.pending_auto_program.take() else {
            return;
        };
        if self.editor.read(cx).text().to_string() == source {
            self.load_compiled_program(program, source, cx);
        }
    }

    fn load_program(&mut self, program: &AssembledProgram, source: &str) {
        self.cancel_run();
        self.executing_instruction = None;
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
        self.tick_vm_once();
        self.vm.user_halt(USER_ID);
        self.run_state = VmRunState::Halted;
        self.status = "Executed one Wave2 tick.".to_owned();
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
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
            self.update_execution_line(cx);
            cx.notify();
            return;
        }

        let ignored_pc = resume_from_breakpoint.then_some(pc);
        self.cancel_run();
        let run_generation = self.run_generation;
        self.vm.user_run(USER_ID);
        self.run_state = VmRunState::Running;
        self.status = format!("Running at {tick_rate} ticks per second.");
        self.update_execution_line(cx);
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
                        this.load_pending_program_if_halted(cx);
                        this.update_execution_line(cx);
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
                            this.load_pending_program_if_halted(cx);
                            this.update_execution_line(cx);
                            cx.notify();
                            return false;
                        }

                        this.tick_vm_once();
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
                            this.load_pending_program_if_halted(cx);
                            this.update_execution_line(cx);
                            cx.notify();
                            return false;
                        }
                    }

                    if rate_changed || ticks_to_run > 0 {
                        if ticks_to_run > 0 {
                            this.update_execution_line(cx);
                        }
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
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
        cx.notify();
    }

    fn halt(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.vm.user_halt(USER_ID);
        self.run_state = VmRunState::Halted;
        self.status = "CPU halted.".to_owned();
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
        cx.notify();
    }

    fn cancel_run(&mut self) {
        self.run_generation = self.run_generation.wrapping_add(1);
    }

    fn current_pc(&self) -> Option<u16> {
        self.vm.find_user(USER_ID).map(|user| user.proc.ins_ptr.x)
    }

    fn tick_vm_once(&mut self) {
        self.vm.tick(1);
        self.executing_instruction = current_instruction_address(&self.vm);
    }

    fn execution_delay(&self) -> u32 {
        self.vm
            .find_user(USER_ID)
            .map_or(0, |user| user.proc.sleep_for)
    }

    fn breakpoint_addresses(&self, cx: &App) -> BTreeSet<u16> {
        let (Some(program), Some(source)) = (&self.program, self.loaded_source.as_deref()) else {
            return BTreeSet::new();
        };

        let ranges = self.breakpoint_decorations.get_ranges(cx);
        breakpoint_addresses_for_ranges(source, &ranges, &program.source_map)
    }

    fn update_execution_line(&mut self, cx: &mut Context<Self>) {
        let theme = gpui_kit::component::Theme::global(cx);
        let execution_delay = self.execution_delay();
        let gutter_color = if execution_delay > 0 {
            theme.warning
        } else if self.run_state == VmRunState::Running {
            theme.success
        } else {
            theme.primary
        };
        let warning_foreground = theme.warning_foreground;
        let danger_color = theme.danger;
        let highlight_color = theme.primary.alpha(0.14);
        let source = self.editor.read(cx).text().to_string();
        let execution_address = if execution_delay > 0 {
            self.executing_instruction
        } else {
            self.current_pc()
        };
        let range = self
            .program
            .as_ref()
            .filter(|_| self.loaded_source.as_deref() == Some(source.as_str()))
            .and_then(|program| {
                execution_address
                    .filter(|pc| {
                        pc.checked_sub(CODE_START)
                            .is_some_and(|offset| usize::from(offset) < program.code.len())
                    })
                    .and_then(|pc| source_line_for_address(&program.source_map, pc))
            })
            .and_then(|line| source_line_range(&source, line));

        if let Some(range) = range {
            self.execution_line_decorations.set(
                vec![
                    RangeDecoration::new(range.clone())
                        .with_style(RangeDecorationStyle::LineFill)
                        .with_color(highlight_color),
                ],
                cx,
            );
            let mut gutter_decoration =
                GutterDecoration::new(range.clone()).with_color(gutter_color);

            let breakpoint_ranges = self.breakpoint_decorations.get_ranges(cx);
            let has_breakpoint = breakpoint_ranges
                .iter()
                .any(|bp_range| bp_range.start == range.start);

            if has_breakpoint {
                gutter_decoration = gutter_decoration.with_shape(GutterDecorationShape::Circle);
            }

            if execution_delay > 0 {
                gutter_decoration =
                    gutter_decoration.with_label(execution_delay.to_string(), warning_foreground);
            } else if has_breakpoint && execution_delay == 0 {
                gutter_decoration = gutter_decoration.with_label("●".to_string(), danger_color);
            }

            self.execution_gutter_decorations
                .set(vec![gutter_decoration], cx);
        } else {
            self.execution_line_decorations.clear(cx);
            self.execution_gutter_decorations.clear(cx);
        }
    }
}

fn current_instruction_address(vm: &SimulationVM) -> Option<u16> {
    vm.find_user(USER_ID).map(|user| user.proc.current_ins_addr)
}

fn parse_tick_rate(value: &str) -> Option<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|rate| (MIN_TICK_RATE..=MAX_TICK_RATE).contains(rate))
}

fn compiler_diagnostics(source: &str, errors: &[AssemblyDiagnostic]) -> Vec<Diagnostic> {
    let ranges = compiler_error_ranges(source, errors);
    errors
        .iter()
        .zip(ranges)
        .map(|(error, span)| {
            Diagnostic::new(
                editor_position(source, span.start)..editor_position(source, span.end),
                error.message.clone(),
            )
            .with_severity(DiagnosticSeverity::Error)
            .with_source("Wave2 assembler")
        })
        .collect()
}

fn compiler_error_ranges(source: &str, errors: &[AssemblyDiagnostic]) -> Vec<Range<usize>> {
    errors
        .iter()
        .map(|error| non_empty_error_span(source, error.span.clone()))
        .collect()
}

fn compiler_error_underlines(
    source: &str,
    errors: &[AssemblyDiagnostic],
    color: gpui_kit::Hsla,
) -> Vec<RangeDecoration> {
    compiler_error_ranges(source, errors)
        .into_iter()
        .map(|range| {
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::Underline)
                .with_color(color)
        })
        .collect()
}

fn compiler_range_highlights(
    source: &str,
    errors: &[AssemblyDiagnostic],
    color: gpui_kit::Hsla,
) -> Vec<RangeDecoration> {
    compiler_error_ranges(source, errors)
        .into_iter()
        .map(|range| {
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::Fill)
                .with_color(color)
        })
        .collect()
}

fn non_empty_error_span(source: &str, span: Range<usize>) -> Range<usize> {
    let start = span.start.min(source.len());
    let end = span.end.min(source.len()).max(start);
    if start < end || source.is_empty() {
        return start..end;
    }

    if let Some(character) = source[start..].chars().next() {
        start..start + character.len_utf8()
    } else {
        source[..start]
            .char_indices()
            .next_back()
            .map_or(start..start, |(previous, character)| {
                previous..previous + character.len_utf8()
            })
    }
}

fn editor_position(source: &str, offset: usize) -> Position {
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|&byte| byte == b'\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |newline| newline + 1);
    Position {
        line: line as u32,
        character: source[line_start..offset].encode_utf16().count() as u32,
    }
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

fn source_line_for_address(source_map: &BTreeMap<usize, u16>, address: u16) -> Option<usize> {
    source_map
        .iter()
        .filter_map(|(&line, &mapped_address)| {
            (mapped_address <= address).then_some((mapped_address, line))
        })
        .max()
        .map(|(_, line)| line)
}

fn source_line_range(source: &str, line: usize) -> Option<Range<usize>> {
    let mut start = 0;
    for _ in 0..line {
        start += source.get(start..)?.find('\n')? + 1;
    }

    let end = source
        .get(start..)?
        .find('\n')
        .map_or(source.len(), |newline| start + newline + 1);
    Some(start..end)
}

#[cfg(test)]
mod tests;
