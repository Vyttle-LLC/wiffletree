//! The actor's side of terminals: a device's commands, each checked against the store, and the
//! host's own commands about who may use one.
use super::{Actor, Reply};
use crate::remote::{DeviceConnection, devices::Device, setup::Offered};
use crate::terminal::{
    AWAY_LIFE, ENDING_LIFE, Ending, GONE, LastWords, MAX_PER_DEVICE, MAX_PER_HOST, Open, Starting,
    Unsaved,
    networks::Network,
    session::{self, Answer, Typed},
    store::{About, Ended, MAX_ROWS, PairedName, Row, Table},
};
use crate::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::{
    net::Ipv4Addr,
    sync::Arc,
    time::{Duration, Instant},
};
use workspace_core::{
    face_id,
    login_shell::{ShellSession, TerminalSize},
};

/// What the tags of allowed keys and networks are for, and nothing else is.
const STORE_LABEL: &str = "wiffletree-terminal-store-v1";
/// The most of what this host did not allow that is listed.
const MAX_NOT_ALLOWED: usize = 50;

/// How long until what was not saved is tried again, and how many tries are logged.
pub(super) const RETRY: Duration = Duration::from_secs(5);
const LOGGED_TRIES: u32 = 3;
/// What the answer to a change that was not saved starts with.
pub(super) const NOT_SAVED: &str = "The change could not be saved, so access is refused only until Wiffletree restarts. It keeps trying to save it";

/// How a device answers for opening or attaching.
enum Given<'a> {
    Signature { nonce: &'a str, signature: &'a str },
    Token(&'a str),
}

impl Actor {
    /// Runs a device's terminal command. Its level is Control, checked already.
    pub(super) fn terminal_command(
        &mut self,
        connection: &Arc<DeviceConnection>,
        device: Device,
        command: Command,
        reply: Reply,
        sent: async_channel::Receiver<()>,
    ) {
        // A timer that slept may not have: what is past its time ends before anything is done.
        self.expire_terminals();
        // It was on its way when remote access went off, which may be on again by now, or when
        // its connection closed otherwise: nothing would ever detach what it attached.
        // One that only takes access away runs all the same.
        let takes_away = matches!(
            command,
            Command::TerminalTurnOff { .. }
                | Command::TerminalForget
                | Command::TerminalClose { .. }
        );
        if !takes_away && (self.remote.port().is_none() || connection.is_closed()) {
            let _ = reply.try_send(Err("The connection closed".into()));
            return;
        }
        // Not for each key typed, nor before something is taken away: it may write.
        let typing = matches!(
            command,
            Command::TerminalInput { .. }
                | Command::TerminalAck { .. }
                | Command::TerminalResize { .. }
        );
        if !takes_away && !typing {
            log(self.note_not_allowed());
        }
        let outcome = match command {
            Command::TerminalOpen {
                nonce,
                signature,
                cols,
                rows,
            } => {
                let signed = (nonce.as_str(), signature.as_str());
                let size = size(cols, rows);
                self.open_terminal(connection, &device, signed, size, &reply, sent)
            }
            Command::TerminalAttach {
                terminal_id,
                from,
                cols,
                rows,
                nonce,
                signature,
                resume_token,
            } => {
                let given = match (&nonce, &signature, &resume_token) {
                    (Some(nonce), Some(signature), None) => {
                        Ok(Given::Signature { nonce, signature })
                    }
                    (None, None, Some(token)) => Ok(Given::Token(token)),
                    _ => {
                        // Any attempt spends the nonce.
                        if nonce.is_some() {
                            connection.nonce.spend(&[], self.terminals.now());
                        }
                        Err(anyhow::anyhow!(
                            "Attach with a signed nonce or a resume token"
                        ))
                    }
                };
                given.and_then(|given| {
                    let attach = Attach {
                        terminal: &terminal_id,
                        from,
                        size: size(cols, rows),
                    };
                    self.attach_terminal(connection, &device, given, attach, &reply, sent)
                })
            }
            command => self
                .simple_terminal_command(connection, device, command)
                .map(Some),
        };
        match outcome {
            Ok(Some(value)) => drop(reply.try_send(Ok(value))),
            Ok(None) => {}
            Err(error) => drop(reply.try_send(Err(format!("{error:#}")))),
        }
    }

