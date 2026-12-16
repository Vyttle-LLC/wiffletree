//! Terminals in the store: each device's key, the networks they work from, the Inbox notes and
//! the history. Never what was typed or shown, nor a nonce, token or signature.
use super::networks::Network;
use crate::*;
use rusqlite::types::{Type, ValueRef};

/// Adds the tables, after `devices`. A key goes with its device's row; the history and the notes
/// stay, so they carry names of their own.
pub(crate) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS terminal_keys (
             device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
             public_key BLOB NOT NULL,
             tag BLOB
         );
         CREATE TABLE IF NOT EXISTS terminal_networks (network TEXT PRIMARY KEY, tag BLOB);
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
             more INTEGER,
             by_id TEXT,
             by_name TEXT
         );
         CREATE TABLE IF NOT EXISTS terminal_notes (
             id TEXT PRIMARY KEY,
             at INTEGER NOT NULL,
             kind TEXT NOT NULL,
             device_id TEXT,
             device_name TEXT,
             network TEXT,
             more INTEGER,
             by_id TEXT,
             by_name TEXT,
             unsaved INTEGER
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

/// The most terminals, and the most changes, the history keeps.
pub(crate) const HISTORY_ROWS: i64 = 1000;

/// Deletes the history past its time, and past its newest rows. A terminal's is counted from
/// when it closed, and one still open stays.
fn prune(db: &Connection, at: i64) -> Result<()> {
    let oldest = at - HISTORY;
    db.execute(
        "DELETE FROM terminal_sessions WHERE closed_at < ?1",
        [oldest],
    )?;
    db.execute("DELETE FROM terminal_changes WHERE at < ?1", [oldest])?;
    db.execute(
        "DELETE FROM terminal_sessions WHERE closed_at IS NOT NULL AND rowid NOT IN
         (SELECT rowid FROM terminal_sessions ORDER BY opened_at DESC, rowid DESC LIMIT ?1)",
        [HISTORY_ROWS],
    )?;
    db.execute(
        "DELETE FROM terminal_changes WHERE id NOT IN
         (SELECT id FROM terminal_changes ORDER BY at DESC, id DESC LIMIT ?1)",
        [HISTORY_ROWS],
    )?;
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
    /// What the store says is allowed, at most `MAX_ROWS`, which anything that can write to it
    /// may have said: the caller checks each one's tag. Also how many more there are, in the
    /// same read, since they may come and go between two.
    pub(crate) fn terminal_rows(&self, table: Table) -> Result<(Vec<Row>, usize)> {
        let mut statement = self.db.prepare(match table {
            Table::Keys => {
                "SELECT rowid, device_id, public_key, tag, (SELECT count(*) FROM terminal_keys)
                 FROM terminal_keys ORDER BY rowid LIMIT ?1"
            }
            Table::Networks => {
                "SELECT rowid, network, NULL, tag, (SELECT count(*) FROM terminal_networks)
                 FROM terminal_networks ORDER BY rowid LIMIT ?1"
            }
        })?;
        let mut all: usize = 0;
        let rows = statement.query_map([MAX_ROWS], |row| {
            all = row.get(4)?;
            Row::read(table, row)
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        // A damaged store may count fewer than it gives.
        let more = all.saturating_sub(rows.len());
        Ok((rows, more))
    }
    /// The device's own row among the keys, its tag unchecked.
    pub(crate) fn terminal_key_row(&self, device: &str) -> Result<Option<Row>> {
        let sql = "SELECT rowid, device_id, public_key, tag FROM terminal_keys
                   WHERE device_id = ?1 AND typeof(device_id) = 'text'";
        Ok(self
            .db
            .query_row(sql, [device], |row| Row::read(Table::Keys, row))
            .optional()?)
    }
    pub(crate) fn set_terminal_key(&self, device: &str, key: &[u8], tag: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_keys (device_id, public_key, tag)
             VALUES (?1, ?2, ?3)",
            params![device, key, tag],
        )?;
        Ok(())
    }
    pub(crate) fn delete_terminal_row(&self, row: &Row) -> Result<()> {
        let sql = match row.table {
            Table::Keys => "DELETE FROM terminal_keys WHERE rowid = ?1",
            Table::Networks => "DELETE FROM terminal_networks WHERE rowid = ?1",
        };
        self.db.execute(sql, [row.rowid])?;
        Ok(())
    }
    /// Forgets the device's key, and says whether it had one.
    pub(crate) fn forget_terminal_key(&self, device: &str) -> Result<bool> {
        let forgotten = self
            .db
            .execute("DELETE FROM terminal_keys WHERE device_id = ?1", [device])?;
        Ok(forgotten > 0)
    }
    pub(crate) fn add_terminal_network(&self, network: Network, tag: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_networks (network, tag) VALUES (?1, ?2)",
            params![network.to_string(), tag],
        )?;
        Ok(())
    }
    pub(crate) fn remove_terminal_network(&self, network: Network) -> Result<()> {
        self.db.execute(
            "DELETE FROM terminal_networks WHERE network = ?1",
            [network.to_string()],
        )?;
        Ok(())
    }
    /// Writes all of a record, or none of it.
    pub(crate) fn write_terminal_record(&self, record: &Record, at: i64) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        match record {
            Record::Opened { terminal, device } => {
                self.terminal_opened(terminal, device, at)?;
                let about = About::Device(device.clone());
                self.note_terminal_change(TerminalChangeKind::Opened, &about, None, at)?;
            }
            Record::Closed { terminal, ended } => self.terminal_closed(terminal, ended, at)?,
            Record::Change {
                kind,
                about,
                by,
                place,
            } => {
                if matches!(place, Place::History | Place::Both) {
                    self.record_terminal_change(*kind, about, by.as_ref(), at)?;
                }
                if matches!(place, Place::Inbox | Place::Both) {
                    self.note_terminal_change(*kind, about, by.as_ref(), at)?;
                }
            }
            Record::NotSaved {
                about,
                change,
                first,
            } => self.note_not_saved(about, *change, *first, at)?,
            Record::Saved { subject, change } => self.note_saved(subject, *change)?,
        }
        Ok(transaction.commit()?)
    }
    /// Records that a terminal opened.
    pub(crate) fn terminal_opened(&self, id: &str, device: &PairedName, at: i64) -> Result<()> {
        self.db.execute(
            "INSERT INTO terminal_sessions (id, device_id, device_name, opened_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, device.id, device.name, at],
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
        let (device, network, more) = about.parts();
        self.db.execute(
            "INSERT INTO terminal_changes
             (at, kind, device_id, device_name, network, more, by_id, by_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                at,
                tag(&kind)?,
                device.map(|device| &device.id),
                device.map(|device| &device.name),
                network,
                more,
                by.map(|by| &by.id),
                by.map(|by| &by.name)
            ],
        )?;
        prune(&self.db, at)
    }
    /// Notes a change in the Inbox, in place of the last such one.
    fn note_terminal_change(
        &self,
        kind: TerminalChangeKind,
        about: &About,
        by: Option<&PairedName>,
        at: i64,
    ) -> Result<()> {
        let (device, network, more) = about.parts();
        let device_id = device.map(|device| &device.id);
        let by_id = by.map(|by| &by.id);
        let kind = tag(&kind)?;
        let subject = device_id.or(network).map(String::as_str);
        let id = [Some(kind.as_str()), by_id.map(String::as_str), subject];
        let id: Vec<_> = id.into_iter().flatten().collect();
        self.db.execute(
            "INSERT OR REPLACE INTO terminal_notes
             (id, at, kind, device_id, device_name, network, more, by_id, by_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id.join(":"),
                at,
                kind,
                device_id,
                device.map(|device| &device.name),
                network,
                more,
                by_id,
                by.map(|by| &by.name)
            ],
        )?;
        Ok(())
    }
    /// Adds a change, a bit of its own, to what the one note of its subject says was not saved,
    /// and raises the note for the first. One dismissed meanwhile is not raised for another.
    fn note_not_saved(&self, about: &About, change: u8, first: bool, at: i64) -> Result<()> {
        let kind = TerminalChangeKind::NotSaved;
        let id = format!("{}:{}", tag(&kind)?, about.subject());
        // What one from before the host restarted says, which raising it again would lose.
        let before: Option<Option<i64>> = (self.db)
            .query_row(
                "SELECT unsaved FROM terminal_notes WHERE id = ?1",
                [&id],
                |row| row.get(0),
            )
            .optional()?;
        if first {
            self.record_terminal_change(kind, about, None, at)?;
            self.note_terminal_change(kind, about, None, at)?;
        }
        let unsaved = before.flatten().unwrap_or(0) | i64::from(change);
        self.db.execute(
            "UPDATE terminal_notes SET unsaved = ?2 WHERE id = ?1",
            params![id, unsaved],
        )?;
        Ok(())
    }
    /// Takes the change from what the note says was not saved, and the note with the last.
    fn note_saved(&self, subject: &str, change: u8) -> Result<()> {
        let id = format!("{}:{subject}", tag(&TerminalChangeKind::NotSaved)?);
        self.db.execute(
            "UPDATE terminal_notes SET unsaved = unsaved & ~?2 WHERE id = ?1",
            params![id, change],
        )?;
        self.db.execute(
            "DELETE FROM terminal_notes WHERE id = ?1 AND coalesce(unsaved, 0) = 0",
            [id],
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
            "SELECT id, at, kind, device_id, device_name, network, more, by_id, by_name
             FROM terminal_notes ORDER BY at, id",
        )?;
        let notes = statement.query_map([], |row| {
            Ok(TerminalNote {
                id: row.get(0)?,
                at: row.get(1)?,
                kind: named(row.get(2)?).unwrap_or(TerminalChangeKind::Unknown),
                short_id: short_id(row.get(3)?).unwrap_or_default(),
                device_name: shown(row.get(4)?).unwrap_or_default(),
                network: shown(row.get(5)?),
                more: row.get(6)?,
                by_short_id: short_id(row.get(7)?),
                turned_off_by: shown(row.get(8)?),
            })
        })?;
        // One that does not read, as something else may have written it, is left out.
        Ok((notes.flatten())
            .filter(|note| note.kind != TerminalChangeKind::Unknown)
            .collect())
    }
    /// The history of the last 30 days, the newest `HISTORY_ROWS` of each, with the terminals
    /// still open.
    pub(crate) fn terminal_history(&self, at: i64) -> Result<TerminalHistory> {
        let oldest = at - HISTORY;
        let mut statement = self.db.prepare(
            "SELECT id, device_id, device_name, opened_at, closed_at, reason, exit_status,
             bytes_in, bytes_out FROM terminal_sessions
             WHERE closed_at IS NULL OR rowid IN (SELECT rowid FROM terminal_sessions
             WHERE closed_at >= ?1 ORDER BY opened_at DESC, rowid DESC LIMIT ?2)
             ORDER BY opened_at DESC, rowid DESC",
        )?;
        let sessions = statement.query_map([oldest, HISTORY_ROWS], |row| {
            let device_id: String = row.get(1)?;
            Ok(TerminalRecord {
                terminal_id: row.get(0)?,
                short_id: pairing::shown_name(&pairing::name_id(&device_id)),
                device_id,
                device_name: pairing::shown_name(&row.get::<_, String>(2)?),
                opened_at: row.get(3)?,
                closed_at: row.get(4)?,
                reason: named(row.get(5)?),
                exit_status: row.get(6)?,
                bytes_in: row.get(7)?,
                bytes_out: row.get(8)?,
            })
        })?;
        let mut statement = self.db.prepare(
            "SELECT at, kind, device_id, device_name, network, more, by_id, by_name
             FROM terminal_changes WHERE at >= ?1 ORDER BY at DESC, id DESC LIMIT ?2",
        )?;
        let changes = statement.query_map([oldest, HISTORY_ROWS], |row| {
            let kind: String = row.get(1)?;
            Ok(TerminalChange {
                at: row.get(0)?,
                kind: named(Some(kind)).unwrap_or(TerminalChangeKind::Unknown),
                device_id: row.get(2)?,
                short_id: short_id(row.get(2)?),
                device_name: shown(row.get(3)?),
                network: shown(row.get(4)?),
                more: row.get(5)?,
                by: row.get(6)?,
                by_short_id: short_id(row.get(6)?),
                by_name: shown(row.get(7)?),
            })
        })?;
        // One written by a newer version, with a kind this one does not know, is left out, and
        // so is one that does not read.
        let changes = (changes.flatten())
            .filter(|change| change.kind != TerminalChangeKind::Unknown)
            .collect();
        Ok(TerminalHistory {
            sessions: sessions.flatten().collect(),
            changes,
        })
    }
}

/// As a person is shown it: cleaned when written, but something else may have written it.
fn shown(text: Option<String>) -> Option<String> {
    text.map(|text| pairing::shown_name(&text))
}

fn short_id(id: Option<String>) -> Option<String> {
    shown(id.map(|id| pairing::name_id(&id)))
}

/// The most keys, and the most networks, that are looked at.
pub(crate) const MAX_ROWS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Keys,
    Networks,
}

