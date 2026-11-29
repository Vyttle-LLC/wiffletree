//! Terminals in the store: each device's key, the networks they work from, the Inbox notes and
//! the history. Never what was typed or shown, nor a nonce, token or signature.
use super::networks::Network;
use crate::*;

/// Adds the tables, after `devices`. A key goes with its device's row; the history and the notes
/// stay, so they carry names of their own.
pub(crate) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS terminal_keys (
             device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
             public_key BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS terminal_networks (network TEXT PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS terminal_sessions (
             id TEXT PRIMARY KEY,
             device_id TEXT NOT NULL,
             device_name TEXT NOT NULL,
             opened_at INTEGER NOT NULL,
             closed_at INTEGER,
             reason TEXT,
             exit_status INTEGER,
             bytes_in INTEGER NOT NULL DEFAULT 0,
             bytes_out INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS terminal_changes (
             id INTEGER PRIMARY KEY,
             at INTEGER NOT NULL,
             kind TEXT NOT NULL,
             device_id TEXT,
             device_name TEXT,
             network TEXT,
             by_id TEXT,
             by_name TEXT
         );
         CREATE TABLE IF NOT EXISTS terminal_notes (
             id TEXT PRIMARY KEY,
             at INTEGER NOT NULL,
             change TEXT,
             device_id TEXT,
             device_name TEXT,
             network TEXT,
             by_id TEXT,
             by_name TEXT
         );",
    )?;
    // A host that did not stop in order left them open; its terminals ended with it.
    db.execute(
        "UPDATE terminal_sessions SET closed_at = ?1, reason = ?2 WHERE closed_at IS NULL",
        params![now(), tag(&TerminalEndReason::HostQuit)?],
    )?;
    prune(db, now())
}

/// How long the history is kept, in milliseconds.
const HISTORY: i64 = 30 * 24 * 60 * 60 * 1000;

/// Deletes the history past its time. A terminal's is counted from when it closed.
fn prune(db: &Connection, at: i64) -> Result<()> {
    let oldest = at - HISTORY;
    db.execute(
        "DELETE FROM terminal_sessions WHERE closed_at < ?1",
        [oldest],
    )?;
    db.execute("DELETE FROM terminal_changes WHERE at < ?1", [oldest])?;
    Ok(())
}

/// Reads what `tag` wrote, or `None` for one this version does not know.
fn named<T: serde::de::DeserializeOwned>(name: Option<String>) -> Option<T> {
    serde_json::from_value(Value::String(name?)).ok()
}

/// How much went through a session, and how it ended.
pub(crate) struct Ended {
    pub(crate) reason: TerminalEndReason,
    pub(crate) exit_status: Option<i32>,
    pub(crate) bytes_in: u64,
    pub(crate) bytes_out: u64,
}

impl Host {
    /// The device's enrolled Face ID key. A device with one has its Terminal switch on.
    pub(crate) fn terminal_key(&self, device: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT public_key FROM terminal_keys WHERE device_id = ?1",
                [device],
                |row| row.get(0),
            )
            .optional()?)
    }
    pub(crate) fn set_terminal_key(&self, device: &str, key: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_keys (device_id, public_key) VALUES (?1, ?2)",
            params![device, key],
        )?;
        Ok(())
    }
    /// Forgets the device's key, and says whether it had one.
    pub(crate) fn forget_terminal_key(&self, device: &str) -> Result<bool> {
        let forgotten = self
            .db
            .execute("DELETE FROM terminal_keys WHERE device_id = ?1", [device])?;
        Ok(forgotten > 0)
    }
    pub(crate) fn terminal_networks(&self) -> Result<Vec<Network>> {
        let mut statement = self
            .db
            .prepare("SELECT network FROM terminal_networks ORDER BY network")?;
        let networks = statement.query_map([], |row| row.get::<_, String>(0))?;
        networks.map(|network| Network::parse(&network?)).collect()
    }
    /// Adds or removes a network, and says whether that changed anything.
    pub(crate) fn set_terminal_network(&self, network: Network, allowed: bool) -> Result<bool> {
        let network = network.to_string();
        let sql = match allowed {
            true => "INSERT OR IGNORE INTO terminal_networks (network) VALUES (?1)",
            false => "DELETE FROM terminal_networks WHERE network = ?1",
        };
        Ok(self.db.execute(sql, [network])? > 0)
    }
    /// Records that a terminal opened, and notes it in the Inbox in place of the device's last
    /// note.
    pub(crate) fn terminal_opened(&self, id: &str, device: &PairedName, at: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO terminal_sessions (id, device_id, device_name, opened_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, device.id, device.name, at],
        )?;
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_notes (id, at, device_id, device_name)
             VALUES (?1, ?2, ?3, ?4)",
            params![format!("opened:{}", device.id), at, device.id, device.name],
        )?;
        prune(&self.db, at)
    }
    pub(crate) fn terminal_closed(&self, id: &str, ended: &Ended, at: i64) -> Result<()> {
        self.db.execute(
            "UPDATE terminal_sessions SET closed_at = ?2, reason = ?3, exit_status = ?4,
             bytes_in = ?5, bytes_out = ?6 WHERE id = ?1",
            params![
                id,
                at,
                tag(&ended.reason)?,
                ended.exit_status,
                ended.bytes_in,
                ended.bytes_out
            ],
        )?;
        prune(&self.db, at)
    }
    pub(crate) fn record_terminal_change(
        &self,
        kind: TerminalChangeKind,
        about: &About,
        by: Option<&PairedName>,
        at: i64,
    ) -> Result<()> {
        let (device, network) = about.parts();
        self.db.execute(
            "INSERT INTO terminal_changes
             (at, kind, device_id, device_name, network, by_id, by_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                at,
                tag(&kind)?,
                device.map(|device| &device.id),
                device.map(|device| &device.name),
                network,
                by.map(|by| &by.id),
                by.map(|by| &by.name)
            ],
        )?;
        prune(&self.db, at)
    }
    /// Notes a change in the Inbox, in place of the last such one.
    pub(crate) fn note_terminal_change(
        &self,
        kind: TerminalChangeKind,
        about: &About,
        by: Option<&PairedName>,
        at: i64,
    ) -> Result<()> {
        let (device, network) = about.parts();
        let device_id = device.map(|device| &device.id);
        let by_id = by.map(|by| &by.id);
        let kind = tag(&kind)?;
        let subject = device_id.or(network).map(String::as_str);
        let id = [Some(kind.as_str()), by_id.map(String::as_str), subject];
        let id: Vec<_> = id.into_iter().flatten().collect();
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_notes
             (id, at, change, device_id, device_name, network, by_id, by_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id.join(":"),
                at,
                kind,
                device_id,
                device.map(|device| &device.name),
                network,
                by_id,
                by.map(|by| &by.name)
            ],
        )?;
        Ok(())
    }
    pub(crate) fn dismiss_terminal_note(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM terminal_notes WHERE id = ?1", [id])?;
        Ok(())
    }
    pub(crate) fn terminal_notes(&self) -> Result<Vec<TerminalNote>> {
        let mut statement = self.db.prepare(
            "SELECT id, at, change, device_id, device_name, network, by_id, by_name
             FROM terminal_notes ORDER BY at, id",
        )?;
        let notes = statement.query_map([], |row| {
            Ok(TerminalNote {
                id: row.get(0)?,
                at: row.get(1)?,
                change: named(row.get(2)?),
                short_id: short_id(row.get(3)?).unwrap_or_default(),
                device_name: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                network: row.get(5)?,
                by_short_id: short_id(row.get(6)?),
                turned_off_by: row.get(7)?,
            })
        })?;
        Ok(notes.collect::<rusqlite::Result<_>>()?)
    }
    /// The history of the last 30 days, with the terminals open longer.
    pub(crate) fn terminal_history(&self, at: i64) -> Result<TerminalHistory> {
        let oldest = at - HISTORY;
        let mut statement = self.db.prepare(
            "SELECT id, device_id, device_name, opened_at, closed_at, reason, exit_status,
             bytes_in, bytes_out FROM terminal_sessions
             WHERE closed_at IS NULL OR closed_at >= ?1 ORDER BY opened_at DESC, rowid DESC",
        )?;
        let sessions = statement.query_map([oldest], |row| {
            let device_id: String = row.get(1)?;
            Ok(TerminalRecord {
                terminal_id: row.get(0)?,
                short_id: pairing::name_id(&device_id),
                device_id,
                device_name: row.get(2)?,
                opened_at: row.get(3)?,
                closed_at: row.get(4)?,
                reason: named(row.get(5)?),
                exit_status: row.get(6)?,
                bytes_in: row.get(7)?,
                bytes_out: row.get(8)?,
            })
        })?;
        let mut statement = self.db.prepare(
            "SELECT at, kind, device_id, device_name, network, by_id, by_name
             FROM terminal_changes WHERE at >= ?1 ORDER BY at DESC, id DESC",
        )?;
        let changes = statement.query_map([oldest], |row| {
            let kind: String = row.get(1)?;
            let change = named(Some(kind)).map(|kind| (row.get(0), kind));
            let Some((at, kind)) = change else {
                return Ok(None);
            };
            Ok(Some(TerminalChange {
                at: at?,
                kind,
                device_id: row.get(2)?,
                short_id: short_id(row.get(2)?),
                device_name: row.get(3)?,
                network: row.get(4)?,
                by: row.get(5)?,
                by_short_id: short_id(row.get(5)?),
                by_name: row.get(6)?,
            }))
        })?;
        Ok(TerminalHistory {
            sessions: sessions.collect::<rusqlite::Result<_>>()?,
            // One written by a newer version, with a kind this one does not know, is left out.
            changes: (changes.collect::<rusqlite::Result<Vec<_>>>()?)
                .into_iter()
                .flatten()
                .collect(),
        })
    }
}

