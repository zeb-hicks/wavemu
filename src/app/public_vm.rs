//! The app's side of the connection to the public VM.

use std::{path::PathBuf, sync::mpsc::Sender};

use gpui_kit::{Context, Task};

use super::{
    WaveApp,
    remote::{self, Command, Control, Event},
    session,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Connection {
    Offline,
    Connecting,
    /// Waiting for the user to post this message in chat.
    Challenged(String),
    LoggedIn,
}

pub(super) struct PublicVm {
    pub(super) connection: Connection,
    /// How many banks are written and out of how many, while uploading.
    pub(super) upload: Option<(usize, usize)>,
    /// Dropping this disconnects.
    pub(super) commands: Option<Sender<Command>>,
    pub(super) session_path: Option<PathBuf>,
    /// Replacing this ignores any events left from the previous connection.
    events: Option<Task<()>>,
}

impl PublicVm {
    pub(super) fn new() -> Self {
        Self {
            connection: Connection::Offline,
            upload: None,
            commands: None,
            session_path: if cfg!(test) {
                None
            } else {
                session::path().ok()
            },
            events: None,
        }
    }

    /// Whether the user's core can be controlled now.
    pub(super) fn is_ready(&self) -> bool {
        self.connection == Connection::LoggedIn && self.upload.is_none()
    }

    fn disconnect(&mut self) {
        self.connection = Connection::Offline;
        self.upload = None;
        self.commands = None;
    }
}

impl WaveApp {
    pub(super) fn log_in(&mut self, cx: &mut Context<Self>) {
        if self.public_vm.connection != Connection::Offline {
            return;
        }
        let token = match self.public_vm.session_path.as_deref().map(session::read) {
            Some(Ok(token)) => token,
            Some(Err(error)) => {
                self.set_status(error);
                None
            }
            None => None,
        };
        let (commands, events) =
            remote::connect(remote::ENDPOINT.to_owned(), token, Default::default());
        self.public_vm.connection = Connection::Connecting;
        self.public_vm.commands = Some(commands);
        self.public_vm.events = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this
                    .update(cx, |this, cx| this.handle_public_vm_event(event, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| this.public_vm_events_ended(cx));
        }));
        self.set_status("Connecting to the public VM.".to_owned());
        cx.notify();
    }

    pub(super) fn cancel_log_in(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.public_vm.connection,
            Connection::Connecting | Connection::Challenged(_)
        ) {
            self.public_vm.events = None;
            self.public_vm.disconnect();
            self.set_status("Login cancelled.".to_owned());
            cx.notify();
        }
    }

    /// Disconnects and forgets the token, which the server has no way to revoke.
    pub(super) fn log_out(&mut self, cx: &mut Context<Self>) {
        if !self.public_vm.is_ready() {
            return;
        }
        self.public_vm.events = None;
        self.public_vm.disconnect();
        if self.forget_session() {
            self.set_status("Logged out of the public VM.".to_owned());
        }
        cx.notify();
    }

    pub(super) fn control_public_vm(&mut self, control: Control, cx: &mut Context<Self>) {
        if self.public_vm.is_ready() && self.send_to_public_vm(Command::Control(control)) {
            self.set_status(format!("Sent {} to the public VM.", control.label()));
            cx.notify();
        }
    }

    /// Replaces the program on the user's public core with the loaded one, and runs it.
    pub(super) fn upload(&mut self, cx: &mut Context<Self>) {
        if !self.public_vm.is_ready() {
            return;
        }
        if let Some(reason) = self.program_not_current("uploading", cx) {
            self.set_status(reason);
            cx.notify();
            return;
        }
        let Some(program) = self.program.clone() else {
            return;
        };
        let banks = program.banks.len();
        if self.send_to_public_vm(Command::Upload(Box::new(program))) {
            self.public_vm.upload = Some((0, banks));
            self.set_status("Uploading to the public VM.".to_owned());
        }
        cx.notify();
    }

    fn send_to_public_vm(&mut self, command: Command) -> bool {
        // If the thread has ended, its last event is about to say why.
        self.public_vm
            .commands
            .as_ref()
            .is_some_and(|commands| commands.send(command).is_ok())
    }

    /// Returns whether it succeeded, after reporting any error.
    fn forget_session(&mut self) -> bool {
        let result = self
            .public_vm
            .session_path
            .as_deref()
            .map_or(Ok(()), session::delete);
        if let Err(error) = &result {
            self.set_status(error.clone());
        }
        result.is_ok()
    }

    /// The connection's thread says goodbye before it ends, unless it panicked.
    pub(super) fn public_vm_events_ended(&mut self, cx: &mut Context<Self>) {
        if self.public_vm.connection != Connection::Offline {
            let reason = "The connection to the public VM ended unexpectedly.".to_owned();
            self.handle_public_vm_event(Event::Disconnected(reason), cx);
        }
    }

    pub(super) fn handle_public_vm_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Challenge(message) => {
                self.forget_session();
                self.public_vm.connection = Connection::Challenged(message);
                self.set_status("Post the login message in Twitch chat to continue.".to_owned());
            }
            Event::LoggedIn { token } => {
                self.public_vm.connection = Connection::LoggedIn;
                self.set_status("Logged in to the public VM.".to_owned());
                if let Some(path) = &self.public_vm.session_path
                    && let Err(error) = session::write(path, &token)
                {
                    self.set_status(error);
                }
            }
            Event::Progress(done, total) => self.public_vm.upload = Some((done, total)),
            Event::Uploaded => {
                self.public_vm.upload = None;
                self.set_status("Uploaded the program and ran it on the public VM.".to_owned());
            }
            Event::UploadFailed(error) => {
                self.public_vm.upload = None;
                self.set_status(error);
            }
            Event::Disconnected(reason) => {
                self.public_vm.disconnect();
                self.set_status(reason);
            }
        }
        cx.notify();
    }
}