/// A row of what is allowed, as the store has it.
pub(crate) struct Row {
    pub(crate) table: Table,
    rowid: i64,
    /// The device a key is for, or the network.
    of: Vec<u8>,
    of_text: bool,
    pub(crate) key: Vec<u8>,
    pub(crate) tag: Vec<u8>,
}
impl Row {
    fn read(table: Table, row: &rusqlite::Row) -> rusqlite::Result<Self> {
        Ok(Self {
            table,
            rowid: row.get(0)?,
            of_text: row.get_ref(1)?.data_type() == Type::Text,
            of: bytes(row.get_ref(1)?),
            key: bytes(row.get_ref(2)?),
            tag: bytes(row.get_ref(3)?),
        })
    }
    pub(crate) fn id(&self) -> String {
        let table = match self.table {
            Table::Keys => "key",
            Table::Networks => "network",
        };
        format!("{table}:{}", self.rowid)
    }
    /// The device or network it names, if that is text. The same bytes as a blob are another
    /// value to the store, which deleting by text would miss.
    pub(crate) fn of(&self) -> Option<&str> {
        let text = self.of_text.then_some(&self.of)?;
        std::str::from_utf8(text).ok()
    }
    /// What it names as a person is shown it, whatever it is.
    pub(crate) fn shown(&self) -> String {
        let text = pairing::device_name(&String::from_utf8_lossy(&self.of));
        pairing::shown_name(&text)
    }
    /// All of it, to tell it from another.
    pub(crate) fn content(&self) -> Vec<u8> {
        let table = self.id();
        let fields = [table.as_bytes(), &self.of, &self.key, &self.tag];
        fields
            .iter()
            .flat_map(|field| [&field.len().to_be_bytes()[..], field].concat())
            .collect()
    }
}

