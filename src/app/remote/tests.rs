use std::{
    net::TcpListener,
    sync::{Arc, Mutex},
};

use super::super::{USER_ID, load_program_into_user};
use super::*;
use crate::meivm2::{MEM_BLOCK_START, SimulationVM, VMAccessPriv, VMUser, vm_write};

const CHALLENGE: &str = "OK> !vm auth eek foxgoddess vm btw";

/// How the test server departs from answering everything at once.
#[derive(Clone, Copy, Default)]
struct Behaviour {
    /// Never tick, so that nothing which is started will halt.
    frozen: bool,
    /// Leave out every other reply to `sta` and `r`.
    drops_replies: bool,
    /// Close the connection on this many `run` commands.
    closes_on_run: Option<usize>,
    /// Change a word of private memory before it is read back.
    corrupts: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    /// Registers and unbanked memory.
    unbanked: Vec<u16>,
    selected_bank: u16,
    banks: Vec<Vec<u16>>,
}

impl Snapshot {
    fn take(user: &VMUser) -> Self {
        Self {
            unbanked: (0..MEM_PRIV_NVT_END)
                .map(|address| user.read_priv(0, address))
                .collect(),
            selected_bank: user.proc.bank1_select,
            banks: user
                .mem_blocks
                .iter()
                .map(|block| block.mem.to_vec())
                .collect(),
        }
    }
}

#[derive(Default)]
struct Log {
    commands: Vec<String>,
    violations: Vec<String>,
    /// The user's core as of the latest `run`.
    at_run: Option<Snapshot>,
    running: bool,
}

/// Notes writes which would crash the public server.
struct Guarded<'a> {
    user: &'a mut VMUser,
    violations: &'a mut Vec<String>,
}

impl VMAccessPriv for Guarded<'_> {
    fn read_priv(&self, core_id: u8, address: u16) -> u16 {
        self.user.read_priv(core_id, address)
    }
    fn write_priv(&mut self, core_id: u8, address: u16, value: u16) {
        if address >= MEM_PRIV_NVT_END {
            self.violations.push(format!("write to 0x{address:04X}"));
        }
        self.user.write_priv(core_id, address, value);
    }
}

/// Serves one connection. The only token it knows is `valid`.
fn serve(behaviour: Behaviour) -> (String, Arc<Mutex<Log>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("ws://{}/wave_api", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Log::default()));
    let shared = log.clone();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        socket
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(2)))
            .unwrap();
        let mut vm = SimulationVM::new();
        // Leftovers of an earlier program: a selected bank, and protected memory.
        let user = vm.make_user(USER_ID);
        user.proc.bank1_select = 0x20;
        user.write_priv(0, 0xf0, 0xdead);
        let mut logged_in = false;
        let mut replies = 0;
        let mut runs = 0;
        loop {
            if !behaviour.frozen {
                vm.tick(168);
            }
            shared.lock().unwrap().running = vm.make_user(USER_ID).proc.is_running;
            let text = match socket.read() {
                Ok(Message::Text(text)) => text.to_string(),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue;
                }
                Err(_) => return,
            };
            let mut log = shared.lock().unwrap();
            log.commands.push(text.clone());
            let words: Vec<_> = text.split_whitespace().collect();
            if !logged_in {
                if words != ["token", "valid"] {
                    socket.send(Message::text(CHALLENGE)).unwrap();
                }
                // As if the message was posted in chat right away.
                socket.send(Message::text("authed 12345 valid")).unwrap();
                logged_in = true;
                continue;
            }
            let mut reply = None;
            match words[..] {
                ["clear", "0"] => vm.user_reset(USER_ID),
                ["halt", "0"] => vm.user_halt(USER_ID),
                ["restart", "0"] => vm.user_restart(USER_ID),
                ["ident"] => {}
                ["run", "0"] => {
                    runs += 1;
                    if behaviour.closes_on_run == Some(runs) {
                        return;
                    }
                    log.at_run = Some(Snapshot::take(vm.make_user(USER_ID)));
                    vm.user_run(USER_ID);
                }
                ["w", "0", ..] => {
                    let mut tokens = text.split_whitespace();
                    tokens.next();
                    tokens.next();
                    let mut guarded = Guarded {
                        user: vm.make_user(USER_ID),
                        violations: &mut log.violations,
                    };
                    vm_write(&mut tokens, &mut guarded, 0, 0);
                }
                ["sta", "0"] => {
                    let user = vm.make_user(USER_ID);
                    let state = if user.proc.is_running { b'R' } else { b'H' };
                    let mut data = vec![8, 0, state];
                    for address in 0..0x40 {
                        data.extend(user.read_priv(0, address).to_le_bytes());
                    }
                    reply = Some(data);
                }
                ["r", "0", address, count] => {
                    let address = u16::from_str_radix(address, 16).unwrap();
                    let count = u16::from_str_radix(count, 16).unwrap();
                    if address + count > MEM_PRIV_NVT_END {
                        log.violations.push(text.clone());
                    }
                    let user = vm.make_user(USER_ID);
                    if behaviour.corrupts {
                        user.write_priv(0, 0xff, 0xbad);
                    }
                    let mut data = vec![9, 0];
                    for offset in 0..count {
                        data.extend(user.read_priv(0, address + offset).to_le_bytes());
                    }
                    reply = Some(data);
                }
                _ => log.violations.push(format!("unknown command {text}")),
            }
            drop(log);
            if let Some(reply) = reply {
                replies += 1;
                if !behaviour.drops_replies || replies % 2 == 0 {
                    socket.send(Message::binary(reply)).unwrap();
                }
            }
        }
    });
    (endpoint, log, server)
}