    /// The commands that are answered at once.
    fn simple_terminal_command(
        &mut self,
        connection: &Arc<DeviceConnection>,
        device: Device,
        command: Command,
    ) -> Result<Value> {
        match command {
            Command::TerminalStatus => {
                let key = self.terminal_key(&device)?;
                let setup = self.terminals.setups.get(&device.id);
                let request = setup.and_then(|setup| setup.request.as_ref());
                Ok(serde_json::to_value(TerminalStatus {
                    enabled: key.is_some(),
                    pending_key_id: request.map(|request| pairing::key_id(&request.public_key)),
                    key_id: key.map(|key| pairing::key_id(&key)),
                    network_allowed: self.terminal_network_allowed(connection.address)?,
                    sessions: self.terminal_summaries(&device.id),
                })?)
            }
            Command::TerminalEnroll { public_key, proof } => {
                ensure!(
                    !self.terminals.denies(&device.id),
                    "Terminal is off for this device. Turn it off again on {}, then set it up",
                    pairing::shown_name(self.remote.name())
                );
                let decode = |text: &str| BASE64.decode(text).unwrap_or_default();
                let offered = self.terminals.setups.offer(
                    &self.remote.host_id(),
                    &device.id,
                    &decode(&public_key),
                    &decode(&proof),
                    connection.address,
                    (self.terminals.options.uptime)(),
                );
                self.terminals.changed |= offered != Offered::Wrong;
                let enrolled = match offered {
                    Offered::Waiting => TerminalEnrolled::Waiting {},
                    Offered::AlreadyUsed => TerminalEnrolled::AlreadyUsed {},
                    Offered::Wrong => bail!(
                        "That code no longer works. Show a new one on {}",
                        pairing::shown_name(self.remote.name())
                    ),
                };
                Ok(serde_json::to_value(enrolled)?)
            }
            Command::TerminalForget => {
                let device = PairedName::from(device);
                let (_, forgotten) = self.turn_terminal_off(&device.id, Some(&device));
                forgotten?;
                Ok(json!({}))
            }
            Command::TerminalNonce => {
                self.terminal_allowed(connection, &device)?;
                let nonce = connection.nonce.issue(self.terminals.now())?;
                Ok(serde_json::to_value(TerminalNonce {
                    nonce: BASE64.encode(nonce),
                })?)
            }
            Command::TerminalInput {
                terminal_id,
                seq,
                bytes,
            } => {
                self.terminal_allowed(connection, &device)?;
                let open = self.attached_terminal(connection, &terminal_id)?;
                let bytes = BASE64.decode(bytes).unwrap_or_default();
                ensure!(
                    (1..=TERMINAL_PIECE_BYTES).contains(&bytes.len()),
                    "Send 1 to {TERMINAL_PIECE_BYTES} bytes of input at once, as base64"
                );
                match open.session.type_in(seq, &bytes) {
                    Typed::Taken { next_input, full } => {
                        Ok(serde_json::to_value(TerminalInputTaken {
                            next_input,
                            full,
                        })?)
                    }
                    Typed::Missing => bail!("Input before that is missing"),
                }
            }
            Command::TerminalResize {
                terminal_id,
                cols,
                rows,
            } => {
                self.terminal_allowed(connection, &device)?;
                let open = self.attached_terminal(connection, &terminal_id)?;
                open.session.set_size(size(cols, rows)?);
                Ok(json!({}))
            }
            Command::TerminalAck {
                terminal_id,
                offset,
            } => {
                self.terminal_allowed(connection, &device)?;
                let open = self.attached_terminal(connection, &terminal_id)?;
                ensure!(open.session.ack(offset), "That much output was never sent");
                Ok(json!({}))
            }
            Command::TerminalClose { terminal_id } => {
                // It only takes away, so a store that cannot be read does not stop it.
                if self.terminal_key(&device).is_ok() && self.terminal_networks().is_ok() {
                    self.terminal_allowed(connection, &device)?;
                }
                self.terminals.of_device(&terminal_id, &device.id)?;
                self.end_terminal(&terminal_id, TerminalEndReason::Closed, None);
                Ok(json!({}))
            }
            Command::TerminalDevices => {
                let devices = (self.devices_and_open().into_iter())
                    .map(|device| {
                        let control = device.level == AccessLevel::Control;
                        let listed = TerminalDevice {
                            enabled: or_default(self.terminal_key(&device)).is_some(),
                            sessions: self.terminal_summaries(&device.id),
                            device_id: device.id,
                            name: pairing::shown_name(&device.name),
                        };
                        (control, listed)
                    })
                    .filter(|(control, listed)| *control || !listed.sessions.is_empty())
                    .map(|(_, listed)| listed)
                    .collect();
                Ok(serde_json::to_value(TerminalDevices { devices })?)
            }
            Command::TerminalTurnOff {
                device_id,
                terminal_id,
            } => {
                let by = PairedName::from(device);
                let (changed, taken) = match terminal_id {
                    Some(id) => {
                        self.terminals.of_device(&id, &device_id)?;
                        (true, self.stop_terminal(&id, &device_id, Some(&by)))
                    }
                    None => self.turn_terminal_off(&device_id, Some(&by)),
                };
                if changed {
                    let device = self.named(&device_id);
                    let (kind, about) = (TerminalChangeKind::TurnedOff, About::Device(&device));
                    log(self.note_terminal_change(kind, &about, Some(&by)));
                } else {
                    self.paired(&device_id)?;
                }
                taken?;
                Ok(json!({}))
            }
            _ => bail!("Not a terminal command"),
        }
    }

    /// Refuses a device whose Terminal is off, or that is on a network terminals do not work
    /// from.
    fn terminal_allowed(&self, connection: &DeviceConnection, device: &Device) -> Result<Vec<u8>> {
        let name = pairing::shown_name(self.remote.name());
        let key = (self.terminal_key(device)?)
            .with_context(|| format!("Terminal is off for this device. Allow it on {name}"))?;
        ensure!(
            self.terminal_network_allowed(connection.address)?,
            "Connect to your VPN to use Terminal on {name}"
        );
        Ok(key)
    }

    fn terminal_network_allowed(&self, address: Ipv4Addr) -> Result<bool> {
        let networks = self.terminal_networks()?;
        Ok(networks.iter().any(|network| network.holds(address)))
    }

    /// The device's key in force: one this host allowed, for this very device.
    fn terminal_key(&self, device: &Device) -> Result<Option<Vec<u8>>> {
        if self.terminals.denies(&device.id) {
            return Ok(None);
        }
        let row = self.host.terminal_key_row(&device.id)?;
        let in_force = row.filter(|row| self.key_allowed(row, device));
        Ok(in_force.map(|row| row.key))
    }

    /// The networks in force. Refuses a store with more than are looked at.
    fn terminal_networks(&self) -> Result<Vec<Network>> {
        let (rows, _) = self.host.terminal_rows(Table::Networks)?;
        ensure!(
            rows.len() < MAX_ROWS,
            "Wiffletree's store has too many networks for Terminal"
        );
        let mut networks: Vec<_> = rows
            .iter()
            .filter_map(|row| self.network_allowed(row))
            .filter(|network| !self.terminals.denies_network(*network))
            .collect();
        networks.sort_by_key(ToString::to_string);
        Ok(networks)
    }

    /// What this host tags a device's key with. `None` while it has not read its own key.
    pub(super) fn key_tag(&self, device: &Device, key: &[u8]) -> Option<Vec<u8>> {
        let fields = [b"key", device.id.as_bytes(), &device.public_key, key];
        self.remote.tag(STORE_LABEL, &fields)
    }

