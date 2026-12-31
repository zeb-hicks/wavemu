use super::*;
use gpui_kit::base::input::{Position, RangeDecorationStyle};
use waveasm::assemble;

#[gpui_kit::test]
fn alt_view_tracks_modifiers_across_focus_changes(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::Modifiers;

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        window.activate_window();
        window.draw(cx).clear(cx);
        window.blur(cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(app.alt_view));
    cx.simulate_modifiers_change(Modifiers::alt() | Modifiers::shift());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(!app.alt_view));
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(app.alt_view));
    cx.simulate_modifiers_change(Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(!app.alt_view));

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| editor.focus(window, cx));
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_modifiers_change(Modifiers::alt());
    app.read_with(cx, |app, _| assert!(app.alt_view));
    cx.simulate_modifiers_change(Modifiers::alt() | Modifiers::control());
    app.read_with(cx, |app, _| assert!(!app.alt_view));
    cx.simulate_modifiers_change(Modifiers::alt());
    app.read_with(cx, |app, _| assert!(app.alt_view));
    cx.simulate_modifiers_change(Modifiers::none());
    app.read_with(cx, |app, _| assert!(!app.alt_view));
}

#[gpui_kit::test]
fn alt_view_clears_when_window_deactivates(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, WindowOptions, div};

    struct OtherWindow;
    impl gpui_kit::Render for OtherWindow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
            div()
        }
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        window.activate_window();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(app.alt_view));
    cx.update(|_, cx| {
        cx.open_window(WindowOptions::default(), |window, cx| {
            window.activate_window();
            cx.new(|_| OtherWindow)
        })
        .detach();
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert!(!app.alt_view);
        assert!(app.modifier_watch.is_none());
    });
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert!(!app.alt_view);
        assert!(app.modifier_watch.is_some());
    });
}

#[gpui_kit::test]
fn the_public_vm_controls_follow_the_connection(cx: &mut gpui_kit::TestAppContext) {
    use public_vm::Connection;
    use remote::{Command, Control, Event};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    cx.run_until_parked();
    let dir = std::env::temp_dir().join(format!(
        "wavemu-login-{}-{:x}",
        std::process::id(),
        rand::random::<u64>()
    ));
    let session_path = dir.join("session.json");
    session::write(&session_path, "expired-token").unwrap();
    // Stands in for the connection's thread.
    let (sender, commands) = std::sync::mpsc::channel();
    app.update(cx, |app, cx| {
        app.public_vm.session_path = Some(session_path.clone());
        app.public_vm.connection = Connection::Connecting;
        app.public_vm.commands = Some(sender.clone());
        app.handle_public_vm_event(Event::Challenge("!vm auth a b c d".to_owned()), cx);
    });
    let click = |cx: &mut gpui_kit::VisualTestContext, name: &'static str| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let position = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(position, gpui_kit::Modifiers::none());
        cx.run_until_parked();
    };

    assert_eq!(session::read(&session_path), Ok(None));
    click(cx, "copy-challenge");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).unwrap();
    assert_eq!(copied.text().as_deref(), Some("!vm auth a b c d"));
    click(cx, "upload");
    assert!(commands.try_recv().is_err(), "not logged in yet");

    app.update(cx, |app, cx| {
        let token = "secret-token".to_owned();
        app.handle_public_vm_event(Event::LoggedIn { token }, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("auth-challenge").is_none());
    assert_eq!(
        session::read(&session_path),
        Ok(Some("secret-token".to_owned()))
    );

    click(cx, "upload");
    let Ok(Command::Upload(program)) = commands.try_recv() else {
        panic!("expected an upload");
    };
    app.update(cx, |app, cx| {
        assert_eq!(Some(&*program), app.program.as_ref());
        // Neither another upload nor anything else may interfere.
        app.upload(cx);
        app.control_public_vm(Control::Run, cx);
        app.log_out(cx);
        assert!(commands.try_recv().is_err());
        assert_eq!(app.public_vm.connection, Connection::LoggedIn);
        app.handle_public_vm_event(Event::Progress(1, 2), cx);
        assert_eq!(app.public_vm.upload, Some((1, 2)));
        app.handle_public_vm_event(Event::UploadFailed("It failed.".to_owned()), cx);
        assert_eq!(app.status, "It failed.");
        app.control_public_vm(Control::Halt, cx);
        assert!(matches!(
            commands.try_recv(),
            Ok(Command::Control(Control::Halt))
        ));
    });

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_value(".code\nnop\n", window, cx);
            });
            app.upload(cx);
            assert!(commands.try_recv().is_err());
            assert_eq!(
                app.status,
                "Assemble the current source before uploading it."
            );

            app.log_out(cx);
            assert_eq!(app.public_vm.connection, Connection::Offline);
            assert!(app.public_vm.commands.is_none());
            app.public_vm.connection = Connection::Connecting;
            app.public_vm_events_ended(cx);
            assert_eq!(app.public_vm.connection, Connection::Offline);
            assert!(app.status.contains("unexpectedly"));
            assert!(
                app.status_history
                    .iter()
                    .all(|entry| !entry.message.contains("token"))
            );
        });
    });
    assert_eq!(session::read(&session_path), Ok(None));
    std::fs::remove_dir(&dir).unwrap();
}

#[gpui_kit::test]
fn background_compilation_applies_only_the_latest_source(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".code\nset r0, $1234\nhalt\n";
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_value(".code\ninvalid_instruction\n", window, cx);
            });
            app.compile_and_load(cx);
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.compile_and_load(cx);
            assert!(app.compile_in_flight);
            assert_eq!(app.queued_compile.as_ref().unwrap().source, source);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert_eq!(app.loaded_source.as_deref(), Some(source));
        assert!(app.status.starts_with("Assembled and loaded"));
        assert!(!app.compile_in_flight);
        assert!(app.queued_compile.is_none());
        assert_eq!(
            app.core
                .vm
                .find_user(USER_ID)
                .unwrap()
                .read_priv(0, CODE_START),
            assemble(source).unwrap().code[0]
        );
    });
}

#[gpui_kit::test]
fn background_auto_compile_waits_until_the_vm_halts(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.run_until_parked();
    let source = ".code\nset r0, $4321\nhalt\n";
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.core.vm.user_run(USER_ID);
            app.run_state = VmRunState::Running;
            app.compile_current_source(false, cx);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert_ne!(app.loaded_source.as_deref(), Some(source));
        assert!(app.pending_auto_program.is_some());
    });
    cx.update(|_, cx| app.update(cx, |app, cx| app.halt(cx)));
    app.read_with(cx, |app, _| {
        assert_eq!(app.loaded_source.as_deref(), Some(source));
        assert!(app.pending_auto_program.is_none());
    });
}

#[gpui_kit::test]
fn skip_delay_ticks_the_simulation_without_executing_the_next_instruction(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Modifiers, MouseButton};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".code\nset r0, $1234\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds("skip-delay").is_none());

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core.vm.make_user(USER_ID).proc.sleep_for = 3;
            app.core.vm.make_user(1).proc.sleep_for = 10;
            app.run_generation = 42;
            app.editor
                .update(cx, |editor, cx| editor.set_value("changed", window, cx));
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let skip = cx.debug_bounds("skip-delay").unwrap().center();
    cx.simulate_mouse_down(skip, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(skip, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        let local = app.core.vm.find_user(USER_ID).unwrap();
        assert_eq!(local.proc.sleep_for, 0);
        assert_eq!(local.proc.ins_ptr.x, CODE_START);
        assert_eq!(local.proc.reg[0].x, 0);
        assert!(!local.proc.is_running);
        assert_eq!(app.run_state, VmRunState::Halted);
        assert_eq!(app.run_generation, 42);
        assert_eq!(app.core.vm.find_user(1).unwrap().proc.sleep_for, 7);
    });
    assert!(cx.debug_bounds("skip-delay").is_none());
}

#[gpui_kit::test]
fn skip_delay_preserves_running_state_and_alt_click_only_clears_local_delay(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Modifiers, MouseButton};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core.vm.user_run(USER_ID);
            app.run_state = VmRunState::Running;
            app.core.vm.make_user(USER_ID).proc.sleep_for = 2;
            app.core.vm.make_user(1).proc.sleep_for = 10;
            app.run_generation = 42;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let skip = cx.debug_bounds("skip-delay").unwrap().center();
    cx.simulate_mouse_down(skip, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(skip, MouseButton::Left, Modifiers::none());
    app.read_with(cx, |app, _| {
        assert_eq!(app.run_state, VmRunState::Running);
        assert_eq!(app.run_generation, 42);
        assert!(app.core.vm.find_user(USER_ID).unwrap().proc.is_running);
        assert_eq!(app.core.vm.find_user(USER_ID).unwrap().proc.sleep_for, 0);
        assert_eq!(app.core.vm.find_user(1).unwrap().proc.sleep_for, 8);
    });

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core.vm.make_user(USER_ID).proc.sleep_for = 4;
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let skip = cx.debug_bounds("skip-delay").unwrap().center();
    let alt = Modifiers {
        alt: true,
        ..Modifiers::none()
    };
    cx.simulate_mouse_down(skip, MouseButton::Left, alt);
    cx.simulate_mouse_up(skip, MouseButton::Left, alt);
    app.read_with(cx, |app, _| {
        assert_eq!(app.run_state, VmRunState::Running);
        assert_eq!(app.run_generation, 42);
        assert!(app.core.vm.find_user(USER_ID).unwrap().proc.is_running);
        assert_eq!(app.core.vm.find_user(USER_ID).unwrap().proc.sleep_for, 0);
        assert_eq!(app.core.vm.find_user(1).unwrap().proc.sleep_for, 8);
    });
}

#[gpui_kit::test]
fn skip_delay_preserves_a_stopped_breakpoint_state(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.core.vm.make_user(USER_ID).proc.sleep_for = 2;
            app.run_state = VmRunState::Breakpoint(CODE_START);
            app.skip_execution_delay(false, cx);
            assert_eq!(app.run_state, VmRunState::Breakpoint(CODE_START));
            let local = app.core.vm.find_user(USER_ID).unwrap();
            assert_eq!(local.proc.sleep_for, 0);
            assert!(!local.proc.is_running);

            let status = app.status.clone();
            app.skip_execution_delay(false, cx);
            assert_eq!(app.status, status);
        });
    });
}

#[gpui_kit::test]
fn skip_delay_handles_a_maximum_sleep_instruction_delay(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let local = app.core.vm.make_user(USER_ID);
            local.proc.ins_ptr.x = CODE_START;
            local.proc.sleep_for = u16::MAX.into();
            app.skip_execution_delay(false, cx);
            let local = app.core.vm.find_user(USER_ID).unwrap();
            assert_eq!(local.proc.sleep_for, 0);
            assert_eq!(local.proc.ins_ptr.x, CODE_START);
            assert!(!local.proc.is_running);
        });
    });
}

#[test]
fn preview_users_load_and_run_the_boid_program() {
    let mut vm = SimulationVM::new();
    populate_preview_users(&mut vm);
    let program = assemble(BOIDS_SAMPLE).unwrap();

    for user_id in 1..=RANDOM_USER_COUNT {
        let user = vm
            .find_user(user_id)
            .expect("every preview user should be initialized");
        assert!(user.proc.is_running);
        assert_eq!(user.proc.ins_ptr.x, CODE_START);
        assert!(user.user_color <= 0x00ff_ffff);
        assert!(user.user_color_loaded);
        for (offset, word) in program.code.iter().copied().enumerate() {
            assert_eq!(
                user.read_priv(0, CODE_START + offset as u16),
                word,
                "preview user {user_id} has different code at offset {offset}"
            );
        }
    }
    assert!(vm.find_user(USER_ID).is_none());
}

