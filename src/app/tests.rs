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
    let executing_instruction = current_instruction_address(&vm);

    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.ins_ptr.x, CODE_START + 1);
    assert_eq!(user.proc.sleep_for, 0);
    assert_eq!(executing_instruction, Some(CODE_START));

    vm.tick(1);
    let executing_instruction = current_instruction_address(&vm);

    let user = vm.find_user(USER_ID).unwrap();
    assert_eq!(user.proc.ins_ptr.x, CODE_START + 1);
    assert!(user.proc.sleep_for > 0);
    assert_eq!(executing_instruction, Some(CODE_START));
    assert_eq!(
        source_line_for_address(&program.source_map, executing_instruction.unwrap()),
        Some(1)
    );
}