    pub(super) fn network_tag(&self, network: Network) -> Option<Vec<u8>> {
        let network = network.to_string();
        self.remote
            .tag(STORE_LABEL, &[b"network", network.as_bytes()])
    }

    fn key_allowed(&self, row: &Row, device: &Device) -> bool {
        (self.key_tag(device, &row.key)).is_some_and(|tag| face_id::same_bytes(&row.tag, &tag))
    }

    fn network_allowed(&self, row: &Row) -> Option<Network> {
        // Written another way, it would outlast its removal, which is by the one way it is kept.
        let network = (Network::parse(row.of()?).ok())
            .filter(|network| row.of() == Some(&network.to_string()))?;
        let tag = self.network_tag(network)?;
        face_id::same_bytes(&row.tag, &tag).then_some(network)
    }

    /// What the store holds that this host did not allow, with the device a key is for: as many
    /// as are listed, and how many more.
    fn rows_not_allowed(&self) -> Result<NotAllowed> {
        let mut found = vec![];
        let (keys, more_keys) = self.host.terminal_rows(Table::Keys)?;
        let (networks, more_networks) = self.host.terminal_rows(Table::Networks)?;
        // Those not looked at count too.
        let mut more = more_keys + more_networks;
        for row in keys {
            let device = row.of().and_then(|id| self.host.device(id).ok().flatten());
            if !(device.as_ref()).is_some_and(|device| self.key_allowed(&row, device)) {
                let unknown = || PairedName {
                    id: row.shown(),
                    name: "A device".into(),
                };
                let device = device.map(PairedName::from).unwrap_or_else(unknown);
                found.push((row, Some(device)));
            }
        }
        for row in networks {
            if self.network_allowed(&row).is_none() {
                found.push((row, None));
            }
        }
        // However many something put there, a person is shown a list they can read.
        more += found.len().saturating_sub(MAX_NOT_ALLOWED);
        found.truncate(MAX_NOT_ALLOWED);
        Ok(NotAllowed {
            listed: found,
            more,
        })
    }

    /// Records and notes what the store holds that this host did not allow, each once while it
    /// runs, and what is more than is listed as one count whenever that rises. Says nothing while
    /// the host has not read the key it would tell that by.
    fn note_not_allowed(&mut self) -> Result<()> {
        if self.remote.host_id().is_empty() {
            return Ok(());
        }
        let NotAllowed { listed, more } = self.rows_not_allowed()?;
        for (row, device) in listed {
            if self.terminals.not_allowed.insert(row.content()) {
                let about = match &device {
                    Some(device) => About::Device(device),
                    None => About::Network(row.shown()),
                };
                self.record_not_allowed(&about)?;
            }
        }
        if more > std::mem::replace(&mut self.terminals.not_allowed_more, more) {
            self.record_not_allowed(&About::More(more))?;
        }
        Ok(())
    }

    fn record_not_allowed(&mut self, about: &About) -> Result<()> {
        let (kind, at) = (TerminalChangeKind::NotAllowed, self.remote.now());
        self.host.record_terminal_change(kind, about, None, at)?;
        self.note_terminal_change(kind, about, None)
    }

    fn attached_terminal(
        &mut self,
        connection: &DeviceConnection,
        terminal: &str,
    ) -> Result<&mut Open> {
        let open = self.terminals.of_device(terminal, &connection.device)?;
        ensure!(open.session.is_attached_to(connection.id), GONE);
        Ok(open)
    }

    /// Spends the connection's nonce and checks the signature over it, made for this action,
    /// host, device and terminal.
    fn face_id_signed(
        &self,
        connection: &DeviceConnection,
        key: Option<&Vec<u8>>,
        action: &str,
        terminal: &str,
        (nonce, signature): (&str, &str),
        now: Duration,
    ) -> bool {
        let decode = |text: &str| BASE64.decode(text).unwrap_or_default();
        let nonce = decode(nonce);
        let alive = connection.nonce.spend(&nonce, now);
        let message = face_id::signed_message(
            TERMINAL_SIGNATURE_LABEL,
            action,
            &nonce,
            &self.remote.host_id(),
            &connection.device,
            terminal,
        );
        match (alive, key, message) {
            (true, Some(key), Ok(message)) => pairing::verify(key, &message, &decode(signature)),
            _ => false,
        }
    }

    /// Answers for itself once the shell has started.
    fn open_terminal(
        &mut self,
        connection: &Arc<DeviceConnection>,
        device: &Device,
        signed: (&str, &str),
        size: Result<TerminalSize>,
        reply: &Reply,
        sent: async_channel::Receiver<()>,
    ) -> Result<Option<Value>> {
        let now = self.terminals.now();
        let key = self.terminal_allowed(connection, device);
        let enrolled = key.as_ref().ok();
        let signed = self.face_id_signed(connection, enrolled, TERMINAL_OPEN, "", signed, now);
        key?;
        if !signed {
            let refused = TerminalOpened::FaceIdNeeded {};
            return Ok(Some(serde_json::to_value(refused)?));
        }
        let size = size?;
        let (of_device, all) = self.terminals.count(&device.id);
        ensure!(
            of_device < MAX_PER_DEVICE && all < MAX_PER_HOST,
            "Close another terminal first"
        );
        let starting = Starting {
            connection: connection.clone(),
            reply: reply.clone(),
            sent,
            signed_at: now,
        };
        self.terminals.start(&new_id(), size, starting);
        Ok(None)
    }

    /// A shell started, or did not. A terminal revoked meanwhile is no longer starting, and its
    /// shell is ended unseen.
    pub(super) fn terminal_started(&mut self, terminal: &str, shell: Result<ShellSession>) {
        let Some(starting) = self.terminals.starting.remove(terminal) else {
            if let Ok(shell) = shell {
                self.terminals.discard(shell);
            }
            return;
        };
        let reply = starting.reply.clone();
        if let Err(error) = self.run_terminal(terminal, starting, shell) {
            let _ = reply.try_send(Err(format!("{error:#}")));
        }
    }