fn short_id(id: Option<String>) -> Option<String> {
    id.map(|id| pairing::name_id(&id))
}

/// What a change is about.
pub(crate) enum About<'a> {
    Device(&'a PairedName),
    Network(String),
}
impl About<'_> {
    fn parts(&self) -> (Option<&PairedName>, Option<&String>) {
        match self {
            Self::Device(device) => (Some(device), None),
            Self::Network(network) => (None, Some(network)),
        }
    }
}

/// A device's id and its name as it is shown, which records of it keep once it is removed.
pub(crate) struct PairedName {
    pub(crate) id: String,
    pub(crate) name: String,
}
impl From<remote::devices::Device> for PairedName {
    fn from(device: remote::devices::Device) -> Self {
        Self {
            id: device.id,
            name: pairing::shown_name(&device.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_devices_key_goes_and_its_history_stays() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let key = workspace_core::pairing::KeyPair::generate().unwrap();
        let device = host.add_device(&key.public_key(), "iPhone", 1).unwrap();
        let phone = PairedName::from(device);
        host.set_terminal_key(&phone.id, b"key").unwrap();
        let at = now();
        host.terminal_opened("t1", &phone, at - 4).unwrap();
        host.terminal_opened("t2", &phone, at - 3).unwrap();
        let ended = Ended {
            reason: TerminalEndReason::Exited,
            exit_status: Some(3),
            bytes_in: 5,
            bytes_out: 6,
        };
        host.terminal_closed("t1", &ended, at - 2).unwrap();
        let (kind, about) = (TerminalChangeKind::TurnedOff, About::Device(&phone));
        host.record_terminal_change(kind, &about, Some(&phone), at - 1)
            .unwrap();
        assert_eq!(host.terminal_notes().unwrap().len(), 1, "the last replaced");

        host.remove_device(&phone.id).unwrap();

        assert_eq!(host.terminal_key(&phone.id).unwrap(), None);
        drop(host);
        let host = Host::open(home.path()).unwrap();
        let TerminalHistory { sessions, changes } = host.terminal_history(at).unwrap();
        assert_eq!(sessions[1].reason, Some(TerminalEndReason::Exited));
        assert_eq!(
            (sessions[1].exit_status, sessions[1].bytes_out),
            (Some(3), 6)
        );
        assert_eq!(
            sessions[0].reason,
            Some(TerminalEndReason::HostQuit),
            "one a host left open ended with it"
        );
        assert_eq!(changes[0].kind, TerminalChangeKind::TurnedOff);
        assert_eq!(changes[0].by_name.as_deref(), Some("iPhone"));
    }

    #[test]
    fn a_store_from_before_terminals_gains_empty_tables_and_keeps_its_devices_and_version() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let key = workspace_core::pairing::KeyPair::generate().unwrap();
        let phone = host.add_device(&key.public_key(), "iPhone", 1).unwrap();
        drop(host);
        let store = Connection::open(home.path().join(STORE_FILE)).unwrap();
        let version = || -> i64 {
            store
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap()
        };
        let before = version();
        store
            .execute_batch(
                "DROP TABLE terminal_keys; DROP TABLE terminal_networks;
                 DROP TABLE terminal_sessions; DROP TABLE terminal_changes;
                 DROP TABLE terminal_notes;",
            )
            .unwrap();

        let host = Host::open(home.path()).unwrap();

        assert_eq!(host.device(&phone.id).unwrap(), Some(phone.clone()));
        assert_eq!(host.terminal_key(&phone.id).unwrap(), None);
        assert!(host.terminal_networks().unwrap().is_empty());
        assert!(host.terminal_notes().unwrap().is_empty());
        assert!(host.terminal_history(now()).unwrap().sessions.is_empty());
        assert_eq!(version(), before, "an older build still opens it");
    }

    #[test]
    fn networks_are_kept_once_and_can_be_removed() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        assert!(host.terminal_networks().unwrap().is_empty());
        let network = Network::parse("192.168.2.0/24").unwrap();
        let set = |allowed| host.set_terminal_network(network, allowed).unwrap();
        assert!(set(true) && !set(true), "the second changes nothing");
        assert_eq!(host.terminal_networks().unwrap(), [network]);
        assert!(set(false) && !set(false));
        assert!(host.terminal_networks().unwrap().is_empty());
    }