#[test]
fn overlay_grab_requires_a_spawned_ship() {
    let mut vm = SimulationVM::new();
    vm.make_user(7);
    let mut grab = ActiveOverlayGrab::new(7, (0., 0.), (0., 0.));
    assert!(!move_grabbed_ship(&mut vm, &mut grab, (10., 20.)));
    apply_overlay_spring(&mut vm, &grab);
    step_overlay_spring(&mut vm, &grab, 0.01);
    release_grabbed_ship(&mut vm, &grab);
    assert!(vm.get_user_and_ship(7).is_none());

    vm.tick(0);
    let (_, phy, _) = vm.get_user_and_ship_mut(7).unwrap();
    phy.pos.x = 0.;
    phy.pos.y = 0.;
    assert!(move_grabbed_ship(&mut vm, &mut grab, (10., 20.)));
    apply_overlay_spring(&mut vm, &grab);
    let (_, phy, _) = vm.get_user_and_ship(7).unwrap();
    assert!(phy.accel.x > 0. && phy.accel.y > 0.);
    release_grabbed_ship(&mut vm, &grab);
    let (_, phy, _) = vm.get_user_and_ship(7).unwrap();
    assert_eq!((phy.accel.x, phy.accel.y), (0., 0.));
}

#[test]
fn running_vm_spring_stays_bounded_at_long_extension() {
    let mut vm = SimulationVM::new();
    vm.make_user(7);
    vm.tick(0);
    let (_, phy, _) = vm.get_user_and_ship_mut(7).unwrap();
    phy.pos.x = 0.;
    phy.pos.y = 0.;
    phy.vel.x = 0.;
    phy.vel.y = 0.;
    let mut grab = ActiveOverlayGrab::new(7, (0., 0.), (0., 0.));
    grab.position = (5000., 0.);

    for _ in 0..60 {
        vm.tick(256);
        apply_overlay_spring(&mut vm, &grab);

        let (_, phy, _) = vm.get_user_and_ship(7).unwrap();
        assert!(phy.pos.x.is_finite() && phy.pos.y.is_finite());
        assert!(phy.vel.length() <= MAX_GRAB_SPEED);
    }
}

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

    let source = "mov r0, unknown";
    let diagnostics = assemble_with_diagnostics(source).unwrap_err();
    assert_eq!(&source[diagnostics[0].span.clone()], "unknown");
    assert!(!diagnostics[0].message.contains("program.w2s"));
    assert!(!diagnostics[0].message.contains('\n'));
    assert!(diagnostics[0].formatted_message.contains("program.w2s:1:"));
}

#[test]
fn compiler_error_spans_map_to_utf16_editor_positions() {
    let source = "😀 bad\nnext";
    let error = SourceError {
        message: "invalid token".to_owned(),
        span: 5..8,
    };
    let diagnostics = compiler_diagnostics(source, std::slice::from_ref(&error), "test");

    assert_eq!(
        diagnostics[0].range,
        Position {
            line: 0,
            character: 3
        }..Position {
            line: 0,
            character: 6
        }
    );

    let red = gpui_kit::Hsla::from(gpui_kit::rgb(0xef4444));
    let highlights =
        compiler_range_highlights(source, std::slice::from_ref(&error), red.alpha(0.18));
    assert_eq!(highlights[0].range(), &(5..8));
    assert_eq!(highlights[0].style(), RangeDecorationStyle::Fill);
    assert_eq!(highlights[0].color(), Some(red.alpha(0.18)));
}

#[test]
fn boid_example_assembles_within_code_region() {
    let program = assemble(include_str!("../../examples/boids.w2s")).unwrap();
    assert!(!program.code.is_empty());
    assert!(program.code.len() <= (0x0100 - CODE_START) as usize);
}

#[test]
fn boid_example_queries_signatures_and_uses_forward_engine_only() {
    let program = assemble(include_str!("../../examples/boids.w2s")).unwrap();
    let mut vm = SimulationVM::new();
    vm.user_reset(USER_ID);
    for (offset, word) in program.code.into_iter().enumerate() {
        vm.make_user(USER_ID)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    vm.user_restart(USER_ID);

    vm.make_user(1);
    vm.tick(0);
    {
        let (_, phy, _) = vm.get_user_and_ship_mut(USER_ID).unwrap();
        phy.pos = crate::meivm2::vectormath::Point2::new(100.0, 100.0);
        phy.vel = crate::meivm2::vectormath::Point2::default();
        phy.heading = 0.0;
        phy.spin = 0.0;
    }
    {
        let (_, phy, _) = vm.get_user_and_ship_mut(1).unwrap();
        phy.pos = crate::meivm2::vectormath::Point2::new(200.0, 100.0);
        phy.vel = crate::meivm2::vectormath::Point2::default();
        phy.heading = 0.0;
        phy.spin = 0.0;
    }
    let contact_eid = vm.find_user(1).unwrap().eid;

    vm.user_run(USER_ID);
    for _ in 0..2000 {
        vm.tick(1);
        if vm.find_user(USER_ID).unwrap().flight.req_heading != 0 {
            break;
        }
    }

    let own = vm.find_user(USER_ID).unwrap();
    assert_ne!(own.flight.req_heading, 0);
    let turn_delta = own
        .flight
        .req_heading
        .wrapping_sub(own.flight.current_compass)
        & 0x7fff;
    assert!(turn_delta > 0 && turn_delta <= 0x0100);

    let mut saw_signature_target = false;
    for _ in 0..2000 {
        vm.tick(1);
        let own = vm.find_user(USER_ID).unwrap();
        saw_signature_target |= own.nav.target_select == 3
            && own.nav.target_id_1 == 1
            && own.nav.target_id_2 == contact_eid as u16
            && own.nav.target_id_3 == (contact_eid >> 16) as u16;
    }

    let own = vm.find_user(USER_ID).unwrap();
    assert_eq!(own.flight.engine, 0x0032);
    assert_eq!(own.flight.req_vel_x, 0);
    assert!(own.flight.req_vel_y >= 0x0300);
    assert!(vm.get_user_and_ship(USER_ID).unwrap().1.vel.length() > 0.);
    assert!(saw_signature_target);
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
fn volatile_memory_executes_and_survives_program_reload() {
    let program = assemble(".code\nhalt\n").unwrap();
    let mut vm = SimulationVM::new();
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    let user = vm.find_user_mut(USER_ID).unwrap();
    for (offset, word) in [0x0107, 0x8106, 0x0000].into_iter().enumerate() {
        user.write_priv(0, 0x900 + offset as u16, word);
    }
    user.proc.cval[0].x = 0x1234;
    user.proc.cval[0].y = 0x2345;
    user.proc.cval[1].x = crate::meivm2::MEM_PRIV_V_END - 1;
    user.proc.ins_ptr.x = 0x900;
    vm.user_run(USER_ID);
    vm.tick(40);

    assert!(!vm.find_user(USER_ID).unwrap().proc.is_running);
    assert_eq!(memory::value(&vm, 0x0fff, 0), Some(0x1234));
    assert_eq!(memory::value(&vm, 0x0800, 0), Some(0x2345));
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    assert_eq!(memory::value(&vm, 0x0fff, 0), Some(0x1234));
    assert_eq!(memory::value(&vm, 0x0800, 0), Some(0x2345));
}

#[test]
fn banked_program_loads_executes_and_reloads_cleanly() {
    let source = ".memory\n1234\n.code\njmp :first\n:done\nhalt\n.bank 1\n:first\nset r0, $4321\njmp :second\n.bank 255\n:second\nset r1, $5678\njmp :done\n";
    let program = assemble(source).unwrap();
    let mut vm = SimulationVM::new();
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    let user = vm.find_user_mut(USER_ID).unwrap();
    assert_eq!(user.proc.bank1_select, 0);
    assert_eq!(user.read_priv(0, 0), 0x1234);
    for (&bank, words) in &program.banks {
        user.proc.bank1_select = bank;
        assert_eq!(user.read_priv(0, MEM_PRIV_NVT_END), words[0]);
    }
    user.proc.bank1_select = 0;
    vm.user_run(USER_ID);
    vm.tick(2000);
    let user = vm.find_user_mut(USER_ID).unwrap();
    assert!(!user.proc.is_running);
    assert_eq!(user.proc.reg[0].x, 0x4321);
    assert_eq!(user.proc.reg[1].x, 0x5678);
    user.proc.bank1_select = 0x11;
    user.write_priv(0, MEM_PRIV_NVT_END, 0xffff);
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    let user = vm.find_user_mut(USER_ID).unwrap();
    assert_eq!(user.proc.bank1_select, 0);
    user.proc.bank1_select = 0x11;
    assert_eq!(user.read_priv(0, MEM_PRIV_NVT_END), program.banks[&0x11][0]);

    let replacement = assemble(".code\nhalt\n").unwrap();
    load_program_into_user(&mut vm, USER_ID, &replacement).unwrap();
    let user = vm.find_user_mut(USER_ID).unwrap();
    user.proc.bank1_select = 0x11;
    assert_eq!(user.read_priv(0, MEM_PRIV_NVT_END), 0);
}

#[test]
fn invalid_banked_program_is_rejected_before_reset() {
    let mut program = assemble(".code\nhalt\n").unwrap();
    let mut vm = SimulationVM::new();
    vm.make_user(USER_ID).proc.reg[0].x = 0x1234;
    program.banks.insert(0x10, vec![0; MEM_BLOCK_WORDS + 1]);
    assert!(load_program_into_user(&mut vm, USER_ID, &program).is_err());
    assert_eq!(vm.find_user(USER_ID).unwrap().proc.reg[0].x, 0x1234);
    program.banks.clear();
    program.banks.insert(MEM_BLOCK_END as u16, vec![0]);
    assert!(validate_program(&program).is_err());
    program.banks.clear();
    program.memory = vec![0; usize::from(MEM_PRIV_NVT_END) + 1];
    assert!(validate_program(&program).is_err());
    program.memory.truncate(usize::from(MEM_PRIV_NVT_END));
    program.code = vec![0; usize::from(MEM_PRIV_NVT_END - CODE_START)];
    program.banks.insert(0x10, vec![0; MEM_BLOCK_WORDS]);
    assert!(validate_program(&program).is_ok());
}

#[test]
fn banked_breakpoints_only_stop_in_the_selected_bank_and_resume() {
    let source =
        ".code\njmp :first\n.bank 1\n:first\nnop\njmp :second\n.bank 2\n:second\nnop\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let line = source.lines().position(|line| line == ":second").unwrap() + 1;
    let range = source_line_range(source, line).unwrap();
    let addresses = source_map::banked_breakpoint_addresses_for_ranges(
        source,
        &[range],
        &program.source_map,
        &regions,
    );
    assert_eq!(
        addresses,
        BTreeSet::from([CodeAddress {
            region: CodeRegion::Bank(0x12),
            address: 0x100
        }])
    );
    let mut vm = SimulationVM::new();
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    sync_vm_banked_breakpoints(&mut vm, &addresses);
    vm.user_run(USER_ID);
    vm.tick(2000);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.bank1_select, 0x12);
    assert_eq!(user.proc.breakpoint_hit(), Some(0x100));
    assert_eq!(user.proc.ins_ptr.x, 0x100);
    vm.user_run(USER_ID);
    vm.tick(2000);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.breakpoint_hit(), None);
    assert!(!user.proc.is_running);
    assert!(user.proc.ins_ptr.x > 0x100);
}

#[test]
fn bank_section_tints_follow_regions_and_selected_bank() {
    let source =
        ".memory\n0000\n.code\nnop\n.bank 1\n:é\n\nnop\n.bank 2\nnop\n.bank $1\nhalt\n.code\nnop\n";
    let regions = source_map::source_regions(source).unwrap();
    let background = gpui_kit::Hsla::from(gpui_kit::rgb(0x123456));
    let sections = bank_section_tints(source, &regions, Some(0x11), background);
    let tint = background.alpha(0.2);
    assert_eq!(sections, ui::RowTints(vec![(8..10, tint)]));

    let switched = bank_section_tints(source, &regions, Some(0x12), background);
    assert_eq!(switched, ui::RowTints(vec![(4..8, tint), (10..12, tint)]));
    let unselected = bank_section_tints(source, &regions, None, background);
    assert_eq!(
        unselected,
        ui::RowTints(vec![(4..8, tint), (8..10, tint), (10..12, tint)])
    );
}

#[test]
fn bank_section_tints_cover_the_empty_row_after_a_final_newline() {
    let source = ".code\nnop\n.bank 0\nnop\n";
    let regions = source_map::source_regions(source).unwrap();
    let color = gpui_kit::Hsla::from(gpui_kit::rgb(0x123456));
    assert_eq!(
        bank_section_tints(source, &regions, None, color),
        ui::RowTints(vec![(2..5, color.alpha(0.2))])
    );
}