/// A value as bytes, whatever its type: the column's type binds no one who writes to the store.
fn bytes(value: ValueRef) -> Vec<u8> {
    match value {
        ValueRef::Null => vec![],
        ValueRef::Integer(number) => number.to_string().into_bytes(),
        ValueRef::Real(number) => number.to_string().into_bytes(),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.to_vec(),
    }
}

/// Something to keep about terminals, which the store may be slow to take.
pub(crate) enum Record {
    Opened {
        terminal: String,
        device: PairedName,
    },
    Closed {
        terminal: String,
        ended: Ended,
    },
    Change {
        kind: TerminalChangeKind,
        about: About,
        by: Option<PairedName>,
        place: Place,
    },
    /// A change that takes away was not saved, the first of its subject's or another.
    NotSaved {
        about: About,
        change: u8,
        first: bool,
    },
    /// It is saved, so the note that it was not goes, unless it is about others too.
    Saved {
        subject: String,
        change: u8,
    },
}
/// Where a change is kept.
pub(crate) enum Place {
    History,
    Inbox,
    Both,
}
impl Record {
    /// What it is about. Those about one thing are written in order.
    pub(crate) fn subject(&self) -> &str {
        match self {
            Self::Opened { terminal, .. } | Self::Closed { terminal, .. } => terminal,
            Self::Change { about, .. } | Self::NotSaved { about, .. } => about.subject(),
            Self::Saved { subject, .. } => subject,
        }
    }
    /// The kind of the note it raises.
    pub(crate) fn noted(&self) -> Option<TerminalChangeKind> {
        match self {
            Self::Opened { .. } => Some(TerminalChangeKind::Opened),
            Self::Change {
                kind,
                place: Place::Inbox | Place::Both,
                ..
            } => Some(*kind),
            Self::NotSaved { first: true, .. } => Some(TerminalChangeKind::NotSaved),
            _ => None,
        }
    }
}

