use super::*;
use gpui_kit::base::input::Position;
use waveasm::assemble;

#[test]
fn preview_users_load_and_run_the_boid_program() {
    let mut vm = SimulationVM::new();
    populate_preview_users(&mut vm);
    let program = assemble(include_str!("../../examples/boids.w2s")).unwrap();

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
fn spring_drag_pulls_the_ship_and_release_preserves_its_momentum() {
    let mut vm = SimulationVM::new();
    let user = vm.make_user(7);
    user.ship.phy.pos.x = 100.;
    user.ship.phy.pos.y = 80.;
    let mut grab = ActiveOverlayGrab::new(7, (100., 80.), (10., 20.));

    assert!(move_grabbed_ship(&mut vm, &mut grab, (60., 45.)));
    let user = vm.find_user(7).unwrap();
    assert_eq!((user.ship.phy.pos.x, user.ship.phy.pos.y), (100., 80.));
    assert_eq!(grab.position, (150., 105.));

    apply_overlay_spring(&mut vm, &grab);
    let user = vm.find_user(7).unwrap();
    assert!(user.ship.phy.accel.x > 0.);
    assert!(user.ship.phy.accel.y > 0.);

    step_overlay_spring(&mut vm, &grab, 0.018);
    let user = vm.find_user(7).unwrap();
    assert!(user.ship.phy.pos.x > 100. && user.ship.phy.pos.x < grab.position.0);
    assert!(user.ship.phy.pos.y > 80. && user.ship.phy.pos.y < grab.position.1);
    let velocity = (user.ship.phy.vel.x, user.ship.phy.vel.y);
    assert!(velocity.0 > 0. && velocity.1 > 0.);

    release_grabbed_ship(&mut vm, &grab);
    let user = vm.find_user(7).unwrap();
    assert_eq!((user.ship.phy.vel.x, user.ship.phy.vel.y), velocity);
    assert_eq!((user.ship.phy.accel.x, user.ship.phy.accel.y), (0., 0.));
}

#[test]
fn spring_force_damps_velocity_toward_the_cursor() {
    let from_rest = overlay_spring_acceleration((0., 0.), (10., 0.), (0., 0.));
    let moving_toward_target = overlay_spring_acceleration((0., 0.), (10., 0.), (10., 0.));

    assert_eq!(from_rest, (3200., 0.));
    assert_eq!(moving_toward_target, (3080., 0.));
}

#[test]
fn spring_long_drag_stays_stable_during_a_delayed_frame() {
    let target = (5000., 0.);
    let mut delayed_vm = SimulationVM::new();
    let delayed_user = delayed_vm.make_user(7);
    delayed_user.ship.phy.pos.x = 0.;
    delayed_user.ship.phy.pos.y = 0.;
    delayed_user.ship.phy.vel.x = 0.;
    delayed_user.ship.phy.vel.y = 0.;
    let mut delayed_grab = ActiveOverlayGrab::new(7, (0., 0.), (0., 0.));
    delayed_grab.position = target;
    step_overlay_spring(&mut delayed_vm, &delayed_grab, 0.15);

    let mut stepped_vm = SimulationVM::new();
    let stepped_user = stepped_vm.make_user(7);
    stepped_user.ship.phy.pos.x = 0.;
    stepped_user.ship.phy.pos.y = 0.;
    stepped_user.ship.phy.vel.x = 0.;
    stepped_user.ship.phy.vel.y = 0.;
    let mut stepped_grab = ActiveOverlayGrab::new(7, (0., 0.), (0., 0.));
    stepped_grab.position = target;
    for _ in 0..18 {
        step_overlay_spring(&mut stepped_vm, &stepped_grab, 0.15 / 18.);
    }

    let delayed = &delayed_vm.find_user(7).unwrap().ship.phy;
    let stepped = &stepped_vm.find_user(7).unwrap().ship.phy;
    assert!(delayed.pos.x.is_finite() && delayed.vel.x.is_finite());
    assert!(delayed.vel.length() <= MAX_GRAB_SPEED);
    assert!((delayed.pos.x - stepped.pos.x).abs() < 0.001);
    assert!((delayed.vel.x - stepped.vel.x).abs() < 0.001);
}

#[test]
fn running_vm_spring_stays_bounded_at_long_extension() {
    let mut vm = SimulationVM::new();
    let user = vm.make_user(7);
    user.ship.phy.pos.x = 0.;
    user.ship.phy.pos.y = 0.;
    user.ship.phy.vel.x = 0.;
    user.ship.phy.vel.y = 0.;
    let mut grab = ActiveOverlayGrab::new(7, (0., 0.), (0., 0.));
    grab.position = (5000., 0.);

    for _ in 0..60 {
        vm.tick(256);
        apply_overlay_spring(&mut vm, &grab);

        let phy = &vm.find_user(7).unwrap().ship.phy;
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
    let error = AssemblyDiagnostic {
        message: "invalid token".to_owned(),
        formatted_message: "invalid token\n  program.w2s:1:0  bad".to_owned(),
        span: 5..8,
    };
    let diagnostics = compiler_diagnostics(source, std::slice::from_ref(&error));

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
    let underlines = compiler_error_underlines(source, std::slice::from_ref(&error), red);
    assert_eq!(underlines[0].range(), &(5..8));
    assert_eq!(underlines[0].style(), RangeDecorationStyle::Underline);
    assert_eq!(underlines[0].color(), Some(red));

    let highlights =
        compiler_range_highlights(source, std::slice::from_ref(&error), red.alpha(0.18));
    assert_eq!(highlights[0].range(), &(5..8));
    assert_eq!(highlights[0].style(), RangeDecorationStyle::Fill);
    assert_eq!(highlights[0].color(), Some(red.alpha(0.18)));
}

#[test]
fn assembles_upstream_labels() {
    let program = assemble(".code\n:start\nnop\njmp :start\n").unwrap();
    assert!(!program.code.is_empty());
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

    {
        let own = vm.make_user(USER_ID);
        own.eid = 1;
        own.ship.phy.pos = meivm2::vectormath::Point2::new(100.0, 100.0);
        own.ship.phy.vel = meivm2::vectormath::Point2::default();
        own.ship.phy.heading = 0.0;
        own.ship.phy.spin = 0.0;
    }
    {
        let contact = vm.make_user(1);
        contact.eid = 0x0012_3456;
        contact.ship.phy.pos = meivm2::vectormath::Point2::new(200.0, 100.0);
        contact.ship.phy.vel = meivm2::vectormath::Point2::default();
        contact.ship.phy.heading = 0.0;
        contact.ship.phy.spin = 0.0;
    }

    vm.user_run(USER_ID);
    for _ in 0..2000 {
        vm.tick(1);
        if vm.find_user(USER_ID).unwrap().ship.flight.req_heading != 0 {
            break;
        }
    }

    let own = vm.find_user(USER_ID).unwrap();
    assert_ne!(own.ship.flight.req_heading, 0);
    let turn_delta = own
        .ship
        .flight
        .req_heading
        .wrapping_sub(own.ship.flight.current_compass)
        & 0x7fff;
    assert!(turn_delta > 0 && turn_delta <= 0x0100);

    let mut saw_signature_target = false;
    for _ in 0..2000 {
        vm.tick(1);
        let own = vm.find_user(USER_ID).unwrap();
        saw_signature_target |= own.ship.nav.target_select == 3
            && own.ship.nav.target_id_1 == 1
            && own.ship.nav.target_id_2 == 0x3456
            && own.ship.nav.target_id_3 == 0x0012;
    }

    let own = vm.find_user(USER_ID).unwrap();
    assert_eq!(own.ship.flight.engine, 0x0032);
    assert_eq!(own.ship.flight.req_vel_x, 0);
    assert!(own.ship.flight.req_vel_y >= 0x0300);
    assert!(own.ship.phy.vel.length() > 0.);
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
fn tick_rate_must_be_within_supported_bounds() {
    assert_eq!(parse_tick_rate("1"), Some(MIN_TICK_RATE));
    assert_eq!(parse_tick_rate("10000"), Some(MAX_TICK_RATE));
    assert_eq!(parse_tick_rate("0"), None);
    assert_eq!(parse_tick_rate("10001"), None);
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

#[test]
fn vm_breakpoints_stop_before_an_instruction_and_resume_once() {
    let source = ".code\nnop\nhalt\n";
    let program = assemble(source).unwrap();
    let breakpoint_offset = source.find("nop").unwrap();
    let addresses = breakpoint_addresses_for_ranges(
        source,
        &[breakpoint_offset..breakpoint_offset + "nop".len()],
        &program.source_map,
    );
    let mut vm = SimulationVM::new();
    vm.user_reset(USER_ID);
    for (offset, word) in program.code.into_iter().enumerate() {
        vm.make_user(USER_ID)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    vm.user_restart(USER_ID);
    sync_vm_breakpoints(&mut vm, &addresses);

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

    assert_eq!(
        source_line_for_address(&program.source_map, 0x0040),
        Some(2)
    );
    assert_eq!(
        source_line_for_address(&program.source_map, 0x0041),
        Some(3)
    );
    assert_eq!(source_line_range(source, 2), Some(13..17));
}

#[test]
fn labelled_jumps_resolve_conditional_and_unconditional_endpoints() {
    let source = ".memory\n0001\n.code\n:start\nnop\nje r0, :done\njump :done\njne r1, :start\n:done\nhalt\n:later\nnop\njmp :finish\n:finish\nhalt\n";
    let program = assemble(source).unwrap();

    assert_eq!(
        source_map::labelled_jumps(source, &program.source_map),
        [
            source_map::LabelledJump {
                source_line: 5,
                target_line: 8,
                conditional: true,
                lane: 1,
            },
            source_map::LabelledJump {
                source_line: 6,
                target_line: 8,
                conditional: false,
                lane: 2,
            },
            source_map::LabelledJump {
                source_line: 7,
                target_line: 3,
                conditional: true,
                lane: 0,
            },
            source_map::LabelledJump {
                source_line: 12,
                target_line: 13,
                conditional: false,
                lane: 0,
            },
        ]
    );
}

#[test]
fn execution_tracking_keeps_the_instruction_during_delay_ticks() {
    let source = ".code\nmov r1, [c7]\nhalt\n";
    let program = assemble(source).unwrap();
    let mut vm = SimulationVM::new();
    vm.user_reset(USER_ID);
    for (offset, word) in program.code.iter().copied().enumerate() {
        vm.make_user(USER_ID)
            .write_priv(0, CODE_START + offset as u16, word);
    }
    vm.user_restart(USER_ID);
    vm.user_run(USER_ID);

    vm.tick(1);
    let executing_instruction = current_instruction_address(&mut vm);

    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.ins_ptr.x, CODE_START + 1);
    assert!(execution_delay(&mut vm) > 0);
    assert_eq!(executing_instruction, Some(CODE_START));

    vm.tick(1);
    let executing_instruction = current_instruction_address(&mut vm);

    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.ins_ptr.x, CODE_START + 1);
    assert!(execution_delay(&mut vm) > 0);
    assert_eq!(executing_instruction, Some(CODE_START));
    assert_eq!(
        source_line_for_address(&program.source_map, executing_instruction.unwrap()),
        Some(1)
    );
}
