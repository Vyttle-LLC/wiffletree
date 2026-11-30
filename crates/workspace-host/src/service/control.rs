//! The actor's side of Face ID for Control: a device's setup, and the host's own commands about
//! it. No build has the switch or makes the check yet.
#[cfg(test)]
mod tests;

use super::Actor;
use super::terminals::NOT_SAVED;
use crate::control::store::{About, Record, Row, Table, USE_A_NEW_KEY};
use crate::remote::{DeviceConnection, devices::Device, setup::Offered};
use crate::terminal::store::{PairedName, Place};
use crate::waiting::{Kept, Unsaved};
use crate::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};

/// The most of what this host did not allow that is listed.
const MAX_NOT_ALLOWED: usize = 50;

/// What a device has in force.
struct InForce {
    key: Option<Row>,
    exempt: bool,
}
impl InForce {
    fn standing(&self) -> ControlStanding {
        match (self.exempt, &self.key) {
            (true, _) => ControlStanding::NotRequired,
            (false, Some(_)) => ControlStanding::FaceId,
            (false, None) => ControlStanding::NoKey,
        }
    }
    fn key_id(&self) -> Option<String> {
        (self.key.as_ref()).map(|row| pairing::key_id(&row.key))
    }
    fn code_made(&self) -> bool {
        self.key.as_ref().is_some_and(Row::has_code)
    }
}

impl Actor {
    /// Runs a device's command. Its level is Control, checked already.
    pub(super) fn control_command(
        &mut self,
        connection: &DeviceConnection,
        device: &Device,
        command: Command,
    ) -> Result<Value> {
        self.expire_control();
        // Forgetting only takes away, and runs on a connection that closed too, once a build has it.
        let closed = self.remote.port().is_none() || connection.is_closed();
        ensure!(
            !closed || matches!(command, Command::ControlForget),
            "The connection closed"
        );
        self.remote.control.refuse_if_unavailable(&command)?;
        log(self.note_control_not_allowed());
        match command {
            Command::ControlStatus => {
                let in_force = self.control_in_force(device)?;
                let setup = self.remote.control.setups.get(&device.id);
                let request = setup.and_then(|setup| setup.request.as_ref());
                Ok(serde_json::to_value(ControlStatus {
                    required: false,
                    available: self.remote.control.options.available,
                    standing: in_force.standing(),
                    key_id: in_force.key_id(),
                    pending_key_id: request.map(|request| pairing::key_id(&request.public_key)),
                    ends_in_ms: None,
                    code_made: in_force.code_made(),
                })?)
            }
            Command::ControlEnroll { public_key, proof } => {
                self.refuse_denied_control(device)?;
                let decode = |text: &str| BASE64.decode(text).unwrap_or_default();
                let (key, proof) = (decode(&public_key), decode(&proof));
                let (host_id, now) = (self.remote.host_id(), self.terminals.now());
                let setups = &self.remote.control.setups;
                if setups.proves(&host_id, &device.id, &key, &proof, now) {
                    let terminal = self.allowed_key(device)?;
                    let used = key == device.public_key || terminal.is_some_and(|it| it == key);
                    ensure!(!used, USE_A_NEW_KEY);
                }
                let setups = &mut self.remote.control.setups;
                let offered =
                    setups.offer(&host_id, &device.id, &key, &proof, connection.address, now);
                let enrolled = match offered {
                    Offered::Waiting => ControlEnrolled::Waiting {},
                    Offered::AlreadyUsed => ControlEnrolled::AlreadyUsed {},
                    Offered::Wrong => bail!(
                        "That code no longer works. Show a new one on {}",
                        pairing::shown_name(self.remote.name())
                    ),
                };
                self.state_changed();
                Ok(serde_json::to_value(enrolled)?)
            }
            _ => bail!(CONTROL_UNAVAILABLE),
        }
    }

