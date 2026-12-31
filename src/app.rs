use std::{
    collections::{BTreeSet, VecDeque, hash_map::RandomState},
    hash::{BuildHasher, Hash, Hasher},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::base::StepAction;
use gpui_kit::base::input::{
    EditorControlClickEvent, GutterClickEvent, GutterDecoration, GutterDecorationCollection,
    GutterDecorationShape, InputEvent, RangeDecoration, RangeDecorationCollection,
    RangeDecorationStyle,
};
use gpui_kit::component::Theme;
use gpui_kit::component::input::{EditorState, InputState};
use gpui_kit::{
    App, Context, Entity, Hsla, PathPromptOptions, Subscription, Task, Window, prelude::*, px,
};
use meivm2::{
    MEM_BLOCK_END, MEM_BLOCK_START, MEM_BLOCK_WORDS, MEM_PRIV_NVT_END, MemoryBlock, SimulationVM,
    VMAccessPriv, register::VMRegister,
};
use waveasm::{AssembledProgram, AssemblyDiagnostic, assemble, assemble_with_diagnostics};

mod diagnostics;
mod layout;
mod memory;
mod profile;
mod source_map;
mod syntax;
mod theme;
mod ui;

use diagnostics::{compiler_diagnostics, compiler_error_underlines, compiler_range_highlights};
use source_map::{CodeAddress, CodeRegion, source_line_range};

const STATUS_HISTORY_LIMIT: usize = 1_000;

struct StatusEntry {
    time: chrono::DateTime<chrono::Local>,
    message: String,
}

const SAMPLE: &str = include_str!("../examples/sample.w2s");
const BOIDS_SAMPLE: &str = include_str!("../examples/flash.w2s");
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
const RANDOM_USER_COUNT: u64 = 12;
const RUN_UPDATE_INTERVAL: Duration = Duration::from_millis(16);
const AUTO_COMPILE_DEBOUNCE: Duration = Duration::from_millis(500);
const JUMP_LANE_SPACING: f32 = 8.;
const MIN_JUMP_LANES: usize = 4;
const HEAT_GUTTER_WIDTH: f32 = 4.;
const PROFILE_REDRAW_INTERVAL: Duration = Duration::from_millis(100);

pub(crate) fn install_theme(cx: &mut App) {
    theme::install(cx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VmRunState {
    Halted,
    Running,
    Breakpoint(u16),
}

struct CompiledSource {
    program: AssembledProgram,
    regions: Vec<Option<CodeRegion>>,
    jumps: Vec<source_map::LabelledJump>,
    mapping: Result<(u16, Vec<source_map::MappedWord>), String>,
}

enum CompileResult {
    Compiled(CompiledSource),
    Diagnostics(Vec<AssemblyDiagnostic>),
    Error(String),
}

struct CompileRequest {
    generation: u64,
    source: String,
    load_while_running: bool,
}

struct VmCore {
    vm: Box<SimulationVM>,
    profile: profile::Profile,
    executing_instruction: Option<CodeAddress>,
}

#[derive(Clone)]
struct CpuRegisters {
    constants: [VMRegister; 8],
    general: [VMRegister; 7],
    instruction: VMRegister,
}

#[derive(Clone)]
struct CpuSnapshot {
    pc: u16,
    word: u16,
    next_instruction: Option<String>,
    registers: Option<CpuRegisters>,
}

#[derive(Clone)]
struct ShipState {
    user_id: u64,
    entity_id: u32,
    position: (f32, f32),
    velocity: (f32, f32),
    acceleration: (f32, f32),
    heading: f32,
    color: u16,
    engine: u16,
    requested_heading: u16,
    radar_count: u16,
    radar_scans: [(u16, u16, u32); 6],
}

impl VmCore {
    fn new() -> Self {
        Self {
            vm: SimulationVM::new(),
            profile: profile::Profile::default(),
            executing_instruction: None,
        }
    }

    fn tick(&mut self, tick_count: usize, grab: Option<ActiveOverlayGrab>) {
        if let Some(user) = self.vm.find_user_mut(USER_ID) {
            user.proc.pc_history.enabled = true;
        }
        self.vm.tick(tick_count);
        if let Some(user) = self.vm.find_user_mut(USER_ID) {
            for &sample in &user.proc.pc_history.samples {
                self.profile.record(sample);
            }
        }
        if let Some(grab) = grab {
            apply_overlay_spring(&mut self.vm, &grab);
        }
        self.executing_instruction = current_instruction_location(&self.vm);
    }

    fn cpu_snapshot(&mut self) -> CpuSnapshot {
        let next_instruction = self
            .vm
            .threads()
            .next()
            .and_then(|line| line.rsplit_once(": ").map(|(_, text)| text.to_owned()));
        let Some(user) = self.vm.find_user(USER_ID) else {
            return CpuSnapshot {
                pc: CODE_START,
                word: 0,
                next_instruction,
                registers: None,
            };
        };
        let proc = &user.proc;
        CpuSnapshot {
            pc: proc.ins_ptr.x,
            word: user.read_priv(0, proc.ins_ptr.x),
            next_instruction,
            registers: Some(CpuRegisters {
                constants: proc.cval,
                general: proc.reg,
                instruction: proc.ins_ptr,
            }),
        }
    }

    fn ship_snapshots(&mut self) -> Vec<ShipState> {
        ship_states(&mut self.vm)
    }

    fn memory_snapshot(
        &self,
        expanded: [bool; memory::SECTIONS.len()],
        bank: u16,
    ) -> memory::MemorySnapshot {
        memory::MemorySnapshot::capture(&self.vm, expanded, bank)
    }

    fn active_bank(&self) -> Option<u16> {
        self.vm
            .find_user(USER_ID)
            .map(|user| user.proc.bank1_select)
    }

    fn next_location(&self) -> Option<CodeAddress> {
        self.vm
            .find_user(USER_ID)
            .map(|user| code_address(user.proc.ins_ptr.x, user.proc.bank1_select))
    }

    fn executing_location(&self) -> Option<CodeAddress> {
        self.executing_instruction
    }

    fn profile_revision(&self) -> u64 {
        self.profile.revision()
    }

    fn profile_is_empty(&self) -> bool {
        self.profile.is_empty()
    }

    fn profile_snapshot(&self) -> profile::Profile {
        self.profile.clone()
    }

    fn populate_preview_users(&mut self) {
        populate_preview_users(&mut self.vm);
    }

    fn is_running(&self) -> bool {
        self.vm
            .find_user(USER_ID)
            .is_some_and(|user| user.proc.is_running)
    }

    fn run(&mut self) {
        self.vm.user_run(USER_ID);
    }

    fn halt(&mut self) {
        self.vm.user_halt(USER_ID);
    }

    fn clear_delay(&mut self) {
        self.vm.make_user(USER_ID).proc.sleep_for = 0;
    }

    fn step(&mut self, grab: Option<ActiveOverlayGrab>) -> Option<u16> {
        self.halt();
        self.run();
        self.tick(1, grab);
        let breakpoint = self.breakpoint_hit();
        self.halt();
        breakpoint
    }

    fn skip_delay(
        &mut self,
        delay: u32,
        local_only: bool,
        was_running: bool,
        grab: Option<ActiveOverlayGrab>,
    ) {
        if local_only {
            self.clear_delay();
        } else {
            if !was_running {
                self.run();
            }
            self.tick(delay as usize, grab);
            if !was_running {
                self.halt();
            }
        }
    }

    fn delay(&mut self) -> u32 {
        execution_delay(&mut self.vm)
    }

    fn breakpoint_hit(&mut self) -> Option<u16> {
        vm_breakpoint_hit(&mut self.vm)
    }

    fn set_breakpoints(&mut self, addresses: &BTreeSet<CodeAddress>) {
        sync_vm_banked_breakpoints(&mut self.vm, addresses);
    }

    fn load(&mut self, program: &AssembledProgram) {
        self.executing_instruction = None;
        self.profile = profile::Profile::default();
        load_program_into_user(&mut self.vm, USER_ID, program)
            .expect("loaded programs have been validated");
    }

    fn move_grab(&mut self, grab: &mut ActiveOverlayGrab, pointer: (f32, f32)) -> bool {
        move_grabbed_ship(&mut self.vm, grab, pointer)
    }

    fn release_grab(&mut self, grab: &ActiveOverlayGrab) {
        release_grabbed_ship(&mut self.vm, grab);
    }

    fn step_spring(&mut self, grab: &ActiveOverlayGrab, elapsed: f32) {
        step_overlay_spring(&mut self.vm, grab, elapsed);
    }
}

struct ProfileProjection {
    heat: Vec<(Range<usize>, f32)>,
    arrows: Vec<(Range<usize>, usize, bool)>,
    lanes: usize,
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
    dynamic_jump_decorations: GutterDecorationCollection,
    heat_decorations: GutterDecorationCollection,
    static_jump_pairs: BTreeSet<(usize, usize)>,
    static_jump_lanes: usize,
    dynamic_jump_lanes: usize,
    core: VmCore,
    drawn_profile_revision: u64,
    last_profile_draw: Instant,
    profile_job_generation: u64,
    profile_job_in_flight: Option<u64>,
    bank_section_decorations: RangeDecorationCollection,
    tinted_bank: Option<u16>,
    execution_line_decorations: RangeDecorationCollection,
    active_line_decorations: RangeDecorationCollection,
    synced_cursor: Option<usize>,
    execution_gutter_decorations: GutterDecorationCollection,
    compiler_range_highlights: RangeDecorationCollection,
    compiler_underlines: RangeDecorationCollection,
    _breakpoint_subscription: Subscription,
    _editor_change_subscription: Subscription,
    _editor_navigation_subscription: Subscription,
    _editor_cursor_subscription: Subscription,
    _window_activation_subscription: Subscription,
    modifier_watch: Option<Task<()>>,
    alt_view: bool,
    tick_rate_input: Entity<InputState>,
    tick_rate: u32,
    program: Option<AssembledProgram>,
    source_regions: Vec<Option<CodeRegion>>,
    private_code_end: u16,
    loaded_word_map: Vec<source_map::MappedWord>,
    memory_source_current: bool,
    pending_auto_program: Option<(CompiledSource, String)>,
    loaded_source: Option<String>,
    current_file: Option<PathBuf>,
    run_state: VmRunState,
    workspace: ui::Workspace,
    layout_error: Option<String>,
    layout_path: Option<PathBuf>,
    layout_ready: bool,
    layout_generation: u64,
    layout_dirty: bool,
    _layout_subscription: Subscription,
    _layout_quit_subscription: Subscription,
    _layout_release_subscription: Subscription,
    memory_view: memory::MemoryView,
    memory_snapshot: Option<Arc<memory::MemorySnapshot>>,
    memory_row_job_in_flight: bool,
    memory_row_input: Option<Arc<memory::RowInput>>,
    memory_row_result: Option<(u64, u64, Arc<memory::RowInput>, Vec<memory::Row>)>,
    source_link: Option<ui::SourceLink>,
    run_generation: u64,
    compile_generation: u64,
    compile_in_flight: bool,
    queued_compile: Option<CompileRequest>,
    overlay_grab: Option<ActiveOverlayGrab>,
    overlay_spring_generation: u64,
    hovered_ship: Option<u64>,
    show_velocity_vector: bool,
    show_heading_visualization: bool,
    show_thrust_vectors: bool,
    show_radar_contacts: bool,
    show_primary_ship_identifier: bool,
    status: String,
    status_history: VecDeque<StatusEntry>,
    status_generation: u64,
}

impl WaveApp {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = if cfg!(test) {
            Ok(None)
        } else {
            layout::path().map(Some)
        };
        Self::new_with_layout_path(window, cx, path)
    }

    fn new_with_layout_path(
        window: &mut Window,
        cx: &mut Context<Self>,
        path: Result<Option<PathBuf>, String>,
    ) -> Self {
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
            dynamic_jump_decorations,
            heat_decorations,
            bank_section_decorations,
            execution_line_decorations,
            active_line_decorations,
            execution_gutter_decorations,
            compiler_range_highlights,
            compiler_underlines,
        ) = editor.update(cx, |state, cx| {
            state.set_gutter_decorations_width(px(HEAT_GUTTER_WIDTH), cx);
            let execution_gutter = state.create_gutter_decorations_collection(Vec::new(), cx);
            let breakpoints = state.create_gutter_decorations_collection(Vec::new(), cx);
            let jumps = state.create_gutter_decorations_collection(Vec::new(), cx);
            let dynamic_jumps = state.create_gutter_decorations_collection(Vec::new(), cx);
            let heat = state.create_gutter_decorations_collection(Vec::new(), cx);
            state.set_gutter_decorations_after_line_numbers_width(jump_gutter_width(0), cx);
            let bank_sections = state.create_range_decorations_collection(Vec::new(), cx);
            let execution_line = state.create_range_decorations_collection(Vec::new(), cx);
            let active_line = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_highlights = state.create_range_decorations_collection(Vec::new(), cx);
            let compiler_underlines = state.create_range_decorations_collection(Vec::new(), cx);
            (
                breakpoints,
                jumps,
                dynamic_jumps,
                heat,
                bank_sections,
                execution_line,
                active_line,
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
                    this.source_link = None;
                    this.memory_view.selected.clear();
                    this.synced_cursor = None;
                    this.profile_job_generation = this.profile_job_generation.wrapping_add(1);
                    this.drawn_profile_revision = u64::MAX;
                    this.memory_source_current = this
                        .loaded_source
                        .as_ref()
                        .is_some_and(|source| this.editor.read(cx).text().to_string() == *source);
                    this.update_bank_section_tints(cx);
                    this.update_execution_line(cx);
                    changed_underlines.clear(cx);
                    changed_highlights.clear(cx);
                    this.clear_jump_decorations(cx);
                    this.schedule_auto_compile(cx);
                }
            });
        let editor_navigation_subscription = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &EditorControlClickEvent, window, cx| {
                this.navigate_from_code(event.offset, window, cx);
            },
        );
        let editor_cursor_subscription = cx.observe(&editor, |this, _, cx| {
            this.sync_active_line(cx);
        });
        let window_activation_subscription =
            cx.observe_window_activation(window, |this, window, cx| {
                this.set_alt_view(
                    window.is_window_active() && Self::alt_view_modifiers(window.modifiers()),
                    cx,
                );
                if window.is_window_active() {
                    this.watch_modifiers(window, cx);
                } else {
                    this.modifier_watch = None;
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
        let workspace = ui::Workspace::new(cx.weak_entity(), window, cx);
        let mut layout_error = None;
        let layout_path = match path {
            Ok(Some(path)) => {
                match layout::read(&path) {
                    Ok(Some(state)) => {
                        if let Err(error) = workspace
                            .area
                            .update(cx, |area, cx| area.load(state, window, cx))
                        {
                            layout_error = Some(format!("Could not restore layout: {error}"));
                            workspace.reset(window, cx);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => layout_error = Some(error),
                }
                Some(path)
            }
            Ok(None) => None,
            Err(error) => {
                layout_error = Some(error);
                None
            }
        };
        let layout_subscription = cx.subscribe(
            &workspace.area,
            |this, _, event: &gpui_kit::component::dock::DockEvent, cx| {
                if matches!(event, gpui_kit::component::dock::DockEvent::LayoutChanged) {
                    this.schedule_layout_save(cx);
                }
            },
        );
        let layout_quit_subscription = cx.on_app_quit(|this, cx| {
            this.save_layout(cx);
            async {}
        });
        let layout_release_subscription = cx.on_release(|this, cx| {
            this.save_layout(cx);
            if let Some(error) = &this.layout_error {
                eprintln!("{error}");
            }
            this.workspace.unregister(cx);
        });

        let mut app = Self {
            editor,
            breakpoint_decorations,
            jump_decorations,
            dynamic_jump_decorations,
            heat_decorations,
            static_jump_pairs: BTreeSet::new(),
            static_jump_lanes: 0,
            dynamic_jump_lanes: 0,
            core: VmCore::new(),
            drawn_profile_revision: 0,
            last_profile_draw: Instant::now(),
            profile_job_generation: 0,
            profile_job_in_flight: None,
            bank_section_decorations,
            tinted_bank: None,
            execution_line_decorations,
            active_line_decorations,
            synced_cursor: None,
            execution_gutter_decorations,
            compiler_range_highlights,
            compiler_underlines,
            _breakpoint_subscription: breakpoint_subscription,
            _editor_change_subscription: editor_change_subscription,
            _editor_navigation_subscription: editor_navigation_subscription,
            _editor_cursor_subscription: editor_cursor_subscription,
            _window_activation_subscription: window_activation_subscription,
            modifier_watch: None,
            alt_view: window.is_window_active() && Self::alt_view_modifiers(window.modifiers()),
            tick_rate_input,
            tick_rate: DEFAULT_TICK_RATE,
            program: None,
            source_regions: Vec::new(),
            private_code_end: CODE_START,
            loaded_word_map: Vec::new(),
            memory_source_current: false,
            pending_auto_program: None,
            loaded_source: None,
            current_file: None,
            run_state: VmRunState::Halted,
            workspace,
            layout_error,
            layout_path,
            layout_ready: false,
            layout_generation: 0,
            layout_dirty: false,
            _layout_subscription: layout_subscription,
            _layout_quit_subscription: layout_quit_subscription,
            _layout_release_subscription: layout_release_subscription,
            memory_view: memory::MemoryView::default(),
            memory_snapshot: None,
            memory_row_job_in_flight: false,
            memory_row_input: None,
            memory_row_result: None,
            source_link: None,
            run_generation: 0,
            compile_generation: 0,
            compile_in_flight: false,
            queued_compile: None,
            overlay_grab: None,
            overlay_spring_generation: 0,
            hovered_ship: None,
            show_velocity_vector: true,
            show_heading_visualization: true,
            show_thrust_vectors: true,
            show_radar_contacts: true,
            show_primary_ship_identifier: true,
            status: "Edit the sample, then assemble and load it.".to_owned(),
            status_history: VecDeque::new(),
            status_generation: 0,
        };
        app.set_status("Edit the sample, then assemble and load it.".to_owned());
        if let Some(error) = app.layout_error.clone() {
            app.set_status(error);
        }
        app.core.populate_preview_users();
        app.update_bank_section_tints(cx);
        app.compile_and_load(cx);
        if window.is_window_active() {
            app.watch_modifiers(window, cx);
        }
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = weak.update(cx, |app, _| app.layout_ready = true);
        });
        app
    }

    fn alt_view_modifiers(modifiers: gpui_kit::Modifiers) -> bool {
        modifiers.alt && modifiers.number_of_modifiers() == 1
    }

    fn set_alt_view(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.alt_view != active {
            self.alt_view = active;
            cx.notify();
        }
    }

    fn watch_modifiers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modifier_watch.is_some() {
            return;
        }
        // GPUI routes modifier events through the focused tree; poll as a fallback
        // when focus is absent or belongs to a window-level overlay.
        self.modifier_watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| {
                        this.set_alt_view(
                            window.is_window_active()
                                && Self::alt_view_modifiers(window.modifiers()),
                            cx,
                        );
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn compile_and_load(&mut self, cx: &mut Context<Self>) {
        self.compile_current_source(true, cx);
    }

    fn set_status(&mut self, message: String) {
        self.status = message.clone();
        self.status_generation = self.status_generation.wrapping_add(1);
        if self.status_history.len() == STATUS_HISTORY_LIMIT {
            self.status_history.pop_front();
        }
        self.status_history.push_back(StatusEntry {
            time: chrono::Local::now(),
            message,
        });
    }

    fn schedule_layout_save(&mut self, cx: &mut Context<Self>) {
        if !self.layout_ready || self.layout_path.is_none() {
            return;
        }
        self.layout_dirty = true;
        self.layout_generation = self.layout_generation.wrapping_add(1);
        let generation = self.layout_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.layout_generation == generation {
                    this.save_layout(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn save_layout(&mut self, cx: &mut App) {
        if !self.layout_dirty {
            return;
        }
        let Some(path) = self.layout_path.as_deref() else {
            return;
        };
        let state = self.workspace.area.read(cx).dump(cx);
        match layout::write(path, &state) {
            Ok(()) => {
                self.layout_dirty = false;
                self.layout_error = None;
            }
            Err(error) => {
                if self.layout_error.as_deref() != Some(&error) {
                    self.set_status(error.clone());
                }
                self.layout_error = Some(error);
            }
        }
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
                        .with_window(this.workspace.area.entity_id(), |window, cx| {
                            editor.update(cx, |state, cx| state.set_value(source, window, cx));
                        })
                        .is_some()
                    {
                        this.source_link = None;
                        this.compile_generation = this.compile_generation.wrapping_add(1);
                        this.pending_auto_program = None;
                        this.breakpoint_decorations.clear(cx);
                        this.current_file = Some(path);
                        this.compile_and_load(cx);
                    } else {
                        this.set_status(
                            "Could not load the file because the editor window is unavailable."
                                .to_owned(),
                        );
                        cx.notify();
                    }
                }
                Err(error) => {
                    this.set_status(error);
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
                            this.set_status(message);
                            cx.notify();
                        });
                    }
                    return;
                }
                Err(error) => {
                    let message = format!("Save dialog response failed: {error}");
                    if let Some(entity) = this.upgrade() {
                        entity.update(cx, |this, cx| {
                            this.set_status(message);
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
                        this.set_status(format!("Saved {display_path}."));
                        cx.notify();
                    }
                    Err(error) => {
                        this.set_status(format!("Could not save {display_path}: {error}"));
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
        self.queued_compile = None;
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
        self.compile_generation = self.compile_generation.wrapping_add(1);
        if load_while_running {
            self.pending_auto_program = None;
        }
        let request = CompileRequest {
            generation: self.compile_generation,
            source: self.editor.read(cx).text().to_string(),
            load_while_running,
        };
        if self.compile_in_flight {
            self.queued_compile = Some(request);
        } else {
            self.start_compile(request, cx);
        }
    }

    fn start_compile(&mut self, request: CompileRequest, cx: &mut Context<Self>) {
        self.compile_in_flight = true;
        cx.spawn(async move |this, cx| {
            let (request, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = compile_source(&request.source);
                    (request, result)
                })
                .await;
            let Some(entity) = this.upgrade() else {
                return;
            };
            entity.update(cx, |this, cx| {
                this.compile_in_flight = false;
                if this.compile_generation == request.generation
                    && this.editor.read(cx).text().to_string() == request.source
                {
                    this.apply_compile_result(
                        request.source,
                        result,
                        request.load_while_running,
                        cx,
                    );
                }
                if let Some(queued) = this.queued_compile.take()
                    && queued.generation == this.compile_generation
                {
                    this.start_compile(queued, cx);
                }
            });
        })
        .detach();
    }

    fn apply_compile_result(
        &mut self,
        source: String,
        result: CompileResult,
        load_while_running: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            CompileResult::Compiled(compiled) => {
                self.update_compiler_diagnostics(&source, &[], cx);
                self.update_jump_decorations(&source, &compiled.jumps, cx);
                if let Err(error) = &compiled.mapping {
                    self.pending_auto_program = None;
                    self.set_status(error.clone());
                } else if load_while_running || self.run_state != VmRunState::Running {
                    self.load_compiled_program(compiled, source, cx);
                } else {
                    self.set_status(format!(
                        "Assembled {} code words, {} memory words and {} banks; halt the CPU to load.",
                        compiled.program.code.len(),
                        compiled.program.memory.len(),
                        compiled.program.banks.len()
                    ));
                    self.pending_auto_program = Some((compiled, source));
                }
            }
            CompileResult::Diagnostics(diagnostics) => {
                self.clear_jump_decorations(cx);
                self.update_compiler_diagnostics(&source, &diagnostics, cx);
                self.set_status(
                    diagnostics
                        .iter()
                        .map(|diagnostic| diagnostic.formatted_message.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            CompileResult::Error(error) => {
                self.update_compiler_diagnostics(&source, &[], cx);
                self.pending_auto_program = None;
                self.clear_jump_decorations(cx);
                self.set_status(error);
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
        jumps: &[source_map::LabelledJump],
        cx: &mut Context<Self>,
    ) {
        self.profile_job_generation = self.profile_job_generation.wrapping_add(1);
        self.drawn_profile_revision = u64::MAX;
        let jump_colors = theme::Palette::from_global(cx).jump_arrows;
        let lane_count = jumps
            .iter()
            .map(|jump| jump.lane + 1)
            .max()
            .unwrap_or_default();
        self.static_jump_lanes = lane_count;
        self.static_jump_pairs = jumps
            .iter()
            .map(|jump| (jump.source_line, jump.target_line))
            .collect();
        let width = jump_gutter_width(lane_count + self.dynamic_jump_lanes);
        let decorations = jumps
            .iter()
            .filter_map(|jump| {
                let source_range = source_line_range(source, jump.source_line)?;
                let target_range = source_line_range(source, jump.target_line)?;
                let color = jump_colors.color(jump.conditional, jump.switches_bank);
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
        self.update_profile_decorations(cx);
    }

    fn clear_jump_decorations(&mut self, cx: &mut Context<Self>) {
        self.jump_decorations.clear(cx);
        self.static_jump_lanes = 0;
        self.static_jump_pairs.clear();
        self.editor.update(cx, |state, cx| {
            state.set_gutter_decorations_after_line_numbers_width(
                jump_gutter_width(self.dynamic_jump_lanes),
                cx,
            );
        });
    }

    fn update_profile_decorations(&mut self, cx: &mut Context<Self>) {
        let revision = self.core.profile_revision();
        if revision == self.drawn_profile_revision {
            return;
        }
        let source = self.editor.read(cx).text().to_string();
        let program = self
            .program
            .as_ref()
            .filter(|_| self.loaded_source.as_deref() == Some(source.as_str()));
        let (Some(program), false) = (program, self.core.profile_is_empty()) else {
            self.profile_job_generation = self.profile_job_generation.wrapping_add(1);
            self.drawn_profile_revision = revision;
            self.heat_decorations.clear(cx);
            self.dynamic_jump_decorations.clear(cx);
            self.set_dynamic_jump_lanes(0, cx);
            return;
        };
        if self.profile_job_in_flight.is_some() {
            return;
        }
        if self.run_state == VmRunState::Running
            && revision != 0
            && self.last_profile_draw.elapsed() < PROFILE_REDRAW_INTERVAL
        {
            return;
        }
        self.last_profile_draw = Instant::now();
        self.profile_job_generation = self.profile_job_generation.wrapping_add(1);
        let generation = self.profile_job_generation;
        self.profile_job_in_flight = Some(generation);
        let profile = self.core.profile_snapshot();
        let program = program.clone();
        let regions = self.source_regions.clone();
        let private_code_end = self.private_code_end;
        let static_pairs = self.static_jump_pairs.clone();
        let compile_generation = self.compile_generation;
        cx.spawn(async move |this, cx| {
            let projection = cx
                .background_executor()
                .spawn(async move {
                    build_profile_projection(
                        &profile,
                        &source,
                        &program,
                        &regions,
                        private_code_end,
                        &static_pairs,
                    )
                })
                .await;
            let Some(entity) = this.upgrade() else {
                return;
            };
            entity.update(cx, |this, cx| {
                if this.profile_job_in_flight != Some(generation) {
                    return;
                }
                this.profile_job_in_flight = None;
                if this.profile_job_generation != generation
                    || this.compile_generation != compile_generation
                {
                    this.update_profile_decorations(cx);
                    return;
                }
                this.drawn_profile_revision = revision;
                this.apply_profile_projection(projection, cx);
                if this.core.profile_revision() != revision {
                    this.update_profile_decorations(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_profile_projection(&mut self, projection: ProfileProjection, cx: &mut Context<Self>) {
        let heat = projection
            .heat
            .into_iter()
            .map(|(range, intensity)| {
                GutterDecoration::new(range)
                    .with_color(theme::heat_color(intensity))
                    .with_shape(GutterDecorationShape::Bar)
            })
            .collect();
        self.heat_decorations.set(heat, cx);
        let color = theme::Palette::from_global(cx).jump_arrows.dynamic();
        let decorations = projection
            .arrows
            .into_iter()
            .map(|(range, lane, source_at_top)| {
                GutterDecoration::new(range)
                    .with_color(color)
                    .with_shape(GutterDecorationShape::JumpArrow)
                    .after_line_numbers()
                    .with_lane(self.static_jump_lanes + lane)
                    .with_jump_arrow_source_at_top(source_at_top)
            })
            .collect();
        self.dynamic_jump_decorations.set(decorations, cx);
        self.set_dynamic_jump_lanes(projection.lanes, cx);
    }

    fn set_dynamic_jump_lanes(&mut self, lanes: usize, cx: &mut Context<Self>) {
        if self.dynamic_jump_lanes == lanes {
            return;
        }
        self.dynamic_jump_lanes = lanes;
        let width = jump_gutter_width(self.static_jump_lanes + lanes);
        self.editor.update(cx, |state, cx| {
            state.set_gutter_decorations_after_line_numbers_width(width, cx);
        });
    }

    fn load_compiled_program(
        &mut self,
        compiled: CompiledSource,
        source: String,
        cx: &mut Context<Self>,
    ) {
        let CompiledSource {
            program,
            regions,
            mapping,
            ..
        } = compiled;
        let (private_code_end, loaded_word_map) = match mapping {
            Ok(mapping) => mapping,
            Err(error) => {
                self.set_status(error);
                return;
            }
        };
        self.install_program(
            &program,
            &source,
            regions,
            private_code_end,
            loaded_word_map,
        );
        self.set_status(format!(
            "Assembled and loaded {} code words, {} memory words and {} banks.",
            program.code.len(),
            program.memory.len(),
            program.banks.len()
        ));
        self.program = Some(program);
        self.sync_vm_breakpoints(cx);
        self.update_execution_line(cx);
        self.sync_active_line(cx);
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

    fn load_program(&mut self, program: &AssembledProgram, source: &str) -> Result<(), String> {
        let regions = source_map::source_regions(source)?;
        let private_code_end = private_code_end(program, source, &regions);
        let loaded_word_map =
            source_map::loaded_word_map(source, program, &regions, private_code_end)?;
        self.install_program(program, source, regions, private_code_end, loaded_word_map);
        Ok(())
    }

    fn install_program(
        &mut self,
        program: &AssembledProgram,
        source: &str,
        regions: Vec<Option<CodeRegion>>,
        private_code_end: u16,
        loaded_word_map: Vec<source_map::MappedWord>,
    ) {
        self.cancel_run();
        self.release_overlay_grab();
        self.core.load(program);
        self.drawn_profile_revision = u64::MAX;
        self.profile_job_generation = self.profile_job_generation.wrapping_add(1);
        self.source_regions = regions;
        self.private_code_end = private_code_end;
        self.loaded_word_map = loaded_word_map;
        self.source_link = None;
        self.memory_view.selected.clear();
        self.synced_cursor = None;
        self.loaded_source = Some(source.to_owned());
        self.memory_source_current = true;
        self.run_state = VmRunState::Halted;
    }

    fn mapping_is_current(&mut self, cx: &mut Context<Self>) -> bool {
        match self.loaded_source.as_deref() {
            None => self.set_status("Load a program before navigating memory.".to_owned()),
            Some(source) if self.editor.read(cx).text().to_string() != source => self.set_status(
                "Memory navigation is unavailable until the loaded source matches the editor."
                    .to_owned(),
            ),
            Some(_) => return true,
        }
        cx.notify();
        false
    }

    fn line_locations(&self, source: &str, line: usize) -> Vec<CodeAddress> {
        let Some(range) = source_line_range(source, line) else {
            return Vec::new();
        };
        let mut locations = self
            .loaded_word_map
            .iter()
            .filter(|word| {
                word.source_parts
                    .iter()
                    .any(|part| part.start < range.end && part.end > range.start)
            })
            .map(|word| word.location)
            .collect::<Vec<_>>();
        let source_region = self.source_regions.get(line).copied().flatten();
        locations.sort_by_key(|location| (Some(location.region) != source_region, *location));
        locations
    }

    fn sync_active_line(&mut self, cx: &mut Context<Self>) {
        let cursor = self.editor.read(cx).cursor();
        if self.synced_cursor == Some(cursor) {
            return;
        }
        self.synced_cursor = Some(cursor);
        let source = self.editor.read(cx).text().to_string();
        let line = line_at_offset(&source, cursor);
        let theme = gpui_kit::component::Theme::global(cx);
        let color = theme.foreground.alpha(0.05);
        match source_line_range(&source, line) {
            Some(range) => self.active_line_decorations.set(
                vec![
                    RangeDecoration::new(range)
                        .with_style(RangeDecorationStyle::LineFill)
                        .with_color(color),
                ],
                cx,
            ),
            None => self.active_line_decorations.clear(cx),
        }
        self.memory_view.selected = if self.loaded_source.as_deref() == Some(source.as_str()) {
            self.line_locations(&source, line)
        } else {
            Vec::new()
        };
        cx.notify();
    }

    fn navigate_from_code(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.source_link = None;
        if !self.mapping_is_current(cx) {
            return;
        }
        let source = self
            .loaded_source
            .as_deref()
            .expect("current mapping has loaded source");
        let line = line_at_offset(source, offset);
        let locations = self.line_locations(source, line);
        if locations.is_empty() {
            self.set_status("This source line has no loaded memory words.".to_owned());
        } else {
            self.start_source_link(&[line], cx);
            let active_bank = self.core.active_bank().unwrap_or(0);
            self.memory_view.reveal(locations, active_bank);
            self.workspace.show(ui::DockView::Memory, window, cx);
            self.set_status("Showing loaded words for the selected source line.".to_owned());
        }
        cx.notify();
    }

    fn navigate_from_memory(
        &mut self,
        location: CodeAddress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_link = None;
        if !self.mapping_is_current(cx) {
            return;
        }
        if let Ok(index) = self
            .loaded_word_map
            .binary_search_by_key(&location, |word| word.location)
        {
            let parts = self.loaded_word_map[index].source_parts.clone();
            let source = self
                .loaded_source
                .as_deref()
                .expect("current mapping has loaded source");
            let lines = parts
                .iter()
                .map(|part| line_at_offset(source, part.start))
                .collect::<BTreeSet<_>>();
            self.start_source_link(&lines.into_iter().collect::<Vec<_>>(), cx);
            self.editor.update(cx, |editor, cx| {
                if let Some((first, rest)) = parts.split_first() {
                    editor.set_selected_range(first.clone(), cx);
                    for range in rest {
                        editor.add_selection(range.clone(), cx);
                    }
                }
            });
            self.workspace.show(ui::DockView::Code, window, cx);
            self.editor
                .update(cx, |editor, cx| editor.focus(window, cx));
            self.set_status(format!("Source for address 0x{:04X}.", location.address));
        } else {
            self.set_status(format!(
                "Address 0x{:04X} has no loaded source mapping.",
                location.address
            ));
        }
        cx.notify();
    }

    fn start_source_link(&mut self, lines: &[usize], cx: &mut Context<Self>) {
        if !self.workspace.source_views_visible(cx) {
            return;
        }
        let Some(source) = self.loaded_source.as_deref() else {
            return;
        };
        let links = lines
            .iter()
            .flat_map(|&line| {
                self.line_locations(source, line)
                    .into_iter()
                    .map(move |location| (line, location))
            })
            .collect();
        self.source_link = Some(ui::SourceLink::new(links));
    }

    fn step(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        let breakpoint_hit = self.core.step(self.overlay_grab);
        if let Some(address) = breakpoint_hit {
            self.run_state = VmRunState::Breakpoint(address);
            self.set_status(format!("Stopped at breakpoint 0x{address:04X}."));
        } else {
            self.run_state = VmRunState::Halted;
            self.set_status("Executed one Wave2 tick.".to_owned());
        }
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
        cx.notify();
    }

    fn skip_execution_delay(&mut self, local_only: bool, cx: &mut Context<Self>) {
        let delay = self.execution_delay();
        if delay == 0 {
            return;
        }

        let was_running = self.run_state == VmRunState::Running;
        self.core
            .skip_delay(delay, local_only, was_running, self.overlay_grab);
        if local_only {
            self.set_status(format!("Cleared {delay} local delay ticks."));
        } else {
            self.set_status(format!("Skipped {delay} execution delay ticks."));
        }
        self.update_execution_line(cx);
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.run_state == VmRunState::Running {
            return;
        }
        if self.program.is_none() {
            self.set_status("Assemble a program before running it.".to_owned());
            cx.notify();
            return;
        }
        let source = self.editor.read(cx).text().to_string();
        if self.loaded_source.as_deref() != Some(source.as_str()) {
            self.set_status("Assemble the current source before running it.".to_owned());
            cx.notify();
            return;
        }
        let Some(tick_rate) = parse_tick_rate(self.tick_rate_input.read(cx).value().as_ref())
        else {
            self.set_status(format!(
                "Tick rate must be a whole number from {MIN_TICK_RATE} to {MAX_TICK_RATE}."
            ));
            cx.notify();
            return;
        };
        self.tick_rate = tick_rate;

        self.cancel_run();
        let run_generation = self.run_generation;
        self.core.run();
        self.run_state = VmRunState::Running;
        self.set_status(format!("Running at {tick_rate} ticks per second."));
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
                        this.core.halt();
                        this.run_state = VmRunState::Halted;
                        this.set_status(
                            "Source changed; assemble it before continuing.".to_owned(),
                        );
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
                        this.set_status(format!("Running at {} ticks per second.", this.tick_rate));
                    }

                    tick_accumulator = (tick_accumulator + elapsed * f64::from(this.tick_rate))
                        .min(MAX_TICKS_PER_UPDATE as f64);
                    let ticks_to_run = tick_accumulator.floor() as usize;
                    tick_accumulator -= ticks_to_run as f64;

                    if ticks_to_run > 0 {
                        this.tick_vm(ticks_to_run);
                        if let Some(address) = this.vm_breakpoint_hit() {
                            this.run_state = VmRunState::Breakpoint(address);
                            this.set_status(format!("Stopped at breakpoint 0x{address:04X}."));
                            this.load_pending_program_if_halted(cx);
                            this.update_execution_line(cx);
                            cx.notify();
                            return false;
                        }
                        if !this.core.is_running() {
                            this.run_state = VmRunState::Halted;
                            this.set_status("CPU halted.".to_owned());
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
                if let Err(error) = self.load_program(&program, &source) {
                    self.set_status(error);
                    cx.notify();
                    return;
                }
                self.sync_vm_breakpoints(cx);
            }
            self.set_status("CPU reset and program restarted.".to_owned());
        } else {
            self.cancel_run();
            self.core.halt();
            self.run_state = VmRunState::Halted;
            self.set_status("Assemble a program before restarting.".to_owned());
        }
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
        cx.notify();
    }

    fn halt(&mut self, cx: &mut Context<Self>) {
        self.cancel_run();
        self.core.halt();
        self.run_state = VmRunState::Halted;
        self.set_status("CPU halted.".to_owned());
        self.load_pending_program_if_halted(cx);
        self.update_execution_line(cx);
        cx.notify();
    }

    fn cancel_run(&mut self) {
        self.run_generation = self.run_generation.wrapping_add(1);
    }

    fn tick_vm(&mut self, tick_count: usize) {
        self.core.tick(tick_count, self.overlay_grab);
    }

    fn release_overlay_grab(&mut self) {
        if let Some(grab) = self.overlay_grab.take() {
            self.overlay_spring_generation = self.overlay_spring_generation.wrapping_add(1);
            self.core.release_grab(&grab);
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
                        this.core.step_spring(&grab, elapsed);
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
        self.core.delay()
    }

    fn breakpoint_addresses(&self, cx: &App) -> BTreeSet<CodeAddress> {
        let (Some(program), Some(source)) = (&self.program, self.loaded_source.as_deref()) else {
            return BTreeSet::new();
        };

        let ranges = self.breakpoint_decorations.get_ranges(cx);
        source_map::banked_breakpoint_addresses_for_ranges(
            source,
            &ranges,
            &program.source_map,
            &self.source_regions,
        )
        .into_iter()
        .filter(|location| match location.region {
            CodeRegion::Private => (CODE_START..self.private_code_end).contains(&location.address),
            CodeRegion::Bank(bank) => program.banks.get(&bank).is_some_and(|words| {
                (MEM_PRIV_NVT_END..MEM_PRIV_NVT_END + words.len() as u16)
                    .contains(&location.address)
            }),
        })
        .collect()
    }

    fn sync_vm_breakpoints(&mut self, cx: &App) {
        let addresses = self.breakpoint_addresses(cx);
        self.core.set_breakpoints(&addresses);
    }

    fn vm_breakpoint_hit(&mut self) -> Option<u16> {
        self.core.breakpoint_hit()
    }

    fn update_bank_section_tints(&mut self, cx: &mut Context<Self>) {
        let source = self.editor.read(cx).text().to_string();
        let active_bank = self.core.active_bank();
        self.tinted_bank = active_bank;
        let regions = match source_map::source_regions(&source) {
            Ok(regions) => regions,
            Err(error) => {
                self.bank_section_decorations.clear(cx);
                self.set_status(error);
                cx.notify();
                return;
            }
        };
        let theme = Theme::global(cx);
        let decorations = bank_section_tints(&source, &regions, active_bank, theme.background);
        self.bank_section_decorations.set(decorations, cx);
    }

    fn update_execution_line(&mut self, cx: &mut Context<Self>) {
        self.update_profile_decorations(cx);
        let active_bank = self.core.active_bank();
        if self.tinted_bank != active_bank {
            self.update_bank_section_tints(cx);
        }
        let theme = gpui_kit::component::Theme::global(cx);
        let execution_delay = self.execution_delay();
        let accent_color = theme.primary;
        let accent_foreground = theme.primary_foreground;
        let breakpoint_color = theme.danger;
        let breakpoint_foreground = theme.danger_foreground;
        let highlight_color = theme.primary.alpha(0.14);
        let source = self.editor.read(cx).text().to_string();
        let execution_address = if execution_delay > 0 {
            self.core.executing_location()
        } else {
            self.core.next_location()
        };
        let range = self
            .program
            .as_ref()
            .filter(|_| self.loaded_source.as_deref() == Some(source.as_str()))
            .and_then(|program| {
                execution_address.and_then(|location| {
                    let end = match location.region {
                        CodeRegion::Private => self.private_code_end,
                        CodeRegion::Bank(bank) => {
                            let words = program.banks.get(&bank)?;
                            MEM_PRIV_NVT_END + words.len() as u16
                        }
                    };
                    source_map::banked_source_line_for_address(
                        &program.source_map,
                        &self.source_regions,
                        location,
                        end,
                    )
                })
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

fn bank_section_tints(
    source: &str,
    regions: &[Option<CodeRegion>],
    active_bank: Option<u16>,
    background: Hsla,
) -> Vec<RangeDecoration> {
    let mut sections: Vec<(u16, std::ops::Range<usize>)> = Vec::new();
    let mut offset = 0;
    for (line, region) in source.split_inclusive('\n').zip(regions) {
        let end = offset + line.len();
        if let Some(CodeRegion::Bank(bank)) = region {
            if let Some((_, range)) = sections
                .last_mut()
                .filter(|(previous, range)| previous == bank && range.end == offset)
            {
                range.end = end;
            } else {
                sections.push((*bank, offset..end));
            }
        }
        offset = end;
    }

    sections
        .into_iter()
        .filter(|(bank, _)| Some(*bank) != active_bank)
        .map(|(_, range)| {
            RangeDecoration::new(range)
                .with_style(RangeDecorationStyle::LineFillWithTrailingEmptyLine)
                .with_color(background.alpha(0.2))
        })
        .collect()
}

fn populate_preview_users(vm: &mut SimulationVM) {
    let program = assemble(BOIDS_SAMPLE).expect("the bundled boids example must assemble");
    let random_state = RandomState::new();
    for user_id in 1..=RANDOM_USER_COUNT {
        let color = random_user_color(&random_state, user_id);
        let user = vm.make_user(user_id);
        user.user_color = color;
        user.user_color_loaded = true;
        user.set_color(color);
        load_program_into_user(vm, user_id, &program).expect("the bundled program must fit");
        vm.user_run(user_id);
    }
}

fn random_user_color(random_state: &RandomState, user_id: u64) -> u32 {
    let mut hasher = random_state.build_hasher();
    user_id.hash(&mut hasher);
    (hasher.finish() & 0x00ff_ffff) as u32
}

fn build_profile_projection(
    profile: &profile::Profile,
    source: &str,
    program: &AssembledProgram,
    regions: &[Option<CodeRegion>],
    private_code_end: u16,
    static_pairs: &BTreeSet<(usize, usize)>,
) -> ProfileProjection {
    let resolve = |location: CodeAddress| {
        let end = match location.region {
            CodeRegion::Private => private_code_end,
            CodeRegion::Bank(bank) => MEM_PRIV_NVT_END + program.banks.get(&bank)?.len() as u16,
        };
        source_map::banked_source_line_for_address(&program.source_map, regions, location, end)
    };
    let line_cycles = profile.line_cycles(resolve);
    let mut destinations = profile.line_destinations(resolve);
    for (&source_line, targets) in &mut destinations {
        *targets = targets
            .iter()
            .filter_map(|&target| {
                let labels = source_map::label_lines_above(source, target);
                if static_pairs.contains(&(source_line, target))
                    || labels
                        .iter()
                        .any(|&label| static_pairs.contains(&(source_line, label)))
                {
                    None
                } else {
                    Some(labels.last().copied().unwrap_or(target))
                }
            })
            .collect();
    }
    destinations.retain(|_, targets| !targets.is_empty());

    let max_cycles = line_cycles.values().copied().max().unwrap_or(0).max(1) as f32;
    let heat = line_cycles
        .into_iter()
        .filter_map(|(line, cycles)| {
            let range = source_line_range(source, line)?;
            Some((range, (cycles as f32).ln_1p() / max_cycles.ln_1p()))
        })
        .collect();

    let mut groups = destinations
        .into_iter()
        .map(|(source_line, targets)| {
            let first = targets
                .first()
                .copied()
                .unwrap_or(source_line)
                .min(source_line);
            let last = targets
                .last()
                .copied()
                .unwrap_or(source_line)
                .max(source_line);
            (first, last, source_line, targets)
        })
        .collect::<Vec<_>>();
    groups.sort_by_key(|&(first, last, ..)| (first, last));
    let mut lane_ends = Vec::<usize>::new();
    let mut arrows = Vec::new();
    for (first, last, source_line, targets) in groups {
        let lane = lane_ends
            .iter()
            .position(|&end| end < first)
            .unwrap_or_else(|| {
                lane_ends.push(0);
                lane_ends.len() - 1
            });
        lane_ends[lane] = last;
        let Some(source_range) = source_line_range(source, source_line) else {
            continue;
        };
        for target in targets {
            let Some(target_range) = source_line_range(source, target) else {
                continue;
            };
            let (top, bottom) = if source_line <= target {
                (&source_range, &target_range)
            } else {
                (&target_range, &source_range)
            };
            arrows.push((top.start..bottom.end, lane, source_line <= target));
        }
    }
    ProfileProjection {
        heat,
        arrows,
        lanes: lane_ends.len(),
    }
}

fn compile_source(source: &str) -> CompileResult {
    let program = match assemble_with_diagnostics(source) {
        Ok(program) => program,
        Err(diagnostics) => return CompileResult::Diagnostics(diagnostics),
    };
    let regions = match source_map::source_regions(source) {
        Ok(regions) => regions,
        Err(error) => return CompileResult::Error(error),
    };
    let jumps = source_map::labelled_jumps(source, &program.source_map, &regions);
    let mapping = validate_program(&program).and_then(|()| {
        let private_code_end = private_code_end(&program, source, &regions);
        source_map::loaded_word_map(source, &program, &regions, private_code_end)
            .map(|mapping| (private_code_end, mapping))
    });
    CompileResult::Compiled(CompiledSource {
        program,
        regions,
        jumps,
        mapping,
    })
}

fn validate_program(program: &AssembledProgram) -> Result<(), String> {
    if program.code.len() > usize::from(MEM_PRIV_NVT_END - CODE_START) {
        return Err("Program exceeds the 192-word private code region.".to_owned());
    }
    if program.memory.len() > usize::from(MEM_PRIV_NVT_END) {
        return Err("Memory section exceeds the 256-word unbanked region.".to_owned());
    }
    for (&bank, words) in &program.banks {
        if !(MEM_BLOCK_START..MEM_BLOCK_END).contains(&usize::from(bank)) {
            return Err(format!("Invalid bank ID 0x{bank:04X}."));
        }
        if words.len() > MEM_BLOCK_WORDS {
            return Err(format!(
                "Bank 0x{bank:04X} exceeds {MEM_BLOCK_WORDS} words."
            ));
        }
    }
    Ok(())
}

fn load_program_into_user(
    vm: &mut SimulationVM,
    user_id: u64,
    program: &AssembledProgram,
) -> Result<(), String> {
    validate_program(program)?;
    vm.user_reset(user_id);
    vm.make_user(user_id).mem_blocks.clear();
    for (address, word) in program.memory.iter().copied().enumerate() {
        vm.make_user(user_id).write_priv(0, address as u16, word);
    }
    for (offset, word) in program.code.iter().copied().enumerate() {
        vm.make_user(user_id)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    for (&bank, words) in &program.banks {
        let user = vm.make_user(user_id);
        let index = usize::from(bank) - MEM_BLOCK_START;
        user.mem_blocks.resize_with(index + 1, MemoryBlock::default);
        user.proc.bank1_select = bank;
        for (offset, &word) in words.iter().enumerate() {
            user.write_priv(0, MEM_PRIV_NVT_END + offset as u16, word);
        }
    }
    vm.make_user(user_id).proc.bank1_select = 0;
    vm.user_restart(user_id);
    Ok(())
}

fn private_code_end(
    program: &AssembledProgram,
    source: &str,
    regions: &[Option<CodeRegion>],
) -> u16 {
    let has_trampoline = source_map::labelled_jumps(source, &program.source_map, regions)
        .into_iter()
        .any(|jump| jump.switches_bank);
    let generated_words = if has_trampoline { 9 } else { 0 };
    CODE_START + (program.code.len() - generated_words) as u16
}

fn line_at_offset(source: &str, offset: usize) -> usize {
    source.as_bytes()[..offset.min(source.len())]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
}

fn code_address(address: u16, bank: u16) -> CodeAddress {
    let region = if (MEM_PRIV_NVT_END..meivm2::MEM_PRIV_NV_END).contains(&address) {
        CodeRegion::Bank(bank)
    } else {
        CodeRegion::Private
    };
    CodeAddress { region, address }
}

fn current_instruction_location(vm: &SimulationVM) -> Option<CodeAddress> {
    let proc = &vm.find_user(USER_ID)?.proc;
    Some(code_address(proc.current_ins_addr, proc.current_ins_bank))
}

fn ship_states(vm: &mut SimulationVM) -> Vec<ShipState> {
    let mut user_ids = Vec::new();
    vm.users_apply(|_, user_id| user_ids.push(user_id));
    user_ids
        .into_iter()
        .filter_map(|user_id| {
            let (user, physics, _) = vm.get_user_and_ship(user_id)?;
            Some(ShipState {
                user_id,
                entity_id: user.eid,
                position: (physics.pos.x, physics.pos.y),
                velocity: (physics.vel.x, physics.vel.y),
                acceleration: (physics.accel.x, physics.accel.y),
                heading: physics.heading,
                color: user.flight.color,
                engine: user.flight.engine,
                requested_heading: user.flight.req_heading,
                radar_count: user.rad.number_scan_returns,
                radar_scans: user.rad.scans,
            })
        })
        .collect()
}

fn move_grabbed_ship(
    vm: &mut SimulationVM,
    grab: &mut ActiveOverlayGrab,
    pointer_position: (f32, f32),
) -> bool {
    if vm.get_user_and_ship(grab.user_id).is_none() {
        return false;
    }
    grab.position = (
        pointer_position.0 + grab.offset.0,
        pointer_position.1 + grab.offset.1,
    );
    true
}

fn apply_overlay_spring(vm: &mut SimulationVM, grab: &ActiveOverlayGrab) {
    let Some((_, phy, _)) = vm.get_user_and_ship_mut(grab.user_id) else {
        return;
    };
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

    let Some((_, phy, _)) = vm.get_user_and_ship_mut(grab.user_id) else {
        return;
    };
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
    if let Some((_, phy, _)) = vm.get_user_and_ship_mut(grab.user_id) {
        phy.accel.x = 0.;
        phy.accel.y = 0.;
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

fn sync_vm_banked_breakpoints(vm: &mut SimulationVM, addresses: &BTreeSet<CodeAddress>) {
    let private = addresses
        .iter()
        .filter_map(|address| (address.region == CodeRegion::Private).then_some(address.address))
        .collect();
    sync_vm_breakpoints(vm, &private);
    let banked = addresses
        .iter()
        .filter_map(|address| match address.region {
            CodeRegion::Bank(bank) => Some((bank, address.address)),
            CodeRegion::Private => None,
        })
        .collect();
    vm.make_user(USER_ID).proc.set_bank_breakpoints(banked);
}

fn vm_breakpoint_hit(vm: &mut SimulationVM) -> Option<u16> {
    vm.find_user(USER_ID)
        .and_then(|user| user.proc.breakpoint_hit())
}

fn execution_delay(vm: &mut SimulationVM) -> u32 {
    vm.find_user(USER_ID)
        .map(|user| user.proc.sleep_for)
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