fn timing() -> Timing {
    Timing {
        reply: Duration::from_millis(60),
        step: Duration::from_secs(2),
    }
}

fn next(events: &async_channel::Receiver<Event>) -> Event {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match events.try_recv() {
            Ok(event) => return event,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
            Err(error) => panic!("no event: {error}"),
        }
    }
}

/// Uploads a program, returning the progress and the event which ended the upload.
fn upload(
    behaviour: Behaviour,
    timing: Timing,
    program: &AssembledProgram,
) -> (Vec<(usize, usize)>, Event, Arc<Mutex<Log>>) {
    let (endpoint, log, server) = serve(behaviour);
    let (commands, events) = connect(endpoint, Some("valid".to_owned()), timing);
    assert!(matches!(next(&events), Event::LoggedIn { .. }));
    commands
        .send(Command::Upload(Box::new(program.clone())))
        .ok()
        .unwrap();
    let mut progress = Vec::new();
    let end = loop {
        match next(&events) {
            Event::Progress(done, total) => progress.push((done, total)),
            event => break event,
        }
    };
    // Any `halt` after a failure is sent before the event, but may not have arrived.
    thread::sleep(Duration::from_millis(30));
    drop(commands);
    server.join().unwrap();
    assert_eq!(log.lock().unwrap().violations, Vec::<String>::new());
    (progress, end, log)
}

fn assert_uploads(program: &AssembledProgram, behaviour: Behaviour) {
    let (progress, end, log) = upload(behaviour, timing(), program);
    if let Event::UploadFailed(error) | Event::Disconnected(error) = &end {
        panic!("{error}");
    }
    assert!(matches!(end, Event::Uploaded));
    let total = program.banks.len();
    let expected: Vec<_> = (0..=total).map(|done| (done, total)).collect();
    assert_eq!(progress, if total == 0 { vec![] } else { expected });

    let mut local = SimulationVM::new();
    load_program_into_user(&mut local, USER_ID, program).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(
        log.at_run.as_ref(),
        Some(&Snapshot::take(local.make_user(USER_ID)))
    );
    assert_eq!(log.commands.last().map(String::as_str), Some("run 0"));
}

fn program(banks: &[(u16, usize)]) -> AssembledProgram {
    let mut program = waveasm::assemble(".code\nset r1, $1234\n:loop\njmp :loop\n").unwrap();
    program.memory = (0..0x20).map(|word| word * 3).collect();
    for &(bank, words) in banks {
        // No zeros, and different in every place of every bank.
        let contents = (0..words).map(|word| (word as u16 + 1) ^ (bank << 8));
        program.banks.insert(bank, contents.collect());
    }
    program
}