#[test]
fn bank_section_tints_cover_final_section_without_a_newline() {
    let source = ".bank 0\nnop";
    let regions = source_map::source_regions(source).unwrap();
    let color = gpui_kit::Hsla::from(gpui_kit::rgb(0x123456));
    assert_eq!(
        bank_section_tints(source, &regions, None, color),
        ui::RowTints(vec![(0..2, color.alpha(0.2))])
    );
    assert_eq!(
        bank_section_tints(source, &regions, Some(0x10), color),
        ui::RowTints::default()
    );
}

#[test]
fn banked_source_mapping_and_jump_classification_use_regions() {
    let source = ".code\njmp :first\n:done\nhalt\n.bank 1\n:first\nje r0, :second\njmp :done\n.bank 2\n:second\njmp :second\n.bank 1\njmp :first\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let jumps = source_map::labelled_jumps(source, &program.source_map, &regions);
    assert_eq!(
        jumps
            .iter()
            .map(|jump| jump.switches_bank)
            .collect::<Vec<_>>(),
        [true, true, false, false, false]
    );
    for (bank, expected_line) in [(0x11, 6), (0x12, 10)] {
        let line = source_map::banked_source_line_for_address(
            &program.source_map,
            &regions,
            CodeAddress {
                region: CodeRegion::Bank(bank),
                address: 0x100,
            },
            MEM_PRIV_NVT_END + program.banks[&bank].len() as u16,
        )
        .unwrap();
        assert_eq!(line, expected_line);
    }
    let end = private_code_end(&program, source, &regions);
    assert!(end < CODE_START + program.code.len() as u16);
    assert_eq!(
        source_map::banked_source_line_for_address(
            &program.source_map,
            &regions,
            CodeAddress {
                region: CodeRegion::Private,
                address: end
            },
            end,
        ),
        None
    );
    assert!(source_map::source_regions(".code nop .bank 2\nhalt\n").is_err());
}

#[test]
fn multiple_bank_jumps_on_one_line_and_unicode_labels_are_mapped() {
    let source =
        ".code\njmp :éclair jmp :other\nhalt\n.bank 1\n:éclair\nhalt\n.bank 2\n:other\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let jumps = source_map::labelled_jumps(source, &program.source_map, &regions);
    assert_eq!(jumps.len(), 2);
    assert!(jumps.iter().all(|jump| jump.switches_bank));
    assert_eq!(
        private_code_end(&program, source, &regions),
        CODE_START + 11
    );
    let mapping = source_map::loaded_word_map(
        source,
        &program,
        &regions,
        private_code_end(&program, source, &regions),
    )
    .unwrap();
    assert_eq!(mapping.iter().filter(|word| word.generated).count(), 19);
    for word in &mapping {
        if word.location.region == CodeRegion::Private
            && (CODE_START..CODE_START + 10).contains(&word.location.address)
        {
            assert!(word.generated);
            assert_eq!(
                word.source_parts,
                vec![source_line_range(source, 1).unwrap()]
            );
        }
    }
}

#[test]
fn generated_mapping_distinguishes_mixed_instructions_and_banks() {
    let source = ".code\nnop jmp :far nop je r0, :far halt\n.bank 1\n:far\nnop\njmp :other\n.bank 2\n:other\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    assert_eq!(end, CODE_START + 20);
    let mapping = source_map::loaded_word_map(source, &program, &regions, end).unwrap();
    let generated = |region, address| {
        mapping
            .iter()
            .find(|word| word.location == CodeAddress { region, address })
            .unwrap()
            .generated
    };
    for offset in 0..20 {
        assert_eq!(
            generated(CodeRegion::Private, CODE_START + offset),
            (1..6).contains(&offset) || (7..19).contains(&offset)
        );
    }
    assert!(!generated(CodeRegion::Bank(0x11), 0x100));
    for address in 0x101..0x106 {
        assert!(generated(CodeRegion::Bank(0x11), address));
    }
    for address in end..end + 9 {
        let word = mapping
            .iter()
            .find(|word| word.location == code_address(address, 0))
            .unwrap();
        assert!(word.generated);
        assert_eq!(
            word.source_parts,
            vec![
                source_line_range(source, 1).unwrap(),
                source_line_range(source, 5).unwrap()
            ]
        );
    }
}

#[test]
fn bank_jump_without_space_before_label_is_mapped() {
    let source = ".code\njmp:target\n.bank 1\n:target\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    assert_eq!(end, CODE_START + 5);
    let mapping = source_map::loaded_word_map(source, &program, &regions, end).unwrap();
    assert_eq!(mapping.iter().filter(|word| word.generated).count(), 14);
}

#[test]
fn generated_mapping_rejects_mismatched_program() {
    let source = ".code\njmp :target\n.bank 1\n:target\nhalt\n";
    let mut program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    program.code[0] = 0;
    let error = source_map::loaded_word_map(source, &program, &regions, end).unwrap_err();
    assert!(error.contains("normalized assembly changed the program"));
}

#[test]
fn shared_trampoline_entries_preserve_private_source_mapping() {
    let source = ".code\njmp :first\nje r0, :alias\njmp :first\nhalt\n.bank 1\n:first\n:alias\nnop\njmp :other\n.bank 2\n:other\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    assert_eq!(end, CODE_START + 23);
    assert_eq!(program.code.len(), 23 + 9);

    let mapping = source_map::loaded_word_map(source, &program, &regions, end).unwrap();
    for (offset, line) in [(0, 1), (5, 2), (17, 3), (22, 4)] {
        let location = code_address(CODE_START + offset, 0);
        assert_eq!(
            source_map::banked_source_line_for_address(
                &program.source_map,
                &regions,
                location,
                end
            ),
            Some(line)
        );
        assert!(mapping.iter().any(|word| {
            word.location == location && word.source == source_line_range(source, line).unwrap()
        }));
    }
    for address in end..CODE_START + program.code.len() as u16 {
        let location = code_address(address, 0);
        assert_eq!(
            source_map::banked_source_line_for_address(
                &program.source_map,
                &regions,
                location,
                end
            ),
            None
        );
        assert!(mapping.iter().any(|word| word.location == location
            && word.generated
            && word.source_parts.len() == 4));
    }
}

#[test]
fn trampoline_boundary_handles_direct_jumps_and_banked_only_sources() {
    for (source, expected_end, generated_words) in [
        (".code\n:local\njmp :local\nhalt\n", CODE_START + 3, 0),
        (
            ".bank 1\njmp :target\n.bank 2\n:target\nhalt\n",
            CODE_START,
            9,
        ),
    ] {
        let program = assemble(source).unwrap();
        let regions = source_map::source_regions(source).unwrap();
        let end = private_code_end(&program, source, &regions);
        assert_eq!(end, expected_end);
        assert_eq!(
            program.code.len(),
            usize::from(end - CODE_START) + generated_words
        );
        assert!(
            !source_map::loaded_word_map(source, &program, &regions, end)
                .unwrap()
                .iter()
                .any(|word| word.location.region == CodeRegion::Private
                    && word.location.address >= end
                    && !word.generated)
        );
    }
}

#[test]
fn banked_instruction_tracking_retains_the_original_bank() {
    let source = ".code\njmp :work\n.bank 1\n:work\nset r0, $0311\nset r1, $0012\nmov [r0.x], r1.x\nhalt\n.bank 2\nnop\nnop\nnop\nnop\nnop\nnop\nhalt\n";
    let program = assemble(source).unwrap();
    let mut vm = SimulationVM::new();
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    vm.user_run(USER_ID);
    for _ in 0..500 {
        vm.tick(1);
        let user = vm.find_user(USER_ID).unwrap();
        if user.proc.bank1_select == 0x12 {
            let location = current_instruction_location(&vm).unwrap();
            assert_eq!(location.region, CodeRegion::Bank(0x11));
            let regions = source_map::source_regions(source).unwrap();
            let line = source_map::banked_source_line_for_address(
                &program.source_map,
                &regions,
                location,
                MEM_PRIV_NVT_END + program.banks[&0x11].len() as u16,
            )
            .unwrap();
            assert!(source.lines().nth(line).unwrap().starts_with("mov [r0.x]"));
            return;
        }
    }
    panic!("program did not change banks");
}

#[test]
fn banked_breakpoint_resume_does_not_skip_a_different_bank() {
    let program = assemble(".code\nhalt\n.bank 1\nnop\n.bank 2\nhalt\n").unwrap();
    let mut vm = SimulationVM::new();
    load_program_into_user(&mut vm, USER_ID, &program).unwrap();
    let user = vm.find_user_mut(USER_ID).unwrap();
    user.proc.bank1_select = 0x11;
    user.proc.ins_ptr.x = MEM_PRIV_NVT_END;
    user.proc
        .set_bank_breakpoints(vec![(0x11, 0x100), (0x12, 0x100)]);
    vm.user_run(USER_ID);
    vm.tick(1);
    assert_eq!(
        vm.find_user(USER_ID).unwrap().proc.breakpoint_hit(),
        Some(0x100)
    );
    vm.find_user_mut(USER_ID).unwrap().proc.bank1_select = 0x12;
    vm.user_run(USER_ID);
    vm.tick(1);
    assert_eq!(
        vm.find_user(USER_ID).unwrap().proc.breakpoint_hit(),
        Some(0x100)
    );
    assert!(!vm.find_user(USER_ID).unwrap().proc.is_running);
}

#[test]
fn tick_rate_must_be_within_supported_bounds() {
    assert_eq!(parse_tick_rate("0"), None);
    assert_eq!(
        parse_tick_rate(&MIN_TICK_RATE.to_string()),
        Some(MIN_TICK_RATE)
    );
    assert_eq!(
        parse_tick_rate(&MAX_TICK_RATE.to_string()),
        Some(MAX_TICK_RATE)
    );
    assert_eq!(parse_tick_rate(&(MIN_TICK_RATE - 1).to_string()), None);
    assert_eq!(parse_tick_rate(&(MAX_TICK_RATE + 1).to_string()), None);
    assert_eq!(parse_tick_rate("60.5"), None);
}

#[test]
fn tick_rate_step_uses_the_most_significant_digit() {
    assert_eq!(tick_rate_step(1000., StepAction::Increment), 1000.);
    assert_eq!(tick_rate_step(1000., StepAction::Decrement), 100.);
    assert_eq!(tick_rate_step(3000., StepAction::Increment), 1000.);
    assert_eq!(tick_rate_step(3000., StepAction::Decrement), 1000.);
    assert_eq!(tick_rate_step(100., StepAction::Decrement), 10.);
    assert_eq!(tick_rate_step(9., StepAction::Increment), 1.);
}

#[test]
fn jump_gutter_reserves_four_lanes_before_expanding() {
    let minimum_width = f32::from(jump_gutter_width(0));

    assert_eq!(f32::from(jump_gutter_width(4)), minimum_width);
    assert!(f32::from(jump_gutter_width(5)) > minimum_width);
}

#[test]
fn breakpoint_ranges_map_to_instruction_addresses() {
    let source = ".code\nnop\n; no instruction\nhalt\n";
    let program = assemble(source).unwrap();
    let halt_offset = source.find("halt").unwrap();
    let comment_offset = source.find("; no instruction").unwrap();
    let regions = source_map::source_regions(source).unwrap();

    assert_eq!(
        source_map::banked_breakpoint_addresses_for_ranges(
            source,
            &[halt_offset..halt_offset + "halt".len()],
            &program.source_map,
            &regions,
        ),
        BTreeSet::from([code_address(0x0041, 0)])
    );
    assert!(
        source_map::banked_breakpoint_addresses_for_ranges(
            source,
            &[comment_offset..comment_offset + "; no instruction".len()],
            &program.source_map,
            &regions,
        )
        .is_empty()
    );
}

