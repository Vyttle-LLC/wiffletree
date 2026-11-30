//! The actor's side of remote access: the host's own remote-access commands, and what paired
//! devices' connections send, checked against each device's level in the store.
use super::terminals::NOT_SAVED;
use super::{Actor, Event, Reply};
use crate::host_files::{self, Reader};
use crate::remote::{DeviceConnection, ToActor, access};
use crate::terminal::Unsaved;
use crate::*;
use std::sync::Arc;

/// The most places one `ResolvePaths` of a device's looks in, each reference in each base: about
/// a second's work, and more than the longest request the app sends.
const MAX_DEVICE_PATHS: usize = 250_000;

impl Actor {
    /// Runs a remote-access command from the host itself.
    pub(super) fn remote_access(&mut self, command: &Command) -> Result<Value> {
        self.wait_briefly();
        let answer = self.run_remote_access(command);
        self.wait_as_usual();
        answer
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
                self.remote.apply(*enabled);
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
                let mut forgotten = Ok(());
                if lowered {
                    forgotten = self.forget_device(device_id, None, ended).1;
                    forgotten = forgotten.and(self.take_all_control(device_id));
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
                match lowered && !saved {
                    true => set.context(NOT_SAVED)?,
                    false => set?,
                }
                forgotten?;
            }
            Command::RemoveDevice { device_id } => {
                let ended = self.end_device(device_id);
                self.end_control(device_id);
                self.remote.close_device(device_id);
                let (_, forgotten) = self.forget_device(device_id, None, ended);
                let forgotten = forgotten.and(self.take_all_control(device_id));
                let removed = self.host.remove_device(device_id);
                let saved = self.row_saved(device_id, &removed);
                self.saved(Unsaved::Row(device_id.clone()), saved);
                match saved {
                    true => removed?,
                    false => removed.context(NOT_SAVED)?,
                }
                self.saved_with_row(device_id);
                drop(forgotten);
            }
            command if command.is_control_access() => return self.control_access_command(command),
            command => return self.terminal_access_command(command),
        }
        Ok(serde_json::to_value(self.remote_state()?)?)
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
            } => self.device_command(connection, command, reply, sent),
            ToActor::Closed { connection } => {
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
                // Unanswered when the store cannot be read, so the device tries again rather
                // than being told it is unpaired.
                let Ok(stored) = self.host.device(&device) else {
                    return None;
                };
                let level = stored.and_then(|stored| {
                    pairing::verify(&stored.public_key, &signed, &signature).then_some(stored.level)
                });
                if level.is_some() {
                    let _ = self.host.device_connected(&device, now());
                    self.state_changed();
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
                let stored = forgotten.and_then(|()| self.host.add_device(&key, &name, now()));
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
    ) -> Option<Event> {
        if command.is_device_terminal()
            && let Err(refusal) = self.terminals.refuse_if_off(&command)
        {
            let _ = reply.try_send(Err(refusal.to_string()));
            return None;
        }
        let device = &connection.device;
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
                let _ = reply.try_send(Err(format!("{error:#}")));
                return None;
            }
        };
        let level = stored.level;
        if let Err(refusal) = access::check(&command, level, self.remote.name()) {
            let _ = reply.try_send(Err(refusal));
            return None;
        }
        if command.is_device_terminal() {
            self.terminal_command(&connection, stored, command, reply, sent);
            return None;
        }
        if command.is_device_control() {
            let answer = self.control_command(&connection, &stored, command);
            let _ = reply.try_send(answer.map_err(|e| format!("{e:#}")));
            return None;
        }
        let reader = Reader::Device(level);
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