    fn run_terminal(
        &mut self,
        id: &str,
        starting: Starting,
        shell: Result<ShellSession>,
    ) -> Result<()> {
        let shell = shell.context("The terminal did not start")?;
        let connection = starting.connection;
        let opened_at = self.remote.now();
        let recorded = self.paired(&connection.device).and_then(|device| {
            self.host.terminal_opened(id, &device, opened_at)?;
            let about = About::Device(&device);
            self.note_terminal_change(TerminalChangeKind::Opened, &about, None)
        });
        let token = recorded.and_then(|()| {
            self.terminals
                .new_token(id, &connection.device, starting.signed_at)
        });
        let token = match token {
            Ok(token) => token,
            Err(error) => {
                self.terminals.discard(shell);
                return Err(error);
            }
        };
        let mut session = self.terminals.run(id, shell);
        let opened = serde_json::to_value(TerminalOpened::Opened {
            terminal_id: id.into(),
            resume_token: BASE64.encode(token),
        })?;
        let (reply, sent) = (starting.reply, starting.sent);
        session.attach(&connection, 0, None, |_, _, _| Answer {
            send: Box::new(move || drop(reply.try_send(Ok(opened)))),
            sent,
        });
        let open = Open {
            device: connection.device.clone(),
            opened_at,
            session,
            away_until: None,
        };
        self.terminals.open.insert(id.into(), open);
        self.terminals.changed = true;
        if connection.is_closed() {
            self.connection_closed(connection.id);
        }
        Ok(())
    }

    /// Answers for itself when it attaches, so the answer goes out before any output.
    fn attach_terminal(
        &mut self,
        connection: &Arc<DeviceConnection>,
        device: &Device,
        given: Given,
        attach: Attach,
        reply: &Reply,
        sent: async_channel::Receiver<()>,
    ) -> Result<Option<Value>> {
        let now = self.terminals.now();
        let Attach {
            terminal,
            from,
            size,
        } = attach;
        let key = self.terminal_allowed(connection, device);
        let (holds, resumed) = match given {
            Given::Signature { nonce, signature } => {
                let key = key.as_ref().ok();
                let given = (nonce, signature);
                let signed =
                    self.face_id_signed(connection, key, TERMINAL_ATTACH, terminal, given, now);
                (signed, None)
            }
            Given::Token(token) => {
                let token = BASE64.decode(token).unwrap_or_default();
                let holds = self
                    .terminals
                    .token_holds(terminal, &device.id, &token, now);
                (holds, Some(token))
            }
        };
        key?;
        if !holds {
            let refused = TerminalAttached::FaceIdNeeded {};
            return Ok(Some(serde_json::to_value(refused)?));
        }
        let ending = self.terminals.endings.get(terminal);
        if let Some(ending) = ending.filter(|ending| ending.device == device.id) {
            let ended = TerminalAttached::Ended {
                reason: ending.reason,
                exit_status: ending.exit_status,
            };
            return Ok(Some(serde_json::to_value(ended)?));
        }
        let size = size?;
        let (_, end) = (self.terminals.of_device(terminal, &device.id)?)
            .session
            .counts();
        ensure!(from <= end, "The terminal has not printed that much");
        let token = match resumed {
            Some(token) => token,
            None => self.terminals.new_token(terminal, &device.id, now)?,
        };
        let reply = reply.clone();
        let open = self.terminals.of_device(terminal, &device.id)?;
        open.session
            .attach(connection, from, Some(size), |from, to, next_input| {
                let attached = serde_json::to_value(TerminalAttached::Attached {
                    from,
                    to,
                    next_input,
                    resume_token: BASE64.encode(token),
                });
                let send = move || {
                    let _ = reply.try_send(attached.map_err(|e| e.to_string()));
                };
                Answer {
                    send: Box::new(send),
                    sent,
                }
            })
            .context("The terminal has not printed that much")?;
        open.away_until = None;
        self.terminals.changed = true;
        Ok(None)
    }

    pub(super) fn terminal_exited(&mut self, terminal: &str, exit_status: Option<i32>) {
        self.end_terminal(terminal, TerminalEndReason::Exited, exit_status);
    }

    /// Detaches the terminals the connection had.
    pub(super) fn connection_closed(&mut self, connection: u64) {
        let until = self.terminals.now() + AWAY_LIFE;
        for open in self.terminals.open.values_mut() {
            if open.session.detach(connection) {
                open.away_until = Some(until);
                self.terminals.changed = true;
            }
        }
    }

    /// Ends what is past its time: terminals away too long, requests no one answered, tokens and
    /// remembered endings.
    pub(super) fn expire_terminals(&mut self) {
        let now = self.terminals.now();
        let away = |open: &Open| open.away_until.is_some_and(|until| now >= until);
        self.end_terminals(TerminalEndReason::AwayTooLong, away);
        for device in self.terminals.setups.expire(now) {
            self.terminals.changed = true;
            let device = self.named(&device);
            log(self.record_terminal_change(TerminalChangeKind::Expired, &device, None));
        }
        self.terminals.expire(now);
        for connection in self.terminals.still_holding() {
            self.remote.close_connection(connection);
        }
    }

    /// Ends the open terminals `which` picks.
    fn end_terminals(&mut self, reason: TerminalEndReason, which: impl Fn(&Open) -> bool) {
        let ending = (self.terminals.open.iter())
            .filter(|(_, open)| which(open))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in ending {
            self.end_terminal(&id, reason, None);
        }
    }