#[test]
fn logs_in_through_chat() {
    let (endpoint, log, server) = serve(Behaviour::default());
    let (commands, events) = connect(endpoint, None, timing());
    let Event::Challenge(message) = next(&events) else {
        panic!("expected a challenge");
    };
    assert_eq!(message, "!vm auth eek foxgoddess vm btw");
    let Event::LoggedIn { token } = next(&events) else {
        panic!("expected a login");
    };
    assert_eq!(token, "valid");
    for control in Control::ALL {
        commands.send(Command::Control(control)).ok().unwrap();
    }
    thread::sleep(Duration::from_millis(400));
    drop(commands);
    assert!(matches!(next(&events), Event::Disconnected(_)));
    server.join().unwrap();
    assert_eq!(
        log.lock().unwrap().commands,
        ["auth", "run 0", "halt 0", "restart 0", "clear 0", "ident"]
    );
}

#[test]
fn logs_in_with_a_token_or_falls_back_to_chat() {
    for (token, challenged) in [("valid", false), ("expired", true)] {
        let (endpoint, _, server) = serve(Behaviour::default());
        let (commands, events) = connect(endpoint, Some(token.to_owned()), timing());
        if challenged {
            assert!(matches!(next(&events), Event::Challenge(_)));
        }
        assert!(matches!(next(&events), Event::LoggedIn { .. }));
        drop(commands);
        server.join().unwrap();
    }
}

#[test]
fn attempts_tls() {
    use std::io::Read as _;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("wss://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut start = [0];
        stream.read_exact(&mut start).unwrap();
        start[0]
    });
    let (_commands, events) = connect(endpoint, None, timing());
    let Event::Disconnected(error) = next(&events) else {
        panic!("expected a failure");
    };
    assert!(error.starts_with("Could not connect"), "{error}");
    assert_eq!(server.join().unwrap(), 0x16, "a TLS handshake record");
}

#[test]
fn reports_an_unreachable_server() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (_commands, events) = connect(format!("ws://127.0.0.1:{port}/"), None, timing());
    let Event::Disconnected(error) = next(&events) else {
        panic!("expected a failure");
    };
    assert!(error.starts_with("Could not connect"), "{error}");
}

#[test]
fn uploads_programs() {
    let example = waveasm::assemble(include_str!("../../../examples/banks.w2s")).unwrap();
    thread::scope(|scope| {
        scope.spawn(|| assert_uploads(&program(&[]), Behaviour::default()));
        scope.spawn(|| assert_uploads(&example, Behaviour::default()));
        // The first bank and the last, one full and one not.
        scope
            .spawn(|| assert_uploads(&program(&[(0x10, 512), (0x10f, 130)]), Behaviour::default()));
        scope.spawn(|| {
            let lossy = Behaviour {
                drops_replies: true,
                ..Default::default()
            };
            assert_uploads(&program(&[(0x11, 512)]), lossy);
        });
    });
}

#[test]
fn failed_uploads_leave_the_core_halted() {
    let banked = program(&[(0x12, 10)]);
    let frozen = Behaviour {
        frozen: true,
        ..Default::default()
    };
    let short = Timing {
        step: Duration::from_millis(200),
        ..timing()
    };
    let (_, end, log) = upload(frozen, short, &banked);
    let Event::UploadFailed(error) = end else {
        panic!("expected a failure");
    };
    assert!(error.contains("bank 0x0012"), "{error}");
    assert!(!log.lock().unwrap().running);

    let corrupts = Behaviour {
        corrupts: true,
        ..Default::default()
    };
    let (_, end, log) = upload(corrupts, timing(), &program(&[]));
    let Event::UploadFailed(error) = end else {
        panic!("expected a failure");
    };
    assert!(error.contains("doesn't match"), "{error}");
    let log = log.lock().unwrap();
    assert!(!log.running && log.at_run.is_none());
}

