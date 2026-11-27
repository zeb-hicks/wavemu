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
    assert_eq!(sections.len(), 1);
    assert_eq!(&source[sections[0].range().clone()], ".bank 2\nnop\n");
    assert_eq!(sections[0].color(), Some(background.alpha(0.2)));
    assert!(
        sections
            .iter()
            .all(|section| section.style() == RangeDecorationStyle::LineFillWithTrailingEmptyLine)
    );

    let switched = bank_section_tints(source, &regions, Some(0x12), background);
    assert_eq!(
        switched
            .iter()
            .map(|section| &source[section.range().clone()])
            .collect::<Vec<_>>(),
        [".bank 1\n:é\n\nnop\n", ".bank $1\nhalt\n"]
    );
    let unselected = bank_section_tints(source, &regions, None, background);
    assert_eq!(unselected.len(), 3);
    assert!(
        unselected
            .iter()
            .all(|section| section.color() == Some(background.alpha(0.2)))
    );
}

#[test]
fn bank_section_tints_cover_final_section_without_a_newline() {
    let source = ".bank 0\nnop";
    let regions = source_map::source_regions(source).unwrap();
    let color = gpui_kit::Hsla::from(gpui_kit::rgb(0x123456));
    let sections = bank_section_tints(source, &regions, None, color);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].range(), &(0..source.len()));
    assert!(bank_section_tints(source, &regions, Some(0x10), color).is_empty());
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
fn conditional_bank_jump_trampoline_is_not_mapped_to_private_source() {
    let source = ".code\nje r0, :target\nhalt\n.bank 0\n:target\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    assert_eq!(private_code_end(&program, source, &regions), CODE_START + 6);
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
    assert_eq!(private_code_end(&program, source, &regions), CODE_START + 5);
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
                target_line: 8,
                conditional: true,
                switches_bank: false,
                lane: 1,
            },
            source_map::LabelledJump {
                source_line: 6,
                target_line: 8,
                conditional: false,
                switches_bank: false,
                lane: 2,
            },
            source_map::LabelledJump {
                source_line: 7,
                target_line: 3,
                conditional: true,
                switches_bank: false,
                lane: 0,
            },
            source_map::LabelledJump {
                source_line: 12,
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
    user.ship.flight.req_vel_x = 0x1234;
    user.write_priv(0, 0x100, 0xabcd);
    let block_count = user.mem_blocks.len();

    assert_eq!(memory::value(&vm, 0x100, 0x10), Some(0xabcd));
    assert_eq!(memory::value(&vm, 0x100, 0x11), Some(0));
    assert_eq!(memory::value(&vm, 0x100, 0), None);
    assert_eq!(memory::value(&vm, 0x324, 0), Some(0x1234));
    assert_eq!(
        memory::word_info(&vm, 0x324).map(|info| info.name),
        Some("RRVx".into())
    );
    assert_eq!(memory::value(&vm, 0x400, 0), None);
    assert_eq!(memory::value(&vm, 0x1000, 0), Some(0));
    assert_eq!(memory::value(&vm, 0x3000, 0), None);
    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.bank1_select, 0x10);
    assert_eq!(user.mem_blocks.len(), block_count);
    assert_eq!(user.ship.flight.req_vel_x, 0x1234);

    vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
    assert_eq!(
        memory::word_info(&vm, 0x324).map(|info| info.name),
        Some("NASx".into())
    );
    assert_eq!(memory::value(&vm, 0x324, 0), Some(0));
}

#[test]
fn memory_view_reveals_locations_without_changing_the_active_bank() {
    let mut view = memory::MemoryView::default();
    assert_eq!(view.bank(0x11), 0x11);
    let location = CodeAddress {
        region: CodeRegion::Bank(0x14),
        address: 0x0108,
    };
    view.expanded[2] = false;
    view.reveal(vec![location], 0x11);
    assert_eq!(view.bank(0x11), 0x14);
    assert!(view.expanded[2]);
    assert_eq!(view.selected, [location]);
    view.bank_override = None;
    assert_eq!(view.bank(0x11), 0x11);
    view.reveal(
        vec![CodeAddress {
            region: CodeRegion::Bank(0x11),
            address: 0x100,
        }],
        0x11,
    );
    assert_eq!(view.bank_override, None);
}