    /// Ends a terminal, and returns what its connection has still to be sent.
    pub(super) fn end_terminal(
        &mut self,
        id: &str,
        reason: TerminalEndReason,
        exit_status: Option<i32>,
    ) -> Option<LastWords> {
        let Open {
            device, session, ..
        } = self.terminals.open.remove(id)?;
        let connection = session.attached();
        let work = session.end(reason, exit_status);
        self.terminals.add_work(work);
        let (bytes_in, bytes_out) = session.counts();
        let ended = Ended {
            reason,
            exit_status,
            bytes_in,
            bytes_out,
        };
        let closed = (id.into(), ended, self.remote.now());
        self.terminals.closed.push(closed);
        self.terminals.changed = true;
        let senders = session.senders();
        self.terminals.let_go_out(device.clone(), session);
        let Some(connection) = connection else {
            let ending = Ending {
                device,
                reason,
                exit_status,
                until: self.terminals.now() + ENDING_LIFE,
            };
            self.terminals.endings.insert(id.into(), ending);
            return None;
        };
        Some(LastWords {
            connection,
            senders,
        })
    }

    /// Ends the device's terminals, those starting included.
    fn end_device_terminals(&mut self, device: &str) {
        let of_device = |open: &Open| open.device == device;
        self.end_terminals(TerminalEndReason::Revoked, of_device);
        self.terminals
            .drop_output(|connection| connection.device == device);
        self.terminals.starting.retain(|_, starting| {
            let keep = starting.connection.device != device;
            if !keep {
                let _ = starting.reply.try_send(Err(GONE.into()));
            }
            keep
        });
    }

    /// Ends every terminal and voids those starting and every setup code, as remote access turned
    /// off does. Returns the devices whose request it withdrew, to record.
    pub(super) fn end_all_terminals(&mut self) -> Vec<String> {
        self.end_terminals(TerminalEndReason::Revoked, |_| true);
        self.terminals.drop_output(|_| true);
        self.terminals.starting.clear();
        self.terminals.changed = true;
        self.terminals.setups.forget_all(self.terminals.now())
    }

    pub(super) fn record_withdrawn(&self, device: &str) -> Result<()> {
        let device = self.named(device);
        self.record_terminal_change(TerminalChangeKind::Withdrawn, &device, None)
    }

    /// Ends every terminal as the host stops, and waits for their shells.
    pub(super) fn quit_terminals(&mut self) {
        let open: Vec<_> = self.terminals.open.keys().cloned().collect();
        let ended = open
            .iter()
            .filter_map(|id| self.end_terminal(id, TerminalEndReason::HostQuit, None));
        let ended = ended.collect();
        self.terminals.starting.clear();
        self.terminals.finish(ended);
        self.terminals.retry_unsaved = Instant::now();
        self.save_terminals();
    }

    /// Records what ended, tries again every few seconds to save what was taken away, and says
    /// in the Inbox what was not, once the store takes it. Run after each event, when all that
    /// ends has ended.
    pub(super) fn save_terminals(&mut self) {
        for (id, ended, at) in std::mem::take(&mut self.terminals.closed) {
            log(self.host.terminal_closed(&id, &ended, at));
        }
        let new = std::mem::take(&mut self.terminals.new_unsaved);
        let due = Instant::now() >= self.terminals.retry_unsaved;
        if self.terminals.unsaved.is_empty() || !(due || new) {
            return;
        }
        // Nothing waits for a store that may stay locked.
        log(self
            .host
            .db
            .busy_timeout(Duration::ZERO)
            .map_err(Into::into));
        if due {
            self.retry_unsaved();
        }
        self.tell_unsaved();
        log(self.host.db.busy_timeout(BUSY_TIMEOUT).map_err(Into::into));
    }

    fn retry_unsaved(&mut self) {
        self.terminals.retry_unsaved = Instant::now() + RETRY;
        self.terminals.unsaved_tries = self.terminals.unsaved_tries.saturating_add(1);
        let unsaved: Vec<_> = self.terminals.unsaved.keys().cloned().collect();
        for change in unsaved {
            let written = match &change {
                Unsaved::Key(device) => self.host.forget_terminal_key(device).map(drop),
                Unsaved::Level(device) => {
                    let set = (self.host).set_device_level(device, AccessLevel::ViewOnly);
                    self.row_written(device, set)
                }
                Unsaved::Row(device) => {
                    let removed = self.host.remove_device(device);
                    self.row_written(device, removed)
                }
                Unsaved::Network(network) => self.host.remove_terminal_network(*network),
            };
            match (written, &change) {
                (Err(error), _) => self.log_unsaved(error),
                (Ok(()), Unsaved::Key(_) | Unsaved::Network(_)) => self.saved(change, true),
                (Ok(()), Unsaved::Level(device) | Unsaved::Row(device)) => {
                    // It may have connected since, under the level it had.
                    self.remote.close_device(device);
                    self.state_changed();
                    self.saved(change, true);
                }
            }
        }
    }

    /// A missing row needs no change.
    fn row_written(&self, device: &str, written: Result<()>) -> Result<()> {
        match self.row_saved(device, &written) {
            true => Ok(()),
            false => written,
        }
    }

    /// Reports a try that failed, the first few times: it goes on for as long as the host runs.
    fn log_unsaved(&self, error: anyhow::Error) {
        if self.logs_unsaved() {
            log(Err(error.context("Saving what was taken away")));
        }
    }

    pub(super) fn logs_unsaved(&self) -> bool {
        self.terminals.unsaved_tries <= LOGGED_TRIES
    }

    fn tell_unsaved(&mut self) {
        let untold = self.terminals.unsaved.iter().filter(|(_, told)| !**told);
        let untold: Vec<_> = untold.map(|(unsaved, _)| unsaved.clone()).collect();
        for unsaved in untold {
            if self.is_told(&unsaved.subject()) {
                self.terminals.unsaved.insert(unsaved, true);
                continue;
            }
            let device = unsaved.device().map(|device| self.named(device));
            let about = match &device {
                Some(device) => About::Device(device),
                None => About::Network(unsaved.subject()),
            };
            if let Err(error) = self.host.note_not_saved(&about, self.remote.now()) {
                return self.log_unsaved(error);
            }
            self.terminals.unsaved.insert(unsaved, true);
            self.terminals.noted.push(TerminalChangeKind::NotSaved);
            self.state_changed();
        }
    }

