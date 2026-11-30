//! Face ID for Control in the store: each device's key and exemption, the switch's row, the Inbox
//! notes and the history. Anything that can write to the store may have written any of it, so a
//! key, exemption or code counts only with its tag. Never a nonce, token, secret, proof or code.
use super::{code_tag, exemption_tag, key_tag, switch_tag};
use crate::terminal::store::{PairedName, Place};
use crate::*;
use remote::devices::Device;
use rusqlite::{
    Transaction, TransactionBehavior,
    types::{Type, ValueRef},
};
use workspace_core::{face_id, pairing::KeyPair};

/// Adds the tables, after `devices`. A key or exemption goes with its device's row; the rest
/// stays.
pub(crate) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS control_keys (
             device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
             public_key BLOB NOT NULL,
             tag BLOB,
             code_tag BLOB
         );
         CREATE TABLE IF NOT EXISTS control_exempt (
             device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
             tag BLOB
         );
         CREATE TABLE IF NOT EXISTS control_switch (
             id INTEGER PRIMARY KEY,
             state TEXT NOT NULL,
             number BLOB NOT NULL,
             change BLOB NOT NULL,
             tag BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS control_changes (
             id INTEGER PRIMARY KEY,
             at INTEGER NOT NULL,
             kind TEXT NOT NULL,
             device_id TEXT,
             device_name TEXT,
             more INTEGER
         );
         CREATE TABLE IF NOT EXISTS control_notes (
             id TEXT PRIMARY KEY,
             at INTEGER NOT NULL,
             kind TEXT NOT NULL,
             device_id TEXT,
             device_name TEXT,
             more INTEGER,
             unsaved INTEGER
         );",
    )?;
    Ok(())
}

/// How long the history is kept, in milliseconds.
const HISTORY: i64 = 30 * 24 * 60 * 60 * 1000;
/// The most keys, and the most exemptions, that are looked at.
pub(crate) const MAX_ROWS: usize = 1000;
/// The switch's columns. A table with others is not one this host reads.
const SWITCH_COLUMNS: &str = "id,state,number,change,tag";

/// Why a recovery code recovers nothing, whatever is wrong.
pub const WRONG_RECOVERY_CODE: &str = "That recovery code doesn't work";
/// Why a key may not become the Control key.
pub const USE_A_NEW_KEY: &str = "Use a new key for Face ID for Control";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    Keys,
    Exemptions,
}

/// A row of what is allowed, as the store has it.
pub(crate) struct Row {
    pub(crate) table: Table,
    rowid: i64,
    /// The device it is for.
    of: Vec<u8>,
    of_text: bool,
    /// Empty for an exemption.
    pub(crate) key: Vec<u8>,
    tag: Vec<u8>,
    /// Whether the key and the tag are stored as what they are.
    blobs: bool,
    /// Of the code, whatever it is worth.
    code_tag: Vec<u8>,
}
impl Row {
    fn read(table: Table, row: &rusqlite::Row) -> rusqlite::Result<Self> {
        let blob = |at| Ok::<_, rusqlite::Error>(row.get_ref(at)?.data_type() == Type::Blob);
        Ok(Self {
            table,
            rowid: row.get(0)?,
            of_text: row.get_ref(1)?.data_type() == Type::Text,
            of: bytes(row.get_ref(1)?),
            blobs: blob(3)? && (table == Table::Exemptions || blob(2)?),
            key: bytes(row.get_ref(2)?),
            tag: bytes(row.get_ref(3)?),
            code_tag: match blob(4)? {
                true => bytes(row.get_ref(4)?),
                false => vec![],
            },
        })
    }
    pub(crate) fn id(&self) -> String {
        let table = match self.table {
            Table::Keys => "key",
            Table::Exemptions => "exempt",
        };
        format!("{table}:{}", self.rowid)
    }
    /// The device it names, if that is text: the same bytes as a blob are another value to the
    /// store, which deleting by text would miss.
    pub(crate) fn of(&self) -> Option<&str> {
        let text = self.of_text.then_some(&self.of)?;
        std::str::from_utf8(text).ok()
    }
    /// What it names as a person is shown it, whatever it is.
    pub(crate) fn shown(&self) -> String {
        let text = pairing::device_name(&String::from_utf8_lossy(&self.of));
        pairing::shown_name(&text)
    }
    /// All of it but the code, to tell it from another.
    pub(crate) fn content(&self) -> Vec<u8> {
        let id = self.id();
        let fields = [id.as_bytes(), &self.of, &self.key, &self.tag];
        fields
            .iter()
            .flat_map(|field| [&field.len().to_be_bytes()[..], field].concat())
            .collect()
    }
    /// Whether this host allowed it, for this very device.
    pub(crate) fn is_allowed(&self, host: &KeyPair, device: &Device) -> bool {
        let tag = match self.table {
            Table::Keys => key_tag(host, device, &self.key),
            Table::Exemptions => exemption_tag(host, device),
        };
        self.of() == Some(&device.id) && self.blobs && face_id::same_bytes(&self.tag, &tag)
    }
    /// Whether it has a code's tag. Only typing the code tells whether that is the host's own.
    pub(crate) fn has_code(&self) -> bool {
        self.code_tag.len() == 32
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

/// Where `table`'s rows are, and what is read of each.
fn select(table: Table) -> &'static str {
    match table {
        Table::Keys => "SELECT rowid, device_id, public_key, tag, code_tag",
        Table::Exemptions => "SELECT rowid, device_id, NULL, tag, NULL",
    }
}
fn name(table: Table) -> &'static str {
    match table {
        Table::Keys => "control_keys",
        Table::Exemptions => "control_exempt",
    }
}