    #[test]
    fn the_history_keeps_thirty_days_and_what_is_open() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let key = workspace_core::pairing::KeyPair::generate().unwrap();
        let device = host.add_device(&key.public_key(), "iPhone", 1).unwrap();
        let phone = PairedName::from(device);
        let about = About::Device(&phone);
        let at = now();
        let record =
            |at| host.record_terminal_change(TerminalChangeKind::Allowed, &about, None, at);
        let ended = || Ended {
            reason: TerminalEndReason::Closed,
            exit_status: None,
            bytes_in: 0,
            bytes_out: 0,
        };
        let old = at - HISTORY;
        record(old - 1).unwrap();
        for id in ["still open", "closed too long ago", "closed in time"] {
            host.terminal_opened(id, &phone, old - 2).unwrap();
        }
        host.terminal_closed("closed too long ago", &ended(), old - 1)
            .unwrap();
        host.terminal_closed("closed in time", &ended(), old)
            .unwrap();
        let rows = |table: &str| -> i64 {
            let count = format!("SELECT count(*) FROM {table}");
            host.db.query_row(&count, [], |row| row.get(0)).unwrap()
        };
        // Nothing was written since, and still only the last 30 days are told.
        let shown = host.terminal_history(at).unwrap();
        assert_eq!((shown.sessions.len(), shown.changes.len()), (2, 0));
        assert_eq!(
            (rows("terminal_sessions"), rows("terminal_changes")),
            (3, 1)
        );
        record(at).unwrap();
        assert_eq!(
            (rows("terminal_sessions"), rows("terminal_changes")),
            (2, 1)
        );
        record(old - 1).unwrap();
        drop(host);
        let host = Host::open(home.path()).unwrap();
        let stored: i64 = (host.db)
            .query_row("SELECT count(*) FROM terminal_changes", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, 1, "and a start prunes too");
    }
}