    fn is_told(&self, subject: &str) -> bool {
        (self.terminals.unsaved.iter()).any(|(other, told)| *told && other.subject() == subject)
    }

    /// Takes note of whether the store took in what was taken away. What it did not stays away
    /// all the same.
    pub(super) fn saved(&mut self, change: Unsaved, saved: bool) {
        if !saved {
            if self.terminals.unsaved.is_empty() {
                self.terminals.unsaved_tries = 0;
            }
            self.terminals.unsaved.entry(change).or_insert(false);
            self.terminals.new_unsaved = true;
            self.terminals.retry_unsaved = Instant::now() + RETRY;
            self.terminals.changed = true;
            self.terminals.tick();
            return;
        }
        if self.terminals.unsaved.remove(&change).is_none() {
            return;
        }
        self.terminals.changed = true;
        let subject = change.subject();
        if !(self.terminals.unsaved.keys()).any(|other| other.subject() == subject) {
            log(self.host.forget_not_saved(&subject));
            self.state_changed();
        }
    }

    /// Whether the store took in a change to a device's row. One that is not there needs none.
    pub(super) fn row_saved(&self, device: &str, written: &Result<()>) -> bool {
        written.is_ok() || matches!(self.host.device(device), Ok(None))
    }

    /// Ends the device's terminals and forgets its request and key. Says whether there was
    /// anything to turn off, and whether the store took it in: what is in memory ends first,
    /// whatever the store does.
    pub(super) fn turn_terminal_off(
        &mut self,
        device: &str,
        by: Option<&PairedName>,
    ) -> (bool, Result<()>) {
        let ended = self.end_device(device);
        self.forget_device(device, by, ended)
    }

    /// Ends what the device has of terminals in memory, and says whether it had anything.
    pub(super) fn end_device(&mut self, device: &str) -> bool {
        let (of_device, _) = self.terminals.count(device);
        self.end_device_terminals(device);
        self.terminals.forget_tokens(device);
        let now = self.terminals.now();
        let code = self.terminals.setups.forget(device, now);
        self.terminals.changed = true;
        code.is_some() || of_device > 0
    }

    /// Forgets the device's key, and records that its Terminal was turned off if that, or what
    /// `ended` in memory, changed anything.
    pub(super) fn forget_device(
        &mut self,
        device: &str,
        by: Option<&PairedName>,
        ended: bool,
    ) -> (bool, Result<()>) {
        let forgotten = self.host.forget_terminal_key(device).context(NOT_SAVED);
        self.saved(Unsaved::Key(device.into()), forgotten.is_ok());
        // One that could not be forgotten is off all the same, if the store has the device.
        let changed = ended
            || match &forgotten {
                Ok(was_on) => *was_on,
                Err(_) => !matches!(self.host.device(device), Ok(None)),
            };
        let recorded = match changed {
            true => {
                let name = self.named(device);
                self.record_terminal_change(TerminalChangeKind::TurnedOff, &name, by)
            }
            false => Ok(()),
        };
        (changed, forgotten.map(drop).and(recorded))
    }

    fn stop_terminal(&mut self, id: &str, device: &str, by: Option<&PairedName>) -> Result<()> {
        self.end_terminal(id, TerminalEndReason::Stopped, None);
        let name = self.named(device);
        self.record_terminal_change(TerminalChangeKind::Stopped, &name, by)
    }

    /// Ends what a device whose row cannot be read asked to end, when it is its own.
    pub(super) fn end_own_terminals(&mut self, device: &str, command: &Command) {
        match command {
            Command::TerminalForget => log(self.turn_terminal_off(device, None).1),
            Command::TerminalClose { terminal_id }
                if self.terminals.of_device(terminal_id, device).is_ok() =>
            {
                self.end_terminal(terminal_id, TerminalEndReason::Closed, None);
            }
            _ => {}
        }
    }

    fn record_terminal_change(
        &self,
        kind: TerminalChangeKind,
        device: &PairedName,
        by: Option<&PairedName>,
    ) -> Result<()> {
        let (about, at) = (About::Device(device), self.remote.now());
        self.host.record_terminal_change(kind, &about, by, at)
    }

    fn note_terminal_change(
        &mut self,
        kind: TerminalChangeKind,
        about: &About,
        by: Option<&PairedName>,
    ) -> Result<()> {
        let at = self.remote.now();
        self.host.note_terminal_change(kind, about, by, at)?;
        self.terminals.noted.push(kind);
        self.state_changed();
        Ok(())
    }

    fn paired(&self, device: &str) -> Result<PairedName> {
        let device = self.host.device(device)?;
        Ok(device.context("No paired device has that id")?.into())
    }

    /// The device as records name it, by its short id when the store does not have its name.
    fn named(&self, device: &str) -> PairedName {
        self.paired(device).unwrap_or_else(|_| PairedName {
            id: device.into(),
            name: pairing::shown_name(&pairing::name_id(device)),
        })
    }

    /// The paired devices, and those with an open terminal the store does not have, which may do
    /// nothing.
    fn devices_and_open(&self) -> Vec<Device> {
        let mut devices = or_default(self.host.devices());
        for open in self.terminals.open.values() {
            if !devices.iter().any(|device| device.id == open.device) {
                devices.push(Device {
                    name: pairing::name_id(&open.device),
                    id: open.device.clone(),
                    public_key: vec![],
                    level: AccessLevel::ViewOnly,
                    paired_at: 0,
                    last_connected_at: None,
                });
            }
        }
        devices
    }

    /// A moment on the uptime clock in Unix milliseconds.
    fn wall_time(&self, at: Duration) -> i64 {
        let now = self.terminals.now();
        self.remote.now() + at.as_millis() as i64 - now.as_millis() as i64
    }

