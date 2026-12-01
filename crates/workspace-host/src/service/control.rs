//! The actor's side of Face ID for Control: whether a device's command may run, a device's setup
//! and check, and the host's own commands about them and the switch.
#[cfg(test)]
mod tests;

use super::{Actor, GivenBy};
use crate::control::store::{About, Record, Row, Table, USE_A_NEW_KEY, WRONG_RECOVERY_CODE};
use crate::control::switch::{Held, Seal, Switch};
use crate::remote::{DeviceConnection, devices::Device, setup::Offered};
use crate::terminal::store::{PairedName, Place};
use crate::waiting::{Kept, Unsaved};
use crate::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::time::Duration;
use workspace_core::{face_id, pairing::KeyPair};

/// The most of what this host did not allow that is listed.
const MAX_NOT_ALLOWED: usize = 50;
/// The answer to what a device asked on a connection that has closed since.
pub(super) const CLOSED: &str = "The connection closed";
/// The answer to a command that is not for where it came.
const NOT_ABOUT_FACE_ID: &str = "Not a command about Face ID";

/// Why a device's command was not run. What an app acts on is the code, when there is one.
pub(super) struct Refused {
    pub(super) error: String,
    pub(super) code: Option<&'static str>,
}
impl From<anyhow::Error> for Refused {
    fn from(error: anyhow::Error) -> Self {
        Self {
            error: format!("{error:#}"),
            code: None,
        }
    }
}