#[test]
fn memory_view_ends_at_the_vm_memory_limit() {
    let mut view = memory::MemoryView::default();
    view.expanded.fill(true);
    let rows = view.rows();
    assert_eq!(memory::section_for(0x2fff), Some(6));
    assert_eq!(memory::section_for(0x3000), None);
    assert_eq!(memory::section_for(0xffff), None);
    assert_eq!(rows.last(), Some(&memory::Row::Words(0x2ffc)));
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, memory::Row::Header(_)))
            .count(),
        7
    );
}

#[test]
fn loaded_word_mapping_handles_memory_fragments_and_banked_instructions() {
    let source =
        ".memory\n00\n0f 1234\n.code\n:start\nset r0, $4321\nhalt\n.bank 2\nset r1, $5678\nhalt\n";
    let program = assemble(source).unwrap();
    let regions = source_map::source_regions(source).unwrap();
    let end = private_code_end(&program, source, &regions);
    let mapping = source_map::loaded_word_map(source, &program, &regions, end);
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
    );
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
    );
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

#[gpui_kit::test]
fn memory_navigation_reveals_loaded_words_and_rejects_stale_source(
    cx: &mut gpui_kit::TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let word = app.read_with(cx, |app, _| {
        app.loaded_word_map
            .iter()
            .find(|word| {
                word.location.region == CodeRegion::Private && word.location.address >= CODE_START
            })
            .unwrap()
            .clone()
    });
    assert_eq!(word.location.address, CODE_START);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.editor.update(cx, |editor, cx| {
                editor.set_selected_range(word.source.start..word.source.start, cx);
                editor.focus(window, cx);
            });
        });
        window.draw(cx).clear(cx);
    });
    let position = app.read_with(cx, |app, cx| {
        let (bounds, line_height) = app.editor.read(cx).cursor_layout().unwrap();
        gpui_kit::point(
            bounds.origin.x + px(2.),
            bounds.origin.y + line_height * 0.5,
        )
    });
    cx.simulate_click(
        position,
        gpui_kit::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    app.read_with(cx, |app, _| {
        assert!(app.code_view == CodeView::Memory);
        assert!(app.memory_view.selected.contains(&word.location));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    for width in [700., 1000., 1600.] {
        cx.simulate_resize(gpui_kit::size(px(width), px(900.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let vector = cx
            .debug_bounds("memory-vector-0040")
            .expect("mapped vector is visible");
        let previous = cx
            .debug_bounds("memory-vector-003c")
            .expect("previous vector is visible");
        let details = cx
            .debug_bounds("memory-info-0040")
            .expect("source details are visible");
        let previous_details = cx
            .debug_bounds("memory-info-003c")
            .expect("previous row details are visible");
        assert_eq!(vector.size.width, px(220.));
        assert_eq!(previous.size.width, px(220.));
        assert_eq!(details.size.width, px(320.));
        assert_eq!(previous_details.size.width, px(320.));
        assert_eq!(vector.origin.x, previous.origin.x);
        assert_eq!(details.origin.x, vector.right() + px(8.));
        assert_eq!(details.origin.x, previous_details.origin.x);
    }
    let details = cx.debug_bounds("memory-info-0040").unwrap();
    for (offset, selector) in [
        "memory-info-cell-0040",
        "memory-info-cell-0041",
        "memory-info-cell-0042",
        "memory-info-cell-0043",
    ]
    .into_iter()
    .enumerate()
    {
        let cell = cx
            .debug_bounds(selector)
            .expect("each word has an information cell");
        assert!((cell.size.width - (details.size.width - px(2.)) / 4.).abs() < px(1.));
        assert!(
            (cell.origin.x - (details.origin.x + px(1.) + cell.size.width * offset as f32)).abs()
                < px(1.)
        );
    }
    let bounds = cx
        .debug_bounds("memory-word-0040")
        .expect("mapped word is visible");
    let edge = cx
        .debug_bounds("memory-link-0040")
        .expect("mapped word has a link indicator");
    assert_eq!(edge.size.height, px(2.));
    assert!(edge.bottom() <= bounds.bottom());
    assert!(cx.debug_bounds("memory-word-003c").is_some());
    assert!(cx.debug_bounds("memory-link-003c").is_none());
    cx.simulate_click(
        bounds.center(),
        gpui_kit::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    app.read_with(cx, |app, cx| {
        assert!(app.code_view == CodeView::Code);
        assert_eq!(app.editor.read(cx).selected_range(), word.source);
    });
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        app.update(cx, |app, cx| {
            app.editor
                .update(cx, |editor, cx| editor.set_value("edited", window, cx));
            app.navigate_from_code(0, cx);
            assert!(app.code_view == CodeView::Code);
            assert!(app.status.contains("unavailable"));
            app.code_view = CodeView::Memory;
            app.navigate_from_memory(word.location, window, cx);
            assert!(app.code_view == CodeView::Memory);
            assert!(app.status.contains("unavailable"));
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    assert!(
        cx.debug_bounds("memory-word-0040").is_some(),
        "the word remains visible with stale source"
    );
    assert!(cx.debug_bounds("memory-link-0040").is_none());
    assert!(cx.debug_bounds("memory-info-0040").is_none());
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.loaded_source = None;
            app.navigate_from_memory(word.location, window, cx);
            assert!(app.code_view == CodeView::Memory);
            assert!(app.status.contains("Load a program"));
        });
    });
}

#[gpui_kit::test]
fn memory_information_fits_at_the_minimum_window_size(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(
        px(crate::MIN_WINDOW_WIDTH),
        px(crate::MIN_WINDOW_HEIGHT),
    ));
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.code_view = CodeView::Memory;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let viewport = cx.debug_bounds("memory-scroll-viewport").unwrap();
    let details = cx.debug_bounds("memory-info-0000").unwrap();
    assert!(details.right() <= viewport.right() - px(16.));
}

#[gpui_kit::test]
fn memory_scrollbar_and_wheel_control_the_virtual_list(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1000.), px(900.)));
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.code_view = CodeView::Memory;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let viewport = cx.debug_bounds("memory-scroll-viewport").unwrap();
    assert!(viewport.size.height < px(900.));
    let max_offset = app.read_with(cx, |app, _| {
        app.memory_view.scroll.0.borrow().base_handle.max_offset().y
    });
    assert!(max_offset > px(0.));
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: viewport.center(),
        delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-120.))),
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let after_wheel = app.read_with(cx, |app, _| {
        app.memory_view.scroll.0.borrow().base_handle.offset().y
    });
    assert!(after_wheel < px(0.));
    let track = gpui_kit::point(viewport.right() - px(8.), viewport.bottom() - px(10.));
    cx.simulate_click(track, gpui_kit::Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let after_track = app.read_with(cx, |app, _| {
        app.memory_view.scroll.0.borrow().base_handle.offset().y
    });
    assert!(after_track < after_wheel);
    cx.simulate_mouse_move(track, None, gpui_kit::Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_event(gpui_kit::MouseDownEvent {
        position: track,
        button: gpui_kit::MouseButton::Left,
        click_count: 1,
        ..Default::default()
    });
    let dragged = gpui_kit::point(track.x, viewport.center().y);
    cx.simulate_event(gpui_kit::MouseMoveEvent {
        position: dragged,
        pressed_button: Some(gpui_kit::MouseButton::Left),
        ..Default::default()
    });
    cx.simulate_event(gpui_kit::MouseUpEvent {
        position: dragged,
        button: gpui_kit::MouseButton::Left,
        ..Default::default()
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let after_drag = app.read_with(cx, |app, _| {
        app.memory_view.scroll.0.borrow().base_handle.offset().y
    });
    assert!(
        after_drag > after_track,
        "track offset {after_track:?}, drag offset {after_drag:?}, max {max_offset:?}, viewport {viewport:?}, base {:?}",
        app.read_with(cx, |app, _| app
            .memory_view
            .scroll
            .0
            .borrow()
            .base_handle
            .bounds())
    );
}

#[gpui_kit::test]
fn joined_memory_cell_uses_first_word_for_navigation(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.simulate_resize(gpui_kit::size(px(1000.), px(900.)));
    let source = app.read_with(cx, |app, _| app.loaded_word_map[0].clone());
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.vm.find_user_mut(USER_ID).unwrap().proc.mod_selects[0] = 0x4050;
            let last = CodeAddress {
                region: CodeRegion::Private,
                address: 0x32f,
            };
            app.memory_view.reveal(vec![last], 0);
            app.code_view = CodeView::Memory;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let first = cx.debug_bounds("memory-word-032c").expect("first cell");
    let joined = cx.debug_bounds("memory-word-032d").expect("joined cell");
    assert!(cx.debug_bounds("memory-word-032e").is_none());
    assert!(cx.debug_bounds("memory-word-032f").is_none());
    assert!((joined.size.width / first.size.width - 3.).abs() < 0.1);
    let first_info = cx.debug_bounds("memory-info-cell-032c").unwrap();
    let joined_info = cx.debug_bounds("memory-info-cell-032d").unwrap();
    assert!((joined_info.size.width / first_info.size.width - 3.).abs() < 0.1);
    assert!(cx.debug_bounds("memory-info-cell-032e").is_none());
    assert!(cx.debug_bounds("memory-info-cell-032f").is_none());
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            let mut mapped = source.clone();
            mapped.location = CodeAddress {
                region: CodeRegion::Private,
                address: 0x32d,
            };
            app.loaded_word_map.push(mapped);
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    let mapped_info = cx.debug_bounds("memory-info-cell-032d").unwrap();
    let other_info = cx.debug_bounds("memory-info-cell-032e").unwrap();
    assert!((other_info.size.width / mapped_info.size.width - 2.).abs() < 0.1);
    assert!(cx.debug_bounds("memory-info-cell-032f").is_none());
    assert!(cx.debug_bounds("memory-link-032d").is_some());
    cx.simulate_click(
        gpui_kit::point(joined.right() - px(3.), joined.center().y),
        gpui_kit::Modifiers {
            control: true,
            ..Default::default()
        },
    );
    app.read_with(cx, |app, cx| {
        assert!(app.code_view == CodeView::Code);
        assert_eq!(app.editor.read(cx).selected_range(), source.source);
        assert!(app.status.contains("0x032D"));
    });
}

#[gpui_kit::test]
fn bank_paging_does_not_change_vm_selection(cx: &mut gpui_kit::TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        install_theme(cx);
    });
    let (app, cx) = cx.add_window_view(WaveApp::new);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.vm.find_user_mut(USER_ID).unwrap().proc.bank1_select = 0x10;
            app.memory_view.reveal(
                vec![CodeAddress {
                    region: CodeRegion::Bank(0x10),
                    address: 0x100,
                }],
                0x10,
            );
            app.code_view = CodeView::Memory;
            cx.notify();
        });
        window.draw(cx).clear(cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let next = cx
        .debug_bounds("memory-bank-next")
        .expect("bank pager is visible");
    cx.simulate_click(next.center(), Default::default());
    app.read_with(cx, |app, _| {
        assert_eq!(app.memory_view.bank_override, Some(0x11));
        assert_eq!(app.vm.find_user(USER_ID).unwrap().proc.bank1_select, 0x10);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let follow = cx
        .debug_bounds("memory-bank-follow")
        .expect("follow control is visible");
    cx.simulate_click(follow.center(), Default::default());
    app.read_with(cx, |app, _| {
        assert_eq!(app.memory_view.bank_override, None);
        assert_eq!(app.vm.find_user(USER_ID).unwrap().proc.bank1_select, 0x10);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let heading = cx
        .debug_bounds("memory-section-2")
        .expect("bank heading is visible");
    cx.simulate_click(heading.center(), Default::default());
    app.read_with(cx, |app, _| assert!(!app.memory_view.expanded[2]));
}

#[test]
fn loaded_word_mapping_excludes_overwritten_data_and_trampolines() {
    let memory = "0001 ".repeat(66);
    let source = format!(".memory\n{memory}\n.code\njmp :target\n.bank 1\n:target\nhalt\n");
    let program = assemble(&source).unwrap();
    let regions = source_map::source_regions(&source).unwrap();
    let end = private_code_end(&program, &source, &regions);
    let mapping = source_map::loaded_word_map(&source, &program, &regions, end);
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
    assert!(at(end).is_empty());
}
