//! Talks to the public VM: logging in through Twitch chat, controlling the user's main
//! core, and uploading programs to it.

use std::{
    fmt::Write as _,
    io::ErrorKind,
    net::{TcpStream, ToSocketAddrs as _},
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
    thread,
    time::{Duration, Instant},
};

use tungstenite::{HandshakeError, Message, WebSocket, http::Uri, stream::MaybeTlsStream};
use waveasm::AssembledProgram;

use super::{CODE_START, session, validate_program};
use crate::meivm2::{MEM_BLOCK_WORDS, MEM_PRIV_NVT_END};

pub(super) const ENDPOINT: &str = "wss://eciv.net/wave_api";

const SHIM: &str = include_str!("bank_shim.w2s");
/// Where the shim reads from, and how much it copies.
const CHUNK_START: u16 = 0x0080;
const CHUNK_WORDS: usize = (MEM_PRIV_NVT_END - CHUNK_START) as usize;
const SHIM_INPUT: u16 = 0x0020;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a read may block, and so how long a command may wait to be sent.
const READ_TIMEOUT: Duration = Duration::from_millis(20);
const PING_AFTER: Duration = Duration::from_secs(30);
const DEAD_AFTER: Duration = Duration::from_secs(75);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Run,
    Halt,
    SoftReset,
    FullClear,
    Ident,
}

impl Control {
    pub(super) const ALL: [Self; 5] = [
        Self::Run,
        Self::Halt,
        Self::SoftReset,
        Self::FullClear,
        Self::Ident,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Run => "Run",
            Self::Halt => "Halt",
            Self::SoftReset => "Soft Reset",
            Self::FullClear => "Full Clear",
            Self::Ident => "Ident",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Run => "run 0",
            Self::Halt => "halt 0",
            Self::SoftReset => "restart 0",
            Self::FullClear => "clear 0",
            Self::Ident => "ident",
        }
    }
}

pub(super) enum Command {
    Control(Control),
    Upload(Box<AssembledProgram>),
}

/// Has no `Debug`, so that the token can't be printed by accident.
pub(super) enum Event {
    /// The message to post in chat. Any token which was sent has been rejected.
    Challenge(String),
    LoggedIn {
        token: String,
    },
    /// How many banks are written, and out of how many.
    Progress(usize, usize),
    Uploaded,
    UploadFailed(String),
    /// Always the last event.
    Disconnected(String),
}

/// How long to wait for the server during an upload.
#[derive(Clone, Copy)]
pub(super) struct Timing {
    /// Before asking again.
    reply: Duration,
    /// Before giving up on a step.
    step: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            reply: Duration::from_millis(750),
            step: Duration::from_secs(5),
        }
    }
}

/// Connects on another thread, which ends once the returned sender is dropped.
pub(super) fn connect(
    endpoint: String,
    token: Option<String>,
    timing: Timing,
) -> (Sender<Command>, async_channel::Receiver<Event>) {
    let (command_tx, command_rx) = channel();
    let (event_tx, event_rx) = async_channel::unbounded();
    let events = event_tx.clone();
    let spawned = thread::Builder::new()
        .name("public-vm".to_owned())
        .spawn(move || {
            let reason = match Client::open(&endpoint, command_rx, events.clone(), timing) {
                Ok(mut client) => match client.serve(token) {
                    Ok(()) => "Disconnected from the public VM.".to_owned(),
                    Err(error) => error,
                },
                Err(error) => error,
            };
            let _ = events.try_send(Event::Disconnected(reason));
        });
    if let Err(error) = spawned {
        let _ = event_tx.try_send(Event::Disconnected(format!(
            "Could not start the connection: {error}"
        )));
    }
    (command_tx, event_rx)
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Challenge(String),
    LoggedIn(String),
    State { running: bool, done: u16 },
    Memory(Vec<u16>),
    Other,
}

