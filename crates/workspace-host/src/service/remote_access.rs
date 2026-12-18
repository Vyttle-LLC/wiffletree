//! The actor's side of remote access: the host's own remote-access commands, and what paired
//! devices' connections send, checked against each device's level in the store.
use super::control::{Asked, CLOSED, Refused};
use super::{Actor, Event, Reply};
use crate::control::class::{Class, control_class};
use crate::host_files::{self, Reader};
use crate::remote::{DeviceConnection, RefusalCode, ToActor, access};
use crate::terminal::Unsaved;
use crate::*;
use std::sync::Arc;

/// The most places one `ResolvePaths` of a device's looks in, each reference in each base: about
/// a second's work, and more than the longest request the app sends.
const MAX_DEVICE_PATHS: usize = 250_000;

/// An answer the app acts on is one of these and nothing more, so that no device's name makes
/// another answer look like it. Why it failed is for the log.
fn answered_whole(error: anyhow::Error) -> anyhow::Error {
    let told = error.to_string();
    let whole = [CONTROL_NOT_STORED, ACCESS_NOT_SAVED, HOST_KEY_UNREAD];
    match whole.into_iter().find(|whole| *whole == told) {
        Some(whole) => {
            eprintln!("Remote access: {error:#}");
            anyhow::anyhow!(whole)
        }
        None => error,
    }
}

impl Actor {
    /// Runs a remote-access command from the host itself.
    pub(super) fn remote_access(&mut self, command: &Command) -> Result<Value> {
        self.wait_briefly();
        let answer = self.run_remote_access(command);
        self.wait_as_usual();
        match command.is_control_access() {
            true => answer.map_err(answered_whole),
            false => answer,
        }
    }

    fn run_remote_access(&mut self, command: &Command) -> Result<Value> {
        match command {
            Command::RemoteAccess => {}
            Command::SetRemoteAccess { enabled } => {
                if !enabled {
                    self.end_all_terminals();
                    self.end_all_control();
                    self.remote.apply(false);
                }
                let mut settings = self.host.settings();
                settings.remote_access = *enabled;
                self.host.save_settings(&settings)?;
                self.apply_remote_access(*enabled);
            }
            Command::OpenPairing => self.remote.open_pairing()?,
            Command::CancelPairing => self.remote.close_pairing(),
            Command::PairingQr => return Ok(serde_json::to_value(self.remote.pairing_qr()?)?),
            Command::DismissPairedNotice { device_id } => {
                self.host.dismiss_paired_notice(device_id)?
            }
            Command::SetDeviceLevel { device_id, level } => {
                // What is in memory goes first, so that nothing the store does keeps it.
                let lowered = *level == AccessLevel::ViewOnly;
                let ended = lowered && self.end_device(device_id);
                if lowered {
                    self.end_control(device_id);
                }
                self.remote.close_device(device_id);
                let (mut forgotten, mut taken) = (Ok(()), Ok(()));
                if lowered {
                    self.read_key_for_control();
                    forgotten = self.forget_device(device_id, None, ended).1;
                    taken = (self.take_all_control(device_id)).map_err(answered_whole);
                }
                let set = self.host.set_device_level(device_id, *level);
                let saved = self.row_saved(device_id, &set);
                // Raising it takes nothing away. It drops what lowering it left, and a removal,
                // which would undo it.
                if lowered || saved {
                    self.saved(Unsaved::Level(device_id.clone()), saved);
                }
                if !lowered && saved {
                    self.saved(Unsaved::Row(device_id.clone()), true);
                }
                // Naming what failed only where that leaves something refused in memory.
                match set {
                    Err(error) if lowered && !saved => {
                        return Err(answered_whole(error.context(ACCESS_NOT_SAVED)));
                    }
                    // The row is gone, but not what stood beside it.
                    Err(error) => return taken.and(Err(error)),
                    // Terminal's says which table it was, and Control's is told apart as a whole.
                    Ok(()) => taken.and(forgotten)?,
                }
            }
            Command::RemoveDevice { device_id } => {
                let ended = self.end_device(device_id);
                self.end_control(device_id);
                self.remote.close_device(device_id);
                self.read_key_for_control();
                // With the row removed, what became of these does not matter.
                let _ = self.forget_device(device_id, None, ended);
                let taken = (self.take_all_control(device_id)).map_err(answered_whole);
                let removed = self
                    .with_switch(|store, seal| store.remove_device_and_control(device_id, seal));
                let saved = self.row_saved(device_id, &removed);
                self.saved(Unsaved::Row(device_id.clone()), saved);
                match removed {
                    Err(error) if !saved => {
                        return Err(answered_whole(error.context(ACCESS_NOT_SAVED)));
                    }
                    // The row is gone, but not what stood beside it.
                    Err(error) => return taken.and(Err(error)),
                    Ok(()) => self.saved_with_row(device_id),
                }
            }
            command if command.is_control_access() => return self.control_access_command(command),
            command => return self.terminal_access_command(command),
        }
        Ok(serde_json::to_value(self.remote_state()?)?)
    }