    fn terminal_summary(&self, id: &str, open: &Open) -> TerminalSummary {
        TerminalSummary {
            terminal_id: id.into(),
            opened_at: open.opened_at,
            attached: open.away_until.is_none(),
            ends_at: open.away_until.map(|until| self.wall_time(until)),
        }
    }

    fn open_of(&self, device: &str) -> Vec<(&String, &Open)> {
        let mut open: Vec<_> = (self.terminals.open.iter())
            .filter(|(_, open)| open.device == device)
            .collect();
        open.sort_by_key(|(id, open)| (open.opened_at, (*id).clone()));
        open
    }

    fn terminal_summaries(&self, device: &str) -> Vec<TerminalSummary> {
        (self.open_of(device).into_iter())
            .map(|(id, open)| self.terminal_summary(id, open))
            .collect()
    }

    /// Runs one of the host's own commands about terminals.
    pub(super) fn terminal_access_command(&mut self, command: &Command) -> Result<Value> {
        self.expire_terminals();
        // Remote access may be off, and its key not read yet. Without it nothing is allowed, and
        // what takes access away works all the same.
        let rows = || -> Result<bool> {
            let (keys, _) = self.host.terminal_rows(Table::Keys)?;
            let (networks, _) = self.host.terminal_rows(Table::Networks)?;
            Ok(!keys.is_empty() || !networks.is_empty())
        };
        // Which writes what it finds, and what takes away does not wait for that.
        let takes_away = matches!(
            command,
            Command::TerminalDisable { .. }
                | Command::TerminalStop { .. }
                | Command::TerminalSetNetwork { allowed: false, .. }
        );
        if or_default(rows()) {
            log(self.remote.read_key().map(drop));
            if !takes_away {
                log(self.note_not_allowed());
            }
        }
        match command {
            Command::TerminalAccess => {}
            Command::TerminalHistory => {
                return Ok(serde_json::to_value(
                    self.host.terminal_history(self.remote.now())?,
                )?);
            }
            Command::TerminalEnrollOpen { device_id } => {
                let device = self.host.device(device_id)?;
                let device = device.context("No paired device has that id")?;
                ensure!(
                    device.level == AccessLevel::Control,
                    "{} needs Control to use a terminal",
                    pairing::shown_name(&device.name)
                );
                ensure!(self.remote.port().is_some(), "Turn on remote access first");
                let host_id = self.remote.host_id();
                self.withdraw_request(device_id)?;
                let now = self.terminals.now();
                let secret = self.terminals.setups.open(device_id, now)?;
                self.terminals.tick();
                self.terminals.changed = true;
                let expires_at = self.wall_time(now + crate::remote::setup::CODE_LIFE);
                return Ok(serde_json::to_value(TerminalQr {
                    payload: TerminalQrPayload {
                        terminal_secret: BASE64.encode(secret),
                        host_id,
                        device_id: device_id.clone(),
                    },
                    expires_at,
                })?);
            }
            Command::TerminalEnrollClose { device_id } => {
                self.withdraw_request(device_id)?;
            }
            Command::TerminalAllow { device_id, key_id } => {
                let device = self.host.device(device_id)?;
                let device = device.context("No paired device has that id")?;
                ensure!(
                    device.level == AccessLevel::Control,
                    "{} needs Control to use a terminal",
                    pairing::shown_name(&device.name)
                );
                ensure!(self.remote.port().is_some(), "Turn on remote access first");
                ensure!(
                    !self.terminals.denies(device_id),
                    "Taking Terminal away from {} was not saved. Do that again first",
                    pairing::shown_name(&device.name)
                );
                self.remote.read_key()?;
                let now = self.terminals.now();
                let key = self.terminals.setups.allow(device_id, key_id, now)?;
                // What the old key opened goes with it: a new face may be a new person.
                self.end_device_terminals(device_id);
                self.terminals.forget_tokens(device_id);
                let tag = self
                    .key_tag(&device, &key)
                    .context("No key to allow with")?;
                self.host.set_terminal_key(device_id, &key, &tag)?;
                let (kind, device) = (TerminalChangeKind::KeyAllowed, device.into());
                self.record_terminal_change(kind, &device, None)?;
                self.note_terminal_change(kind, &About::Device(&device), None)?;
                self.terminals.changed = true;
            }
            Command::TerminalDecline { device_id, key_id } => {
                let now = self.terminals.now();
                self.terminals.setups.take(device_id, key_id, now)?;
                let device = self.named(device_id);
                self.record_terminal_change(TerminalChangeKind::Declined, &device, None)?;
                self.terminals.changed = true;
            }
            Command::TerminalDisable { device_id } => {
                let (changed, taken) = self.turn_terminal_off(device_id, None);
                if !changed {
                    self.paired(device_id)?;
                }
                taken?;
            }
            Command::TerminalStop { terminal_id } => {
                let open = self.terminals.open.get(terminal_id).context(GONE)?;
                let device = open.device.clone();
                self.stop_terminal(terminal_id, &device, None)?;
            }
            Command::TerminalSetNetwork {
                network,
                allowed: true,
            } => {
                let network = Network::parse(network)?;
                let was_allowed = self.terminal_networks()?.contains(&network);
                self.remote.read_key()?;
                let tag = self.network_tag(network).context("No key to allow with")?;
                self.host.add_terminal_network(network, &tag)?;
                self.saved(Unsaved::Network(network), true);
                self.terminals.changed = true;
                if !was_allowed {
                    let (about, at) = (About::Network(network.to_string()), self.remote.now());
                    let kind = TerminalChangeKind::NetworkAdded;
                    (self.host).record_terminal_change(kind, &about, None, at)?;
                    self.note_terminal_change(kind, &about, None)?;
                }
            }
            Command::TerminalSetNetwork {
                network,
                allowed: false,
            } => {
                let network = Network::parse(network)?;
                let networks = self.terminal_networks();
                let was_allowed = self.terminals.denies_network(network)
                    || (networks.as_ref()).map_or(true, |all| all.contains(&network));
                // With none that can be read, nothing attached is from an allowed one.
                let mut left = or_default(networks);
                left.retain(|other| *other != network);
                self.end_terminals_outside(&left);
                self.terminals.changed = true;
                let removed = self.host.remove_terminal_network(network);
                self.saved(Unsaved::Network(network), removed.is_ok());
                let recorded = match was_allowed {
                    true => {
                        let about = About::Network(network.to_string());
                        let (kind, at) = (TerminalChangeKind::NetworkRemoved, self.remote.now());
                        self.host.record_terminal_change(kind, &about, None, at)
                    }
                    false => Ok(()),
                };
                removed.context(NOT_SAVED)?;
                recorded?;
            }
            Command::TerminalDismissNote { note_id } => {
                self.host.dismiss_terminal_note(note_id)?;
                self.state_changed();
            }
            Command::TerminalRemoveNotAllowed { id } => {
                let found = self.rows_not_allowed()?.listed;
                let (row, device) = (found.into_iter())
                    .find(|(row, _)| row.id() == *id)
                    .context("That is no longer there")?;
                self.host.delete_terminal_row(&row)?;
                let about = match &device {
                    Some(device) => About::Device(device),
                    None => About::Network(row.shown()),
                };
                let (kind, at) = (TerminalChangeKind::NotAllowedRemoved, self.remote.now());
                self.host.record_terminal_change(kind, &about, None, at)?;
                self.terminals.changed = true;
            }
            _ => bail!("Not a command about terminals"),
        }
        Ok(serde_json::to_value(self.terminal_access())?)
    }