    /// Runs one of the host's own commands about Face ID for Control.
    pub(super) fn control_access_command(&mut self, command: &Command) -> Result<Value> {
        self.remote.control.refuse_if_unavailable(command)?;
        self.expire_control();
        // Remote access may be off, and its key not read yet. Without it nothing is allowed, and
        // what takes access away works all the same.
        let takes_away = matches!(
            command,
            Command::ControlDisable { .. } | Command::ControlExempt { exempt: false, .. }
        );
        if [Table::Keys, Table::Exemptions].into_iter().any(|table| {
            let rows = or_default(self.host.control_rows(table).map(|(rows, _)| rows.len()));
            rows > 0
        }) {
            log(self.remote.read_key().map(drop));
            if !takes_away {
                log(self.note_control_not_allowed());
            }
        }
        match command {
            Command::ControlAccess => {}
            Command::ControlHistory => {
                self.terminals.new_records = true;
                self.save_terminals();
                return Ok(serde_json::to_value(
                    self.host.control_history(self.remote.now())?,
                )?);
            }
            Command::ControlEnrollOpen { device_id } => {
                let device = self.control_device(device_id)?;
                self.refuse_denied_control(&device)?;
                ensure!(self.remote.port().is_some(), "Turn on remote access first");
                let host_id = self.remote.host_id();
                self.withdraw_control_request(device_id);
                let now = self.terminals.now();
                let secret = self.remote.control.setups.open(device_id, now)?;
                self.terminals.tick();
                self.state_changed();
                let expires_at = self.wall_time(now + crate::remote::setup::CODE_LIFE);
                return Ok(serde_json::to_value(ControlQr {
                    payload: ControlQrPayload {
                        control_secret: BASE64.encode(secret),
                        host_id,
                        device_id: device_id.clone(),
                    },
                    expires_at,
                })?);
            }
            Command::ControlEnrollClose { device_id } => {
                self.withdraw_control_request(device_id);
            }
            Command::ControlAllow { device_id, key_id } => {
                let device = self.control_device(device_id)?;
                ensure!(self.remote.port().is_some(), "Turn on remote access first");
                self.refuse_denied_control(&device)?;
                let host = self.remote.read_key()?.clone();
                let now = self.terminals.now();
                let key = (self.remote.control.setups).allow(device_id, key_id, now)?;
                self.state_changed();
                self.host.allow_control_key(&host, &device, &key)?;
                self.record_control(ControlChangeKind::KeyAllowed, device_id, Place::Both);
            }
            Command::ControlDecline { device_id, key_id } => {
                let now = self.terminals.now();
                (self.remote.control.setups).take(device_id, key_id, now)?;
                self.record_control(ControlChangeKind::Declined, device_id, Place::History);
            }
            Command::ControlDisable { device_id } => {
                let ended = self.end_control(device_id);
                let (changed, taken) = self.take_control(device_id, Table::Keys);
                if !ended && !changed {
                    self.paired(device_id)?;
                }
                taken?;
            }
            Command::ControlExempt {
                device_id,
                exempt: true,
            } => {
                let device = self.control_device(device_id)?;
                self.refuse_denied_control(&device)?;
                let host = self.remote.read_key()?.clone();
                let row = self
                    .host
                    .allowed_control_row(Table::Exemptions, &host, &device)?;
                self.host.exempt_from_control(&host, &device)?;
                if row.is_none() {
                    self.record_control(ControlChangeKind::Exempted, device_id, Place::Both);
                }
            }
            Command::ControlExempt {
                device_id,
                exempt: false,
            } => {
                let ended = self.end_control(device_id);
                let (changed, taken) = self.take_control(device_id, Table::Exemptions);
                if !ended && !changed {
                    self.paired(device_id)?;
                }
                taken?;
            }
            Command::ControlMakeCode { device_id } => {
                let device = self.control_device(device_id)?;
                self.refuse_denied_control(&device)?;
                let host = self.remote.read_key()?.clone();
                let key = (self.control_in_force(&device)?.key)
                    .with_context(|| {
                        format!(
                            "Set up Face ID for {} first",
                            pairing::shown_name(&device.name)
                        )
                    })?
                    .key;
                let code = crate::remote::random_bytes(RECOVERY_CODE_BYTES)?;
                self.host.set_control_code(&host, &device, &key, &code)?;
                self.record_control(ControlChangeKind::CodeMade, device_id, Place::History);
                let code = code.try_into().ok().context("The code has its length")?;
                return Ok(serde_json::to_value(ControlCode {
                    code: show_recovery_code(&code),
                })?);
            }
            Command::ControlDismissNote { note_id } => {
                self.host.dismiss_control_note(note_id)?;
                self.state_changed();
            }
            Command::ControlRemoveNotAllowed { id } => {
                let found = self.control_rows_not_allowed()?;
                let unknown = found.unknown.contains(id);
                ensure!(!unknown, "Whether that was allowed could not be read");
                let (row, device) = (found.listed.into_iter())
                    .find(|(row, _)| row.id() == *id)
                    .context("That is no longer there")?;
                self.host.delete_control_row(&row)?;
                let kind = ControlChangeKind::NotAllowedRemoved;
                self.keep_control(kind, About::Device(device), Place::History);
            }
            _ => bail!(CONTROL_UNAVAILABLE),
        }
        Ok(serde_json::to_value(self.control_access())?)
    }

