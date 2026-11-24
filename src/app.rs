use std::{
    collections::{BTreeSet, hash_map::RandomState},
    hash::{BuildHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui_kit::base::StepAction;
use gpui_kit::base::input::{
    GutterClickEvent, GutterDecoration, GutterDecorationCollection, GutterDecorationShape,
    InputEvent, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle,
};
use gpui_kit::component::Theme;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::{App, Context, Entity, PathPromptOptions, Subscription, Window, prelude::*, px};
use meivm2::{SimulationVM, VMAccessPriv};
use waveasm::{AssembledProgram, AssemblyDiagnostic, assemble, assemble_with_diagnostics};

mod diagnostics;
mod source_map;
mod syntax;
mod theme;
mod ui;

use diagnostics::{compiler_diagnostics, compiler_error_underlines, compiler_range_highlights};
use source_map::{breakpoint_addresses_for_ranges, source_line_for_address, source_line_range};

const SAMPLE: &str = include_str!("../examples/sample.w2s");
const BOIDS_SAMPLE: &str = include_str!("../examples/boids.w2s");
const USER_ID: u64 = 0;
const CODE_START: u16 = 0x0040;
const DEFAULT_TICK_RATE: u32 = 10_000;
const MIN_TICK_RATE: u32 = 1;
const MAX_TICK_RATE: u32 = 100_000;
const MAX_TICKS_PER_UPDATE: usize = 256;
const MAX_GRAB_SPEED: f32 = 8192.;
const OVERLAY_SPRING_STIFFNESS: f32 = 1024.;
const OVERLAY_SPRING_DAMPING: f32 = 64.;
const MAX_OVERLAY_SPRING_ACCELERATION: f32 = 8192.;
const MAX_OVERLAY_SPRING_STEP: f32 = 0.15;
const MAX_OVERLAY_SPRING_SUBSTEP: f32 = 1. / 120.;
const RANDOM_USER_COUNT: u64 = 64;
const RUN_UPDATE_INTERVAL: Duration = Duration::from_millis(16);
const AUTO_COMPILE_DEBOUNCE: Duration = Duration::from_millis(500);
const JUMP_LANE_SPACING: f32 = 8.;
const MIN_JUMP_LANES: usize = 4;

pub(crate) fn install_theme(cx: &mut App) {
    theme::install(cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VmRunState {
    Halted,
    Running,
    Breakpoint(u16),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodeView {
    Code,
    StreamOverlay,
}

#[derive(Clone, Copy, Debug)]
struct ActiveOverlayGrab {
    user_id: u64,
    offset: (f32, f32),
    position: (f32, f32),
}

impl ActiveOverlayGrab {
    fn new(user_id: u64, ship_position: (f32, f32), pointer_position: (f32, f32)) -> Self {
        Self {
            user_id,
            offset: (
                ship_position.0 - pointer_position.0,
                ship_position.1 - pointer_position.1,
            ),
            position: ship_position,
        }
    }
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
    jump_decorations: GutterDecorationCollection,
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
    current_file: Option<PathBuf>,
    run_state: VmRunState,
    code_view: CodeView,
    run_generation: u64,
    compile_generation: u64,
    overlay_grab: Option<ActiveOverlayGrab>,
    overlay_spring_generation: u64,
    hovered_ship: Option<u64>,
    show_velocity_vector: bool,
    show_heading_visualization: bool,
    show_thrust_vectors: bool,
    show_radar_contacts: bool,
    show_primary_ship_identifier: bool,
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
            jump_decorations,
            execution_line_decorations,
            execution_gutter_decorations,
            compiler_range_highlights,
            compiler_underlines,
        ) = editor.update(cx, |state, cx| {
            state.set_gutter_decorations_width(px(0.), cx);
            let execution_gutter = state.create_gutter_decorations_collection(Vec::new(), cx);
            let breakpoints = state.create_gutter_decorations_collection(Vec::new(), cx);
            let jumps = state.create_gutter_decorations_collection(Vec::new(), cx);
            state.set_gutter_decorations_after_line_numbers_width(jump_gutter_width(0), cx);
            let execution_line = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_highlights = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_underlines = state.create_range_decorations_collection(Vec::new(), cx);
            (
                breakpoints,
                jumps,
                execution_line,
                execution_gutter,
                compiler_highlights,
                compiler_underlines,
            )
        });
        let click_decorations = breakpoint_decorations.clone();
        let breakpoint_subscription =
            cx.subscribe(&editor, move |this, _, event: &GutterClickEvent, cx| {
                let breakpoint_color = gpui_kit::component::Theme::global(cx).danger;
                let ranges = click_decorations.get_ranges(cx);
                let already_set = ranges.iter().any(|range| range.start == event.range.start);
                let decorations = ranges
                    .into_iter()
                    .filter(|range| range.start != event.range.start)
                    .map(|range| {
                        GutterDecoration::new(range)
                            .with_color(breakpoint_color)
                            .with_shape(GutterDecorationShape::LineNumberPill)
                    })
                    .chain((!already_set).then(|| {
                        GutterDecoration::new(event.range.clone())
                            .with_color(breakpoint_color)
                            .with_shape(GutterDecorationShape::LineNumberPill)
                    }))
                    .collect();
                click_decorations.set(decorations, cx);
                this.sync_vm_breakpoints(cx);
                this.update_execution_line(cx);
            });
        let changed_underlines = compiler_underlines.clone();
        let changed_highlights = compiler_range_highlights.clone();
        let editor_change_subscription =
            cx.subscribe(&editor, move |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.update_execution_line(cx);
                    changed_underlines.clear(cx);
                    changed_highlights.clear(cx);
                    this.clear_jump_decorations(cx);
                    this.schedule_auto_compile(cx);
                }
            });
        let tick_rate_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(DEFAULT_TICK_RATE.to_string())
                .step_by(|value, action, _| tick_rate_step(value, action))
                .min(MIN_TICK_RATE as f64)
                .max(MAX_TICK_RATE as f64)
                .validate(|value, _| parse_tick_rate(value).is_some())
        });

        let mut app = Self {
            editor,
            breakpoint_decorations,
            jump_decorations,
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
            current_file: None,
            run_state: VmRunState::Halted,
            code_view: CodeView::Code,
            run_generation: 0,
            compile_generation: 0,
            overlay_grab: None,
            overlay_spring_generation: 0,
            hovered_ship: None,
            show_velocity_vector: true,
            show_heading_visualization: true,
            show_thrust_vectors: true,
            show_radar_contacts: true,
            show_primary_ship_identifier: true,
            status: "Edit the sample, then assemble and load it.".to_owned(),
        };
        populate_preview_users(&mut app.vm);
        app.compile_and_load(cx);
        app
    }

    fn compile_and_load(&mut self, cx: &mut Context<Self>) {
        self.compile_current_source(true, cx);
    }

    fn open_file(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open Wave2 Assembly".into()),
        });

        cx.spawn(async move |this, cx| {
            let result = match receiver.await {
                Ok(Ok(Some(mut paths))) => {
                    let Some(path) = paths.pop() else {
                        return;
                    };
                    let display_path = path.display().to_string();
                    let current_file = path.clone();
                    cx.background_executor()
                        .spawn(async move { std::fs::read_to_string(path) })
                        .await
                        .map_err(|error| format!("Could not open {display_path}: {error}"))
                        .map(|source| (source, current_file))
                }
                Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(format!("Could not open file picker: {error}")),
                Err(error) => Err(format!("File picker response failed: {error}")),
            };

            let Some(entity) = this.upgrade() else {
                return;
            };
            entity.update(cx, |this, cx| match result {
                Ok((source, path)) => {
                    let editor = this.editor.clone();
                    if cx
                        .with_window(editor.entity_id(), |window, cx| {
                            editor.update(cx, |state, cx| state.set_value(source, window, cx));
                        })
                        .is_some()
                    {
                        this.compile_generation = this.compile_generation.wrapping_add(1);
                        this.pending_auto_program = None;
                        this.breakpoint_decorations.clear(cx);
                        this.current_file = Some(path);
                        this.compile_and_load(cx);
                    } else {
                        this.status =
                            "Could not load the file because the editor window is unavailable."
                                .to_owned();
                        cx.notify();
                    }
                }
                Err(error) => {
                    this.status = error;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_file(&mut self, cx: &mut Context<Self>) {
        let source = self.editor.read(cx).text().to_string();
        if let Some(path) = self.current_file.clone() {
            self.write_file(path, source, cx);
        } else {
            self.save_file_as_source(source, cx);
        }
    }

    fn save_file_as(&mut self, cx: &mut Context<Self>) {
        let source = self.editor.read(cx).text().to_string();
        self.save_file_as_source(source, cx);
    }

    fn save_file_as_source(&mut self, source: String, cx: &mut Context<Self>) {
        let directory = self
            .current_file
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let suggested_name = self
            .current_file
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("program.w2s")
            .to_owned();
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested_name));

        cx.spawn(async move |this, cx| {
            let path = match receiver.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let message = format!("Could not open save dialog: {error}");
                    if let Some(entity) = this.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.status = message;
                            cx.notify();
                        });
                    }
                    return;
                }
                Err(error) => {
                    let message = format!("Save dialog response failed: {error}");
                    if let Some(entity) = this.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.status = message;
                            cx.notify();
                        });
                    }
                    return;
                }
            };

            if let Some(entity) = this.upgrade() {
                entity.update(cx, |this, cx| this.write_file(path, source, cx));
            }
        })
        .detach();
    }

    fn write_file(&mut self, path: PathBuf, source: String, cx: &mut Context<Self>) {
        let display_path = path.display().to_string();
        cx.spawn(async move |this, cx| {
            let (path, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = std::fs::write(&path, source);
                    (path, result)
                })
                .await;

            if let Some(entity) = this.upgrade() {
                entity.update(cx, |this, cx| match result {
                    Ok(()) => {
                        this.current_file = Some(path);
                        this.status = format!("Saved {display_path}.");
                        cx.notify();
                    }
                    Err(error) => {
                        this.status = format!("Could not save {display_path}: {error}");
                        cx.notify();
                    }
                });
            }
        })
        .detach();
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
                self.update_jump_decorations(&source, &program, cx);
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
                self.clear_jump_decorations(cx);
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

    fn update_jump_decorations(
        &mut self,
        source: &str,
        program: &AssembledProgram,
        cx: &mut Context<Self>,
    ) {
        let conditional_color = theme::jump_conditional_color();
        let unconditional_color = theme::jump_unconditional_color(cx);
        let jumps = source_map::labelled_jumps(source, &program.source_map);
        let lane_count = jumps
            .iter()
            .map(|jump| jump.lane + 1)
            .max()
            .unwrap_or_default();
        let width = jump_gutter_width(lane_count);
        let decorations = jumps
            .into_iter()
            .filter_map(|jump| {
                let source_range = source_line_range(source, jump.source_line)?;
                let target_range = source_line_range(source, jump.target_line)?;
                let color = if jump.conditional {
                    conditional_color
                } else {
                    unconditional_color
                };
                let (first, last) = if jump.source_line <= jump.target_line {
                    (&source_range, &target_range)
                } else {
                    (&target_range, &source_range)
                };

                Some(
                    GutterDecoration::new(first.start..last.end)
                        .with_color(color)
                        .with_shape(GutterDecorationShape::JumpArrow)
                        .after_line_numbers()
                        .with_lane(jump.lane)
                        .with_jump_arrow_source_at_top(jump.source_line <= jump.target_line),
                )
            })
            .collect();
        self.jump_decorations.set(decorations, cx);
        self.editor.update(cx, |state, cx| {
            state.set_gutter_decorations_after_line_numbers_width(width, cx);
        });
    }

    fn clear_jump_decorations(&mut self, cx: &mut Context<Self>) {
        self.jump_decorations.clear(cx);
        self.editor.update(cx, |state, cx| {
            state.set_gutter_decorations_after_line_numbers_width(jump_gutter_width(0), cx);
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
        self.sync_vm_breakpoints(cx);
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
        self.release_overlay_grab();
        self.executing_instruction = None;
        load_program_into_user(&mut self.vm, USER_ID, program);
        self.loaded_source = Some(source.to_owned());
        self.run_state = VmRunState::Halted;
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.vm.user_halt(USER_ID);
        self.vm.user_run(USER_ID);
        self.tick_vm(1);
        let breakpoint_hit = self.vm_breakpoint_hit();
        self.vm.user_halt(USER_ID);
        if let Some(address) = breakpoint_hit {
            self.run_state = VmRunState::Breakpoint(address);
            self.status = format!("Stopped at breakpoint 0x{address:04X}.");
        } else {
            self.run_state = VmRunState::Halted;
            self.status = "Executed one Wave2 tick.".to_owned();
        }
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

        self.cancel_run();
        let run_generation = self.run_generation;
        self.vm.user_run(USER_ID);
        self.run_state = VmRunState::Running;
        self.status = format!("Running at {tick_rate} ticks per second.");
        self.update_execution_line(cx);
        cx.notify();

        cx.spawn(async move |this, cx| {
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

                    if ticks_to_run > 0 {
                        this.tick_vm(ticks_to_run);
                        if let Some(address) = this.vm_breakpoint_hit() {
                            this.run_state = VmRunState::Breakpoint(address);
                            this.status = format!("Stopped at breakpoint 0x{address:04X}.");
                            this.load_pending_program_if_halted(cx);
                            this.update_execution_line(cx);
                            cx.notify();
                            return false;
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
                    } else if this.overlay_grab.is_some() {
                        this.tick_vm(0);
                    }

                    if rate_changed || ticks_to_run > 0 || this.overlay_grab.is_some() {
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
                self.sync_vm_breakpoints(cx);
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

    fn current_pc(&mut self) -> Option<u16> {
        self.vm.find_user(USER_ID).map(|user| user.proc.ins_ptr.x)
    }

    fn tick_vm(&mut self, tick_count: usize) {
        self.vm.tick(tick_count);
        if let Some(grab) = self.overlay_grab {
            apply_overlay_spring(&mut self.vm, &grab);
        }
        self.executing_instruction = current_instruction_address(&mut self.vm);
    }

    fn release_overlay_grab(&mut self) {
        if let Some(grab) = self.overlay_grab.take() {
            self.overlay_spring_generation = self.overlay_spring_generation.wrapping_add(1);
            release_grabbed_ship(&mut self.vm, &grab);
        }
    }

    fn start_overlay_spring_animation(&mut self, cx: &mut Context<Self>) {
        self.overlay_spring_generation = self.overlay_spring_generation.wrapping_add(1);
        let generation = self.overlay_spring_generation;
        cx.spawn(async move |this, cx| {
            let mut last_update = cx.background_executor().now();
            loop {
                cx.background_executor().timer(RUN_UPDATE_INTERVAL).await;
                let now = cx.background_executor().now();
                let elapsed = now
                    .duration_since(last_update)
                    .as_secs_f32()
                    .min(MAX_OVERLAY_SPRING_STEP);
                last_update = now;

                let Some(entity) = this.upgrade() else {
                    break;
                };
                let keep_running = entity.update(cx, |this, cx| {
                    if this.overlay_spring_generation != generation || this.overlay_grab.is_none() {
                        return false;
                    }
                    if this.run_state != VmRunState::Running
                        && let Some(grab) = this.overlay_grab
                    {
                        step_overlay_spring(&mut this.vm, &grab, elapsed);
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

    fn execution_delay(&mut self) -> u32 {
        execution_delay(&mut self.vm)
    }

    fn breakpoint_addresses(&self, cx: &App) -> BTreeSet<u16> {
        let (Some(program), Some(source)) = (&self.program, self.loaded_source.as_deref()) else {
            return BTreeSet::new();
        };

        let ranges = self.breakpoint_decorations.get_ranges(cx);
        breakpoint_addresses_for_ranges(source, &ranges, &program.source_map)
    }

    fn sync_vm_breakpoints(&mut self, cx: &App) {
        let addresses = self.breakpoint_addresses(cx);
        sync_vm_breakpoints(&mut self.vm, &addresses);
    }

    fn vm_breakpoint_hit(&mut self) -> Option<u16> {
        vm_breakpoint_hit(&mut self.vm)
    }

    fn update_execution_line(&mut self, cx: &mut Context<Self>) {
        let theme = gpui_kit::component::Theme::global(cx);
        let execution_delay = self.execution_delay();
        let accent_color = theme.primary;
        let accent_foreground = theme.primary_foreground;
        let breakpoint_color = theme.danger;
        let breakpoint_foreground = theme.danger_foreground;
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
            let has_breakpoint = self
                .breakpoint_decorations
                .get_ranges(cx)
                .iter()
                .any(|breakpoint| breakpoint.start < range.end && range.start < breakpoint.end);
            let indicator_color = if has_breakpoint {
                breakpoint_color
            } else {
                accent_color
            };
            let indicator_foreground = if has_breakpoint {
                breakpoint_foreground
            } else {
                accent_foreground
            };
            let mut gutter_decoration = GutterDecoration::new(range.clone())
                .with_color(indicator_color)
                .with_shape(GutterDecorationShape::LineNumberIndicator);

            if execution_delay > 0 {
                gutter_decoration = gutter_decoration
                    .with_line_number_text(execution_delay.to_string(), indicator_foreground);
            }

            self.execution_gutter_decorations
                .set(vec![gutter_decoration], cx);
        } else {
            self.execution_line_decorations.clear(cx);
            self.execution_gutter_decorations.clear(cx);
        }
    }
}

fn populate_preview_users(vm: &mut SimulationVM) {
    let program = assemble(BOIDS_SAMPLE).expect("the bundled boids example must assemble");
    let random_state = RandomState::new();
    for user_id in 1..=RANDOM_USER_COUNT {
        let color = random_user_color(&random_state, user_id);
        let user = vm.make_user(user_id);
        user.user_color = color;
        user.user_color_loaded = true;
        user.ship.set_color(color);
        load_program_into_user(vm, user_id, &program);
        vm.user_run(user_id);
    }
}

fn random_user_color(random_state: &RandomState, user_id: u64) -> u32 {
    let mut hasher = random_state.build_hasher();
    user_id.hash(&mut hasher);
    (hasher.finish() & 0x00ff_ffff) as u32
}

fn load_program_into_user(vm: &mut SimulationVM, user_id: u64, program: &AssembledProgram) {
    vm.user_reset(user_id);
    for (address, word) in program.memory.iter().copied().enumerate() {
        vm.make_user(user_id).write_priv(0, address as u16, word);
    }
    for (offset, word) in program.code.iter().copied().enumerate() {
        vm.make_user(user_id)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    vm.user_restart(user_id);
}

fn move_grabbed_ship(
    vm: &mut SimulationVM,
    grab: &mut ActiveOverlayGrab,
    pointer_position: (f32, f32),
) -> bool {
    if vm.find_user(grab.user_id).is_none() {
        return false;
    }
    grab.position = (
        pointer_position.0 + grab.offset.0,
        pointer_position.1 + grab.offset.1,
    );
    true
}

fn apply_overlay_spring(vm: &mut SimulationVM, grab: &ActiveOverlayGrab) {
    let Some(user) = vm.find_user_mut(grab.user_id) else {
        return;
    };
    let phy = &mut user.ship.phy;
    let spring = overlay_spring_acceleration(
        (phy.pos.x, phy.pos.y),
        grab.position,
        (phy.vel.x, phy.vel.y),
    );
    phy.accel.x += spring.0;
    phy.accel.y += spring.1;
}

fn step_overlay_spring(vm: &mut SimulationVM, grab: &ActiveOverlayGrab, elapsed_seconds: f32) {
    if elapsed_seconds <= 0. || !elapsed_seconds.is_finite() {
        return;
    }
    let elapsed_seconds = elapsed_seconds.min(MAX_OVERLAY_SPRING_STEP);

    let Some(user) = vm.find_user_mut(grab.user_id) else {
        return;
    };
    let phy = &mut user.ship.phy;
    let substep_count = (elapsed_seconds / MAX_OVERLAY_SPRING_SUBSTEP).ceil() as usize;
    let substep = elapsed_seconds / substep_count as f32;
    let substep_squared = substep * substep;
    for _ in 0..substep_count {
        let acceleration = overlay_spring_acceleration(
            (phy.pos.x, phy.pos.y),
            grab.position,
            (phy.vel.x, phy.vel.y),
        );
        phy.pos.x += phy.vel.x * substep + acceleration.0 * substep_squared;
        phy.pos.y += phy.vel.y * substep + acceleration.1 * substep_squared;
        (phy.vel.x, phy.vel.y) = limit_vector(
            phy.vel.x + acceleration.0 * substep,
            phy.vel.y + acceleration.1 * substep,
            MAX_GRAB_SPEED,
        );
        phy.accel.x = acceleration.0;
        phy.accel.y = acceleration.1;
    }
}

fn release_grabbed_ship(vm: &mut SimulationVM, grab: &ActiveOverlayGrab) {
    if let Some(user) = vm.find_user_mut(grab.user_id) {
        user.ship.phy.accel.x = 0.;
        user.ship.phy.accel.y = 0.;
    }
}

fn overlay_spring_acceleration(
    position: (f32, f32),
    target: (f32, f32),
    velocity: (f32, f32),
) -> (f32, f32) {
    if !position.0.is_finite()
        || !position.1.is_finite()
        || !target.0.is_finite()
        || !target.1.is_finite()
        || !velocity.0.is_finite()
        || !velocity.1.is_finite()
    {
        return (0., 0.);
    }

    limit_vector(
        (target.0 - position.0) * OVERLAY_SPRING_STIFFNESS - velocity.0 * OVERLAY_SPRING_DAMPING,
        (target.1 - position.1) * OVERLAY_SPRING_STIFFNESS - velocity.1 * OVERLAY_SPRING_DAMPING,
        MAX_OVERLAY_SPRING_ACCELERATION,
    )
}

fn limit_vector(x: f32, y: f32, max_length: f32) -> (f32, f32) {
    let length = x.hypot(y);
    if !length.is_finite() {
        return (0., 0.);
    }
    if length > max_length {
        let scale = max_length / length;
        return (x * scale, y * scale);
    }
    (x, y)
}

fn current_instruction_address(vm: &mut SimulationVM) -> Option<u16> {
    vm.find_user(USER_ID).map(|user| user.proc.current_ins_addr)
}

fn sync_vm_breakpoints(vm: &mut SimulationVM, addresses: &BTreeSet<u16>) {
    let proc = &mut vm.make_user(USER_ID).proc;
    let existing = proc.breakpoints.clone();

    for address in existing {
        if !addresses.contains(&address) {
            proc.remove_breakpoint(address);
        }
    }
    for address in addresses {
        proc.set_breakpoint(*address);
    }
}

fn vm_breakpoint_hit(vm: &mut SimulationVM) -> Option<u16> {
    vm.find_user(USER_ID)
        .and_then(|user| user.proc.breakpoint_hit())
}

fn execution_delay(vm: &mut SimulationVM) -> u32 {
    vm.find_user(USER_ID)
        .and_then(|user| {
            let status = user.proc.to_string();
            status
                .split_once("ria=")?
                .0
                .strip_prefix("SLEEP ")?
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

fn parse_tick_rate(value: &str) -> Option<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|rate| (MIN_TICK_RATE..=MAX_TICK_RATE).contains(rate))
}

fn tick_rate_step(value: f64, action: StepAction) -> f64 {
    let value = (value as u32).clamp(MIN_TICK_RATE, MAX_TICK_RATE);
    let mut place_value = 1;
    while value >= place_value * 10 {
        place_value *= 10;
    }

    if action == StepAction::Decrement && value / place_value == 1 {
        f64::from(place_value) / 10.
    } else {
        f64::from(place_value)
    }
}

fn jump_gutter_width(lane_count: usize) -> gpui_kit::Pixels {
    let lanes = lane_count.max(MIN_JUMP_LANES);
    px((lanes as f32 + 1.) * JUMP_LANE_SPACING + 4.)
}

#[cfg(test)]
mod tests;