    /// Forgets the device's setup code, and records it when a request goes with it.
    fn withdraw_request(&mut self, device: &str) -> Result<()> {
        self.terminals.changed = true;
        let now = self.terminals.now();
        let code = self.terminals.setups.forget(device, now);
        if code.is_some_and(|code| code.request.is_some()) {
            self.record_withdrawn(device)?;
        }
        Ok(())
    }

    /// Ends the terminals attached, or being opened, from outside the networks.
    fn end_terminals_outside(&mut self, networks: &[Network]) {
        let outside = |address: Ipv4Addr| !networks.iter().any(|network| network.holds(address));
        let attached_outside = |session: &session::Session| {
            (session.attached()).is_some_and(|connection| outside(connection.address))
        };
        self.end_terminals(TerminalEndReason::Revoked, |open| {
            attached_outside(&open.session)
        });
        self.terminals
            .drop_output(|connection| outside(connection.address));
        self.terminals.starting.retain(|_, starting| {
            let keep = !outside(starting.connection.address);
            if !keep {
                let _ = starting.reply.try_send(Err(GONE.into()));
            }
            keep
        });
    }

    /// Who may use a terminal. What cannot be read allows nothing, and what is open is listed
    /// all the same, so that it can be ended.
    fn terminal_access(&self) -> TerminalAccess {
        let devices = self.devices_and_open().into_iter().map(|device| {
            let key = or_default(self.terminal_key(&device));
            let setup = self.terminals.setups.get(&device.id).map(|setup| {
                let request = setup.request.as_ref();
                TerminalSetup {
                    shown_at: self.wall_time(setup.shown_at),
                    expires_at: self.wall_time(setup.expires_at()),
                    request: request.map(|request| TerminalRequest {
                        key_id: pairing::key_id(&request.public_key),
                        address: request.address.to_string(),
                        asked_at: self.wall_time(request.asked_at),
                        allow_at: self.wall_time(request.allow_at()),
                        another_key: request.another_key,
                    }),
                }
            });
            let open = self.open_of(&device.id).into_iter();
            let sessions = open.map(|(id, open)| OpenTerminal {
                summary: self.terminal_summary(id, open),
                address: (open.session.attached()).map(|from| from.address.to_string()),
            });
            TerminalAccessDevice {
                sessions: sessions.collect(),
                short_id: pairing::name_id(&device.id),
                device_id: device.id,
                name: pairing::shown_name(&device.name),
                level: device.level,
                enabled: key.is_some(),
                key_id: key.map(|key| pairing::key_id(&key)),
                setup,
            }
        });
        let networks = or_default(self.terminal_networks());
        let NotAllowed { listed, more } = or_default(self.rows_not_allowed());
        let not_allowed = listed.into_iter().map(|(row, device)| {
            let network = device.is_none().then(|| row.shown());
            let (device_id, device_name) = device.map(|device| (device.id, device.name)).unzip();
            TerminalNotAllowed {
                id: row.id(),
                short_id: device_id.as_deref().map(pairing::name_id),
                device_id,
                device_name,
                network,
            }
        });
        TerminalAccess {
            not_allowed: not_allowed.collect(),
            not_allowed_more: more as u64,
            devices: devices.collect(),
            networks: networks.iter().map(ToString::to_string).collect(),
        }
    }
}

/// What the store holds that this host did not allow.
#[derive(Default)]
struct NotAllowed {
    /// With the device a key is for.
    listed: Vec<(Row, Option<PairedName>)>,
    more: usize,
}

/// What was read, or nothing when the store could not be.
fn or_default<T: Default>(read: Result<T>) -> T {
    read.unwrap_or_else(|error| {
        eprintln!("Reading about terminals: {error:#}");
        T::default()
    })
}

/// What to attach to, and how.
struct Attach<'a> {
    terminal: &'a str,
    from: u64,
    size: Result<TerminalSize>,
}

fn size(columns: u16, rows: u16) -> Result<TerminalSize> {
    let side = 1..=MAX_TERMINAL_SIDE;
    ensure!(
        side.contains(&columns) && side.contains(&rows),
        "A terminal has 1 to {MAX_TERMINAL_SIDE} columns and rows"
    );
    Ok(TerminalSize { rows, columns })
}

/// Reports a record that could not be kept; what it is about has happened all the same.
fn log(recorded: Result<()>) {
    if let Err(error) = recorded {
        eprintln!("Recording a terminal: {error:#}");
    }
}