impl Host {
    /// What the store says is allowed, at most `MAX_ROWS`, and how many more there are, in the
    /// same read.
    pub(crate) fn control_rows(&self, table: Table) -> Result<(Vec<Row>, usize)> {
        let (select, name) = (select(table), name(table));
        let mut statement = self.db.prepare(&format!(
            "{select}, (SELECT count(*) FROM {name}) FROM {name} ORDER BY rowid LIMIT ?1"
        ))?;
        let mut all: usize = 0;
        let rows = statement.query_map([MAX_ROWS], |row| {
            all = row.get(5)?;
            Row::read(table, row)
        })?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        // A damaged store may count fewer than it gives.
        let more = all.saturating_sub(rows.len());
        Ok((rows, more))
    }
    /// The device's own row, its tag unchecked.
    pub(crate) fn control_row(&self, table: Table, device: &str) -> Result<Option<Row>> {
        let (select, name) = (select(table), name(table));
        let sql =
            format!("{select} FROM {name} WHERE device_id = ?1 AND typeof(device_id) = 'text'");
        Ok(self
            .db
            .query_row(&sql, [device], |row| Row::read(table, row))
            .optional()?)
    }
    /// The device's row if this host allowed it.
    pub(crate) fn allowed_control_row(
        &self,
        table: Table,
        host: &KeyPair,
        device: &Device,
    ) -> Result<Option<Row>> {
        let row = self.control_row(table, &device.id)?;
        Ok(row.filter(|row| row.is_allowed(host, device)))
    }
    /// Stores the device's key in place of the last, whose recovery code goes with it.
    pub(crate) fn allow_control_key(
        &self,
        host: &KeyPair,
        device: &Device,
        key: &[u8],
    ) -> Result<()> {
        self.give_control(host, || self.set_control_key(host, device, key))
    }
    fn set_control_key(&self, host: &KeyPair, device: &Device, key: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO control_keys (device_id, public_key, tag, code_tag)
             VALUES (?1, ?2, ?3, NULL)",
            params![device.id, key, key_tag(host, device, key)],
        )?;
        Ok(())
    }
    pub(crate) fn exempt_from_control(&self, host: &KeyPair, device: &Device) -> Result<()> {
        self.give_control(host, || {
            self.db.execute(
                "INSERT OR REPLACE INTO control_exempt (device_id, tag) VALUES (?1, ?2)",
                params![device.id, exemption_tag(host, device)],
            )?;
            Ok(())
        })
    }
    /// Runs a write that gives a key or an exemption. The first of either also writes the
    /// switch's row, so that a host which makes the check finds it off, or neither is written.
    fn give_control(&self, host: &KeyPair, write: impl FnOnce() -> Result<()>) -> Result<()> {
        let transaction = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let first = !self.has_control_allowed(host) && self.lacks_control_switch();
        if first {
            let change = remote::random_bytes(16)?;
            let (state, number) = ("not_required", 1_u64);
            let tag = switch_tag(host, state, number, &change);
            self.db.execute(
                "INSERT INTO control_switch (id, state, number, change, tag)
                 VALUES (1, ?1, ?2, ?3, ?4)",
                params![state, number.to_be_bytes(), change, tag],
            )?;
        }
        write()?;
        Ok(transaction.commit()?)
    }
    /// Whether a key or exemption this host allowed is there. One that may be there counts: a
    /// table that cannot be read, and what is past the rows that are looked at.
    fn has_control_allowed(&self, host: &KeyPair) -> bool {
        let Ok(devices) = self.devices() else {
            return true;
        };
        [Table::Keys, Table::Exemptions].into_iter().any(|table| {
            self.control_rows(table).map_or(true, |(rows, more)| {
                let allowed = |row: &Row| devices.iter().any(|it| row.is_allowed(host, it));
                more > 0 || rows.iter().any(allowed)
            })
        })
    }
    /// Whether the switch's table, as this host made it, has no row. Nothing of a row is read.
    fn lacks_control_switch(&self) -> bool {
        let ours = "SELECT (SELECT type FROM sqlite_schema WHERE name = 'control_switch')
             IS 'table' AND ?1 IS (SELECT group_concat(name, ',') FROM
             (SELECT name FROM pragma_table_info('control_switch') ORDER BY cid))";
        let count = "SELECT count(*) FROM control_switch";
        let ours = self.db.query_row(ours, [SWITCH_COLUMNS], |row| row.get(0));
        let count = self.db.query_row(count, [], |row| row.get::<_, i64>(0));
        ours.unwrap_or(false) && count.is_ok_and(|count| count == 0)
    }
    /// Deletes the device's key with its code, or its exemption, and says whether there was one.
    /// With none there is nothing to write, whatever the store takes.
    pub(crate) fn take_control(&self, table: Table, device: &str) -> Result<bool> {
        if matches!(self.control_row(table, device), Ok(None)) {
            return Ok(false);
        }
        let name = name(table);
        let sql = format!("DELETE FROM {name} WHERE device_id = ?1");
        Ok(self.db.execute(&sql, [device])? > 0)
    }
    pub(crate) fn delete_control_row(&self, row: &Row) -> Result<()> {
        let name = name(row.table);
        let sql = format!("DELETE FROM {name} WHERE rowid = ?1");
        self.db.execute(&sql, [row.rowid])?;
        Ok(())
    }
    /// Stores a recovery code's tag beside the key in force, in place of the last.
    pub(crate) fn set_control_code(
        &self,
        host: &KeyPair,
        device: &Device,
        key: &[u8],
        code: &[u8],
    ) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE control_keys SET code_tag = ?3 WHERE device_id = ?1 AND public_key = ?2",
            params![device.id, key, code_tag(host, device, key, code)],
        )?;
        ensure!(changed == 1, "The device's key is no longer there");
        Ok(())
    }
    /// Spends a recovery code: the new key takes the old one's place, the code goes, and the
    /// history and the Inbox say so, or none of it. The caller has seen that the device is not
    /// denied, ended what it had in memory, and gives its Terminal key in force, if any. Returns
    /// the new key's id.
    pub fn recover_control(
        &self,
        host: &KeyPair,
        device_id: &str,
        code: &[u8],
        public_key: &[u8],
        terminal_key: Option<&[u8]>,
        at: i64,
    ) -> Result<String> {
        // What is spent is what was looked at: no one else writes in between.
        let transaction = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let device = self.device(device_id)?.context(WRONG_RECOVERY_CODE)?;
        let row = self.allowed_control_row(Table::Keys, host, &device)?;
        let taken = |key: &[u8]| {
            key == device.public_key
                || terminal_key == Some(key)
                || row.as_ref().is_some_and(|row| row.key == key)
        };
        ensure!(
            pairing::is_public_key(public_key) && !taken(public_key),
            USE_A_NEW_KEY
        );
        let row = row.context(WRONG_RECOVERY_CODE)?;
        let right = code_tag(host, &device, &row.key, code);
        ensure!(
            device.level == AccessLevel::Control
                && row.has_code()
                && face_id::same_bytes(&row.code_tag, &right),
            WRONG_RECOVERY_CODE
        );
        self.set_control_key(host, &device, public_key)?;
        let record = Record::Change {
            kind: ControlChangeKind::Recovered,
            about: About::Device(device.into()),
            place: Place::Both,
        };
        self.add_control_record(&record, at)?;
        transaction.commit()?;
        Ok(pairing::key_id(public_key))
    }

    /// Writes all of a record, or none of it.
    pub(crate) fn write_control_record(&self, record: &Record, at: i64) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        self.add_control_record(record, at)?;
        Ok(transaction.commit()?)
    }
    fn add_control_record(&self, record: &Record, at: i64) -> Result<()> {
        match record {
            Record::Change { kind, about, place } => {
                if matches!(place, Place::History | Place::Both) {
                    self.record_control_change(*kind, about, at)?;
                }
                if matches!(place, Place::Inbox | Place::Both) {
                    self.note_control_change(*kind, about, at)?;
                }
                Ok(())
            }
            Record::NotSaved {
                device,
                change,
                first,
            } => self.note_control_not_saved(device, *change, *first, at),
            Record::Saved { device, change } => self.note_control_saved(device, *change),
        }
    }
    fn record_control_change(&self, kind: ControlChangeKind, about: &About, at: i64) -> Result<()> {
        let (device, more) = about.parts();
        self.db.execute(
            "INSERT INTO control_changes (at, kind, device_id, device_name, more)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                at,
                tag(&kind)?,
                device.map(|device| &device.id),
                device.map(|device| &device.name),
                more
            ],
        )?;
        let oldest = at - HISTORY;
        (self.db).execute("DELETE FROM control_changes WHERE at < ?1", [oldest])?;
        Ok(())
    }
    /// Notes a change in the Inbox, in place of the last such one.
    fn note_control_change(&self, kind: ControlChangeKind, about: &About, at: i64) -> Result<()> {
        let (device, more) = about.parts();
        let kind = tag(&kind)?;
        let id = match device {
            Some(device) => format!("{kind}:{}", device.id),
            None => kind.clone(),
        };
        self.db.execute(
            "INSERT OR REPLACE INTO control_notes (id, at, kind, device_id, device_name, more)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                at,
                kind,
                device.map(|device| &device.id),
                device.map(|device| &device.name),
                more
            ],
        )?;
        Ok(())
    }
    /// Adds a change, a bit of its own, to what the one note of its device says was not saved,
    /// and raises the note for the first. One dismissed meanwhile is not raised for another.
    fn note_control_not_saved(
        &self,
        device: &PairedName,
        change: u8,
        first: bool,
        at: i64,
    ) -> Result<()> {
        let id = not_saved_id(&device.id);
        // What one from before the host restarted says, which raising it again would lose.
        let sql = "SELECT unsaved FROM control_notes WHERE id = ?1";
        let before: Option<Option<i64>> =
            (self.db.query_row(sql, [&id], |row| row.get(0))).optional()?;
        if first {
            let (kind, about) = (ControlChangeKind::NotSaved, About::Device(device.clone()));
            self.record_control_change(kind, &about, at)?;
            self.note_control_change(kind, &about, at)?;
        }
        let unsaved = before.flatten().unwrap_or(0) | i64::from(change);
        self.db.execute(
            "UPDATE control_notes SET unsaved = ?2 WHERE id = ?1",
            params![id, unsaved],
        )?;
        Ok(())
    }
    /// Takes the change from what the note says was not saved, and the note with the last.
    fn note_control_saved(&self, device: &str, change: u8) -> Result<()> {
        let id = not_saved_id(device);
        self.db.execute(
            "UPDATE control_notes SET unsaved = unsaved & ~?2 WHERE id = ?1",
            params![id, change],
        )?;
        self.db.execute(
            "DELETE FROM control_notes WHERE id = ?1 AND coalesce(unsaved, 0) = 0",
            [id],
        )?;
        Ok(())
    }
    /// Whether a note says that something taken from the device was not saved, or may say it.
    pub(crate) fn may_note_control_not_saved(&self, device: &str) -> bool {
        let sql = "SELECT count(*) FROM control_notes WHERE id = ?1";
        let count = (self.db).query_row(sql, [not_saved_id(device)], |row| row.get::<_, i64>(0));
        count.map_or(true, |count| count > 0)
    }
    pub(crate) fn dismiss_control_note(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM control_notes WHERE id = ?1", [id])?;
        Ok(())
    }
    pub(crate) fn control_notes(&self) -> Result<Vec<ControlNote>> {
        let mut statement = self.db.prepare(
            "SELECT id, at, kind, device_id, device_name, more FROM control_notes
             ORDER BY at, id",
        )?;
        let notes = statement.query_map([], |row| {
            Ok(ControlNote {
                id: row.get(0)?,
                at: row.get(1)?,
                kind: kind(row.get(2)?),
                short_id: short_id(row.get(3)?).unwrap_or_default(),
                device_name: shown(row.get(4)?).unwrap_or_default(),
                more: row.get(5)?,
            })
        })?;
        // One that does not read, as something else may have written it, is left out.
        Ok((notes.flatten())
            .filter(|note| note.kind != ControlChangeKind::Unknown)
            .collect())
    }
    /// The history of the last 30 days.
    pub(crate) fn control_history(&self, at: i64) -> Result<ControlHistory> {
        let mut statement = self.db.prepare(
            "SELECT at, kind, device_id, device_name, more FROM control_changes
             WHERE at >= ?1 ORDER BY at DESC, id DESC",
        )?;
        let changes = statement.query_map([at - HISTORY], |row| {
            Ok(ControlChange {
                at: row.get(0)?,
                kind: kind(row.get(1)?),
                device_id: row.get(2)?,
                short_id: short_id(row.get(2)?),
                device_name: shown(row.get(3)?),
                more: row.get(4)?,
            })
        })?;
        // One of a later version's kind is left out, and so is one that does not read.
        Ok(ControlHistory {
            changes: (changes.flatten())
                .filter(|change| change.kind != ControlChangeKind::Unknown)
                .collect(),
        })
    }
}