#[test]
fn vm_breakpoints_stop_before_an_instruction_and_resume_once() {
    let source = ".code\nnop\nhalt\n";
    let program = assemble(source).unwrap();
    let breakpoint_offset = source.find("nop").unwrap();
    let addresses = source_map::banked_breakpoint_addresses_for_ranges(
        source,
        &[breakpoint_offset..breakpoint_offset + "nop".len()],
        &program.source_map,
        &source_map::source_regions(source).unwrap(),
    );
    let mut vm = SimulationVM::new();
    vm.user_reset(USER_ID);
    for (offset, word) in program.code.into_iter().enumerate() {
        vm.make_user(USER_ID)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    vm.user_restart(USER_ID);
    sync_vm_banked_breakpoints(&mut vm, &addresses);

    vm.user_run(USER_ID);
    vm.tick(8);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.breakpoint_hit(), Some(CODE_START));
    assert_eq!(user.proc.ins_ptr.x, CODE_START);
    assert!(!user.proc.is_running);

    vm.user_run(USER_ID);
    vm.tick(1);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.breakpoint_hit(), None);
    assert_eq!(user.proc.ins_ptr.x, CODE_START + 1);
}

#[test]
fn execution_address_resolves_to_the_instruction_source_line() {
    let source = ".code\n:start\nnop\njmp :start\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = CODE_START + program.code.len() as u16;

    assert_eq!(
        source_map::banked_source_line_for_address(
            &program.source_map,
            &regions,
            code_address(0x0040, 0),
            end
        ),
        Some(2)
    );
    assert_eq!(
        source_map::banked_source_line_for_address(
            &program.source_map,
            &regions,
            code_address(0x0041, 0),
            end
        ),
        Some(3)
    );
    assert_eq!(source_line_range(source, 2), Some(13..17));
}

#[test]
fn labelled_jumps_resolve_conditional_and_unconditional_endpoints() {
    let source = ".memory\n0001\n.code\n:start\nnop\nje r0, :done\njump :done\njne r1, :start\n:done\nhalt\n:later\nnop\njmp :finish\n:finish\nhalt\n";
    let program = assemble(source).unwrap();

    assert_eq!(
        source_map::labelled_jumps(
            source,
            &program.source_map,
            &source_map::source_regions(source).unwrap()
        ),
        [
            source_map::LabelledJump {
                source_line: 5,
                source_offset: source.find("je r0").unwrap(),
                target_line: 8,
                conditional: true,
                switches_bank: false,
                lane: 1,
            },
            source_map::LabelledJump {
                source_line: 6,
                source_offset: source.find("jump :done").unwrap(),
                target_line: 8,
                conditional: false,
                switches_bank: false,
                lane: 2,
            },
            source_map::LabelledJump {
                source_line: 7,
                source_offset: source.find("jne r1").unwrap(),
                target_line: 3,
                conditional: true,
                switches_bank: false,
                lane: 0,
            },
            source_map::LabelledJump {
                source_line: 12,
                source_offset: source.find("jmp :finish").unwrap(),
                target_line: 13,
                conditional: false,
                switches_bank: false,
                lane: 0,
            },
        ]
    );
}

#[test]
fn memory_inspection_is_read_only_and_respects_banks_and_module_mapping() {
    let mut vm = SimulationVM::new();
    let user = vm.make_user(USER_ID);
    user.proc.bank1_select = 0x10;
    user.proc.mod_selects[0] = 0x4000;
    user.flight.req_vel_x = 0x1234;
    user.write_priv(0, 0x100, 0xabcd);
    user.write_priv(0, 0x800, 0x1234);
    user.write_priv(0, 0xfff, 0x5678);
    user.write_priv(1, 0x800, 0xffff);
    let block_count = user.mem_blocks.len();

    assert_eq!(memory::value(&vm, 0x100, 0x10), Some(0xabcd));
    assert_eq!(memory::value(&vm, 0x100, 0x11), Some(0));
    assert_eq!(memory::value(&vm, 0x100, 0), None);
    assert_eq!(memory::value(&vm, 0x324, 0), Some(0x1234));
    assert_eq!(memory::value(&vm, 0x400, 0), None);
    assert_eq!(memory::value(&vm, 0x7ff, 0), None);
    assert_eq!(memory::value(&vm, 0x800, 0), Some(0x1234));
    assert_eq!(memory::value(&vm, 0xfff, 0), Some(0x5678));
    assert_eq!(memory::value(&vm, 0x1000, 0), Some(0));
    assert_eq!(memory::value(&vm, 0x3000, 0), None);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.bank1_select, 0x10);
    assert_eq!(user.mem_blocks.len(), block_count);
    assert_eq!(user.flight.req_vel_x, 0x1234);

    vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
    assert_eq!(memory::value(&vm, 0x324, 0), Some(0));
}

#[gpui_kit::test]
fn volatile_memory_is_painted_and_updates(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded = [false, false, false, false, false, true, false];
            app.core.vm.make_user(USER_ID).write_priv(0, 0x800, 0x1234);
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert!(
            app.memory_view
                .painted_words
                .borrow()
                .contains(&(0x800, Some(0x1234)))
        );
    });
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core.vm.make_user(USER_ID).write_priv(0, 0x800, 0x5678);
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert!(
            app.memory_view
                .painted_words
                .borrow()
                .contains(&(0x800, Some(0x5678)))
        );
    });
}

#[test]
fn memory_reveal_expands_sections_and_selects_the_correct_bank() {
    let mut view = memory::MemoryView::default();
    let target = CodeAddress {
        region: CodeRegion::Bank(0x11),
        address: 0x102,
    };
    view.expanded[2] = false;
    view.reveal(vec![target], 0x10);
    assert!(view.expanded[2]);
    assert_eq!(view.bank(0x10), 0x11);
    assert_eq!(view.pending_reveal, Some(0x100));
    assert_eq!(view.selected, vec![target]);
    let mut vm = SimulationVM::new();
    vm.make_user(USER_ID);
    view.update_rows(&vm, &[]);
    assert!(view.rows().contains(&memory::Row::Words(0x100)));
}

#[gpui_kit::test]
fn running_memory_rows_reject_old_bank_jobs_and_halt_exactly(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.run_until_parked();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            let user = app.core.vm.make_user(USER_ID);
            user.proc.bank1_select = 0x10;
            user.write_priv(0, 0x180, 1);
            user.proc.bank1_select = 0x11;
            user.write_priv(0, 0x1a0, 2);
            user.proc.bank1_select = 0x10;
            app.memory_view.expanded = [false, false, true, false, false, false, false];
            app.run_state = VmRunState::Running;
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
        window.draw(cx).clear(cx);
        app.update(cx, |app, cx| {
            app.memory_view.bank_override = Some(0x11);
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        assert!(app.memory_view.rows().contains(&memory::Row::Words(0x1a0)));
        assert!(!app.memory_view.rows().contains(&memory::Row::Words(0x180)));
    });

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.bank_override = Some(0x10);
            cx.notify();
        });
        window.draw(cx).clear(cx);
        app.update(cx, |app, cx| app.halt(cx));
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        assert!(app.memory_view.rows().contains(&memory::Row::Words(0x180)));
        assert!(!app.memory_view.rows().contains(&memory::Row::Words(0x1a0)));
    });
}

#[gpui_kit::test]
fn memory_scrollbar_stays_interactive_when_idle(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::Theme;
    use gpui_kit::component::scroll::ScrollbarMode;
    use gpui_kit::{Modifiers, MouseButton};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
        Theme::set_scrollbar_mode(ScrollbarMode::Scrolling, cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded.fill(true);
            let user = app.core.vm.find_user_mut(USER_ID).unwrap();
            user.proc.bank1_select = MEM_BLOCK_START as u16;
            for address in (0x100..0x300).step_by(4) {
                user.write_priv(0, address, 1);
            }
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    let scroll = app.read_with(cx, |app, _| app.memory_view.scroll.clone());
    assert!(scroll.max_offset().y > px(0.));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let viewport = scroll.bounds();
    let track = cx.debug_bounds("memory-scrollbar-track").unwrap();
    assert!(viewport.right() <= track.left());
    let position = gpui_kit::point(track.center().x, track.bottom() - px(10.));
    cx.simulate_event(gpui_kit::MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers: Modifiers::none(),
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    assert!(scroll.offset().y < px(0.));
}

#[gpui_kit::test]
fn memory_table_virtualizes_and_scrolls_to_the_last_row(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded.fill(true);
            let user = app.core.vm.find_user_mut(USER_ID).unwrap();
            user.proc.bank1_select = MEM_BLOCK_START as u16;
            for address in (0x100..0x300).step_by(4) {
                user.write_priv(0, address, 1);
            }
            app.workspace.show(ui::DockView::Memory, window, cx)
        });
        window.draw(cx).clear(cx);
    });
    let scroll = app.read_with(cx, |app, _| app.memory_view.scroll.clone());
    assert!(cx.debug_bounds("memory-scroll-viewport").is_some());
    assert_eq!(scroll.offset().y, px(0.));
    app.read_with(cx, |app, _| {
        let painted = app.memory_view.painted_words.borrow();
        assert!(painted.iter().any(|(address, _)| *address == 0));
        assert!(!painted.iter().any(|(address, _)| *address == 0x2fff));
        assert!(
            painted.len() < 4 * (scroll.bounds().size.height / px(memory::ROW_HEIGHT)) as usize + 8
        );
    });
    assert!(scroll.max_offset().y > px(1_000.));
    scroll.set_offset(gpui_kit::point(px(0.), -scroll.max_offset().y));
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
    app.read_with(cx, |app, _| {
        let painted = app.memory_view.painted_words.borrow();
        assert!(painted.iter().any(|(address, _)| *address == 0x2fff));
        assert!(!painted.iter().any(|(address, _)| *address == 0));
    });
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: scroll.bounds().center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(60.))),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(scroll.offset().y > -scroll.max_offset().y);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded[6] = false;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(scroll.offset().y >= -scroll.max_offset().y);
}

#[gpui_kit::test]
fn memory_view_elides_unavailable_sections(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded = [false, false, false, false, true, true, false];
            app.workspace.show(ui::DockView::Memory, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Header(4))
            .unwrap();
        assert_eq!(
            &rows[index..index + 8],
            &[
                memory::Row::Header(4),
                memory::Row::Words(0x400),
                memory::Row::Ellipsis(0x404, 0x7fc),
                memory::Row::Words(0x7fc),
                memory::Row::Header(5),
                memory::Row::Words(0x800),
                memory::Row::Ellipsis(0x804, 0xffc),
                memory::Row::Words(0xffc),
            ]
        );
        let painted = app.memory_view.painted_words.borrow();
        assert!(painted.contains(&(0x400, None)));
        assert!(painted.contains(&(0x7ff, None)));
        assert!(!painted.iter().any(|(address, _)| *address == 0x404));
    });
}

#[gpui_kit::test]
fn memory_paints_latest_vm_value_on_the_next_update(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Memory, window, cx);
            app.core
                .vm
                .find_user_mut(USER_ID)
                .unwrap()
                .write_priv(0, 0x00, 0x1234);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert!(
            app.memory_view
                .painted_words
                .borrow()
                .contains(&(0, Some(0x1234)))
        );
    });
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core
                .vm
                .find_user_mut(USER_ID)
                .unwrap()
                .write_priv(0, 0x00, 0xabcd);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert!(
            app.memory_view
                .painted_words
                .borrow()
                .contains(&(0, Some(0xabcd)))
        );
    });
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.painted_words.borrow_mut().clear();
            app.workspace.show(ui::DockView::Assembly, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert!(app.memory_view.painted_words.borrow().is_empty());
    });
}

#[gpui_kit::test]
fn memory_scroll_anchors_visible_row_when_blank_runs_change(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded = [false, true, true, false, false, false, false];
            let user = app.core.vm.find_user_mut(USER_ID).unwrap();
            user.proc.bank1_select = MEM_BLOCK_START as u16;
            user.write_priv(0, 0x40, 1);
            for address in (0x100..0x300).step_by(4) {
                user.write_priv(0, address, 1);
            }
            app.workspace.show(ui::DockView::Memory, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let (scroll, old_index) = app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Words(0x200))
            .unwrap();
        (app.memory_view.scroll.clone(), index)
    });
    scroll.set_offset(gpui_kit::point(
        px(0.),
        -px(old_index as f32 * memory::ROW_HEIGHT + 7.),
    ));
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        app.update(cx, |app, cx| {
            app.core
                .vm
                .find_user_mut(USER_ID)
                .unwrap()
                .write_priv(0, 0xc0, 1);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let new_index = rows
            .iter()
            .position(|row| *row == memory::Row::Words(0x200))
            .unwrap();
        assert!(new_index > old_index);
        assert_eq!(
            scroll.offset().y,
            -px(new_index as f32 * memory::ROW_HEIGHT + 7.)
        );
    });
}