    /// The paired device, refusing one that has not Control.
    fn control_device(&self, id: &str) -> Result<Device> {
        let device = self.host.device(id)?;
        let device = device.context("No paired device has that id")?;
        ensure!(
            device.level == AccessLevel::Control,
            "{} needs Control to use Face ID for Control",
            pairing::shown_name(&device.name)
        );
        Ok(device)
    }

    fn refuse_denied_control(&self, device: &Device) -> Result<()> {
        ensure!(
            !self.terminals.denies_control(&device.id),
            "Taking access from this device was not saved. Do that again on {} first",
            pairing::shown_name(self.remote.name())
        );
        Ok(())
    }

    /// What this host allowed the device, which is nothing while something taken from it was not
    /// saved, or while the host has not read its own key.
    fn control_in_force(&self, device: &Device) -> Result<InForce> {
        let host = (self.remote.key()).filter(|_| !self.terminals.denies_control(&device.id));
        let allowed = |table| match host {
            Some(host) => self.host.allowed_control_row(table, host, device),
            None => Ok(None),
        };
        Ok(InForce {
            key: allowed(Table::Keys)?,
            exempt: allowed(Table::Exemptions)?.is_some(),
        })
    }

    /// Ends what the device has in memory, before the store is asked anything, and says whether
    /// it had anything. A request that waited is recorded, as nothing else would tell of it.
    pub(super) fn end_control(&mut self, device: &str) -> bool {
        self.withdraw_control_request(device)
    }

    /// Takes the device's key with its code, and its exemption. Each is tried and denied by
    /// itself.
    pub(super) fn take_all_control(&mut self, device: &str) -> Result<()> {
        let (_, key) = self.take_control(device, Table::Keys);
        let (_, exemption) = self.take_control(device, Table::Exemptions);
        key.and(exemption)
    }

    /// Deletes what the device has in `table`. What the store did not take is denied in memory.
    /// Says whether there was anything to take.
    fn take_control(&mut self, device: &str, table: Table) -> (bool, Result<()>) {
        let (change, kind) = match table {
            Table::Keys => (
                Unsaved::ControlKey(device.into()),
                ControlChangeKind::Forgotten,
            ),
            Table::Exemptions => (
                Unsaved::Exemption(device.into()),
                ControlChangeKind::ExemptionEnded,
            ),
        };
        let taken = self.host.take_control(table, device);
        let unsaved = taken.is_err() && !matches!(self.host.device(device), Ok(None));
        if taken.is_ok() || unsaved {
            self.saved(change, taken.is_ok());
        }
        let changed = unsaved || matches!(taken, Ok(true));
        if changed {
            self.record_control(kind, device, Place::History);
        }
        let taken = match unsaved {
            true => taken.context(NOT_SAVED),
            false => taken,
        };
        (changed, taken.map(drop))
    }

    /// Voids every setup code and request, as remote access turned off does.
    pub(super) fn end_all_control(&mut self) {
        let now = self.terminals.now();
        for device in self.remote.control.setups.forget_all(now) {
            self.record_control(ControlChangeKind::Withdrawn, &device, Place::History);
        }
        self.state_changed();
    }

    /// Forgets the codes and requests that are past their time.
    pub(super) fn expire_control(&mut self) {
        let now = self.terminals.now();
        for device in self.remote.control.setups.expire(now) {
            self.record_control(ControlChangeKind::Expired, &device, Place::History);
        }
    }

    /// Forgets the device's setup code, and records it when a request goes with it. Says whether
    /// there was a code.
    fn withdraw_control_request(&mut self, device: &str) -> bool {
        let now = self.terminals.now();
        let code = self.remote.control.setups.forget(device, now);
        if code.as_ref().is_some_and(|code| code.request.is_some()) {
            self.record_control(ControlChangeKind::Withdrawn, device, Place::History);
        }
        self.state_changed();
        code.is_some()
    }

    /// Keeps a change of a device's to be written once the event is over.
    fn record_control(&mut self, kind: ControlChangeKind, device: &str, place: Place) {
        let about = About::Device(self.named(device));
        self.keep_control(kind, about, place);
    }