#[test]
fn a_disconnect_interrupts_an_upload() {
    let closes = Behaviour {
        closes_on_run: Some(3),
        ..Default::default()
    };
    let (_, end, _) = upload(closes, timing(), &program(&[(0x10, 512)]));
    let Event::Disconnected(error) = end else {
        panic!("expected a disconnect");
    };
    assert!(error.starts_with("Upload interrupted."), "{error}");
}

#[test]
fn an_invalid_program_sends_nothing() {
    let (_, end, log) = upload(Behaviour::default(), timing(), &program(&[(0x10, 513)]));
    assert!(matches!(end, Event::UploadFailed(_)));
    assert_eq!(log.lock().unwrap().commands, ["token valid", "halt 0"]);
}

#[test]
fn the_shim_changes_only_its_target() {
    let shim = waveasm::assemble(SHIM).unwrap().code;
    assert!(shim.len() <= usize::from(CHUNK_START - CODE_START));
    for bank in [0x10, 0x10f] {
        for part in 0..MEM_BLOCK_WORDS / CHUNK_WORDS {
            let mut vm = SimulationVM::new();
            let user = vm.make_user(USER_ID);
            for (offset, &word) in shim.iter().enumerate() {
                user.write_priv(0, CODE_START + offset as u16, word);
            }
            for offset in 0..CHUNK_WORDS as u16 {
                user.write_priv(0, CHUNK_START + offset, 0x5500 + offset);
            }
            let start = part * CHUNK_WORDS;
            let input = shim_input(bank, MEM_PRIV_NVT_END + start as u16, 7);
            for (offset, word) in input.into_iter().enumerate() {
                user.write_priv(0, SHIM_INPUT + offset as u16, word);
            }
            let before = Snapshot::take(user);
            vm.user_run(USER_ID);
            for _ in 0..40 {
                vm.tick(168);
            }
            let user = vm.make_user(USER_ID);
            assert!(!user.proc.is_running);
            assert_eq!(user.read_priv(0, 0x38), 7);
            let after = Snapshot::take(user);
            let code = usize::from(CODE_START);
            assert_eq!(after.unbanked[code..], before.unbanked[code..]);
            let index = usize::from(bank) - MEM_BLOCK_START;
            assert_eq!(after.banks.len(), index + 1);
            for (block, words) in after.banks.iter().enumerate() {
                for (offset, &word) in words.iter().enumerate() {
                    let copied = block == index && (start..start + CHUNK_WORDS).contains(&offset);
                    let expected = if copied {
                        0x5500 + (offset - start) as u16
                    } else {
                        0
                    };
                    assert_eq!(word, expected, "bank {block} word {offset}");
                }
            }
        }
    }
}

#[test]
fn commands_stay_out_of_the_bank_window() {
    assert_eq!(write_command(0, &[0x12, 0xabcd]).unwrap(), "w 0 0012abcd");
    assert_eq!(write_command(0x40, &[1]).unwrap(), "w 0 40ᚢ0001");
    assert!(write_command(0xff, &[1]).is_ok());
    assert!(write_command(0xff, &[1, 2]).is_err());
    assert!(write_command(0x100, &[1]).is_err());
    assert_eq!(read_command(0x40, 192).unwrap(), "r 0 40 c0");
    assert!(read_command(0x40, 193).is_err());
}

#[test]
fn replies_are_parsed_strictly() {
    for text in [
        "OK> !vm auth one two three",
        "OK> !vm auth one two three four five",
        "OK> !vm clear one two three four",
        "OK> !vm auth one two three !vm",
        "authed 1 bad\"token",
        "authed 1",
        "NACK",
    ] {
        assert_eq!(parse_text(text), Reply::Other, "{text}");
    }
    assert_eq!(parse_binary(&[8, 0, b'H', 1]), Reply::Other);
    assert_eq!(parse_binary(&[9, 0, 1, 2, 3]), Reply::Other);
    assert_eq!(parse_binary(&[9, 0, 1, 2]), Reply::Memory(vec![0x201]));
    assert_eq!(parse_binary(&[]), Reply::Other);
}