#[gpui_kit::test]
fn memory_scroll_anchors_a_row_as_an_interior_run_folds_and_unfolds(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.memory_view.expanded = [false, false, true, false, false, false, false];
            let user = app.core.vm.find_user_mut(USER_ID).unwrap();
            user.proc.bank1_select = MEM_BLOCK_START as u16;
            for address in (0x100..0x300).step_by(4) {
                user.write_priv(0, address, 1);
            }
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    let scroll = app.read_with(cx, |app, _| app.memory_view.scroll.clone());
    let old_index = app.read_with(cx, |app, _| {
        app.memory_view
            .rows()
            .iter()
            .position(|row| *row == memory::Row::Words(0x204))
            .unwrap()
    });
    scroll.set_offset(gpui_kit::point(
        px(0.),
        -px(old_index as f32 * memory::ROW_HEIGHT + 7.),
    ));
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        app.update(cx, |app, cx| {
            let user = app.core.vm.find_user_mut(USER_ID).unwrap();
            for address in (0x200..0x210).step_by(4) {
                user.write_priv(0, address, 0);
            }
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Ellipsis(0x204, 0x20c))
            .unwrap();
        assert_eq!(
            scroll.offset().y,
            -px(index as f32 * memory::ROW_HEIGHT + 7.)
        );
    });
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.core
                .vm
                .find_user_mut(USER_ID)
                .unwrap()
                .write_priv(0, 0x208, 1);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Words(0x204))
            .unwrap();
        assert_eq!(
            scroll.offset().y,
            -px(index as f32 * memory::ROW_HEIGHT + 7.)
        );
    });
}

#[gpui_kit::test]
fn source_navigation_reveals_mapped_zero_rows(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".memory\n0000 0000 0000 0000\n0000 0000 0000 0000\n0000 0000 0000 0000\n0000 0000 0000 0000\n0000 ; target\n.code\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            let offset = source.find("0000 ; target").unwrap();
            app.editor.update(cx, |editor, cx| {
                editor.set_selected_range(offset..offset, cx)
            });
            app.navigate_from_code(offset, window, cx);
        });
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Words(0x10))
            .unwrap();
        let top = px(index as f32 * memory::ROW_HEIGHT) + app.memory_view.scroll.offset().y;
        assert!(top >= px(0.) && top < app.memory_view.scroll.bounds().size.height);
        assert_eq!(
            memory::value(&app.core.vm, 0x10, app.memory_view.bank(0)),
            Some(0)
        );
        assert_eq!(app.memory_view.pending_reveal, None);
        assert_eq!(app.memory_view.selected[0].address, 0x10);
    });
}

#[gpui_kit::test]
fn memory_cell_control_click_navigates_to_the_pointed_word(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".memory\n0001 0002 0003 0004\n.code\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.workspace.show(ui::DockView::Memory, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let bounds = app.read_with(cx, |app, _| app.memory_view.scroll.bounds());
    let position = bounds.origin + point(px(55. + 41.25 + 5.), px(24. + 12.));
    cx.simulate_mouse_down(
        position,
        MouseButton::Left,
        Modifiers {
            control: true,
            ..Modifiers::none()
        },
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, cx| {
        assert!(app.workspace.is_selected(ui::DockView::Assembly, cx));
        assert_eq!(&source[app.editor.read(cx).selected_range()], "0002");
    });
}

#[gpui_kit::test]
fn source_navigation_reveals_memory_and_rejects_stale_source(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".memory\n0001 0002\n.code\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.navigate_from_code(source.find("0001").unwrap(), window, cx);
            assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
            assert_eq!(app.memory_view.selected.len(), 2);
            app.editor
                .update(cx, |editor, cx| editor.set_value("changed", window, cx));
            app.navigate_from_memory(
                CodeAddress {
                    region: CodeRegion::Private,
                    address: 0,
                },
                window,
                cx,
            );
            assert!(app.status.contains("until the loaded source matches"));
        });
    });
}

#[gpui_kit::test]
fn source_navigation_scrolls_to_a_previously_hidden_bank_row(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".code\nhalt\n.bank 2\nset r1, $5678\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.memory_view.expanded[2] = false;
            let offset = source.find("set r1").unwrap();
            app.editor.update(cx, |editor, cx| {
                editor.set_selected_range(offset..offset, cx)
            });
            app.navigate_from_code(offset, window, cx);
        });
        window.draw(cx).clear(cx);
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let target = app.memory_view.selected[0];
        assert!(matches!(target.region, CodeRegion::Bank(_)));
        assert!(app.memory_view.expanded[2]);
        assert!(app.memory_view.bank_override.is_some());
        assert_eq!(app.memory_view.pending_reveal, None);
        let rows = app.memory_view.rows();
        let index = rows
            .iter()
            .position(|row| *row == memory::Row::Words(target.address & !3))
            .unwrap();
        let scroll = &app.memory_view.scroll;
        let top = px(index as f32 * memory::ROW_HEIGHT) + scroll.offset().y;
        assert!(top >= px(0.) && top < scroll.bounds().size.height);
    });
}

#[gpui_kit::test]
fn generated_jump_navigation_prefers_inline_bank_and_maps_shared_sources(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".bank 1\njmp :target\nnop\njmp :target\n.bank 2\n:target\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.navigate_from_code(source.find("jmp").unwrap(), window, cx);
            assert_eq!(
                app.memory_view.selected[0],
                CodeAddress {
                    region: CodeRegion::Bank(0x11),
                    address: 0x100
                }
            );
            assert_eq!(app.memory_view.bank_override, Some(0x11));
            assert_eq!(app.memory_view.selected.len(), 14);
            let shared = code_address(CODE_START, 0);
            let word = app
                .loaded_word_map
                .iter()
                .find(|word| word.location == shared)
                .unwrap();
            assert_eq!(
                word.source_parts,
                vec![
                    source_line_range(source, 1).unwrap(),
                    source_line_range(source, 3).unwrap()
                ]
            );
            app.navigate_from_memory(shared, window, cx);
            assert_eq!(
                app.editor.read(cx).selected_range(),
                source_line_range(source, 1).unwrap()
            );
        });
    });
}

#[gpui_kit::test]
fn generated_memory_hover_has_tooltip_only_for_current_source(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".code\njmp :target\n.bank 1\n:target\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.memory_view.expanded[0] = false;
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    let bounds = app.read_with(cx, |app, _| app.memory_view.scroll.bounds());
    let position = bounds.origin + point(px(60.), px(60.));
    cx.simulate_mouse_move(position, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        assert_eq!(app.memory_view.hovered, Some(CODE_START))
    });
    assert!(cx.debug_bounds("memory-tooltip-0040").is_some());
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value("changed", window, cx));
            app.memory_source_current = false;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(cx.debug_bounds("memory-tooltip-0040").is_none());
}

#[gpui_kit::test]
fn joined_memory_cell_control_click_uses_pointed_word(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".memory\n0001 0002 0003\n.code\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            for word in &mut app.loaded_word_map {
                if word.location.address < 3 {
                    word.location.address += 0x305;
                }
            }
            app.loaded_word_map.sort_by_key(|word| word.location);
            app.memory_view.expanded = [false, false, false, true, false, false, false];
            app.workspace.show(ui::DockView::Memory, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let bounds = app.read_with(cx, |app, _| app.memory_view.scroll.bounds());
    // The second displayed cell word is the highest-addressed part of CUID.
    let position = bounds.origin + point(px(55. + 41.25 + 5.), px(5. * 24. + 12.));
    cx.simulate_mouse_down(
        position,
        MouseButton::Left,
        Modifiers {
            control: true,
            ..Modifiers::none()
        },
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, cx| {
        assert!(app.workspace.is_selected(ui::DockView::Assembly, cx));
        assert_eq!(&source[app.editor.read(cx).selected_range()], "0003");
    });
}

#[gpui_kit::test]
fn memory_hover_tracks_the_word_under_the_pointer(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Memory, window, cx)
        });
        window.draw(cx).clear(cx);
    });
    let bounds = app.read_with(cx, |app, _| app.memory_view.scroll.bounds());
    let first = bounds.origin + point(px(60.), px(36.));
    cx.simulate_mouse_move(first, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| assert_eq!(app.memory_view.hovered, Some(0)));
    assert!(cx.debug_bounds("memory-tooltip-0000").is_some());
    let second = bounds.origin + point(px(102.), px(36.));
    cx.simulate_mouse_move(second, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| assert_eq!(app.memory_view.hovered, Some(1)));
    assert!(cx.debug_bounds("memory-tooltip-0001").is_some());
}

#[gpui_kit::test]
fn memory_alt_view_keeps_hover_and_selection(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let selected = code_address(0, 0);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Memory, window, cx);
            app.memory_view.selected = vec![selected];
            cx.notify();
        });
        window.activate_window();
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    let bounds = app.read_with(cx, |app, _| app.memory_view.scroll.bounds());
    cx.simulate_mouse_move(
        bounds.origin + point(px(60.), px(36.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_modifiers_change(Modifiers::alt());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        assert!(app.alt_view);
        assert_eq!(app.memory_view.hovered, Some(0));
        assert_eq!(app.memory_view.selected, vec![selected]);
    });
    assert!(cx.debug_bounds("memory-tooltip-0000").is_some());
    cx.simulate_modifiers_change(Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| assert!(!app.alt_view));
}