    pub(super) fn keep_control(&mut self, kind: ControlChangeKind, about: About, place: Place) {
        let record = Record::Change { kind, about, place };
        let at = self.remote.now();
        self.terminals.keep_any(at, Kept::Control(record));
        self.state_changed();
    }

    /// What the store holds that this host did not allow, with the device it is for: as many as
    /// are listed, and how many more. What cannot be told, because this host's key or the device's
    /// row cannot be read, may be allowed, so it is not among them.
    fn control_rows_not_allowed(&self) -> Result<NotAllowed> {
        let mut found = vec![];
        let mut unknown = vec![];
        let mut more = 0;
        for table in [Table::Keys, Table::Exemptions] {
            let (rows, beyond) = self.host.control_rows(table)?;
            // Those not looked at count too.
            if self.remote.key().is_some() {
                more += beyond;
            }
            for row in rows {
                let device = row.of().map_or(Ok(None), |id| self.host.device(id));
                let (Some(host), Ok(device)) = (self.remote.key(), device) else {
                    unknown.push(row.id());
                    continue;
                };
                if !(device.as_ref()).is_some_and(|device| row.is_allowed(host, device)) {
                    let unpaired = || PairedName {
                        id: row.shown(),
                        name: "A device".into(),
                    };
                    let device = device.map(PairedName::from).unwrap_or_else(unpaired);
                    found.push((row, device));
                }
            }
        }
        // However many something put there, a person is shown a list they can read.
        more += found.len().saturating_sub(MAX_NOT_ALLOWED);
        found.truncate(MAX_NOT_ALLOWED);
        Ok(NotAllowed {
            listed: found,
            unknown,
            more,
        })
    }

    /// Records and notes what the store holds that this host did not allow, each once while it
    /// runs, and what is more than is listed as one count whenever that rises. Says nothing while
    /// the host has not read the key it would tell that by.
    fn note_control_not_allowed(&mut self) -> Result<()> {
        if self.remote.key().is_none() {
            return Ok(());
        }
        let NotAllowed { listed, more, .. } = self.control_rows_not_allowed()?;
        let kind = ControlChangeKind::NotAllowed;
        for (row, device) in listed {
            if self.remote.control.not_allowed.insert(row.content()) {
                self.keep_control(kind, About::Device(device), Place::Both);
            }
        }
        if more > std::mem::replace(&mut self.remote.control.not_allowed_more, more) {
            self.keep_control(kind, About::More(more), Place::Both);
        }
        Ok(())
    }

    /// Who has what. What cannot be read allows nothing.
    fn control_access(&self) -> ControlAccess {
        let devices = or_default(self.host.devices()).into_iter().map(|device| {
            let in_force = or_default(self.control_in_force(&device).map(Some));
            let setup = self.remote.control.setups.get(&device.id);
            ControlDevice {
                short_id: pairing::name_id(&device.id),
                name: pairing::shown_name(&device.name),
                level: device.level,
                standing: (in_force.as_ref()).map_or(ControlStanding::NoKey, InForce::standing),
                key_id: in_force.as_ref().and_then(InForce::key_id),
                code_made: in_force.as_ref().is_some_and(InForce::code_made),
                ends_in_ms: None,
                setup: setup.map(|setup| self.setup_shown(setup)),
                device_id: device.id,
            }
        });
        let NotAllowed { listed, more, .. } = or_default(self.control_rows_not_allowed());
        let not_allowed = listed.into_iter().map(|(row, device)| ControlNotAllowed {
            id: row.id(),
            short_id: pairing::name_id(&device.id),
            device_name: device.name,
            device_id: device.id,
        });
        ControlAccess {
            required: false,
            available: self.remote.control.options.available,
            devices: devices.collect(),
            not_allowed: not_allowed.collect(),
            not_allowed_more: more as u64,
        }
    }
}

/// What was read, or nothing when the store could not be.
fn or_default<T: Default>(read: Result<T>) -> T {
    read.unwrap_or_else(|error| {
        eprintln!("Reading about Face ID for Control: {error:#}");
        T::default()
    })
}

/// Reports what could not be done; what it is about has happened all the same.
fn log(done: Result<()>) {
    if let Err(error) = done {
        eprintln!("Face ID for Control: {error:#}");
    }
}

/// What the store holds that this host did not allow.
#[derive(Default)]
struct NotAllowed {
    listed: Vec<(Row, PairedName)>,
    /// The ids of those that cannot be told.
    unknown: Vec<String>,
    more: usize,
}
