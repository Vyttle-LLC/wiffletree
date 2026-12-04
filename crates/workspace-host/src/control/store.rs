//! Face ID for Control in the store: each device's key and exemption, the switch's row, the Inbox
//! notes and the history. Anything that can write to the store may have written any of it, so a
//! key, exemption or code counts only with its tag. Never a nonce, token, secret, proof or code.
use super::switch::{self, Held, Seal, Switch};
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
    db.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS control_switch {SWITCH_TABLE}"
    ))?;
    Ok(())
}

/// The switch's table, as it is made at the start and again whenever the switch changes.
const SWITCH_TABLE: &str = "(
    id INTEGER PRIMARY KEY,
    state TEXT NOT NULL,
    number BLOB NOT NULL,
    change BLOB NOT NULL,
    tag BLOB NOT NULL
)";
const CHANGE_BYTES: usize = 16;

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

/// What is where the switch's row should be.
enum StoredSwitch {
    /// The table this host made, with no row, or nothing of its name.
    Missing,
    Good {
        required: bool,
        row: Held,
    },
    /// Something this host did not seal, or more than one row.
    NotSealed,
    /// No table this host made, or one that cannot be read.
    Unreadable,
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
        switch: &Switch,
    ) -> Result<Option<Held>> {
        self.give_control(host, switch, || self.set_control_key(host, device, key))
    }
    fn set_control_key(&self, host: &KeyPair, device: &Device, key: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO control_keys (device_id, public_key, tag, code_tag)
             VALUES (?1, ?2, ?3, NULL)",
            params![device.id, key, key_tag(host, device, key)],
        )?;
        Ok(())
    }
    pub(crate) fn exempt_from_control(
        &self,
        host: &KeyPair,
        device: &Device,
        switch: &Switch,
    ) -> Result<Option<Held>> {
        self.give_control(host, switch, || {
            self.db.execute(
                "INSERT OR REPLACE INTO control_exempt (device_id, tag) VALUES (?1, ?2)",
                params![device.id, exemption_tag(host, device)],
            )?;
            Ok(())
        })
    }
    /// Runs a write that gives a key or an exemption, with the switch's row, or neither.
    fn give_control(
        &self,
        host: &KeyPair,
        switch: &Switch,
        write: impl FnOnce() -> Result<()>,
    ) -> Result<Option<Held>> {
        let transaction = self.immediate()?;
        let host = Some(host);
        let seal = Seal { host, switch };
        let kept = self.keep_control_switch(&seal)?;
        write()?;
        self.ensure_control_switch_kept(&seal, kept.as_ref())?;
        transaction.commit()?;
        Ok(kept)
    }
    /// Begins a transaction in which no one else writes between what it reads and what it writes.
    fn immediate(&self) -> Result<Transaction<'_>> {
        let behavior = TransactionBehavior::Immediate;
        Ok(Transaction::new_unchecked(&self.db, behavior)?)
    }
    /// Within a transaction that stores, replaces or deletes a key or an exemption: writes the
    /// switch's row where there is none, as it is held, and returns it. Without the row, the next
    /// start could not tell what the switch was once the last of either is gone. Whatever is
    /// there, good or not, is left.
    fn keep_control_switch(&self, seal: &Seal) -> Result<Option<Held>> {
        if !matches!(self.stored_control_switch(seal.host), StoredSwitch::Missing) {
            return Ok(None);
        }
        let host = seal.host.context("The host's key could not be read")?;
        let row = match &seal.switch.row {
            Some(row) => row.clone(),
            None => Held {
                number: 1,
                change: remote::random_bytes(CHANGE_BYTES)?,
            },
        };
        self.make_control_switch()?;
        self.insert_control_switch(host, seal.switch.state_to_keep(), &row)?;
        Ok(Some(row))
    }
    /// At the end of such a transaction: the row is there, and if it was written, it is that one.
    /// A trigger, or what is in the table's place, may have taken it meanwhile without an error.
    fn ensure_control_switch_kept(&self, seal: &Seal, written: Option<&Held>) -> Result<()> {
        let kept = match (self.stored_control_switch(seal.host), written) {
            (StoredSwitch::Good { required, row }, Some(written)) => {
                switch::state_name(required) == seal.switch.state_to_keep() && row == *written
            }
            (StoredSwitch::Missing, _) | (_, Some(_)) => false,
            (_, None) => true,
        };
        ensure!(kept, "The store did not keep the switch's row");
        Ok(())
    }
    fn make_control_switch(&self) -> Result<()> {
        Ok(self.db.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS control_switch {SWITCH_TABLE}"
        ))?)
    }
    fn insert_control_switch(&self, host: &KeyPair, state: &str, row: &Held) -> Result<()> {
        let tag = switch_tag(host, state, row.number, &row.change);
        self.db.execute(
            "INSERT INTO control_switch (id, state, number, change, tag)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![state, row.number.to_be_bytes(), row.change, tag],
        )?;
        Ok(())
    }
    /// Writes the switch, and returns its row. The table is made again, so that neither other
    /// columns nor a trigger on it keep what was there.
    pub(crate) fn set_control_switch(
        &self,
        host: &KeyPair,
        switch: &Switch,
        required: bool,
    ) -> Result<Held> {
        let transaction = self.immediate()?;
        let held = switch.row.as_ref().map_or(0, |row| row.number);
        let stored = match self.stored_control_switch(Some(host)) {
            StoredSwitch::Good { row, .. } => row.number,
            _ => 0,
        };
        let last = held.max(stored);
        let row = Held {
            number: last.checked_add(1).context("The switch has no number")?,
            change: remote::random_bytes(CHANGE_BYTES)?,
        };
        self.db.execute_batch(&format!(
            "DROP TABLE IF EXISTS control_switch;
             CREATE TABLE control_switch {SWITCH_TABLE}"
        ))?;
        self.insert_control_switch(host, switch::state_name(required), &row)?;
        transaction.commit()?;
        Ok(row)
    }
    /// What the switch is, from its row and from whether anything is allowed beside it. A row
    /// that is gone beside a key or an exemption, or that this host did not seal, is on: no one
    /// turns the switch off by damaging it.
    pub(crate) fn read_control_switch(&self, host: &KeyPair) -> Switch {
        use ControlSwitchProblem::{Missing, NotSealed, Unreadable};
        let on_because = |problem| Switch {
            required: true,
            problem: Some(problem),
            ..Switch::default()
        };
        let switch = match self.stored_control_switch(Some(host)) {
            StoredSwitch::Good { required, row } => Switch {
                required,
                row: Some(row),
                ..Switch::default()
            },
            StoredSwitch::Missing if self.has_control_allowed(host) => on_because(Missing),
            StoredSwitch::Missing => Switch::default(),
            StoredSwitch::NotSealed => on_because(NotSealed),
            StoredSwitch::Unreadable => on_because(Unreadable),
        };
        Switch {
            settled: true,
            ..switch
        }
    }
    /// Whether the host has anything of Control's that its key is needed to read, or may have.
    pub(crate) fn uses_control(&self) -> bool {
        let has_rows = |table| {
            self.control_rows(table)
                .map_or(true, |(rows, _)| !rows.is_empty())
        };
        has_rows(Table::Keys)
            || has_rows(Table::Exemptions)
            || !matches!(self.stored_control_switch(None), StoredSwitch::Missing)
    }
    /// Without the host's key no row is good.
    fn stored_control_switch(&self, host: Option<&KeyPair>) -> StoredSwitch {
        match self.sealed_control_switch(host) {
            Ok(stored) => stored,
            Err(_) => StoredSwitch::Unreadable,
        }
    }
    fn sealed_control_switch(&self, host: Option<&KeyPair>) -> Result<StoredSwitch> {
        let gone = "SELECT NOT EXISTS (SELECT 1 FROM sqlite_schema
             WHERE type != 'trigger' AND name = 'control_switch' COLLATE NOCASE)";
        if (self.db).query_row(gone, [], |row| row.get(0))? {
            return Ok(StoredSwitch::Missing);
        }
        // An ordinary table, so no virtual one, with no hidden or generated column, be it one of
        // its own or beside them.
        let ours = "SELECT (SELECT type FROM pragma_table_list('control_switch')
             WHERE schema = 'main' AND name = 'control_switch') IS 'table'
             AND ?1 IS (SELECT group_concat(name, ',') FROM
             (SELECT name FROM pragma_table_xinfo('control_switch') ORDER BY cid))
             AND NOT EXISTS (SELECT 1 FROM pragma_table_xinfo('control_switch') WHERE hidden != 0)";
        let ours: bool = (self.db).query_row(ours, [SWITCH_COLUMNS], |row| row.get(0))?;
        ensure!(ours, "The switch's table is not this host's");
        let sql = format!("SELECT {SWITCH_COLUMNS} FROM control_switch LIMIT 2");
        let mut statement = self.db.prepare(&sql)?;
        let mut rows = statement.query([])?;
        let Some(row) = rows.next()? else {
            return Ok(StoredSwitch::Missing);
        };
        let of = |at: usize, wanted: Type| {
            let value = row.get_ref(at)?;
            Ok::<_, rusqlite::Error>((value.data_type() == wanted).then(|| bytes(value)))
        };
        let stored = (
            of(0, Type::Integer)?,
            of(1, Type::Text)?,
            of(2, Type::Blob)?,
            of(3, Type::Blob)?,
            of(4, Type::Blob)?,
        );
        let only = rows.next()?.is_none();
        let (Some(host), Some(id), Some(state), Some(number), Some(change), Some(tag)) =
            (host, stored.0, stored.1, stored.2, stored.3, stored.4)
        else {
            return Ok(StoredSwitch::NotSealed);
        };
        let Ok(number) = number.try_into().map(u64::from_be_bytes) else {
            return Ok(StoredSwitch::NotSealed);
        };
        let required = match state.as_slice() {
            b"required" => true,
            b"not_required" => false,
            _ => return Ok(StoredSwitch::NotSealed),
        };
        let sealed = switch_tag(host, switch::state_name(required), number, &change);
        let good = only
            && id == b"1"
            && number > 0
            && change.len() == CHANGE_BYTES
            && face_id::same_bytes(&tag, &sealed);
        Ok(match good {
            true => StoredSwitch::Good {
                required,
                row: Held { number, change },
            },
            false => StoredSwitch::NotSealed,
        })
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
    /// Deletes the device's key with its code, or its exemption, and says whether there was one,
    /// with the switch's row if that was written with it. With none there is nothing to write,
    /// whatever the store takes.
    pub(crate) fn take_control(
        &self,
        table: Table,
        device: &str,
        seal: &Seal,
    ) -> Result<(bool, Option<Held>)> {
        if matches!(self.control_row(table, device), Ok(None)) {
            return Ok((false, None));
        }
        let name = name(table);
        let sql = format!("DELETE FROM {name} WHERE device_id = ?1");
        let transaction = self.immediate()?;
        let kept = self.keep_control_switch(seal)?;
        let deleted = self.db.execute(&sql, [device])?;
        self.ensure_control_switch_kept(seal, kept.as_ref())?;
        transaction.commit()?;
        Ok((deleted > 0, kept))
    }
    /// Runs a write of the device's row that takes its key and exemption along, if it has any.
    fn with_control_of<T>(
        &self,
        device: &str,
        seal: &Seal,
        write: impl FnOnce() -> Result<T>,
    ) -> Result<(T, Option<Held>)> {
        let transaction = self.immediate()?;
        let takes = [Table::Keys, Table::Exemptions]
            .into_iter()
            .any(|table| !matches!(self.control_row(table, device), Ok(None)));
        let kept = match takes {
            true => self.keep_control_switch(seal)?,
            false => None,
        };
        let written = write()?;
        if takes {
            self.ensure_control_switch_kept(seal, kept.as_ref())?;
        }
        transaction.commit()?;
        Ok((written, kept))
    }
    /// `remove_device`, with the switch's row if a key or an exemption goes along.
    pub(crate) fn remove_device_and_control(
        &self,
        device: &str,
        seal: &Seal,
    ) -> Result<((), Option<Held>)> {
        self.with_control_of(device, seal, || self.remove_device(device))
    }
    /// `add_device`, with the switch's row if the row it replaces takes a key or an exemption
    /// along.
    pub(crate) fn add_device_and_control(
        &self,
        public_key: &[u8],
        name: &str,
        at: i64,
        seal: &Seal,
    ) -> Result<(Device, Option<Held>)> {
        let id = pairing::key_id(public_key);
        self.with_control_of(&id, seal, || self.add_device(public_key, name, at))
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
    /// The device, if the code recovers it with the public key, or why it does not. Changes
    /// nothing, so that a wrong code ends nothing.
    pub(crate) fn recoverable_control(
        &self,
        host: &KeyPair,
        device_id: &str,
        code: &[u8],
        public_key: &[u8],
        terminal_key: Option<&[u8]>,
    ) -> Result<Device> {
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
        Ok(device)
    }
    /// Spends a recovery code: the new key takes the old one's place, the code goes, and the
    /// history and the Inbox say so, with the switch's row if there is none, or none of it. The
    /// caller has seen that the device is not denied, ended what it had in memory, and gives its
    /// Terminal key in force, if any. Returns the new key's id.
    #[allow(clippy::too_many_arguments)]
    pub fn recover_control(
        &self,
        host: &KeyPair,
        device_id: &str,
        code: &[u8],
        public_key: &[u8],
        terminal_key: Option<&[u8]>,
        at: i64,
        switch: &Switch,
    ) -> Result<(String, Option<Held>)> {
        // What is spent is what was looked at: no one else writes in between.
        let transaction = self.immediate()?;
        let device = self.recoverable_control(host, device_id, code, public_key, terminal_key)?;
        let seal = Seal {
            host: Some(host),
            switch,
        };
        let kept = self.keep_control_switch(&seal)?;
        self.set_control_key(host, &device, public_key)?;
        let record = Record::Change {
            kind: ControlChangeKind::Recovered,
            about: About::Device(device.into()),
            place: Place::Both,
        };
        self.add_control_record(&record, at)?;
        self.ensure_control_switch_kept(&seal, kept.as_ref())?;
        transaction.commit()?;
        Ok((pairing::key_id(public_key), kept))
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
    Switch,
    Device(PairedName),
    /// How many: more rows than are listed, or records that were lost.
    More(usize),
}
impl About {
    fn parts(&self) -> (Option<&PairedName>, Option<usize>) {
        match self {
            Self::Switch => (None, None),
            Self::Device(device) => (Some(device), None),
            Self::More(count) => (None, Some(*count)),
        }
    }
}