/// What a device asked of Face ID itself.
pub(super) struct Asked<'a> {
    pub(super) connection: &'a DeviceConnection,
    pub(super) device: &'a Device,
    pub(super) command: Command,
    /// The command gave this connection's nonce, which it spent.
    pub(super) nonce_spent: bool,
}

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
    /// Whether a change of the device's may run: its connection is checked, or it is exempt.
    pub(super) fn control_checked(
        &self,
        connection: &DeviceConnection,
        device: &Device,
    ) -> std::result::Result<(), Refused> {
        if self.is_checked(connection) {
            return Ok(());
        }
        let in_force = self.control_in_force(device)?;
        match in_force.exempt {
            true => Ok(()),
            false => Err(self.unchecked(&in_force)),
        }
    }

    /// Spends the connection's nonce if the command gives one, whatever its fields hold, and says
    /// whether it was that nonce, still alive.
    pub(super) fn spend_control_nonce(
        &mut self,
        connection: &DeviceConnection,
        command: &Command,
    ) -> bool {
        let Command::ControlCheck { nonce, .. } = command else {
            return false;
        };
        let given = decoded(nonce);
        let now = self.terminals.now();
        let checks = &mut self.remote.control.checks;
        checks.spend_nonce(connection.id, &given, now)
    }

    /// Ends the check of a connection that closed. Its device may resume it on another.
    pub(super) fn control_connection_closed(&mut self, connection: u64) {
        self.remote.control.checks.closed(connection);
    }

    /// What a command that the device just gave, and may, is kept with while it is held back.
    pub(super) fn given_by(&self, device: String) -> GivenBy {
        let revocations = self.remote.control.checks.revocations(&device);
        GivenBy {
            device,
            revocations,
        }
    }

    /// Whether access was taken from the device since it gave the command.
    pub(super) fn is_revoked(&self, given: &GivenBy) -> bool {
        self.remote.control.checks.revocations(&given.device) != given.revocations
    }

    fn is_checked(&self, connection: &DeviceConnection) -> bool {
        self.control_left(connection).is_some()
    }

    /// What is left of the connection's check.
    fn control_left(&self, connection: &DeviceConnection) -> Option<Duration> {
        let now = self.terminals.now();
        let checks = &self.remote.control.checks;
        checks.left(connection.id, &connection.device, now)
    }

    /// Why a device that has `in_force` and is not checked is refused. Only one whose key is in
    /// force is told to ask for a face.
    fn unchecked(&self, in_force: &InForce) -> Refused {
        let host = pairing::shown_name(self.remote.name());
        match in_force.key {
            Some(_) => Refused {
                error: format!("Face ID is needed for this on {host}"),
                code: Some(FACE_ID_NEEDED),
            },
            None => Refused {
                error: format!(
                    "{host} needs Face ID for this, and this device isn't set up for it. Set it up on {host}"
                ),
                code: Some(FACE_ID_NOT_SET_UP),
            },
        }
    }

    /// Runs a device's command about Face ID itself. Its level is Control, checked already.
    pub(super) fn control_command(&mut self, asked: Asked) -> std::result::Result<Value, Refused> {
        let Asked {
            connection,
            device,
            command,
            nonce_spent,
        } = asked;
        self.expire_control();
        // Forgetting only takes away, and runs on a connection that closed too.
        let forgets = matches!(command, Command::ControlForget);
        let closed = self.remote.port().is_none() || connection.is_closed();
        if closed && !forgets {
            return Err(anyhow::anyhow!(CLOSED).into());
        }
        self.remote.control.refuse_if_unavailable(&command)?;
        if !forgets {
            log(self.note_control_not_allowed());
        }
        let now = self.terminals.now();
        match command {
            Command::ControlNonce => {
                let in_force = self.control_in_force(device)?;
                if in_force.key.is_none() {
                    return Err(self.unchecked(&in_force));
                }
                let checks = &mut self.remote.control.checks;
                let nonce = checks.issue_nonce(connection.id, &device.id, now)?;
                Ok(value(ControlNonce {
                    nonce: BASE64.encode(nonce),
                })?)
            }
            Command::ControlForget => {
                if !self.is_checked(connection) {
                    let in_force = self.control_in_force(device)?;
                    return Err(self.unchecked(&in_force));
                }
                self.end_control(&device.id);
                let (_, taken) = self.take_control(&device.id, Table::Keys);
                taken?;
                Ok(json!({}))
            }
            Command::ControlCheck { nonce, signature } => {
                let checked = self.control_signed(device, &nonce, &signature)? && nonce_spent;
                if !checked {
                    return Ok(value(ControlChecked::FaceIdNeeded {})?);
                }
                let checks = &mut self.remote.control.checks;
                let token = checks.begin(connection.id, &device.id, self.terminals.now())?;
                self.state_changed();
                Ok(value(checked_for(&token, crate::control::checks::LIFE))?)
            }
            Command::ControlResume { resume_token } => {
                let token = decoded(&resume_token);
                let has_key = self.control_in_force(device)?.key.is_some();
                let checks = &mut self.remote.control.checks;
                let left = match has_key {
                    true => checks.resume(connection.id, &device.id, &token, now),
                    false => None,
                };
                if left.is_some() {
                    self.state_changed();
                }
                Ok(value(match left {
                    Some(left) => checked_for(&token, left),
                    None => ControlChecked::FaceIdNeeded {},
                })?)
            }
            Command::ControlRecover { code, public_key } => {
                Ok(self.recover_control(device, &code, &public_key)?)
            }
            command => Ok(self.simple_control_command(connection, device, command)?),
        }
    }

    /// Whether the device's key in force made the signature over this nonce, host and device.
    fn control_signed(&self, device: &Device, nonce: &str, signature: &str) -> Result<bool> {
        let Some(row) = self.control_in_force(device)?.key else {
            return Ok(false);
        };
        let message = face_id::signed_message(
            CONTROL_SIGNATURE_LABEL,
            CONTROL_CHECK,
            &decoded(nonce),
            &self.remote.host_id(),
            &device.id,
            "",
        )?;
        Ok(pairing::verify(&row.key, &message, &decoded(signature)))
    }

    /// Puts a new key in the place of one whose face is gone, by its recovery code. A wrong code
    /// ends nothing, or anyone with a copy of the pairing key could.
    fn recover_control(&mut self, device: &Device, code: &str, public_key: &str) -> Result<Value> {
        ensure!(
            !self.terminals.denies_control(&device.id),
            WRONG_RECOVERY_CODE
        );
        let (code, public_key) = (decoded(code), decoded(public_key));
        let terminal = self.allowed_key(device)?;
        let terminal = terminal.as_deref();
        let host = self.read_host_key()?;
        (self.host).recoverable_control(&host, &device.id, &code, &public_key, terminal)?;
        self.remote.control.checks.end(&device.id);
        self.state_changed();
        let at = self.remote.now();
        let key_id = self.with_switch(|store, seal| {
            store.recover_control(
                &host,
                &device.id,
                &code,
                &public_key,
                terminal,
                at,
                seal.switch,
            )
        })?;
        value(ControlRecovered::Recovered { key_id })
    }

    fn simple_control_command(
        &mut self,
        connection: &DeviceConnection,
        device: &Device,
        command: Command,
    ) -> Result<Value> {
        match command {
            Command::ControlStatus => {
                let in_force = self.control_in_force(device)?;
                let setup = self.remote.control.setups.get(&device.id);
                let request = setup.and_then(|setup| setup.request.as_ref());
                let Switch { required, row, .. } = &self.remote.control.switch;
                value(ControlStatus {
                    required: *required,
                    switch_number: row.as_ref().map_or(0, |row| row.number),
                    switch_change: row.as_ref().map(|row| pairing::hex(&row.change)),
                    available: self.remote.control.options.available,
                    standing: in_force.standing(),
                    key_id: in_force.key_id(),
                    pending_key_id: request.map(|request| pairing::key_id(&request.public_key)),
                    ends_in_ms: self.control_left(connection).map(milliseconds),
                    code_made: in_force.code_made(),
                })
            }
            Command::ControlEnroll { public_key, proof } => {
                self.refuse_denied_control(device)?;
                let (key, proof) = (decoded(&public_key), decoded(&proof));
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
                value(enrolled)
            }
            _ => bail!(NOT_ABOUT_FACE_ID),
        }
    }

    /// Reads the host's key, and with it, once, the switch's row. Run before the host listens, so
    /// no device's command is decided before the switch is known. Without the key no row can be
    /// checked, so a host that has anything of Control's is on until it can.
    pub(super) fn read_host_key(&mut self) -> Result<KeyPair> {
        let before = self.told_by_the_key();
        let read = self.remote.read_key().cloned();
        match &read {
            _ if self.remote.control.switch.settled => {}
            Ok(host) => {
                let switch = self.host.read_control_switch(host);
                let lost = switch.required && switch.problem.is_some();
                self.remote.control.switch = switch;
                if lost {
                    let kind = ControlChangeKind::SwitchLost;
                    self.keep_control(kind, About::Switch, Place::Both);
                }
            }
            Err(_) if self.host.uses_control() => {
                let switch = &mut self.remote.control.switch;
                switch.required = true;
                switch.problem = Some(ControlSwitchProblem::Unreadable);
            }
            Err(_) => {}
        }
        // Who hears of it asks, which may read a key that cannot be read again.
        if self.told_by_the_key() != before {
            self.state_changed();
        }
        read
    }

    /// What is told of the host that reading its key can change.
    fn told_by_the_key(&self) -> (bool, bool, Option<ControlSwitchProblem>) {
        let switch = &self.remote.control.switch;
        (self.remote.key().is_some(), switch.required, switch.problem)
    }

    /// Reads the key for a host that has anything of Control's, and says whether it has: remote
    /// access may be off, and the key not read yet. Without it nothing is allowed, and what takes
    /// access away works all the same.
    pub(super) fn read_key_for_control(&mut self) -> bool {
        let uses = self.host.uses_control();
        if uses {
            log(self.read_host_key().map(drop));
        }
        uses
    }

    /// Runs a write that adds the switch's row where there is none. What is held in memory
    /// follows only once the write is made.
    pub(super) fn with_switch<T>(
        &mut self,
        write: impl FnOnce(&Host, &Seal) -> Result<(T, Option<Held>)>,
    ) -> Result<T> {
        let seal = Seal {
            host: self.remote.key(),
            switch: &self.remote.control.switch,
        };
        let (written, kept) = write(&self.host, &seal)?;
        if let Some(row) = kept {
            self.remote.control.switch.kept(row);
            self.state_changed();
        }
        Ok(written)
    }

    /// Turns the switch on, which is written before it counts, and only while some device could
    /// be checked and has a way back.
    fn require_control(&mut self) -> Result<()> {
        if self.remote.control.switch.required {
            return Ok(());
        }
        let mut keys = vec![];
        for device in self.host.devices()? {
            if device.level == AccessLevel::Control {
                keys.extend(self.control_in_force(&device)?.key);
            }
        }
        ensure!(!keys.is_empty(), FACE_ID_FIRST);
        ensure!(keys.iter().any(Row::has_code), RECOVERY_CODE_FIRST);
        let row = self
            .write_control_switch(true)
            .map_err(|error| not_saved(error, SWITCH_STILL_OFF))?;
        self.remote.control.switch = Switch {
            required: true,
            problem: None,
            row: Some(row),
            settled: true,
        };
        self.remote.control.checks.revoke_all();
        self.keep_control(ControlChangeKind::RequiredOn, About::Switch, Place::History);
        Ok(())
    }

    /// Turns the switch off, whatever the store does: the human at the host is always the way
    /// back. What it did not take is off until the host restarts.
    fn no_longer_require_control(&mut self) -> Result<()> {
        let was_on = self.remote.control.switch.required;
        if !was_on && self.remote.control.switch.problem.is_none() {
            return Ok(());
        }
        let written = self.write_control_switch(false);
        let switch = &mut self.remote.control.switch;
        switch.required = false;
        switch.settled = true;
        let saved = match written {
            Ok(row) => {
                switch.problem = None;
                switch.row = Some(row);
                Ok(())
            }
            Err(error) => {
                switch.problem = Some(ControlSwitchProblem::NotSaved);
                Err(error)
            }
        };
        self.state_changed();
        if was_on {
            let kind = ControlChangeKind::RequiredOff;
            self.keep_control(kind, About::Switch, Place::Both);
        }
        saved.map_err(|error| not_saved(error, SWITCH_OFF_FOR_NOW))
    }

    fn write_control_switch(&self, required: bool) -> Result<Held> {
        let host = self.remote.key();
        let host = host.context("The host's key could not be read")?;
        let switch = &self.remote.control.switch;
        self.host.set_control_switch(host, switch, required)
    }

    /// Runs one of the host's own commands about Face ID for Control.
    pub(super) fn control_access_command(&mut self, command: &Command) -> Result<Value> {
        self.remote.control.refuse_if_unavailable(command)?;
        self.expire_control();
        // What is in memory goes first, so that nothing the key or the store does keeps it.
        let ended = match command {
            Command::ControlDisable { device_id }
            | Command::ControlExempt {
                device_id,
                exempt: false,
            } => Some(self.end_control(device_id)),
            _ => None,
        };
        if self.read_key_for_control() && ended.is_none() {
            log(self.note_control_not_allowed());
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
                ensure!(self.remote.port().is_some(), REMOTE_ACCESS_FIRST);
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
                ensure!(self.remote.port().is_some(), REMOTE_ACCESS_FIRST);
                self.refuse_denied_control(&device)?;
                let host = self.read_host_key()?;
                let now = self.terminals.now();
                let key = (self.remote.control.setups).allow(device_id, key_id, now)?;
                self.remote.control.checks.end(device_id);
                self.state_changed();
                self.with_switch(|store, seal| {
                    let kept = store.allow_control_key(&host, &device, &key, seal.switch)?;
                    Ok(((), kept))
                })
                .context(CONTROL_NOT_STORED)?;
                self.record_control(ControlChangeKind::KeyAllowed, device_id, Place::Both);
            }
            Command::ControlDecline { device_id, key_id } => {
                let now = self.terminals.now();
                (self.remote.control.setups).take(device_id, key_id, now)?;
                self.record_control(ControlChangeKind::Declined, device_id, Place::History);
            }
            Command::ControlDisable { device_id } => {
                let (changed, taken) = self.take_control(device_id, Table::Keys);
                if ended != Some(true) && !changed {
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
                let host = self.read_host_key()?;
                let row = self
                    .host
                    .allowed_control_row(Table::Exemptions, &host, &device)?;
                self.with_switch(|store, seal| {
                    let kept = store.exempt_from_control(&host, &device, seal.switch)?;
                    Ok(((), kept))
                })
                .context(CONTROL_NOT_STORED)?;
                if row.is_none() {
                    self.record_control(ControlChangeKind::Exempted, device_id, Place::Both);
                }
            }
            Command::ControlExempt {
                device_id,
                exempt: false,
            } => {
                let (changed, taken) = self.take_control(device_id, Table::Exemptions);
                if ended != Some(true) && !changed {
                    self.paired(device_id)?;
                }
                taken?;
            }
            Command::ControlMakeCode { device_id } => {
                let device = self.control_device(device_id)?;
                self.refuse_denied_control(&device)?;
                let host = self.read_host_key()?;
                let key = (self.control_in_force(&device)?.key)
                    .with_context(|| {
                        format!(
                            "Set up Face ID for {} first",
                            pairing::shown_name(&device.name)
                        )
                    })?
                    .key;
                let code = crate::remote::random_bytes(RECOVERY_CODE_BYTES)?;
                (self.host.set_control_code(&host, &device, &key, &code))
                    .context(CONTROL_NOT_STORED)?;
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
            Command::ControlSetRequired { required: true } => self.require_control()?,
            Command::ControlSetRequired { required: false } => self.no_longer_require_control()?,
            _ => bail!(NOT_ABOUT_FACE_ID),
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
        let checked = self.remote.control.checks.end(device);
        self.withdraw_control_request(device) || checked
    }

    /// Ends what the device has in memory when its own row cannot be read and it asked to be
    /// forgotten, if it was checked to ask that.
    pub(super) fn end_own_control(&mut self, connection: &DeviceConnection, command: &Command) {
        if matches!(command, Command::ControlForget) && self.is_checked(connection) {
            self.end_control(&connection.device);
        }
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
        let had = matches!(self.host.control_row(table, device), Ok(Some(_)));
        let taken = self.with_switch(|store, seal| store.take_control(table, device, seal));
        // Without the device's row too: what is still stored counts again once that is back.
        self.saved(change, taken.is_ok());
        let changed = !matches!(taken, Ok(false));
        // What the store could not be asked about is not said to have been there.
        if matches!(taken, Ok(true)) || (taken.is_err() && had) {
            self.record_control(kind, device, Place::History);
        }
        (changed, taken.context(ACCESS_NOT_SAVED).map(drop))
    }

    /// Ends every check and voids every setup code and request, as remote access turned off does.
    pub(super) fn end_all_control(&mut self) {
        self.remote.control.checks.end_all();
        let now = self.terminals.now();
        for device in self.remote.control.setups.forget_all(now) {
            self.record_control(ControlChangeKind::Withdrawn, &device, Place::History);
        }
        self.state_changed();
    }

    /// Forgets the checks, codes and requests that are past their time.
    pub(super) fn expire_control(&mut self) {
        let now = self.terminals.now();
        self.remote.control.checks.expire(now);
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
        let mut unsaved = self.terminals.unsaved_of_control();
        let stored = or_default(self.host.devices());
        let devices = stored.into_iter().map(|device| {
            let in_force = or_default(self.control_in_force(&device).map(Some));
            let setup = self.remote.control.setups.get(&device.id);
            let left = (self.remote.control.checks).left_of(&device.id, self.terminals.now());
            ControlDevice {
                short_id: pairing::name_id(&device.id),
                name: pairing::shown_name(&device.name),
                level: device.level,
                standing: (in_force.as_ref()).map_or(ControlStanding::NoKey, InForce::standing),
                key_id: in_force.as_ref().and_then(InForce::key_id),
                code_made: in_force.as_ref().is_some_and(InForce::code_made),
                ends_in_ms: left.map(milliseconds),
                setup: setup.map(|setup| self.setup_shown(setup)),
                not_saved: unsaved.remove(&device.id).unwrap_or_default(),
                device_id: device.id,
            }
        });
        let mut devices: Vec<_> = devices.collect();
        // One whose row is gone, or can't be read, is denied all the same.
        devices.extend(unsaved.into_iter().map(|(id, not_saved)| ControlDevice {
            short_id: pairing::name_id(&id),
            name: "A device".into(),
            level: AccessLevel::ViewOnly,
            standing: ControlStanding::NoKey,
            key_id: None,
            code_made: false,
            ends_in_ms: None,
            setup: None,
            not_saved,
            device_id: id,
        }));
        let NotAllowed { listed, more, .. } = or_default(self.control_rows_not_allowed());
        let not_allowed = listed.into_iter().map(|(row, device)| ControlNotAllowed {
            id: row.id(),
            short_id: pairing::name_id(&device.id),
            device_name: device.name,
            device_id: device.id,
        });
        ControlAccess {
            required: self.remote.control.switch.required,
            switch_problem: self.remote.control.switch.problem,
            available: self.remote.control.options.available,
            devices,
            not_allowed: not_allowed.collect(),
            not_allowed_more: more as u64,
        }
    }
}

fn value(reply: impl serde::Serialize) -> Result<Value> {
    Ok(serde_json::to_value(reply)?)
}

/// What the human is told when the switch was not saved. Why is for the log.
fn not_saved(error: anyhow::Error, told: &'static str) -> anyhow::Error {
    log(Err(error));
    anyhow::anyhow!(told)
}

fn milliseconds(time: Duration) -> u64 {
    time.as_millis() as u64
}

fn checked_for(token: &[u8], left: Duration) -> ControlChecked {
    ControlChecked::Checked {
        resume_token: BASE64.encode(token),
        ends_in_ms: milliseconds(left),
    }
}

/// What base64 stands for, or nothing for what is not base64.
fn decoded(text: &str) -> Vec<u8> {
    BASE64.decode(text).unwrap_or_default()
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