fn parse_text(text: &str) -> Reply {
    let words: Vec<_> = text.split_ascii_whitespace().collect();
    match words[..] {
        // The user is asked to post this under their own name, so take nothing else.
        ["OK>", "!vm", "auth", ref phrase @ ..]
            if phrase.len() == 4
                && phrase.iter().all(|word| {
                    word.len() <= 32 && word.bytes().all(|byte| byte.is_ascii_lowercase())
                }) =>
        {
            Reply::Challenge(format!("!vm auth {}", phrase.join(" ")))
        }
        ["authed", _, token] if session::is_token(token) => Reply::LoggedIn(token.to_owned()),
        _ => Reply::Other,
    }
}

fn parse_binary(data: &[u8]) -> Reply {
    match data {
        // The registers follow eight constant registers.
        [8, 0, state @ (b'R' | b'H'), registers @ ..] => {
            const DONE: usize = (8 + 6) * 8;
            let Some(&[low, high]) = registers.get(DONE..DONE + 2) else {
                return Reply::Other;
            };
            Reply::State {
                running: *state == b'R',
                done: u16::from_le_bytes([low, high]),
            }
        }
        [9, 0, words @ ..] if words.len() % 2 == 0 => Reply::Memory(
            words
                .as_chunks()
                .0
                .iter()
                .map(|word| u16::from_le_bytes(*word))
                .collect(),
        ),
        _ => Reply::Other,
    }
}

/// Checks that remote access stays out of the bank window. The server indexes the user's
/// banks without checking that they exist, so touching a missing one crashes it for
/// everyone. Stores by the core itself create the bank.
fn check_range(address: u16, count: usize) -> Result<(), String> {
    if usize::from(address) + count > usize::from(MEM_PRIV_NVT_END) {
        return Err(format!(
            "Refused to access {count} words at 0x{address:04X}, outside of unbanked memory."
        ));
    }
    Ok(())
}

fn write_command(address: u16, words: &[u16]) -> Result<String, String> {
    check_range(address, words.len())?;
    let mut command = "w 0 ".to_owned();
    // The server takes an offset of zero as one.
    if address != 0 {
        let _ = write!(command, "{address:x}ᚢ");
    }
    for word in words {
        let _ = write!(command, "{word:04x}");
    }
    Ok(command)
}