#[gpui_kit::test]
fn memory_bank_controls_do_not_change_the_vm_bank(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton};
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let program = assemble(".code\nhalt\n.bank 0\nset r0, $1234\nhalt\n").unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            load_program_into_user(&mut app.core.vm, USER_ID, &program).unwrap();
            app.memory_view.expanded[0] = false;
            app.memory_view.expanded[1] = false;
            app.workspace.show(ui::DockView::Memory, window, cx);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        assert_eq!(app.core.vm.find_user(USER_ID).unwrap().proc.bank1_select, 0);
        assert_eq!(app.memory_view.bank_override, None);
        assert_eq!(app.memory_view.bank(0), MEM_BLOCK_START as u16);
        assert_eq!(
            app.memory_snapshot.as_ref().unwrap().value(0x100),
            Some(program.banks.get(&(MEM_BLOCK_START as u16)).unwrap()[0])
        );
    });
    let track = cx.debug_bounds("memory-scrollbar-track").unwrap();
    let follow = cx.debug_bounds("memory-bank-follow").unwrap();
    assert!(follow.right() <= track.left());
    let next = cx.debug_bounds("memory-bank-next").unwrap().center();
    cx.simulate_mouse_down(next, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(next, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    app.read_with(cx, |app, _| {
        assert_eq!(
            app.memory_view.bank_override,
            Some(MEM_BLOCK_START as u16 + 1)
        );
        assert_eq!(app.core.vm.find_user(USER_ID).unwrap().proc.bank1_select, 0);
    });
    let follow = cx.debug_bounds("memory-bank-follow").unwrap().center();
    cx.simulate_mouse_down(follow, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(follow, MouseButton::Left, Modifiers::none());
    app.read_with(cx, |app, _| {
        assert_eq!(app.memory_view.bank_override, None);
        assert_eq!(app.memory_view.bank(0), MEM_BLOCK_START as u16);
        assert_eq!(app.memory_view.bank(0x12), 0x12);
    });
}

#[test]
fn loaded_word_mapping_handles_memory_fragments_and_banked_instructions() {
    let source =
        ".memory\n00\n0f 1234\n.code\n:start\nset r0, $4321\nhalt\n.bank 2\nset r1, $5678\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    let mapping = source_map::loaded_word_map(source, &program, &regions, end).unwrap();
    let lookup = |region, address| {
        mapping
            .iter()
            .find(|word| word.location == CodeAddress { region, address })
            .unwrap()
    };
    assert_eq!(
        &source[lookup(CodeRegion::Private, 0).source.clone()],
        "00\n0f"
    );
    assert_eq!(
        lookup(CodeRegion::Private, 0)
            .source_parts
            .iter()
            .map(|range| &source[range.clone()])
            .collect::<Vec<_>>(),
        ["00", "0f"]
    );
    assert_eq!(
        &source[lookup(CodeRegion::Private, 1).source.clone()],
        "1234"
    );
    let instruction = lookup(CodeRegion::Private, CODE_START);
    assert!(source[instruction.source.clone()].contains("set r0"));
    assert_eq!(
        instruction.source,
        lookup(CodeRegion::Private, CODE_START + 1).source
    );
    assert!(source[lookup(CodeRegion::Bank(0x12), 0x100).source.clone()].contains("set r1"));
    assert_ne!(
        lookup(CodeRegion::Bank(0x12), 0x100).source,
        lookup(CodeRegion::Private, CODE_START).source
    );
}

#[test]
fn memory_fragments_do_not_claim_intervening_code_lines() {
    let source = ".memory\n00\n.code\nnop\n.memory\n0f\n.code\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let mapping = source_map::loaded_word_map(
        source,
        &program,
        &regions,
        private_code_end(&program, source, &regions),
    )
    .unwrap();
    let word = mapping
        .iter()
        .find(|word| word.location == code_address(0, 0))
        .unwrap();
    let code_line = source_line_range(source, 3).unwrap();
    assert!(
        !word
            .source_parts
            .iter()
            .any(|part| part.start < code_line.end && part.end > code_line.start)
    );
    assert_eq!(word.source_parts.len(), 2);
}

#[test]
fn memory_links_alternate_by_source_line_and_reset_at_region_gaps() {
    let source = ".memory\n0001 0002\n\n0003\n.code\nset r0, $4321\n\nnop\n; comment\nhalt\n.bank 1\nnop\nnop\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let mapping = source_map::loaded_word_map(
        source,
        &program,
        &regions,
        private_code_end(&program, source, &regions),
    )
    .unwrap();
    let dimmed = |region, address| {
        mapping
            .iter()
            .find(|word| word.location == CodeAddress { region, address })
            .unwrap()
            .dim_link
    };
    assert!(!dimmed(CodeRegion::Private, 0));
    assert!(!dimmed(CodeRegion::Private, 1));
    assert!(dimmed(CodeRegion::Private, 2));
    assert!(!dimmed(CodeRegion::Private, 0x40));
    assert!(!dimmed(CodeRegion::Private, 0x41));
    assert!(dimmed(CodeRegion::Private, 0x42));
    assert!(!dimmed(CodeRegion::Private, 0x43));
    assert!(!dimmed(CodeRegion::Bank(0x11), 0x100));
    assert!(dimmed(CodeRegion::Bank(0x11), 0x101));
}

#[test]
fn loaded_word_mapping_excludes_overwritten_data_and_trampolines() {
    let memory = "0001 ".repeat(66);
    let source = format!(".memory\n{memory}\n.code\njmp :target\n.bank 1\n:target\nhalt\n");
    let program = assemble(&source).unwrap();
    let regions = source_map::source_regions(&source).unwrap();
    let end = private_code_end(&program, &source, &regions);
    let mapping = source_map::loaded_word_map(&source, &program, &regions, end).unwrap();
    let at = |address| {
        mapping
            .iter()
            .filter(|word| {
                word.location
                    == CodeAddress {
                        region: CodeRegion::Private,
                        address,
                    }
            })
            .collect::<Vec<_>>()
    };
    assert!(source[at(0x40)[0].source.clone()].contains("jmp"));
    assert_eq!(at(0x40).len(), 1);
    assert!(at(end)[0].generated);
}

fn open_app(
    cx: &mut gpui_kit::TestAppContext,
) -> (Entity<WaveApp>, &mut gpui_kit::VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.run_until_parked();
    (app, cx)
}

fn set_waver(app: &Entity<WaveApp>, source: &str, cx: &mut gpui_kit::VisualTestContext) {
    let source = source.to_owned();
    cx.update(|window, cx| {
        let editor = app.read(cx).waver.editor.clone();
        editor.update(cx, |editor, cx| editor.replace_all(source, window, cx));
    });
}

fn compile_waver(app: &Entity<WaveApp>, cx: &mut gpui_kit::VisualTestContext) {
    cx.update(|_, cx| app.update(cx, |app, cx| app.compile_waver(cx)));
    cx.run_until_parked();
}

fn assembly_text(app: &Entity<WaveApp>, cx: &mut gpui_kit::VisualTestContext) -> String {
    app.read_with(cx, |app, cx| app.editor.read(cx).text().to_string())
}

const WAVER_STORE: &str = "entry {\n    store(0x900, 42);\n    halt();\n}\n";

#[gpui_kit::test]
fn compiling_waver_replaces_and_loads_the_assembly(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    let before = assembly_text(&app, cx);
    set_waver(&app, WAVER_STORE, cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.current_file = Some("handwritten.w2s".into());
            app.toggle_breakpoint(0, cx);
            app.run(cx);
            assert_eq!(app.run_state, VmRunState::Running);
        });
    });
    compile_waver(&app, cx);

    let assembly = assembly_text(&app, cx);
    assert!(assembly.contains("; store(0x900, 42);"));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(app.loaded_source.as_deref(), Some(assembly.as_str()));
            assert_eq!(app.run_state, VmRunState::Halted);
            assert_eq!(app.current_file, None, "Save must not overwrite the file");
            assert!(app.breakpoint_rows(cx).is_empty());
            assert!(!app.load_next_change);
            app.core.run();
            app.core.tick(200, None);
            let user = app.core.vm.find_user(USER_ID).unwrap();
            assert_eq!(user.read_priv(0, 0x900), 42);

            app.current_file = Some("generated.w2s".into());
        });
    });

    // Compiling the same source again reloads it, and the file still belongs to it.
    compile_waver(&app, cx);
    app.read_with(cx, |app, _| {
        assert_eq!(app.current_file, Some("generated.w2s".into()));
        let user = app.core.vm.find_user(USER_ID).unwrap();
        assert_ne!(user.read_priv(0, CODE_START), 0);
        assert_eq!(user.proc.ins_ptr.x, CODE_START);
    });

    cx.update(|window, cx| {
        let editor = app.read(cx).editor.clone();
        editor.update(cx, |editor, cx| editor.focus(window, cx));
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("ctrl-z");
    assert_eq!(assembly_text(&app, cx), before);
}

#[gpui_kit::test]
fn waver_errors_leave_the_program_alone(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    let before = assembly_text(&app, cx);
    set_waver(&app, "entry {\n    missing();\n}\n", cx);
    let errors = |app: &Entity<WaveApp>, cx: &mut gpui_kit::VisualTestContext| {
        app.read_with(cx, |app, cx| {
            app.waver.error_highlights.get_ranges(cx).len()
        })
    };
    assert_eq!(errors(&app, cx), 0);
    cx.executor().advance_clock(AUTO_COMPILE_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(errors(&app, cx), 1, "errors are shown while typing");

    compile_waver(&app, cx);
    assert_eq!(assembly_text(&app, cx), before);
    app.read_with(cx, |app, _| {
        assert!(app.status.starts_with("Waver line 2: "), "{}", app.status);
        assert_eq!(app.loaded_source.as_deref(), Some(before.as_str()));
    });

    set_waver(&app, WAVER_STORE, cx);
    assert_eq!(errors(&app, cx), 0);
}

#[gpui_kit::test]
fn waver_compilation_is_dropped_if_the_source_changes(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    let before = assembly_text(&app, cx);
    cx.update(|_, cx| app.update(cx, |app, cx| app.compile_waver(cx)));
    set_waver(&app, WAVER_STORE, cx);
    cx.run_until_parked();
    assert_eq!(assembly_text(&app, cx), before);
}

#[gpui_kit::test]
fn stepping_marks_the_waver_statement(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    set_waver(&app, WAVER_STORE, cx);
    compile_waver(&app, cx);
    let mut rows = Vec::new();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for _ in 0..200 {
                rows.extend(app.waver.executing_rows.clone());
                app.step(cx);
            }
        });
    });
    rows.dedup();
    assert_eq!(rows, [0..1, 1..2, 2..3]);

    cx.update(|_, cx| app.update(cx, |app, cx| app.restart(cx)));
    app.read_with(cx, |app, _| {
        assert_eq!(app.waver.executing_rows, Some(0..1));
    });
    set_waver(&app, "entry {}", cx);
    app.read_with(cx, |app, _| assert_eq!(app.waver.executing_rows, None));
}

#[gpui_kit::test]
fn control_enter_compiles_waver_without_inserting_a_line(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    set_waver(&app, WAVER_STORE, cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Waver, window, cx);
            app.waver
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(assembly_text(&app, cx).contains("; store(0x900, 42);"));
    app.read_with(cx, |app, cx| {
        assert_eq!(app.waver.editor.read(cx).text().to_string(), WAVER_STORE);
        assert_eq!(app.active_document, Document::Waver);
    });
}

#[gpui_kit::test]
fn typing_waver_offers_completions(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    set_waver(&app, "", cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Waver, window, cx);
            app.waver
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_input("ent");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("enter");
    app.read_with(cx, |app, cx| {
        assert_eq!(app.waver.editor.read(cx).text().to_string(), "entry");
    });
}

#[gpui_kit::test]
fn files_open_and_save_in_their_own_editor(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    let directory = std::env::temp_dir().join(format!("wavemu-files-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let waver = directory.join("program.WVR");
    let assembly = directory.join("program.w2s");
    let before = assembly_text(&app, cx);
    let load = |path: &Path, source: &str, cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.load_document(path.to_owned(), source.to_owned(), window, cx);
            });
        });
        cx.run_until_parked();
    };
    let save = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| app.update(cx, |app, cx| app.save_file(cx)));
        cx.run_until_parked();
    };

    load(&waver, WAVER_STORE, cx);
    assert_eq!(assembly_text(&app, cx), before, "opening does not compile");
    app.read_with(cx, |app, cx| {
        assert!(app.workspace.is_selected(ui::DockView::Waver, cx));
    });
    save(cx);
    assert_eq!(std::fs::read_to_string(&waver).unwrap(), WAVER_STORE);
    assert!(!assembly.exists());

    load(&assembly, ".code\nhalt\n", cx);
    save(cx);
    assert_eq!(std::fs::read_to_string(&assembly).unwrap(), ".code\nhalt\n");

    // Selecting a tab is enough to choose what Save applies to.
    set_waver(&app, "entry {}", cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(app.active_document, Document::Assembly);
            app.workspace.show(ui::DockView::Waver, window, cx);
        });
    });
    cx.run_until_parked();
    save(cx);
    assert_eq!(std::fs::read_to_string(&waver).unwrap(), "entry {}");

    std::fs::remove_file(waver).unwrap();
    std::fs::remove_file(assembly).unwrap();
    std::fs::remove_dir(directory).unwrap();
}

#[gpui_kit::test]
fn layouts_saved_before_the_waver_view_still_load(cx: &mut gpui_kit::TestAppContext) {
    let (app, cx) = open_app(cx);
    let file = std::env::temp_dir().join(format!("wavemu-old-layout-{}.json", std::process::id()));
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.toggle(ui::DockView::Waver, window, cx);
            let state = app.workspace.area.read(cx).dump(cx);
            let text = serde_json::to_string(&state).unwrap();
            assert!(text.contains("wave.code") && !text.contains("wave.waver"));
            std::fs::write(&file, text).unwrap();
            app.workspace.reset(window, cx);
            let state = layout::read(&file).unwrap().unwrap();
            app.workspace
                .area
                .update(cx, |area, cx| area.load(state, window, cx).unwrap());
            assert!(app.workspace.contains(ui::DockView::Assembly, cx));
            app.workspace.toggle(ui::DockView::Waver, window, cx);
            assert!(app.workspace.is_selected(ui::DockView::Waver, cx));
        });
    });
    std::fs::remove_file(file).unwrap();
}