    /// Listens, or stops. What the switch of Face ID for Control is has to be known first, so the
    /// key it listens with is the one read here, with the switch's row.
    pub(super) fn apply_remote_access(&mut self, enabled: bool) {
        match enabled.then(|| self.read_host_key()) {
            Some(Err(error)) => self.remote.cannot_listen(&error),
            Some(Ok(_)) | None => self.remote.apply(enabled),
        }
    }

    pub(super) fn remote_state(&self) -> Result<RemoteAccess> {
        let connected = self.remote.connected();
        let devices = self.host.devices()?.into_iter().map(|device| PairedDevice {
            connected: connected.contains(&device.id),
            id: device.id,
            name: device.name,
            level: device.level,
            paired_at: device.paired_at,
            last_connected_at: device.last_connected_at,
        });
        let enabled = self.host.settings().remote_access;
        Ok(RemoteAccess {
            enabled,
            host_name: self.remote.name().into(),
            host_id: self.remote.host_id(),
            addresses: if enabled {
                crate::remote::addresses()
            } else {
                vec![]
            },
            port: self.remote.port(),
            error: self.remote.error(),
            pairing: self.remote.pairing(),
            devices: devices.collect(),
        })
    }

    /// Handles what a device's connection sent. Returns the command to run as the host's own
    /// once the device's level allows it; everything else is answered here.
    pub(super) fn remote_message(&mut self, message: ToActor) -> Option<Event> {
        self.wait_briefly();
        let command = self.run_remote_message(message);
        self.wait_as_usual();
        command
    }

    fn run_remote_message(&mut self, message: ToActor) -> Option<Event> {
        match message {
            ToActor::Command {
                connection,
                command,
                reply,
                sent,
                code,
            } => self.device_command(connection, command, reply, sent, code),
            ToActor::Closed { connection } => {
                self.control_connection_closed(connection);
                self.connection_closed(connection);
                None
            }
            ToActor::TerminalStarted { terminal, shell } => {
                self.terminal_started(&terminal, shell);
                None
            }
            ToActor::TerminalExited {
                terminal,
                exit_status,
            } => {
                self.terminal_exited(&terminal, exit_status);
                None
            }
            ToActor::TerminalTick => {
                self.expire_terminals();
                self.expire_control();
                if self.remote.control.setups.is_empty() {
                    self.terminals.rest();
                }
                None
            }
            ToActor::Authenticate {
                device,
                signed,
                signature,
                reply,
            } => {
                // A removal the store refused counts all the same, before the store is asked.
                if self.terminals.denies_row(&device) {
                    let _ = reply.try_send(None);
                    return None;
                }
                // Unanswered when the store cannot be read, so the device tries again rather
                // than being told it is unpaired. So it is when the stored key is not the one
                // its id is made from: something else put it there.
                let Ok(stored) = self.host.device(&device) else {
                    return None;
                };
                if (stored.as_ref())
                    .is_some_and(|stored| pairing::key_id(&stored.public_key) != device)
                {
                    return None;
                }
                let level = stored.and_then(|stored| {
                    let signed = pairing::verify(&stored.public_key, &signed, &signature);
                    signed.then(|| self.terminals.level_of(&stored))
                });
                // Clients are told once the connection has signed in.
                if level.is_some() {
                    let _ = self.host.device_connected(&device, now());
                }
                let _ = reply.try_send(level);
                None
            }
            ToActor::Paired {
                key,
                name,
                by_qr,
                reply,
            } => {
                // The exchange has taken its pairing mode already; one opened since stays open.
                // A device paired again starts anew, so what it had of terminals goes.
                // So does its Control key, with its code, and its exemption.
                let id = pairing::key_id(&key);
                self.end_control(&id);
                let (_, forgotten) = self.turn_terminal_off(&id, None);
                let forgotten = forgotten.and(self.take_all_control(&id));
                let stored = forgotten.and_then(|()| {
                    self.with_switch(|store, seal| {
                        store.add_device_and_control(&key, &name, now(), seal)
                    })
                });
                let stored = stored.and_then(|device| {
                    // A row of its own from now, whatever was to become of the last.
                    self.saved(Unsaved::Row(device.id.clone()), true);
                    self.saved(Unsaved::Level(device.id.clone()), true);
                    if by_qr {
                        self.host.note_paired(&device.id)?;
                    }
                    Ok(device)
                });
                self.remote.refresh();
                self.state_changed();
                let _ = reply.try_send(stored.map(|_| ()).map_err(|e| format!("{e:#}")));
                None
            }
            // `process` deletes expired uploads before every event.
            ToActor::Tick => None,
            ToActor::Changed => {
                self.remote.refresh();
                self.state_changed();
                None
            }
        }
    }