/// What a change is about.
pub(crate) enum About {
    Device(PairedName),
    Network(String),
    /// How many: more keys and networks than are listed, or records that were lost.
    More(usize),
}
impl About {
    fn subject(&self) -> &str {
        match self {
            Self::Device(device) => &device.id,
            Self::Network(network) => network,
            Self::More(_) => "",
        }
    }
    fn parts(&self) -> (Option<&PairedName>, Option<&String>, Option<usize>) {
        match self {
            Self::Device(device) => (Some(device), None, None),
            Self::Network(network) => (None, Some(network), None),
            Self::More(count) => (None, None, Some(*count)),
        }
    }
}

/// A device's id and its name as it is shown, which records of it keep once it is removed.
#[derive(Clone)]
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
        host.set_terminal_key(&phone.id, b"key", b"tag").unwrap();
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
        let (kind, about) = (TerminalChangeKind::TurnedOff, About::Device(phone.clone()));
        host.record_terminal_change(kind, &about, Some(&phone), at - 1)
            .unwrap();

        host.remove_device(&phone.id).unwrap();

        assert!(host.terminal_rows(Table::Keys).unwrap().0.is_empty());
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
        for table in [Table::Keys, Table::Networks] {
            assert!(host.terminal_rows(table).unwrap().0.is_empty());
        }
        assert!(host.terminal_notes().unwrap().is_empty());
        assert!(host.terminal_history(now()).unwrap().sessions.is_empty());
        assert_eq!(version(), before, "an older build still opens it");
    }

    #[test]
    fn a_store_whose_count_is_less_than_its_rows_gives_the_rows() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        // Gives one row or two each time it is read, so the count and the rows disagree.
        let view = "DROP TABLE terminal_networks;
            CREATE VIEW terminal_networks AS
            SELECT 1 AS rowid, 'one' AS network, NULL AS tag
            UNION ALL SELECT 2, 'two', NULL WHERE random() > 0";
        host.db.execute_batch(view).unwrap();
        let reads = (0..200).map(|_| host.terminal_rows(Table::Networks).unwrap());
        let seen: std::collections::HashSet<_> =
            reads.map(|(rows, more)| (rows.len(), more)).collect();
        assert!(seen.contains(&(2, 0)) && seen.contains(&(1, 1)), "{seen:?}");
    }

    #[test]
    fn rows_that_come_and_go_meanwhile_are_counted_with_those_read() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let store = Connection::open(home.path().join(STORE_FILE)).unwrap();
        store.execute_batch("PRAGMA synchronous = OFF").unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let stopping = &stop;
        std::thread::scope(|scope| {
            let stop = stopping;
            scope.spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let come_and_go = "BEGIN;
                        WITH RECURSIVE n(i) AS
                            (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1005)
                        INSERT INTO terminal_networks (network) SELECT i FROM n;
                        COMMIT; DELETE FROM terminal_networks;";
                    store.execute_batch(come_and_go).unwrap();
                }
            });
            let mut seen = std::collections::HashSet::new();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let (mut reads, mut odd) = (0, vec![]);
            while (reads < 3000 || seen.len() < 2) && std::time::Instant::now() < deadline {
                let (rows, more) = host.terminal_rows(Table::Networks).unwrap();
                if ![(0, 0), (MAX_ROWS, 5)].contains(&(rows.len(), more)) {
                    odd.push((rows.len(), more));
                }
                seen.insert(rows.len());
                reads += 1;
            }
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            assert_eq!(seen.len(), 2, "they came and went");
            assert!(odd.is_empty(), "{odd:?}");
        });
    }

    #[test]
    fn a_record_of_a_kind_a_later_version_wrote_is_left_out() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let at = now();
        for kind in ["kind of a later version", "network_added"] {
            let insert = "INSERT INTO terminal_notes (id, at, kind) VALUES (?1, ?2, ?1)";
            host.db.execute(insert, params![kind, at]).unwrap();
            let insert = "INSERT INTO terminal_changes (at, kind) VALUES (?1, ?2)";
            host.db.execute(insert, params![at, kind]).unwrap();
        }
        let notes = host.terminal_notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, TerminalChangeKind::NetworkAdded);
        assert_eq!(host.terminal_history(at).unwrap().changes.len(), 1);
    }

    #[test]
    fn the_history_keeps_thirty_days_and_what_is_open() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let key = workspace_core::pairing::KeyPair::generate().unwrap();
        let device = host.add_device(&key.public_key(), "iPhone", 1).unwrap();
        let phone = PairedName::from(device);
        let about = About::Device(phone.clone());
        let at = now();
        let record =
            |at| host.record_terminal_change(TerminalChangeKind::KeyAllowed, &about, None, at);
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

    #[test]
    fn the_history_keeps_its_newest_rows_and_what_is_open() {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open(home.path()).unwrap();
        let key = workspace_core::pairing::KeyPair::generate().unwrap();
        let device = host.add_device(&key.public_key(), "iPhone", 1).unwrap();
        let phone = PairedName::from(device);
        let about = About::Device(phone.clone());
        let at = now();
        let ended = Ended {
            reason: TerminalEndReason::Closed,
            exit_status: None,
            bytes_in: 0,
            bytes_out: 0,
        };
        host.terminal_opened("open", &phone, at - 1).unwrap();
        let more = HISTORY_ROWS + 5;
        for n in 0..more {
            let id = n.to_string();
            host.terminal_opened(&id, &phone, at + n).unwrap();
            host.terminal_closed(&id, &ended, at + n).unwrap();
            (host.record_terminal_change(TerminalChangeKind::KeyAllowed, &about, None, at + n))
                .unwrap();
        }
        let rows = |table: &str| -> i64 {
            let count = format!("SELECT count(*) FROM {table}");
            host.db.query_row(&count, [], |row| row.get(0)).unwrap()
        };
        let kept = (rows("terminal_sessions"), rows("terminal_changes"));
        assert_eq!(kept, (HISTORY_ROWS + 1, HISTORY_ROWS));
        let shown = host.terminal_history(at + more).unwrap();
        let told = (shown.sessions.len() as i64, shown.changes.len() as i64);
        assert_eq!(told, (HISTORY_ROWS + 1, HISTORY_ROWS));
        let newest = more - 1;
        assert_eq!(shown.sessions[0].terminal_id, newest.to_string());
        assert_eq!(shown.sessions.last().unwrap().terminal_id, "open");
        assert_eq!(shown.changes[0].at, at + newest);
    }
}