fn read_command(address: u16, count: usize) -> Result<String, String> {
    check_range(address, count)?;
    Ok(format!("r 0 {address:x} {count:x}"))
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

struct Client {
    socket: Socket,
    commands: Receiver<Command>,
    events: async_channel::Sender<Event>,
    timing: Timing,
    last_heard: Instant,
    last_ping: Instant,
}

/// Why an upload stopped.
enum UploadError {
    Failed(String),
    /// The connection is of no more use.
    Lost(String),
}

impl Client {
    fn open(
        endpoint: &str,
        commands: Receiver<Command>,
        events: async_channel::Sender<Event>,
        timing: Timing,
    ) -> Result<Self, String> {
        let failed =
            |error: &dyn std::fmt::Display| format!("Could not connect to the public VM: {error}");
        let uri: Uri = endpoint.parse().map_err(|error| failed(&error))?;
        let host = uri.host().ok_or_else(|| failed(&"invalid address"))?;
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("wss") => 443,
            _ => 80,
        });
        let addresses = (host, port)
            .to_socket_addrs()
            .map_err(|error| failed(&error))?;
        let mut result = Err(failed(&"the server has no address"));
        for address in addresses {
            result = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
                .map_err(|error| failed(&error));
            if result.is_ok() {
                break;
            }
        }
        let stream = result?;
        // Rustls panics without a provider. This fails if there already is one, which is fine.
        // Ring is deprecated for lacking post-quantum algorithms, but its replacement needs a
        // large C library.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let control = stream.try_clone().map_err(|error| failed(&error))?;
        control
            .set_nodelay(true)
            .and_then(|()| control.set_write_timeout(Some(CONNECT_TIMEOUT)))
            .and_then(|()| control.set_read_timeout(Some(CONNECT_TIMEOUT)))
            .map_err(|error| failed(&error))?;
        let (socket, _) =
            tungstenite::client_tls(endpoint, stream).map_err(|error| match error {
                HandshakeError::Failure(error) => failed(&error),
                HandshakeError::Interrupted(_) => failed(&"the server did not answer in time"),
            })?;
        control
            .set_read_timeout(Some(READ_TIMEOUT))
            .map_err(|error| failed(&error))?;
        Ok(Self {
            socket,
            commands,
            events,
            timing,
            last_heard: Instant::now(),
            last_ping: Instant::now(),
        })
    }

    fn serve(&mut self, token: Option<String>) -> Result<(), String> {
        self.send(match token {
            Some(token) => format!("token {token}"),
            None => "auth".to_owned(),
        })?;
        let mut logged_in = false;
        loop {
            match self.commands.try_recv() {
                Ok(_) if !logged_in => {}
                Ok(Command::Control(control)) => self.send(control.command().to_owned())?,
                Ok(Command::Upload(program)) => match self.upload(&program) {
                    Ok(()) => self.emit(Event::Uploaded),
                    Err(UploadError::Failed(error)) => {
                        let error = match self.send(Control::Halt.command().to_owned()) {
                            Ok(()) => error,
                            Err(_) => format!("{error} The core could not be halted."),
                        };
                        self.emit(Event::UploadFailed(error));
                    }
                    Err(UploadError::Lost(error)) => {
                        return Err(format!("Upload interrupted. {error}"));
                    }
                },
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    let _ = self.socket.close(None);
                    let _ = self.socket.flush();
                    return Ok(());
                }
            }
            match self.receive()? {
                Some(Reply::Challenge(message)) if !logged_in => {
                    self.emit(Event::Challenge(message));
                }
                Some(Reply::LoggedIn(token)) => {
                    logged_in = true;
                    self.emit(Event::LoggedIn { token });
                }
                _ => {}
            }
        }
    }

    fn emit(&self, event: Event) {
        let _ = self.events.try_send(event);
    }

    fn send(&mut self, command: String) -> Result<(), String> {
        self.socket.send(Message::text(command)).map_err(lost)
    }

    /// Waits up to [`READ_TIMEOUT`] for a message.
    fn receive(&mut self) -> Result<Option<Reply>, String> {
        match self.socket.read() {
            Ok(message) => {
                self.last_heard = Instant::now();
                Ok(match message {
                    Message::Text(text) => Some(parse_text(&text)),
                    Message::Binary(data) => Some(parse_binary(&data)),
                    _ => None,
                })
            }
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                if self.last_heard.elapsed() > DEAD_AFTER {
                    return Err("The public VM stopped answering.".to_owned());
                }
                if self.last_heard.max(self.last_ping).elapsed() > PING_AFTER {
                    self.last_ping = Instant::now();
                    self.socket
                        .send(Message::Ping(Default::default()))
                        .map_err(lost)?;
                }
                Ok(None)
            }
            Err(error) => Err(lost(error)),
        }
    }

    /// Repeats a request until `accept` takes a reply, as the server drops replies when busy.
    fn request<T>(
        &mut self,
        command: &str,
        accept: impl Fn(Reply) -> Option<T>,
    ) -> Result<Option<T>, UploadError> {
        let deadline = Instant::now() + self.timing.step;
        while Instant::now() < deadline {
            self.send(command.to_owned()).map_err(UploadError::Lost)?;
            let retry = deadline.min(Instant::now() + self.timing.reply);
            while Instant::now() < retry {
                match self.receive().map_err(UploadError::Lost)? {
                    None | Some(Reply::Other) => {}
                    Some(reply) => {
                        if let Some(value) = accept(reply) {
                            return Ok(Some(value));
                        }
                        // An answer, but not the one hoped for: ask again shortly.
                        thread::sleep(READ_TIMEOUT);
                        break;
                    }
                }
            }
        }
        Ok(None)
    }

    fn upload(&mut self, program: &AssembledProgram) -> Result<(), UploadError> {
        use UploadError::{Failed, Lost};

        validate_program(program).map_err(Failed)?;
        let shim = waveasm::assemble(SHIM)
            .map_err(|error| Failed(format!("Could not assemble the bank loader: {error}")))?
            .code;
        if shim.len() > usize::from(CHUNK_START - CODE_START) {
            return Err(Failed("The bank loader is too large.".to_owned()));
        }

        // Besides halting the core, this lifts any protection set by the last program.
        self.send(Control::FullClear.command().to_owned())
            .map_err(Lost)?;
        if !program.banks.is_empty() {
            self.write(CODE_START, &shim)?;
            self.emit(Event::Progress(0, program.banks.len()));
        }
        let mut sequence = 0;
        for (index, (&bank, words)) in program.banks.iter().enumerate() {
            let mut contents = words.clone();
            contents.resize(MEM_BLOCK_WORDS, 0);
            for (part, chunk) in contents.chunks(CHUNK_WORDS).enumerate() {
                sequence += 1;
                let target = MEM_PRIV_NVT_END + (part * CHUNK_WORDS) as u16;
                self.write(CHUNK_START, chunk)?;
                self.write(SHIM_INPUT, &shim_input(bank, target, sequence))?;
                for control in [Control::SoftReset, Control::Run] {
                    self.send(control.command().to_owned()).map_err(Lost)?;
                }
                self.request("sta 0", |reply| {
                    (reply
                        == Reply::State {
                            running: false,
                            done: sequence,
                        })
                    .then_some(())
                })?
                .ok_or_else(|| {
                    Failed(format!(
                        "Upload failed: bank 0x{bank:04X} was not confirmed in time."
                    ))
                })?;
            }
            self.emit(Event::Progress(index + 1, program.banks.len()));
        }

        // Back to the default registers, and no bank selected.
        self.send(Control::FullClear.command().to_owned())
            .map_err(Lost)?;
        self.write(0, &program.memory)?;
        self.write(CODE_START, &program.code)?;
        let expected = expected_private_memory(program);
        let command = read_command(CODE_START, expected.len()).map_err(Failed)?;
        let matches = self
            .request(&command, |reply| match reply {
                Reply::Memory(words) if words.len() == expected.len() => Some(words == expected),
                _ => None,
            })?
            .ok_or_else(|| {
                Failed("Upload failed: the program was not confirmed in time.".into())
            })?;
        if !matches {
            return Err(Failed(
                "Upload failed: the public VM's memory doesn't match the program.".to_owned(),
            ));
        }
        for control in [Control::SoftReset, Control::Run] {
            self.send(control.command().to_owned()).map_err(Lost)?;
        }
        Ok(())
    }

    fn write(&mut self, address: u16, words: &[u16]) -> Result<(), UploadError> {
        if words.is_empty() {
            return Ok(());
        }
        let command = write_command(address, words).map_err(UploadError::Failed)?;
        self.send(command).map_err(UploadError::Lost)
    }
}

/// The registers r0 to r2, which each hold four words.
fn shim_input(bank: u16, target: u16, sequence: u16) -> [u16; 12] {
    [bank, 0, 0, 0, target, 0, 0, 0, sequence, 0, 0, 0]
}

/// The unbanked program memory after an upload.
fn expected_private_memory(program: &AssembledProgram) -> Vec<u16> {
    let start = usize::from(CODE_START);
    let mut words = vec![0; usize::from(MEM_PRIV_NVT_END) - start];
    let memory = program.memory.get(start..).unwrap_or_default();
    for section in [memory, &program.code] {
        words[..section.len()].copy_from_slice(section);
    }
    words
}

fn lost(error: tungstenite::Error) -> String {
    match error {
        // Also what happens when the account logs in elsewhere.
        tungstenite::Error::ConnectionClosed
        | tungstenite::Error::AlreadyClosed
        | tungstenite::Error::Protocol(_) => {
            "The public VM closed the connection. Another login may have replaced this one."
                .to_owned()
        }
        error => format!("Lost the connection to the public VM: {error}"),
    }
}

#[cfg(test)]
mod tests;