    fn device_command(
        &mut self,
        connection: Arc<DeviceConnection>,
        command: Command,
        reply: Reply,
        sent: async_channel::Receiver<()>,
        code: RefusalCode,
    ) -> Option<Event> {
        let refuse = |refused: Refused| {
            if let Some(refusal) = refused.code {
                let _ = code.set(refusal);
            }
            let _ = reply.try_send(Err(refused.error));
        };
        // Whatever becomes of the command, its nonce is spent.
        let nonce_spent = self.spend_control_nonce(&connection, &command);
        if command.is_device_terminal()
            && let Err(refusal) = self.terminals.refuse_if_off(&command)
        {
            let _ = reply.try_send(Err(refusal.to_string()));
            return None;
        }
        let device = &connection.device;
        // A removal the store refused counts all the same, before the store is asked.
        if self.terminals.denies_row(device) {
            self.remote.close_device(device);
            let _ = reply.try_send(Err(UNPAIRED.into()));
            return None;
        }
        let stored = match self.host.device(device) {
            Ok(Some(stored)) => stored,
            Ok(None) => {
                // Removed while connected: its connections close now if they have not, and what
                // it has of terminals goes if the host did not remove it.
                self.end_control(device);
                if let Err(error) = self.turn_terminal_off(device, None).1 {
                    eprintln!("Turning off the Terminal of a removed device: {error:#}");
                }
                self.remote.close_device(device);
                let _ = reply.try_send(Err(UNPAIRED.into()));
                return None;
            }
            Err(error) => {
                self.end_own_terminals(device, &command);
                self.end_own_control(&connection, &command);
                let _ = reply.try_send(Err(format!("{error:#}")));
                return None;
            }
        };
        let level = self.terminals.level_of(&stored);
        if let Err(refusal) = access::check(&command, level, self.remote.name()) {
            let _ = reply.try_send(Err(refusal));
            return None;
        }
        if command.is_device_terminal() {
            self.terminal_command(&connection, stored, command, reply, sent);
            return None;
        }
        if command.is_device_control() {
            let answer = self.control_command(Asked {
                connection: &connection,
                device: &stored,
                command,
                nonce_spent,
            });
            match answer {
                Ok(answer) => drop(reply.try_send(Ok(answer))),
                Err(refused) => refuse(refused),
            }
            return None;
        }
        // View only keeps what it has: nothing it may give is a change.
        let required = self.remote.control.switch.required && level == AccessLevel::Control;
        let mut reader = Reader::Device(level);
        match control_class(&command) {
            Class::Check if required => {
                if connection.is_closed() {
                    refuse(anyhow::anyhow!(CLOSED).into());
                    return None;
                }
                if let Err(refused) = self.control_checked(&connection, &stored) {
                    refuse(refused);
                    return None;
                }
            }
            // Never refused with a code, or opening a page could have a device ask for a face.
            Class::ListFolder
                if required && self.control_checked(&connection, &stored).is_err() =>
            {
                reader = Reader::Device(AccessLevel::ViewOnly);
            }
            Class::Check
            | Class::ListFolder
            | Class::Read
            | Class::Terminal
            | Class::Control
            | Class::Refused => {}
        }
        match command {
            Command::ResolvePaths { references, bases }
                if references.len().saturating_mul(bases.len()) > MAX_DEVICE_PATHS =>
            {
                let _ = reply.try_send(Err("Ask for fewer paths at once".into()));
                None
            }
            Command::ResolvePaths { references, bases } => {
                self.files_off_thread(reply, move |roots| {
                    let home = std::env::var_os("HOME").map(PathBuf::from);
                    let resolved = host_files::resolve_paths_within(
                        &roots,
                        &references,
                        &bases,
                        home.as_deref(),
                    );
                    Ok(serde_json::to_value(resolved)?)
                });
                None
            }
            Command::ListFolder { path } => {
                self.files_off_thread(reply, move |roots| {
                    Ok(serde_json::to_value(host_files::list_folder(
                        &roots, &path, reader,
                    )?)?)
                });
                None
            }
            command => Some(Event::Command(command, reply)),
        }
    }

    /// Runs `read` against the host's roots on its own thread.
    fn files_off_thread(
        &self,
        reply: Reply,
        read: impl FnOnce(host_files::Roots) -> Result<Value> + Send + 'static,
    ) {
        match self.host.file_roots() {
            Ok(roots) => {
                std::thread::spawn(move || {
                    let _ = reply.try_send(read(roots).map_err(|e| format!("{e:#}")));
                });
            }
            Err(error) => {
                let _ = reply.try_send(Err(format!("{error:#}")));
            }
        }
    }
}