#[gpui_kit::test]
fn dock_views_can_be_closed_reopened_and_reset(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            for view in ui::DockView::ALL {
                assert!(app.workspace.contains(view, cx));
            }
            assert!(app.workspace.is_selected(ui::DockView::Assembly, cx));
            assert!(app.workspace.is_selected(ui::DockView::Status, cx));
            for view in ui::DockView::ALL {
                app.workspace.toggle(view, window, cx);
                assert!(!app.workspace.contains(view, cx));
            }
            app.workspace.show(ui::DockView::Memory, window, cx);
            assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
            app.workspace.show(ui::DockView::Memory, window, cx);
            assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
            app.workspace.reset(window, cx);
            for view in ui::DockView::ALL {
                assert!(app.workspace.contains(view, cx));
            }
            assert!(app.workspace.is_selected(ui::DockView::Assembly, cx));
            assert!(!app.workspace.is_selected(ui::DockView::Memory, cx));
        });
        window.draw(cx).clear(cx);
    });
}

#[gpui_kit::test]
fn memory_panel_maximum_applies_to_a_split_and_survives_resize(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    cx.update(|window, cx| {
        app.update(cx, |app, cx| app.workspace.split_source_views(window, cx));
        window.draw(cx).clear(cx);
    });
    for _ in 0..4 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let memory_width = |cx: &mut gpui_kit::VisualTestContext| {
        let viewport = cx.debug_bounds("memory-scroll-viewport").unwrap();
        let track = cx.debug_bounds("memory-scrollbar-track").unwrap();
        track.right() - viewport.left()
    };
    assert_eq!(memory_width(cx), px(236.));

    let viewport = cx.debug_bounds("memory-scroll-viewport").unwrap();
    let start = point(viewport.left() - px(2.), viewport.top() + px(30.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(start.x - px(10.), start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        point(start.x - px(200.), start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(start.x - px(200.), start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(memory_width(cx), px(236.));

    cx.simulate_resize(gpui_kit::size(px(1600.), px(900.)));
    for _ in 0..4 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    assert_eq!(memory_width(cx), px(236.));
}

#[gpui_kit::test]
fn panel_minimums_are_restored_when_a_drag_ends_without_a_save(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::component::dock::PanelInfo;
    use gpui_kit::{Modifiers, MouseButton, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    let settle = |cx: &mut gpui_kit::VisualTestContext| {
        for _ in 0..6 {
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
    };
    // The widths of the two columns: code above status, and the CPU panels.
    let columns = |cx: &mut gpui_kit::VisualTestContext| {
        app.read_with(cx, |app, cx| {
            match app.workspace.area.read(cx).dump(cx).center.info {
                PanelInfo::Stack { sizes, .. } => (f32::from(sizes[0]), f32::from(sizes[1])),
                other => panic!("the center is not split: {other:?}"),
            }
        })
    };
    settle(cx);
    let (left, right) = columns(cx);
    assert!(right > 399., "{right}");
    app.read_with(cx, |app, _| {
        assert!(app.layout_corrections.is_empty(), "the layout has settled");
        assert_eq!(app.layout_generation, 0, "corrections are not saved");
    });

    let divider = point(px(left), px(300.));
    cx.simulate_mouse_down(divider, MouseButton::Left, Modifiers::none());
    for distance in [10., 250.] {
        cx.simulate_mouse_move(
            point(divider.x + px(distance), divider.y),
            MouseButton::Left,
            Modifiers::none(),
        );
    }
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (_, dragged) = columns(cx);
    assert!(
        dragged < 200.,
        "limits don't apply during a drag: {dragged}"
    );
    cx.simulate_mouse_up(
        point(divider.x + px(250.), divider.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    settle(cx);
    let (_, right) = columns(cx);
    assert!((right - 400.).abs() < 1., "{right}");
    app.read_with(cx, |app, _| {
        assert!(app.layout_corrections.is_empty());
        assert!(!app.correcting_layout);
    });
}

#[gpui_kit::test]
fn panel_title_bar_buttons_maximize_restore_and_close(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let maximize = cx
        .debug_bounds("dock-tab-bar-zoom-control")
        .expect("panel maximize button")
        .center();
    cx.simulate_mouse_down(maximize, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(maximize, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(app.read_with(cx, |app, cx| app.workspace.area.read(cx).is_zoomed()));

    cx.update(|window, cx| window.draw(cx).clear(cx));
    let restore = cx
        .debug_bounds("dock-tab-bar-zoom-control")
        .expect("panel restore button")
        .center();
    cx.simulate_mouse_down(restore, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(restore, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert!(!app.read_with(cx, |app, cx| app.workspace.area.read(cx).is_zoomed()));

    let views_before = app.read_with(cx, |app, cx| {
        ui::DockView::ALL
            .into_iter()
            .filter(|view| app.workspace.contains(*view, cx))
            .count()
    });
    let close = cx
        .debug_bounds("dock-tab-bar-close-control")
        .expect("panel close button")
        .center();
    cx.simulate_mouse_down(close, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(close, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    let views_after = app.read_with(cx, |app, cx| {
        ui::DockView::ALL
            .into_iter()
            .filter(|view| app.workspace.contains(*view, cx))
            .count()
    });
    assert_eq!(views_after, views_before - 1);
}

#[gpui_kit::test]
fn dragging_a_dock_tab_reorders_views(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};

    fn tab_names(node: &gpui_kit::component::dock::PanelState) -> Option<Vec<String>> {
        if node
            .children
            .iter()
            .any(|child| child.panel_name == "wave.overlay")
        {
            return Some(
                node.children
                    .iter()
                    .map(|child| child.panel_name.clone())
                    .collect(),
            );
        }
        node.children.iter().find_map(tab_names)
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let source = cx.debug_bounds("dock-tab-3").expect("overlay tab").center();
    let target = cx.debug_bounds("dock-tab-2").expect("memory tab").center();
    cx.simulate_mouse_down(source, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(source.x + px(10.), source.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    app.read_with(cx, |app, cx| {
        let state = app.workspace.area.read(cx).dump(cx);
        assert_eq!(
            tab_names(&state.center).unwrap(),
            ["wave.code", "wave.waver", "wave.overlay", "wave.memory"]
        );
    });
}

#[gpui_kit::test]
fn hiding_the_overlay_releases_its_grab(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Overlay, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.overlay_grab = Some(ActiveOverlayGrab::new(USER_ID, (0., 0.), (0., 0.)));
            app.hovered_ship = Some(USER_ID);
            app.workspace.show(ui::DockView::Assembly, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert!(app.overlay_grab.is_none());
        assert!(app.hovered_ship.is_none());
    });
}

#[gpui_kit::test]
fn status_history_is_bounded_and_survives_panel_reset(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.status_history.clear();
            for index in 0..1_002 {
                app.set_status(format!("message {index}"));
            }
            assert_eq!(app.status_history.len(), STATUS_HISTORY_LIMIT);
            assert_eq!(app.status_history.front().unwrap().message, "message 2");
            assert_eq!(app.status_history.back().unwrap().message, "message 1001");
            assert_eq!(
                app.status_history
                    .back()
                    .unwrap()
                    .time
                    .format("%H:%M:%S")
                    .to_string()
                    .len(),
                8
            );
            app.workspace.toggle(ui::DockView::Status, window, cx);
            app.set_status("multiline\nmessage".to_owned());
            app.workspace.reset(window, cx);
            assert_eq!(
                app.status_history.back().unwrap().message,
                "multiline\nmessage"
            );
            assert_eq!(app.status_history.len(), STATUS_HISTORY_LIMIT);
        });
        window.draw(cx).clear(cx);
    });
}

#[gpui_kit::test]
fn status_history_follows_the_bottom_only_when_already_there(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let scroll = app.read_with(cx, |app, cx| app.workspace.status_scroll(cx));

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for index in 0..30 {
                app.set_status(format!("message {index}"));
            }
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(scroll.max_offset().y > px(0.));
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
    let older = cx.debug_bounds("status-entry-message 28").unwrap();
    let newer = cx.debug_bounds("status-entry-message 29").unwrap();
    assert!(older.top() < newer.top());

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_status("new\nmultiline status".to_owned());
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);

    let bottom_offset = scroll.offset().y;
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: scroll.bounds().center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(60.))),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let reading_offset = scroll.offset().y;
    assert!(reading_offset > bottom_offset);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_status("another status".to_owned());
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(scroll.offset().y, reading_offset);
    assert!(scroll.offset().y > -scroll.max_offset().y);

    scroll.set_offset(gpui_kit::point(px(0.), -scroll.max_offset().y));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_status("following again".to_owned());
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.toggle(ui::DockView::Status, window, cx);
            app.set_status("while closed".to_owned());
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.show(ui::DockView::Status, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
}

#[gpui_kit::test]
fn status_history_preserves_the_reader_when_old_entries_expire(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for index in 0..STATUS_HISTORY_LIMIT {
                app.set_status(if index == 0 {
                    "first\nmultiline".to_owned()
                } else {
                    format!("message {index}")
                });
            }
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let scroll = app.read_with(cx, |app, cx| app.workspace.status_scroll(cx));
    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
    scroll.set_offset(gpui_kit::point(px(0.), -scroll.max_offset().y / 2.));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let before = scroll.bounds_for_item(500).unwrap().top() + scroll.offset().y;

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_status("new one".to_owned());
            app.set_status("new two".to_owned());
            cx.notify();
        });
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let after = scroll.bounds_for_item(498).unwrap().top() + scroll.offset().y;
    assert!((before - after).abs() <= px(1.));
    assert!(scroll.offset().y > -scroll.max_offset().y);
}

#[gpui_kit::test]
fn layout_round_trip_and_save_errors(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let path = std::env::temp_dir().join(format!(
        "wavemu-layout-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let file = path.join("layout.json");
    assert!(layout::read(&file).unwrap().is_none());
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.toggle(ui::DockView::Overlay, window, cx);
            app.workspace.show(ui::DockView::Memory, window, cx);
            let expected = app.workspace.area.read(cx).dump(cx);
            layout::write(&file, &expected).unwrap();
            let saved = layout::read(&file).unwrap().unwrap();
            assert_eq!(saved, expected);
            let mut invalid = saved.clone();
            invalid.version = Some(999);
            layout::write(&file, &invalid).unwrap();
            assert!(
                layout::read(&file)
                    .unwrap_err()
                    .contains("unsupported layout version")
            );
            layout::write(&file, &saved).unwrap();
            app.workspace.reset(window, cx);
            app.workspace
                .area
                .update(cx, |area, cx| area.load(saved, window, cx).unwrap());
            assert!(!app.workspace.contains(ui::DockView::Overlay, cx));
            assert!(app.workspace.is_selected(ui::DockView::Memory, cx));

            app.layout_path = Some(file.clone());
            app.layout_dirty = true;
            app.save_layout(cx);
            assert!(!app.layout_dirty);
            assert_eq!(layout::read(&file).unwrap().unwrap(), expected);
            app.layout_path = Some(file.join("cannot-write"));
            app.layout_dirty = true;
            app.save_layout(cx);
            assert!(app.layout_dirty);
            assert!(app.layout_error.as_ref().unwrap().contains("Could not"));
            assert!(app.status.contains("Could not"));
            app.layout_dirty = false;
        });
    });
    std::fs::write(&file, b"{invalid").unwrap();
    assert!(layout::read(&file).unwrap_err().contains("Invalid layout"));
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(path).unwrap();
}

#[gpui_kit::test]
fn corrupt_layout_is_not_overwritten_until_a_user_change_and_then_restores(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let path = std::env::temp_dir().join(format!(
        "wavemu-layout-startup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let file = path.join("layout.json");
    std::fs::write(&file, b"{invalid").unwrap();
    let first_path = file.clone();
    let (app, cx) = cx.add_window_view(|window, cx| {
        WaveApp::new_with_layout_path(window, cx, Ok(Some(first_path)))
    });
    let first_window = cx.update(|window, _| window.window_handle());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    assert_eq!(std::fs::read(&file).unwrap(), b"{invalid");
    app.read_with(cx, |app, _| {
        assert!(
            app.layout_error
                .as_ref()
                .unwrap()
                .contains("Invalid layout")
        );
    });
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.toggle(ui::DockView::Overlay, window, cx);
            app.workspace.show(ui::DockView::Memory, window, cx);
        });
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    app.read_with(cx, |app, _| {
        assert!(app.layout_error.is_none());
        assert!(!app.layout_dirty);
    });
    let second_path = file.clone();
    let (restored, cx) = cx.cx.add_window_view(|window, cx| {
        WaveApp::new_with_layout_path(window, cx, Ok(Some(second_path)))
    });
    restored.read_with(cx, |app, cx| {
        assert!(!app.workspace.contains(ui::DockView::Overlay, cx));
        assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
    });
    let state = layout::read(&file).unwrap().unwrap();
    cx.cx
        .update_window(first_window, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.workspace
                    .area
                    .update(cx, |area, cx| area.load(state, window, cx).unwrap());
                assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
            });
        })
        .unwrap();
    restored.read_with(cx, |app, cx| {
        assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
    });
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(path).unwrap();
}

#[gpui_kit::test]
fn pending_layout_is_flushed_on_shutdown(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let path = std::env::temp_dir().join(format!(
        "wavemu-layout-shutdown-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let file = path.join("layout.json");
    let saved_path = file.clone();
    let (app, cx) = cx.add_window_view(|window, cx| {
        WaveApp::new_with_layout_path(window, cx, Ok(Some(saved_path)))
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.workspace.toggle(ui::DockView::Overlay, window, cx);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| assert!(app.layout_dirty));
    assert!(!file.exists());
    cx.cx.update(|cx| cx.shutdown());
    assert!(layout::read(&file).unwrap().is_some());
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(path).unwrap();
}

const FLOCKING_SAMPLE: &str = include_str!("../../examples/flocking.w2s");

#[test]
fn flocking_example_pages_phases_into_banks() {
    let program = assemble(FLOCKING_SAMPLE).unwrap();
    validate_program(&program).unwrap();
    assert_eq!(
        program.banks.keys().copied().collect::<Vec<_>>(),
        [0x0011, 0x0012, 0x0013]
    );
    let banked_words: usize = program.banks.values().map(Vec::len).sum();
    assert!(program.code.len() + banked_words > usize::from(MEM_PRIV_NVT_END - CODE_START));
}

#[test]
fn flocking_example_aligns_a_flock_with_forward_thrust_only() {
    use crate::meivm2::vectormath::Point2;

    const SHIPS: u64 = 8;
    let program = assemble(FLOCKING_SAMPLE).unwrap();
    let mut vm = SimulationVM::new();
    let mut state = 7_u64;
    let mut random = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as f32 / (1_u64 << 31) as f32
    };
    for id in 1..=SHIPS {
        vm.make_user(id);
    }
    vm.tick(0);
    let entity_ids: std::collections::BTreeMap<_, _> = (1..=SHIPS)
        .map(|id| (id, vm.find_user(id).unwrap().eid))
        .collect();
    for id in 1..=SHIPS {
        let (_, phy, _) = vm.get_user_and_ship_mut(id).unwrap();
        phy.pos = Point2::new(700. + random() * 500., 300. + random() * 300.);
        let angle = random() * std::f32::consts::TAU;
        let speed = 10. + random() * 60.;
        phy.vel = Point2::new(angle.cos() * speed, angle.sin() * speed);
        phy.heading = random();
        phy.spin = random() * 4. - 2.;
        load_program_into_user(&mut vm, id, &program).unwrap();
        vm.user_run(id);
    }

    let polarization = |vm: &SimulationVM| {
        let (x, y) = (1..=SHIPS)
            .map(|id| vm.get_user_and_ship(id).unwrap().1.vel)
            .fold((0., 0.), |(x, y), vel| {
                let length = vel.length().max(f32::EPSILON);
                (x + vel.x / length, y + vel.y / length)
            });
        (x * x + y * y).sqrt() / SHIPS as f32
    };

    let initial_polarization = polarization(&vm);
    let mut queried_contacts = std::collections::BTreeSet::new();
    // About 160 VM cycles per physics step, the default ratio of the app.
    for _ in 0..4500 {
        vm.tick(160);
        for id in 1..=SHIPS {
            let ship = vm.find_user(id).unwrap();
            assert_eq!(ship.flight.req_vel_x, 0, "ship {id} used a side thruster");
            assert!(matches!(ship.flight.engine, 0 | 0x32), "ship {id} engines");
            if ship.nav.target_select == 3 && ship.nav.target_id_1 == 1 {
                queried_contacts.insert((
                    u32::from(ship.nav.target_id_3) << 16 | u32::from(ship.nav.target_id_2),
                    id,
                ));
            }
        }
    }

    assert!(queried_contacts.iter().all(|(eid, id)| {
        entity_ids.values().any(|candidate| candidate == eid) && *eid != entity_ids[id]
    }));
    assert!(queried_contacts.len() > SHIPS as usize);
    assert!(polarization(&vm) > 0.85, "initial {initial_polarization}");
    let mean_speed = (1..=SHIPS)
        .map(|id| vm.get_user_and_ship(id).unwrap().1.vel.length())
        .sum::<f32>()
        / SHIPS as f32;
    assert!(
        (15.0..32.0).contains(&mean_speed),
        "mean speed {mean_speed}"
    );
}

#[gpui_kit::test]
fn flocking_example_loads_with_source_mapping(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let program = assemble(FLOCKING_SAMPLE).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_value(FLOCKING_SAMPLE, window, cx)
            });
            app.load_program(&program, FLOCKING_SAMPLE).unwrap();
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    app.read_with(cx, |app, _| {
        let user = app.core.vm.find_user(USER_ID).unwrap();
        assert_eq!(user.mem_blocks.len(), 4);
        assert_eq!(user.proc.ins_ptr.x, CODE_START);
    });
}

#[gpui_kit::test]
fn profiling_draws_heat_and_computed_jump_destinations(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    let source = ".code\nset r1, $0046\nmov ri, r1\nnop\nnop\nnop\nnop\nhalt\n";
    let program = assemble(source).unwrap();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.load_program(&program, source).unwrap();
            app.program = Some(program.clone());
            app.core.vm.user_run(USER_ID);
            app.tick_vm(4);
            app.update_execution_line(cx);
            app.tick_vm(8);
            app.update_execution_line(cx);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        let heat = app.heat.iter().map(|(row, _)| *row).collect::<Vec<_>>();
        assert_eq!(app.drawn_profile_revision, app.core.profile.revision());
        assert!(heat.contains(&1));
        assert!(heat.contains(&2));
        assert!(!heat.contains(&3), "skipped nops never execute");

        let arrows = app
            .dynamic_jump_arrows
            .iter()
            .map(|arrow| (arrow.source, arrow.target))
            .collect::<Vec<_>>();
        assert_eq!(arrows, [(2, 6)]);
        assert_eq!(app.dynamic_jump_lanes, 1);
    });

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.tick_vm(1);
            app.update_execution_line(cx);
            app.load_program(&program, source).unwrap();
            app.update_execution_line(cx);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert!(app.heat.is_empty());
        assert!(app.dynamic_jump_arrows.is_empty());
    });
}