fn not_saved_id(device: &str) -> String {
    format!("not_saved:{device}")
}
/// Reads what `tag` wrote.
fn kind(name: String) -> ControlChangeKind {
    serde_json::from_value(Value::String(name)).unwrap_or(ControlChangeKind::Unknown)
}
/// As a person is shown it: cleaned when written, but something else may have written it.
fn shown(text: Option<String>) -> Option<String> {
    text.map(|text| pairing::shown_name(&text))
}
fn short_id(id: Option<String>) -> Option<String> {
    shown(id.map(|id| pairing::name_id(&id)))
}

/// Something to keep about Face ID for Control, which the store may be slow to take.
pub(crate) enum Record {
    Change {
        kind: ControlChangeKind,
        about: About,
        place: Place,
    },
    /// A change that takes away was not saved, the first of its device's or another.
    NotSaved {
        device: PairedName,
        change: u8,
        first: bool,
    },
    /// It is saved, so the note that it was not goes, unless it is about another too.
    Saved { device: String, change: u8 },
}
impl Record {
    /// The device it is about. Those about one are written in order.
    pub(crate) fn subject(&self) -> &str {
        match self {
            Self::Change { about, .. } => about.parts().0.map_or("", |device| &device.id),
            Self::NotSaved { device, .. } => &device.id,
            Self::Saved { device, .. } => device,
        }
    }
}

/// What a change is about.
pub(crate) enum About {
    Device(PairedName),
    /// How many: more rows than are listed, or records that were lost.
    More(usize),
}
impl About {
    fn parts(&self) -> (Option<&PairedName>, Option<usize>) {
        match self {
            Self::Device(device) => (Some(device), None),
            Self::More(count) => (None, Some(*count)),
        }
    }
}