fn draw_gutter(
    app: &Entity<WaveApp>,
    cx: &mut gpui_kit::VisualTestContext,
) -> (Option<ui::GutterLayout>, gpui_kit::Bounds<gpui_kit::Pixels>) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| {
        let state = app.read(cx);
        let input = state.editor.read(cx).input_bounds();
        (ui::gutter_layout(state, input, window, cx), input)
    })
}

#[gpui_kit::test]
fn clicking_a_line_number_toggles_a_breakpoint_which_follows_edits(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Modifiers, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    let source = ".code\nnop\nset r0, $1234\nhalt\n";
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.compile_and_load(cx);
        });
    });
    cx.run_until_parked();
    let (layout, _) = draw_gutter(&app, cx);
    let layout = layout.expect("the editor is laid out");
    assert!(layout.pills.is_empty());
    let row = app.read_with(cx, |app, cx| app.editor.read(cx).row_bounds(2).unwrap());
    let number = point(layout.numbers.center().x, row.center().y);
    let cursor = app.read_with(cx, |app, cx| app.editor.read(cx).cursor());

    cx.simulate_mouse_move(number, None, Modifiers::none());
    app.read_with(cx, |app, _| assert_eq!(app.hovered_gutter_row, Some(2)));
    cx.simulate_click(number, Modifiers::none());
    app.read_with(cx, |app, cx| {
        assert_eq!(app.breakpoint_rows(cx), BTreeSet::from([2]));
        assert_eq!(app.breakpoint_addresses(cx).len(), 1);
        assert_eq!(app.editor.read(cx).cursor(), cursor, "the caret stays put");
    });

    cx.simulate_mouse_move(
        point(row.right() - px(40.), row.center().y),
        None,
        Modifiers::none(),
    );
    app.read_with(cx, |app, _| assert_eq!(app.hovered_gutter_row, None));
    let (layout, _) = draw_gutter(&app, cx);
    let layout = layout.unwrap();
    assert_eq!(layout.pills.len(), 1);
    assert_eq!(layout.pills[0].row, 2);
    assert!(row.contains(&layout.pills[0].bounds.center()));

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_cursor_position(Position::new(0, 0), window, cx);
                editor.insert("; note\n", window, cx);
            });
        });
    });
    app.read_with(cx, |app, cx| {
        assert_eq!(app.breakpoint_rows(cx), BTreeSet::from([3]));
    });
    draw_gutter(&app, cx);
    let moved = app.read_with(cx, |app, cx| app.editor.read(cx).row_bounds(3).unwrap());
    cx.simulate_click(point(number.x, moved.center().y), Modifiers::none());
    app.read_with(cx, |app, cx| assert!(app.breakpoint_rows(cx).is_empty()));
}

#[gpui_kit::test]
fn control_clicking_code_navigates_and_moves_the_caret(cx: &mut gpui_kit::TestAppContext) {
    use gpui_kit::{Modifiers, point};

    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    let source = ".code\nnop\nset r0, $1234\nhalt\n";
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.compile_and_load(cx);
            // The link is only kept while both views are visible.
            app.workspace.split_source_views(window, cx);
        });
    });
    cx.run_until_parked();
    draw_gutter(&app, cx);
    let offset = source.find("$1234").unwrap();
    let caret = app.read_with(cx, |app, cx| {
        app.editor
            .read(cx)
            .range_to_bounds(&(offset..offset))
            .unwrap()
    });
    let position = point(caret.left() + px(1.), caret.center().y);

    cx.simulate_click(position, Modifiers::control());
    cx.run_until_parked();
    app.read_with(cx, |app, cx| {
        assert_eq!(app.editor.read(cx).cursor(), offset);
        assert!(app.source_link.is_some());
        assert!(app.workspace.is_selected(ui::DockView::Memory, cx));
    });
}

#[gpui_kit::test]
fn gutter_marks_follow_scrolling(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1400.), px(900.)));
    let source = format!(".code\n:top\n{}jmp :top\n", "nop\n".repeat(100));
    let last = 102;
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value(source, window, cx));
            app.compile_and_load(cx);
        });
    });
    cx.run_until_parked();
    app.read_with(cx, |app, _| {
        assert_eq!(app.jump_arrows.len(), 1);
        assert_eq!(
            (app.jump_arrows[0].source, app.jump_arrows[0].target),
            (last, 1)
        );
        assert_eq!(app.execution_marker.as_ref().unwrap().row, 2);
    });
    let (layout, input) = draw_gutter(&app, cx);
    let layout = layout.unwrap();
    assert!(layout.indicator.is_some());
    // The far end of the arrow is out of view, below the editor.
    assert_eq!(layout.arrows.len(), 1);
    assert!(layout.arrows[0].target_y < input.bottom());
    assert!(layout.arrows[0].source_y > input.bottom());

    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_cursor_position(Position::new(last as u32, 0), window, cx);
            });
        });
    });
    draw_gutter(&app, cx);
    let (layout, input) = draw_gutter(&app, cx);
    let layout = layout.unwrap();
    assert!(layout.indicator.is_none(), "the next instruction is above");
    assert_eq!(layout.arrows.len(), 1);
    assert!(layout.arrows[0].target_y < input.top());
    assert!(layout.arrows[0].source_y < input.bottom());
}
