//! The switch: what its row gives when the host starts, what writes it, and what no row can tell.
use super::*;

pub(super) const NOT_OFF: &str =
    "Require Face ID could not be saved, so it is off only until Wiffletree restarts";
const STILL_OFF: &str = "Require Face ID could not be saved, so it is still off";

pub(super) fn set(studio: &Studio, required: bool) -> Result<Value, String> {
    let set = json!({"type": "control_set_required", "required": required});
    host(studio, set)
}
/// Allows the phone's key, makes it a code and turns the switch on.
pub(super) fn required(studio: &Studio, name: &str) -> Phone {
    let phone = Phone::enrolled(studio, name);
    make_code(studio, &phone.id()).unwrap();
    set(studio, true).unwrap();
    phone
}
/// The raw answer to a message the phone sends to the coordinator.
pub(super) fn sends(studio: &Studio, phone: &mut Phone) -> Value {
    static SENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!("m{}", SENT.fetch_add(1, Ordering::SeqCst));
    phone.raw(json!({"type": "send", "id": id, "sender": null,
        "recipient": studio.coordinator, "body": "Look", "attachments": [], "uploads": []}))
}
/// The code of what it gets, or `runs`.
pub(super) fn send_code(studio: &Studio, phone: &mut Phone) -> String {
    let answer = sends(studio, phone);
    match answer["error"].as_str() {
        None => "runs".into(),
        Some(error) => answer["code"].as_str().unwrap_or(error).into(),
    }
}
/// Stops the host, edits its store, and starts it again as it was.
pub(super) fn edited(studio: Studio, edit: impl FnOnce(&Store)) -> Studio {
    let key = studio.key.clone();
    let Studio {
        data,
        service,
        coordinator,
        ..
    } = studio;
    service.shutdown();
    drop(service);
    let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
    store.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    edit(&store);
    drop(store);
    let options = control::Options { available: true };
    let studio = Studio::with_key(data, 0, coordinator, LIMITS, true, key, options);
    // It answers, whatever it says, once it has started, which is when it reads the row.
    let _ = host(&studio, json!({"type": "remote_access"}));
    studio
}
fn sql(sql: impl Into<String>) -> impl FnOnce(&Store) {
    let sql = sql.into();
    move |store| {
        store
            .execute_batch(&sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }
}
fn restart(studio: Studio) -> Studio {
    edited(studio, |_| {})
}
fn problem(studio: &Studio) -> Option<ControlSwitchProblem> {
    access(studio).switch_problem
}
fn on_and_why(studio: &Studio) -> (bool, Option<ControlSwitchProblem>) {
    let access = access(studio);
    (access.required, access.switch_problem)
}
fn number_and_change(phone: &mut Phone) -> (u64, Option<String>) {
    let status = phone.status();
    (status.switch_number, status.switch_change)
}
/// The state and number of the row in the store, whose tag is checked.
fn stored(studio: &Studio) -> Option<(String, u64)> {
    let (_, state, number, change, tag) = switch_row(studio)?;
    let fields: [&[u8]; 4] = [b"switch", state.as_bytes(), &number, &change];
    assert_eq!(tag, studio.key.tag(LABEL, &fields), "it is sealed");
    Some((state, u64::from_be_bytes(number.try_into().unwrap())))
}
fn sealed(key: &KeyPair, id: i64, state: &str, number: &[u8], change: &[u8]) -> String {
    let fields: [&[u8]; 4] = [b"switch", state.as_bytes(), number, change];
    let tag = hex(&key.tag(LABEL, &fields));
    let (number, change) = (hex(number), hex(change));
    format!(
        "INSERT INTO control_switch VALUES ({id}, '{state}', x'{number}', x'{change}', x'{tag}');"
    )
}
fn numbered(key: &KeyPair, state: &str, number: u64) -> String {
    let row = sealed(key, 1, state, &number.to_be_bytes(), &[number as u8; 16]);
    format!("DELETE FROM control_switch; {row}")
}
const NO_ROW: &str = "DELETE FROM control_switch;";
fn trigger(write: &str) -> String {
    format!("CREATE TRIGGER no BEFORE {write} BEGIN SELECT RAISE(ABORT, 'no'); END;")
}
fn until_saved(what: &str, done: impl FnMut() -> bool) {
    until_within(Duration::from_secs(20), what, done);
}

use ControlSwitchProblem::{Missing, NotSaved, NotSealed, Unreadable};

// What a row gives.

/// What is beside the row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Nothing,
    Key,
    Exemption,
    ExemptionOfViewOnly,
    KeyOfViewOnly,
    PlantedKey,
}
impl Beside {
    fn counts(self) -> bool {
        !matches!(self, Self::Nothing | Self::PlantedKey)
    }
}

/// A host with that beside its row, and a device with neither, whose key is the vectors'.
fn host_beside(beside: Beside) -> (Studio, Phone) {
    let vectors: Value = serde_json::from_str(VECTORS).unwrap();
    let secret = unhex(vectors["keys"]["host_secret"].as_str().unwrap()).unwrap();
    let studio = restarted_as(studio(), KeyPair::from_secret(&secret).unwrap(), true);
    let bare = Phone::pair(&studio, "Bare");
    let other = Phone::pair(&studio, "Other");
    let (id, key) = (other.id(), other.face.public_key());
    let tag = other.key_tag(&studio.key, &key);
    match beside {
        Beside::Nothing => {}
        Beside::Key | Beside::KeyOfViewOnly => plant_key(&studio, &id, &key, Some(&tag), None),
        Beside::Exemption | Beside::ExemptionOfViewOnly => {
            plant_exemption(&studio, &id, Some(&other.exempt_tag(&studio.key)))
        }
        Beside::PlantedKey => plant_key(&studio, &id, &key, Some(&[7; 32]), None),
    }
    if matches!(beside, Beside::KeyOfViewOnly | Beside::ExemptionOfViewOnly) {
        tamper(
            &studio,
            &format!("UPDATE devices SET level = 'view_only' WHERE id = '{id}'"),
        );
    }
    (studio, bare)
}

/// Starts the host with the row, and says what the contract's table is asked: whether it is on and
/// why, the number and change id, and what an unchecked change and a read get.
fn assert_gives(
    what: &str,
    beside: Beside,
    row: impl FnOnce(&Store),
    gives: (bool, Option<ControlSwitchProblem>),
    number: (u64, Option<String>),
) {
    let what = format!("{what}, beside {beside:?}");
    let (studio, mut bare) = host_beside(beside);
    let studio = edited(studio, row);
    assert_eq!(on_and_why(&studio), gives, "{what}");
    bare.reconnect(&studio);
    assert_eq!(number_and_change(&mut bare), number, "{what}");
    let code = send_code(&studio, &mut bare);
    let expected = if gives.0 {
        "face_id_not_set_up"
    } else {
        "runs"
    };
    assert_eq!(code, expected, "{what}");
    for read in [
        json!({"type": "snapshot"}),
        json!({"type": "messages", "session_id": studio.coordinator, "before": null, "limit": 5}),
    ] {
        assert!(bare.call(read).is_ok(), "{what}: every device reads");
    }
    let lost = matches!(gives.1, Some(Missing | NotSealed | Unreadable));
    let times = usize::from(lost);
    let kind = ControlChangeKind::SwitchLost;
    assert_eq!(noted(&studio, kind), times, "{what}");
    assert_eq!(recorded(&studio, kind), times, "{what}");
    assert_eq!(noted(&studio, ControlChangeKind::RequiredOff), 0, "{what}");
}

#[test]
fn a_good_row_gives_its_state_whatever_is_beside_it() {
    for beside in [Beside::Nothing, Beside::Key, Beside::Exemption] {
        for (state, on) in [("required", true), ("not_required", false)] {
            let key = host_beside(beside).0.key.clone();
            let row = sql(numbered(&key, state, 9));
            let number = (9, Some("09".repeat(16)));
            assert_gives(state, beside, row, (on, None), number);
        }
    }
}

#[test]
fn no_row_is_on_beside_a_key_or_an_exemption_of_whatever_level_and_off_beside_none() {
    for beside in [
        Beside::Nothing,
        Beside::PlantedKey,
        Beside::Key,
        Beside::KeyOfViewOnly,
        Beside::Exemption,
        Beside::ExemptionOfViewOnly,
    ] {
        for (what, row) in [("none", NO_ROW), ("gone", "DROP TABLE control_switch;")] {
            let gives = match beside.counts() {
                true => (true, Some(Missing)),
                false => (false, None),
            };
            assert_gives(what, beside, sql(row), gives, (0, None));
        }
    }
}

#[test]
fn no_row_is_on_where_it_cannot_be_known_that_nothing_is_allowed() {
    let planted = |table: &'static str, columns: &'static str, values: &'static str| {
        format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1001)
             INSERT INTO {table} (rowid, {columns}) SELECT i - 100000, {values} FROM n;"
        )
    };
    for (what, damage) in [
        (
            "the keys unreadable",
            "ALTER TABLE control_keys RENAME COLUMN tag TO other;".to_owned(),
        ),
        (
            "the exemptions unreadable",
            "ALTER TABLE control_exempt RENAME COLUMN tag TO other;".into(),
        ),
        (
            "1,001 planted keys",
            planted(
                "control_keys",
                "device_id, public_key",
                "'planted ' || i, x'00'",
            ),
        ),
        (
            "1,001 planted exemptions",
            planted("control_exempt", "device_id", "'planted ' || i"),
        ),
        (
            "another device's row unreadable",
            "UPDATE devices SET name = x'ff' WHERE name = 'Other';".into(),
        ),
    ] {
        let (studio, _) = host_beside(Beside::Nothing);
        let studio = edited(studio, sql(damage));
        assert_eq!(on_and_why(&studio), (true, Some(Missing)), "{what}");
        assert_eq!(noted(&studio, ControlChangeKind::SwitchLost), 1, "{what}");
    }
    // A tagged one behind 1,001 that were planted first, in either table.
    for (table, columns, values, beside) in [
        (
            "control_keys",
            "device_id, public_key",
            "'planted ' || i, x'00'",
            Beside::Key,
        ),
        (
            "control_exempt",
            "device_id",
            "'planted ' || i",
            Beside::Exemption,
        ),
    ] {
        let damage = planted(table, columns, values);
        let damage = format!("{NO_ROW} {damage}");
        assert_gives(
            "behind 1,001",
            beside,
            sql(damage),
            (true, Some(Missing)),
            (0, None),
        );
    }
    // The devices: no one can connect, and it is on.
    let (studio, _) = host_beside(Beside::Nothing);
    let damage = "ALTER TABLE devices RENAME COLUMN level TO other;";
    let studio = edited(studio, sql(damage));
    assert_eq!(on_and_why(&studio), (true, Some(Missing)));
}

/// Each a row that this host did not write, or not like that.
#[test]
fn a_row_that_is_not_good_is_on_whatever_is_beside_it() {
    let vectors: Value = serde_json::from_str(VECTORS).unwrap();
    let switch = &vectors["switch"];
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let (number, change) = (text(&switch["number"]), text(&switch["change"]));
    let tag = text(&switch["required"]["tag"]);
    let key = {
        let secret = text(&vectors["keys"]["host_secret"]);
        KeyPair::from_secret(&unhex(&secret).unwrap()).unwrap()
    };
    let (n, c) = (format!("x'{number}'"), format!("x'{change}'"));
    let row = |state: &str, number: &str, change: &str, tag: &str| {
        format!("INSERT INTO control_switch VALUES (1, {state}, {number}, {change}, {tag});")
    };
    let good = row("'required'", &n, &c, &format!("x'{tag}'"));
    let mut rows = vec![
        ("no tag".to_owned(), row("'required'", &n, &c, "x''")),
        (
            "a blob for the state".into(),
            row("CAST('required' AS BLOB)", &n, &c, &format!("x'{tag}'")),
        ),
        (
            "text for the number".into(),
            row(
                "'required'",
                "CAST(x'0000000000000007' AS TEXT)",
                &c,
                &format!("x'{tag}'"),
            ),
        ),
        (
            "text for the change".into(),
            row(
                "'required'",
                &n,
                &format!("CAST({c} AS TEXT)"),
                &format!("x'{tag}'"),
            ),
        ),
        (
            "text for the tag".into(),
            row("'required'", &n, &c, &format!("CAST(x'{tag}' AS TEXT)")),
        ),
        (
            "7 number bytes".into(),
            sealed(&key, 1, "required", &[0, 0, 0, 0, 0, 0, 7], &[1; 16]),
        ),
        (
            "9 number bytes".into(),
            sealed(&key, 1, "required", &[0, 0, 0, 0, 0, 0, 0, 0, 7], &[1; 16]),
        ),
        (
            "15 change bytes".into(),
            sealed(&key, 1, "required", &7_u64.to_be_bytes(), &[1; 15]),
        ),
        (
            "17 change bytes".into(),
            sealed(&key, 1, "required", &7_u64.to_be_bytes(), &[1; 17]),
        ),
        (
            "number 0".into(),
            sealed(&key, 1, "required", &[0; 8], &[1; 16]),
        ),
        (
            "a third state".into(),
            sealed(&key, 1, "maybe", &7_u64.to_be_bytes(), &[1; 16]),
        ),
        (
            "another id".into(),
            sealed(&key, 2, "required", &7_u64.to_be_bytes(), &[1; 16]),
        ),
        (
            "a second row".into(),
            good.clone() + &sealed(&key, 2, "not_required", &8_u64.to_be_bytes(), &[1; 16]),
        ),
        (
            "a second row before it".into(),
            good + &sealed(&key, -1, "not_required", &8_u64.to_be_bytes(), &[1; 16]),
        ),
        (
            "not_required by another host's key".into(),
            sealed(
                &KeyPair::generate().unwrap(),
                1,
                "not_required",
                &7_u64.to_be_bytes(),
                &[1; 16],
            ),
        ),
        (
            "not_required with a bit of the tag changed".into(),
            sealed(&key, 1, "not_required", &7_u64.to_be_bytes(), &[1; 16])
                + "UPDATE control_switch SET tag = substr(tag, 1, 31) || x'00';",
        ),
        (
            "another device's key's tag".into(),
            row(
                "'not_required'",
                &n,
                &c,
                &format!("x'{}'", text(&vectors["store"]["key"]["tag"])),
            ),
        ),
    ];
    let wrong = switch["tags_that_must_not_count"].as_object().unwrap();
    assert_eq!(wrong.len(), 10);
    for (name, value) in wrong {
        let tag = match value {
            Value::String(tag) => tag.clone(),
            other => text(&other["tag"]),
        };
        rows.push((
            name.clone(),
            row("'required'", &n, &c, &format!("x'{tag}'")),
        ));
    }
    for (what, row) in rows {
        for beside in [Beside::Nothing, Beside::Key] {
            let row = sql(format!("{NO_ROW} {row}"));
            assert_gives(&what, beside, row, (true, Some(NotSealed)), (0, None));
        }
    }
}

#[test]
fn a_table_that_is_not_this_hosts_or_cannot_be_read_is_on_whatever_is_beside_it() {
    let made = "DROP TABLE control_switch; CREATE TABLE control_switch";
    let view = "DROP TABLE control_switch; CREATE VIEW control_switch AS SELECT";
    let columns =
        "1 AS id, 'not_required' AS state, x'00' AS number, x'00' AS change, x'00' AS tag";
    for (what, damage) in [
        (
            "other columns",
            format!("{made} (id, state, number, change, tag, more);"),
        ),
        (
            "other columns and a row",
            format!("{made} (id, other); INSERT INTO control_switch VALUES (1, 2);"),
        ),
        (
            "in another order",
            format!("{made} (state, id, number, change, tag);"),
        ),
        (
            "a row it cannot read",
            format!(
                "{made} (id, state, number, change);
                 INSERT INTO control_switch VALUES (1, 'no json', 3, 4);
                 ALTER TABLE control_switch ADD COLUMN tag AS (json(state));"
            ),
        ),
        ("a view", format!("{view} {columns};")),
        ("a view of none", format!("{view} {columns} WHERE 0;")),
        (
            "a view it cannot read",
            format!("{view} * FROM no_such_table;"),
        ),
    ] {
        for beside in [Beside::Nothing, Beside::Key] {
            let gives = (true, Some(Unreadable));
            assert_gives(what, beside, sql(damage.clone()), gives, (0, None));
        }
    }
}

#[test]
fn a_device_with_a_key_is_asked_for_a_face_in_each_problem_and_a_checked_or_exempt_one_goes_on() {
    for (what, damage, why) in [
        ("missing", NO_ROW.to_owned(), Missing),
        (
            "not sealed",
            "UPDATE control_switch SET tag = x'00';".into(),
            NotSealed,
        ),
        (
            "unreadable",
            "ALTER TABLE control_switch RENAME COLUMN tag TO other;".into(),
            Unreadable,
        ),
    ] {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        let mut exempted = Phone::pair(&studio, "Mac");
        exempt(&studio, &exempted.id(), true).unwrap();
        let mut viewer = Phone::pair(&studio, "iPad");
        level(&studio, &viewer.id(), "view_only").unwrap();
        let studio = edited(studio, sql(damage));
        assert_eq!(on_and_why(&studio), (true, Some(why)), "{what}");
        for phone in [&mut phone, &mut exempted, &mut viewer] {
            phone.reconnect(&studio);
        }
        assert_eq!(send_code(&studio, &mut phone), "face_id_needed", "{what}");
        assert_eq!(send_code(&studio, &mut exempted), "runs", "{what}");
        assert_eq!(send_code(&studio, &mut viewer), VIEW_ONLY, "{what}");
        phone.check(&studio);
        assert_eq!(send_code(&studio, &mut phone), "runs", "{what}");
        for phone in [&mut phone, &mut exempted, &mut viewer] {
            let read = json!({"type": "messages", "session_id": studio.coordinator,
                              "before": null, "limit": 5});
            assert!(phone.call(read).is_ok(), "{what}");
            assert!(phone.call(json!({"type": "snapshot"})).is_ok(), "{what}");
            let served = studio.data.path().join("workspaces");
            std::fs::create_dir_all(&served).unwrap();
            let list = phone.raw(json!({"type": "list_folder", "path": served}));
            assert_eq!(list.get("code"), None, "{what}");
        }
        // The Mac's own app is never asked.
        let answer = studio.host(super::send("own", &studio.coordinator));
        assert!(answer.is_ok(), "{what}");
        set(&studio, false).unwrap();
        assert_eq!(on_and_why(&studio), (false, None), "{what}");
    }
}

#[test]
fn nothing_that_happens_to_the_row_while_the_host_runs_changes_anything() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let before = number_and_change(&mut phone);
    let older = numbered(&studio.key, "not_required", 1);
    for edit in [
        NO_ROW.to_owned(),
        older.clone(),
        "DROP TABLE control_switch;".into(),
    ] {
        tamper(&studio, &edit);
        assert_eq!(on_and_why(&studio), (true, None), "{edit}");
        assert_eq!(number_and_change(&mut phone), before, "{edit}");
        assert_eq!(send_code(&studio, &mut phone), "face_id_needed", "{edit}");
        // Nor is it read again by what reads the key, or by a retry.
        host(&studio, json!({"type": "control_history"})).unwrap();
        for enabled in [false, true] {
            host(
                &studio,
                json!({"type": "set_remote_access", "enabled": enabled}),
            )
            .unwrap();
        }
        phone.reconnect(&studio);
        assert_eq!(send_code(&studio, &mut phone), "face_id_needed", "{edit}");
    }
    // And off does not turn on.
    let studio = self::studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    for edit in [NO_ROW.to_owned(), numbered(&studio.key, "required", 9)] {
        tamper(&studio, &edit);
        assert_eq!(send_code(&studio, &mut phone), "runs", "{edit}");
        assert_eq!(on_and_why(&studio), (false, None), "{edit}");
    }
    let studio = restart(studio);
    assert_eq!(on_and_why(&studio), (true, None), "the next start reads it");
}

/// The row is changed as the host begins to listen, which is when it advertises. What was read
/// before that stands.
#[test]
fn the_row_is_read_before_the_host_listens() {
    struct Edits(PathBuf);
    impl workspace_host::remote::Advertiser for Edits {
        fn advertise(&mut self, _: &str, _: u16, _: &[(&str, &str)]) -> anyhow::Result<()> {
            let store = Store::open(&self.0)?;
            store.execute_batch("DELETE FROM control_switch; DELETE FROM control_keys;")?;
            Ok(())
        }
        fn withdraw(&mut self) {}
    }
    let studio = studio();
    required(&studio, "iPhone");
    let key = studio.key.clone();
    let Studio {
        data,
        service,
        coordinator,
        ..
    } = studio;
    service.shutdown();
    drop(service);
    let options = workspace_host::remote::Options {
        port: 0,
        key: Box::new(move || Ok(key.clone())),
        advertiser: Box::new(Edits(data.path().join("workspace.sqlite3"))),
        name: Some("Studio Mac".into()),
        control: control::Options { available: true },
        ..Default::default()
    };
    let service = workspace_host::service::Service::start_with_disk(
        data.path().into(),
        env!("CARGO_BIN_EXE_wiffletree-host").into(),
        options,
        workspace_host::DiskRoots::isolated(data.path()),
    )
    .unwrap();
    drop(coordinator);
    let ask = |json: Value| {
        let reply = service.request(command(json)).unwrap();
        reply.recv_blocking().unwrap().unwrap()
    };
    assert!(ask(json!({"type": "remote_access"}))["port"].is_number());
    let access = ask(json!({"type": "control_access"}));
    assert_eq!(access["devices"][0]["standing"], "no_key", "it was edited");
    assert_eq!(access["required"], true);
    service.shutdown();
}

/// The key cannot be read the first time it is asked for and can the next, as a Keychain that is
/// unlocked in between. A host that listened by that second read would not have read the row.
#[test]
fn a_host_whose_key_cannot_be_read_does_not_listen_by_reading_it_again() {
    for (state, on, code) in [
        ("not_required", false, "runs"),
        ("required", true, "face_id_needed"),
    ] {
        for at_start in [true, false] {
            let what = format!("{state}, remote access on at the start: {at_start}");
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            if !at_start {
                let off = json!({"type": "set_remote_access", "enabled": false});
                host(&studio, off).unwrap();
            }
            tamper(&studio, &numbered(&studio.key, state, 7));
            let studio = failing_once(studio);
            let turn_on = json!({"type": "set_remote_access", "enabled": true});
            if !at_start {
                host(&studio, turn_on.clone()).unwrap();
            }
            let shown = studio.state();
            assert_eq!(shown.port, None, "{what}: there is no remote access");
            assert_eq!(studio.key_reads.load(Ordering::SeqCst), 1, "{what}");
            assert!(
                shown.error.unwrap().contains("The key cannot be read"),
                "{what}"
            );
            // Turned on again, the key is read and the row with it, before it listens.
            host(&studio, turn_on).unwrap();
            phone.reconnect(&studio);
            let number = number_and_change(&mut phone).0;
            assert_eq!(number, 7, "{what}");
            assert_eq!(send_code(&studio, &mut phone), code, "{what}");
            assert_eq!(on_and_why(&studio), (on, None), "{what}");
        }
    }
}

/// A host whose remote access is off at its start reads its key only for a host that has anything
/// of Control's.
#[test]
fn with_remote_access_off_the_key_is_read_only_when_one_of_the_three_tables_has_a_row() {
    let off = |studio: &Studio| {
        host(
            studio,
            json!({"type": "set_remote_access", "enabled": false}),
        )
        .unwrap();
    };
    let empty = "DELETE FROM control_keys; DELETE FROM control_exempt; DELETE FROM control_switch;";
    for (what, left, reads) in [
        ("none", empty, false),
        (
            "a key",
            "DELETE FROM control_exempt; DELETE FROM control_switch;",
            true,
        ),
        (
            "an exemption",
            "DELETE FROM control_keys; DELETE FROM control_switch;",
            true,
        ),
        (
            "the row",
            "DELETE FROM control_exempt; DELETE FROM control_keys;",
            true,
        ),
        (
            "a table that cannot be read",
            "DELETE FROM control_keys; DELETE FROM control_switch; DROP TABLE control_exempt; CREATE TABLE control_exempt (a);",
            true,
        ),
    ] {
        for ask in [
            json!({"type": "control_access"}),
            json!({"type": "control_history"}),
            json!({"type": "remove_device", "device_id": "ID"}),
            json!({"type": "set_device_level", "device_id": "ID", "level": "view_only"}),
            json!({"type": "control_set_required", "required": false}),
        ] {
            let studio = studio();
            let phone = Phone::enrolled(&studio, "iPhone");
            exempt(&studio, &phone.id(), true).unwrap();
            off(&studio);
            tamper(&studio, left);
            let studio = restarted_off(studio);
            assert_eq!(studio.key_reads.load(Ordering::SeqCst), 0);
            let ask: Value =
                serde_json::from_str(&ask.to_string().replace("ID", &phone.id())).unwrap();
            let _ = host(&studio, ask.clone());
            let read = studio.key_reads.load(Ordering::SeqCst) > 0;
            assert_eq!(read, reads, "{what}: {ask}");
        }
    }
    // Setting Control takes nothing away, so it has nothing to read the key for.
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    off(&studio);
    let studio = restarted_off(studio);
    level(&studio, &phone.id(), "control").unwrap();
    assert_eq!(studio.key_reads.load(Ordering::SeqCst), 0);
}

#[test]
fn while_the_key_cannot_be_read_a_host_that_has_anything_is_on_and_off_works() {
    for (what, left, on) in [
        (
            "nothing",
            "DELETE FROM control_keys; DELETE FROM control_switch;",
            false,
        ),
        ("a key", "DELETE FROM control_switch;", true),
        ("the row", "DELETE FROM control_keys;", true),
    ] {
        for at_start in [true, false] {
            let studio = studio();
            Phone::enrolled(&studio, "iPhone");
            if !at_start {
                host(
                    &studio,
                    json!({"type": "set_remote_access", "enabled": false}),
                )
                .unwrap();
            }
            tamper(&studio, left);
            let studio = keyless(studio);
            let what = format!("{what}, remote access on at the start: {at_start}");
            let expected = match on {
                true => (true, Some(Unreadable)),
                false => (false, None),
            };
            assert_eq!(on_and_why(&studio), expected, "{what}");
            let lost = ControlChangeKind::SwitchLost;
            assert_eq!(
                (noted(&studio, lost), recorded(&studio, lost)),
                (0, 0),
                "{what}"
            );
            let off = set(&studio, false);
            match on {
                true => {
                    assert_eq!(off.unwrap_err(), NOT_OFF, "{what}");
                    assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "{what}");
                }
                false => {
                    off.unwrap();
                    assert_eq!(on_and_why(&studio), expected, "{what}");
                }
            }
        }
    }
    // Once the key is read, the row is.
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let studio = keyless(studio);
    assert_eq!(on_and_why(&studio), (true, Some(Unreadable)));
    studio.keyless.store(false, Ordering::SeqCst);
    assert_eq!(on_and_why(&studio), (false, None), "its row says off");
    studio.on();
    phone.reconnect(&studio);
    assert_eq!(number_and_change(&mut phone).0, 1);
}

/// The human's off wins until the restart, also over a row that could not be read then.
#[test]
fn off_while_the_key_cannot_be_read_stands_though_it_is_read_later_in_that_run() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let studio = keyless(studio);
    assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF);
    studio.keyless.store(false, Ordering::SeqCst);
    studio.on();
    phone.reconnect(&studio);
    assert_eq!(on_and_why(&studio), (false, Some(NotSaved)));
    assert_eq!(
        number_and_change(&mut phone),
        (0, None),
        "the row is not read"
    );
    assert_eq!(send_code(&studio, &mut phone), "runs");
    assert_eq!(stored(&studio), Some(("required".into(), 2)));
    assert_eq!(noted(&studio, ControlChangeKind::RequiredOff), 1);
    let studio = restart(studio);
    assert_eq!(on_and_why(&studio), (true, None), "the restart reads it");
}

/// The same data under another start whose key cannot be read.
fn keyless(studio: Studio) -> Studio {
    unreadable_key(studio, u64::MAX)
}
/// The same whose key cannot be read the first time.
fn failing_once(studio: Studio) -> Studio {
    unreadable_key(studio, 1)
}
/// The same whose key cannot be read as often as `times`, or until `keyless` is cleared.
fn unreadable_key(studio: Studio, times: u64) -> Studio {
    let key = studio.key.clone();
    let Studio {
        data,
        service,
        coordinator,
        ..
    } = studio;
    service.shutdown();
    drop(service);
    let options = control::Options { available: true };
    let none = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let none = (none, times);
    Studio::with_key_unless(data, 0, coordinator, LIMITS, true, key, options, none)
}

// What writes it.

type Change = fn(&Studio, &mut Phone) -> Result<(), String>;
fn recovers(studio: &Studio, phone: &mut Phone) -> Result<(), String> {
    let code = make_code(studio, &phone.id())?;
    phone.face = KeyPair::generate().unwrap();
    let recover = json!({"type": "control_recover", "code": BASE64.encode(code),
                         "public_key": BASE64.encode(phone.face.public_key())});
    phone.call(recover).map(drop)
}
/// What gives, which is written before it counts.
fn gives() -> [(&'static str, Change); 3] {
    [
        ("Allow", |studio, phone| {
            give(studio, phone, "Allow").map(drop)
        }),
        ("exemption", |studio, phone| {
            give(studio, phone, "exemption").map(drop)
        }),
        ("recovery", recovers),
    ]
}
/// What takes away, with the table its delete is of.
fn takes() -> [(&'static str, &'static str, Change); 8] {
    fn pair(studio: &Studio, phone: &mut Phone) -> Result<(), String> {
        DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
        pair_again(studio, &phone.id()).map(drop)
    }
    let remove: Change = |studio, phone| super::remove(studio, &phone.id()).map(drop);
    let lower: Change = |studio, phone| super::level(studio, &phone.id(), "view_only").map(drop);
    [
        ("Forget", "control_keys", |studio, phone| {
            forget(studio, &phone.id()).map(drop)
        }),
        ("an ended exemption", "control_exempt", |studio, phone| {
            exempt(studio, &phone.id(), false).map(drop)
        }),
        ("Remove", "control_keys", remove),
        ("Remove", "control_exempt", remove),
        ("View only", "control_keys", lower),
        ("View only", "control_exempt", lower),
        ("paired again", "control_keys", pair),
        ("paired again", "control_exempt", pair),
    ]
}
/// Leaves the device only what is in the table.
fn leave_only(studio: &Studio, table: &str) {
    let other = match table {
        "control_keys" => "control_exempt",
        _ => "control_keys",
    };
    tamper(studio, &format!("DELETE FROM {other}"));
}

/// What memory holds before the change: on or off, with the number of a row or with none.
type Memory = (&'static str, fn(&KeyPair) -> String, bool, u64);
fn memories() -> [Memory; 4] {
    [
        ("required, 9", |key| numbered(key, "required", 9), true, 9),
        (
            "not_required, 9",
            |key| numbered(key, "not_required", 9),
            false,
            9,
        ),
        ("missing", |_| NO_ROW.into(), true, 0),
        (
            "off, and none",
            |_| format!("{NO_ROW} DELETE FROM control_keys; DELETE FROM control_exempt;"),
            false,
            0,
        ),
    ]
}

/// A host in that memory, with no row in its store, and a device with a key and an exemption.
fn without_row(memory: usize) -> (Studio, Phone) {
    let (_, row, ..) = memories()[memory];
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    exempt(&studio, &phone.id(), true).unwrap();
    let row = row(&studio.key);
    let emptied = row.contains("control_keys");
    let (key, tag) = (
        phone.face.public_key(),
        phone.key_tag(&studio.key, &phone.face.public_key()),
    );
    let exempt_tag = phone.exempt_tag(&studio.key);
    let studio = edited(studio, sql(row));
    phone.reconnect(&studio);
    if emptied {
        // Put back once the host runs, which changes nothing in memory.
        plant_key(&studio, &phone.id(), &key, Some(&tag), None);
        plant_exemption(&studio, &phone.id(), Some(&exempt_tag));
    }
    tamper(&studio, NO_ROW);
    (studio, phone)
}

#[test]
fn with_no_row_each_change_of_a_key_or_exemption_writes_it_as_memory_holds_it() {
    let changes = || {
        let gives = gives().map(|(name, change)| (name, "", change));
        gives.into_iter().chain(takes())
    };
    std::thread::scope(|scope| {
        for (at, (memory, _, on, number)) in memories().into_iter().enumerate() {
            scope.spawn(move || {
                for (name, table, change) in changes() {
                    let what = format!("{name} {table}, {memory}");
                    let (studio, mut phone) = without_row(at);
                    if !table.is_empty() {
                        leave_only(&studio, table);
                    }
                    let held = phone.status();
                    change(&studio, &mut phone).unwrap_or_else(|e| panic!("{what}: {e}"));
                    let state = if on { "required" } else { "not_required" };
                    let number = number.max(1);
                    assert_eq!(stored(&studio), Some((state.into(), number)), "{what}");
                    assert_eq!(on_and_why(&studio), (on, None), "{what}: `missing` is gone");
                    // Memory has the row's number and change id now, and had them if it had any.
                    let mut reader = Phone::pair(&studio, "Reader");
                    let (held_now, change_now) = number_and_change(&mut reader);
                    let in_store = switch_row(&studio).map(|row| hex(&row.3));
                    assert_eq!((held_now, &change_now), (number, &in_store), "{what}");
                    if held.switch_number > 0 {
                        assert_eq!(change_now, held.switch_change, "{what}: the same");
                    }
                    let row = dump(&studio, "control_switch");
                    give(&studio, &mut reader, "Allow").unwrap();
                    assert_eq!(
                        dump(&studio, "control_switch"),
                        row,
                        "{what}: the next leaves it"
                    );
                    let studio = restart(studio);
                    assert_eq!(on_and_why(&studio), (on, None), "{what}: after a restart");
                }
            });
        }
    });
}

/// What finds nothing to delete, or gives and takes neither, writes none.
#[test]
fn what_changes_no_key_and_no_exemption_writes_no_row() {
    let (studio, mut phone) = without_row(0);
    let none = |what: &str| assert_eq!(switch_row(&studio), None, "{what}");
    make_code(&studio, &phone.id()).unwrap();
    none("a code");
    level(&studio, &phone.id(), "control").unwrap();
    none("setting Control");
    phone.reconnect(&studio);
    let mut other = Phone::pair(&studio, "iPad");
    none("pairing");
    plant_key(&studio, &other.id(), b"planted", None, None);
    let planted = access(&studio).not_allowed[0].id.clone();
    let take = json!({"type": "control_remove_not_allowed", "id": planted});
    host(&studio, take).unwrap();
    none("removing what is not allowed");
    forget(&studio, &other.id()).unwrap();
    exempt(&studio, &other.id(), false).unwrap();
    none("taking what is not there");
    setup_code(&studio, &other.id());
    none("a setup code");
    let wrong = json!({"type": "control_recover", "code": "", "public_key": ""});
    assert!(phone.call(wrong).is_err());
    none("a wrong recovery");
    level(&studio, &other.id(), "view_only").unwrap();
    other.reconnect(&studio);
    none("View only of a device with neither");
    DEVICES.with(|devices| devices.borrow_mut().push(other.device.clone()));
    pair_again(&studio, &other.id()).unwrap();
    none("pairing it again");
    remove(&studio, &other.id()).unwrap();
    none("Remove of a device with neither");
    let dismiss = json!({"type": "control_dismiss_note", "note_id": "n"});
    host(&studio, dismiss).unwrap();
    none("dismissing a note");
}

#[test]
fn with_no_row_and_a_row_that_cannot_be_written_what_gives_changes_nothing_and_denies_nothing() {
    for (damage, mend) in [
        (trigger("INSERT ON control_switch"), "DROP TRIGGER no"),
        (failing_commit("control_switch"), "DROP TRIGGER no"),
        ("BEGIN IMMEDIATE".into(), "ROLLBACK"),
    ] {
        for (name, change) in gives() {
            let what = format!("{name}, {damage}");
            let (studio, mut phone) = without_row(0);
            let code = make_code(&studio, &phone.id()).unwrap();
            let old = phone.face.clone();
            let before = [
                rows_of(&studio, "control_keys"),
                rows_of(&studio, "control_exempt"),
            ];
            // What comes before the write is done first, so only the write meets the damage.
            let new = KeyPair::generate().unwrap();
            if name == "Allow" {
                phone.face = new.clone();
                phone.request(&studio);
                studio.pass(SETTLE);
            }
            let damaged = store(&studio);
            damaged.execute_batch(&damage).unwrap();
            let refused = match name {
                "Allow" => allow(&studio, &phone.id(), &phone.face.id()).map(drop),
                "recovery" => {
                    let public = BASE64.encode(new.public_key());
                    let recover = json!({"type": "control_recover", "public_key": public,
                                         "code": BASE64.encode(code)});
                    phone.call(recover).map(drop)
                }
                _ => change(&studio, &mut phone),
            };
            let refused = refused.expect_err(&what);
            assert!(!refused.contains(NOT_SAVED), "{what}: {refused}");
            damaged.execute_batch(mend).unwrap();
            assert_eq!(switch_row(&studio), None, "{what}");
            let after = [
                rows_of(&studio, "control_keys"),
                rows_of(&studio, "control_exempt"),
            ];
            assert_eq!(after, before, "{what}");
            let status = phone.status();
            assert_eq!(status.key_id, Some(old.id()), "{what}: not denied");
            assert!(status.code_made, "{what}: nor spent");
            assert_eq!((status.required, status.switch_number), (true, 9), "{what}");
            phone.face = old;
            phone.check(&studio);
            let recover = json!({"type": "control_recover", "code": BASE64.encode(code),
                                 "public_key": BASE64.encode(new.public_key())});
            phone
                .call(recover)
                .unwrap_or_else(|e| panic!("{what}: the code works: {e}"));
            assert_eq!(stored(&studio), Some(("required".into(), 9)), "{what}");
        }
    }
}

#[test]
fn with_no_row_and_a_row_that_cannot_be_written_what_is_taken_is_denied_until_it_is_saved() {
    std::thread::scope(|scope| {
        for (name, table, take) in takes() {
            scope.spawn(move || {
                let what = format!("{name}, {table}");
                let (studio, mut phone) = without_row(0);
                leave_only(&studio, table);
                store(&studio)
                    .execute_batch(&trigger("INSERT ON control_switch"))
                    .unwrap();
                let refused = take(&studio, &mut phone).unwrap_err();
                assert!(refused.contains(NOT_SAVED), "{what}: {refused}");
                assert_eq!(switch_row(&studio), None, "{what}");
                assert_eq!(count(&studio, table), 1, "{what}: it has not happened");
                let listed = device(&studio, &phone.id());
                assert_eq!(listed.standing, ControlStanding::NoKey, "{what}: denied");
                assert_eq!(noted(&studio, ControlChangeKind::NotSaved), 1, "{what}");
                // Terminal needs no row of the switch's.
                assert_eq!(
                    count(&studio, "terminal_notes WHERE kind = 'not_saved'"),
                    match name {
                        "Remove" => 1,
                        _ => 0,
                    },
                    "{what}"
                );
                store(&studio).execute_batch("DROP TRIGGER no").unwrap();
                until_saved("the host to save it", || count(&studio, table) == 0);
                until_saved("the row", || switch_row(&studio).is_some());
                assert_eq!(stored(&studio), Some(("required".into(), 9)), "{what}");
                until_saved("its note to go", || {
                    noted(&studio, ControlChangeKind::NotSaved) == 0
                });
            });
        }
    });
}

/// Remove's third write takes the key along when the first did not: that transaction writes the
/// row, or is not made.
#[test]
fn the_cascade_alone_writes_the_row_too() {
    let cascade_only = "CREATE TRIGGER first BEFORE DELETE ON control_keys
                        WHEN (SELECT count(*) FROM devices WHERE id = OLD.device_id) > 0
                        BEGIN SELECT RAISE(ABORT, 'no'); END;";
    let (studio, phone) = without_row(0);
    leave_only(&studio, "control_keys");
    tamper(&studio, cascade_only);
    remove(&studio, &phone.id()).unwrap();
    assert_eq!(given(&studio), (0, 0));
    assert_eq!(stored(&studio), Some(("required".into(), 9)));
    let studio = restart(studio);
    assert_eq!(on_and_why(&studio), (true, None));
    // And with a row that cannot be written it has not happened.
    let (studio, phone) = without_row(0);
    leave_only(&studio, "control_keys");
    tamper(
        &studio,
        &(cascade_only.to_owned() + &trigger("INSERT ON control_switch")),
    );
    let refused = remove(&studio, &phone.id()).unwrap_err();
    assert!(refused.contains(NOT_SAVED), "{refused}");
    assert_eq!((given(&studio), switch_row(&studio)), ((1, 0), None));
    assert_eq!(studio.devices().len(), 1);
}

#[test]
fn with_no_row_and_no_key_of_the_hosts_a_delete_is_not_saved() {
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    let id = phone.id();
    host(
        &studio,
        json!({"type": "set_remote_access", "enabled": false}),
    )
    .unwrap();
    tamper(&studio, NO_ROW);
    let studio = keyless(studio);
    let refused = forget(&studio, &id).unwrap_err();
    assert!(refused.contains(NOT_SAVED), "{refused}");
    assert_eq!(
        (count(&studio, "control_keys"), switch_row(&studio)),
        (1, None)
    );
    // With a row there it needs none.
    tamper(&studio, &numbered(&studio.key, "required", 9));
    forget(&studio, &id).unwrap();
    assert_eq!(count(&studio, "control_keys"), 0);
    assert_eq!(stored(&studio), Some(("required".into(), 9)));
}

/// A table that is not there is no row, so the delete of the last key or exemption writes both, or
/// leaves what the next start finds in its place, which is on.
#[test]
fn a_table_taken_away_while_it_is_on_never_leaves_the_next_start_off() {
    let forgets: Change = |studio, phone| {
        phone.check(studio);
        phone.call(json!({"type": "control_forget"})).map(drop)
    };
    std::thread::scope(|scope| {
        for (what, damage, gone) in [
            ("dropped", "DROP TABLE control_switch", true),
            ("renamed", "ALTER TABLE control_switch RENAME TO gone", true),
            (
                "dropped, with a trigger of its name",
                "DROP TABLE control_switch;
                 CREATE TRIGGER control_switch AFTER INSERT ON devices BEGIN SELECT 1; END",
                true,
            ),
            (
                "a view",
                "DROP TABLE control_switch; CREATE VIEW control_switch AS SELECT 1 AS id",
                false,
            ),
            (
                "a view of it renamed",
                "ALTER TABLE control_switch RENAME TO gone;
                 CREATE VIEW Control_Switch AS SELECT * FROM gone",
                false,
            ),
            (
                "other columns",
                "DROP TABLE control_switch; CREATE TABLE control_switch (id, other)",
                false,
            ),
        ] {
            scope.spawn(move || {
                let own = ("control_forget", "control_keys", forgets);
                for (name, table, take) in takes().into_iter().chain([own]) {
                    let what = format!("{what}: {name} {table}");
                    let (studio, mut phone) = without_row(0);
                    leave_only(&studio, table);
                    tamper(&studio, &numbered(&studio.key, "required", 9));
                    tamper(&studio, damage);
                    let before = dump_schema(&studio);
                    take(&studio, &mut phone).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(given(&studio), (0, 0), "{what}");
                    assert_eq!(on_and_why(&studio), (true, None), "{what}");
                    let problem = match gone {
                        true => {
                            let row = Some(("required".into(), 9));
                            assert_eq!(stored(&studio), row, "{what}");
                            None
                        }
                        false => {
                            assert_eq!(dump_schema(&studio), before, "{what}: it is left");
                            Some(Unreadable)
                        }
                    };
                    let studio = restart(studio);
                    assert_eq!(on_and_why(&studio), (true, problem), "{what}");
                }
            });
        }
    });
}
/// What the store has that bears the switch's name.
fn dump_schema(studio: &Studio) -> Vec<(String, Option<String>)> {
    let store = store(studio);
    let sql = "SELECT type, sql FROM sqlite_schema WHERE name LIKE 'control_switch'";
    let mut statement = store.prepare(sql).unwrap();
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

/// What gives writes the table too.
#[test]
fn with_no_table_what_gives_writes_it_as_memory_holds_it() {
    for (name, give) in gives() {
        let (studio, mut phone) = without_row(1);
        tamper(&studio, "DROP TABLE control_switch");
        give(&studio, &mut phone).unwrap_or_else(|e| panic!("{name}: {e}"));
        let row = Some(("not_required".into(), 9));
        assert_eq!(stored(&studio), row, "{name}");
    }
}

#[test]
fn a_row_that_is_not_good_or_a_table_that_cannot_be_read_is_left_by_each_change() {
    for (what, damage) in [
        ("not sealed", "UPDATE control_switch SET tag = x'00';"),
        (
            "other columns",
            "DROP TABLE control_switch; CREATE TABLE control_switch (id, other);",
        ),
        (
            "a view",
            "DROP TABLE control_switch; CREATE VIEW control_switch AS SELECT 1 AS id;",
        ),
    ] {
        let (give_all, take_all) = (gives(), takes());
        for (name, change) in give_all
            .into_iter()
            .chain(take_all.map(|(name, _, change)| (name, change)))
        {
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            exempt(&studio, &phone.id(), true).unwrap();
            let studio = edited(studio, sql(damage));
            let why = on_and_why(&studio);
            phone.reconnect(&studio);
            let before = dump(&studio, "control_switch");
            change(&studio, &mut phone).unwrap_or_else(|e| panic!("{what}, {name}: {e}"));
            assert_eq!(dump(&studio, "control_switch"), before, "{what}, {name}");
            assert_eq!(
                on_and_why(&studio),
                why,
                "{what}, {name}: and so is why it is on"
            );
        }
    }
}

// On.

#[test]
fn on_needs_a_key_in_force_and_a_code_for_that_very_key() {
    let no_key = "Set up Face ID for a device first";
    let no_code = "Make a recovery code for a device first";
    let studio = studio();
    let before = dump(&studio, "control_switch");
    let refused = |words: &str, what: &str| {
        assert_eq!(set(&studio, true).unwrap_err(), words, "{what}");
        assert_eq!(on_and_why(&studio), (false, None), "{what}");
    };
    refused(no_key, "no device");
    assert_eq!(dump(&studio, "control_switch"), before);
    let mut exempted = Phone::pair(&studio, "Mac");
    exempt(&studio, &exempted.id(), true).unwrap();
    refused(no_key, "an exempt device with no key");
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let row = dump(&studio, "control_switch");
    refused(no_code, "a key and no code");
    let mut other = Phone::enrolled(&studio, "iPad");
    make_code(&studio, &other.id()).unwrap();
    // Its code is of a key that is not in force.
    level(&studio, &other.id(), "view_only").unwrap();
    level(&studio, &other.id(), "control").unwrap();
    let (key, tag) = (
        other.face.public_key(),
        other.key_tag(&studio.key, &other.face.public_key()),
    );
    plant_key(&studio, &other.id(), &key, Some(&tag), Some(&[1; 32]));
    tamper(
        &studio,
        "UPDATE devices SET level = 'view_only' WHERE name = 'iPad'",
    );
    refused(no_code, "the code of a View only device");
    tamper(
        &studio,
        "UPDATE devices SET level = 'control' WHERE name = 'iPad'",
    );
    plant_key(&studio, &other.id(), &key, Some(&[0; 32]), Some(&[1; 32]));
    refused(no_code, "the code beside a key with no tag");
    plant_key(&studio, &other.id(), &key, Some(&tag), Some(&[1; 32]));
    tamper(&studio, &trigger("DELETE ON control_keys"));
    assert!(forget(&studio, &other.id()).is_err());
    refused(no_code, "the code of a denied device");
    tamper(&studio, "DROP TRIGGER no");
    assert_eq!(dump(&studio, "control_switch"), row);
    // The first of two, whichever has the code: one key and one code of one device.
    make_code(&studio, &phone.id()).unwrap();
    set(&studio, true).unwrap();
    assert_eq!(on_and_why(&studio), (true, None));
    assert_eq!(stored(&studio), Some(("required".into(), 2)));
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert_eq!(send_code(&studio, &mut exempted), "runs");
    assert_eq!(recorded(&studio, ControlChangeKind::RequiredOn), 1);
    other.reconnect(&studio);
    assert_eq!(send_code(&studio, &mut other), "face_id_not_set_up");
    // On already: as it is, whatever there is, and nothing is written.
    let row = dump(&studio, "control_switch");
    forget(&studio, &phone.id()).unwrap();
    set(&studio, true).unwrap();
    assert_eq!(dump(&studio, "control_switch"), row);
    assert_eq!(recorded(&studio, ControlChangeKind::RequiredOn), 1);
}

#[test]
fn an_exempt_device_counts_for_a_key_and_code_of_its_own() {
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    make_code(&studio, &phone.id()).unwrap();
    exempt(&studio, &phone.id(), true).unwrap();
    set(&studio, true).unwrap();
    assert_eq!(on_and_why(&studio), (true, None));
}

/// A spent or deleted code never turns the switch off and never blocks a check.
#[test]
fn once_it_is_on_it_stays_on_without_a_code_and_everything_else_goes_on() {
    let spends: Change = |studio, phone| {
        let code = make_code(studio, &phone.id())?;
        let public = BASE64.encode(KeyPair::generate().unwrap().public_key());
        let recover = json!({"type": "control_recover", "code": BASE64.encode(code),
                             "public_key": public});
        phone.call(recover).map(drop)
    };
    let cases: [(&str, Change); 5] = [
        ("spent", spends),
        ("its key forgotten", |studio, phone| {
            forget(studio, &phone.id()).map(drop)
        }),
        ("its key replaced", |studio, phone| {
            give(studio, phone, "Allow").map(drop)
        }),
        ("lowered", |studio, phone| {
            level(studio, &phone.id(), "view_only").map(drop)
        }),
        ("removed", |studio, phone| {
            remove(studio, &phone.id()).map(drop)
        }),
    ];
    for (what, loses) in cases {
        let studio = studio();
        let mut phone = required(&studio, "iPhone");
        let mut other = Phone::enrolled(&studio, "iPad");
        let mut exempted = Phone::pair(&studio, "Mac");
        exempt(&studio, &exempted.id(), true).unwrap();
        let token = other.check(&studio);
        loses(&studio, &mut phone).unwrap();
        assert!(!device_code_made(&studio, &phone.id()), "{what}");
        assert!(!other.status().code_made, "{what}");
        assert_eq!(on_and_why(&studio), (true, None), "{what}");
        assert_eq!(
            send_code(&studio, &mut other),
            "runs",
            "{what}: still checked"
        );
        assert_eq!(send_code(&studio, &mut exempted), "runs", "{what}");
        other.reconnect(&studio);
        assert_eq!(send_code(&studio, &mut other), "face_id_needed", "{what}");
        assert!(other.resume(&token), "{what}");
        assert_eq!(send_code(&studio, &mut other), "runs", "{what}");
        other.check(&studio);
        let studio = restart(studio);
        assert_eq!(on_and_why(&studio), (true, None), "{what}: after a restart");
        other.reconnect(&studio);
        other.check(&studio);
        assert_eq!(send_code(&studio, &mut other), "runs", "{what}");
        set(&studio, false).unwrap();
        let again = set(&studio, true).unwrap_err();
        assert_eq!(again, "Make a recovery code for a device first", "{what}");
        make_code(&studio, &other.id()).unwrap();
        set(&studio, true).unwrap();
    }
}
fn device_code_made(studio: &Studio, id: &str) -> bool {
    let devices = access(studio).devices;
    let found = devices.iter().find(|device| device.device_id == id);
    found.is_some_and(|device| device.code_made)
}

/// A lock, a view in the table's place, and a commit that fails. The trigger that fails it is on
/// another table, as the switch's own is made again.
fn unwritable() -> [(&'static str, &'static str, &'static str); 4] {
    [
        ("a lock", "BEGIN IMMEDIATE", "ROLLBACK"),
        (
            "a view",
            "ALTER TABLE control_switch RENAME TO gone;
             CREATE VIEW control_switch AS SELECT * FROM gone;",
            "DROP VIEW control_switch; ALTER TABLE gone RENAME TO control_switch;",
        ),
        (
            "a commit that fails",
            "INSERT INTO control_switch VALUES (77, '', x'', x'', x'');
             CREATE TABLE late (id INTEGER REFERENCES control_switch(id)
                                DEFERRABLE INITIALLY DEFERRED);
             INSERT INTO late VALUES (77);",
            "DROP TABLE late; DELETE FROM control_switch WHERE id = 77;",
        ),
        (
            "a foreign key on it, which keeps it from being made again",
            "CREATE TABLE late (id INTEGER REFERENCES control_switch(id));
             INSERT INTO late VALUES (1);",
            "DROP TABLE late;",
        ),
    ]
}

#[test]
fn on_makes_the_table_again_so_nothing_in_it_keeps_it_off() {
    for damage in [
        trigger("INSERT ON control_switch"),
        trigger("DELETE ON control_switch"),
        trigger("UPDATE ON control_switch"),
        "CREATE TRIGGER no BEFORE INSERT ON control_switch BEGIN SELECT RAISE(IGNORE); END".into(),
        "DROP TABLE control_switch; CREATE TABLE control_switch (id, other)".into(),
        "DROP TABLE control_switch".into(),
        NO_ROW.into(),
        "UPDATE control_switch SET tag = x'00'".into(),
        "INSERT INTO control_switch VALUES (2, '', x'', x'', x'')".into(),
    ] {
        for required in [true, false] {
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            make_code(&studio, &phone.id()).unwrap();
            if !required {
                set(&studio, true).unwrap();
            }
            let number = number_and_change(&mut phone).0;
            store(&studio).execute_batch(&damage).unwrap();
            set(&studio, required).unwrap_or_else(|e| panic!("{damage}: {e}"));
            let state = if required { "required" } else { "not_required" };
            assert_eq!(
                stored(&studio),
                Some((state.into(), number + 1)),
                "{damage}"
            );
            assert_eq!(count(&studio, "control_switch"), 1, "{damage}");
            let triggers = "sqlite_schema WHERE type = 'trigger'";
            assert_eq!(count(&studio, triggers), 0, "{damage}");
            let studio = restart(studio);
            assert_eq!(on_and_why(&studio), (required, None), "{damage}");
        }
    }
}

#[test]
fn on_that_cannot_be_written_changes_nothing() {
    for (what, damage, mend) in unwritable() {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        make_code(&studio, &phone.id()).unwrap();
        let before = (
            number_and_change(&mut phone),
            rows_of(&studio, "control_switch"),
        );
        let damaged = store(&studio);
        damaged.execute_batch(damage).unwrap();
        let in_damage = rows_of(&studio, "control_switch");
        assert_eq!(set(&studio, true).unwrap_err(), STILL_OFF, "{what}");
        assert_eq!(rows_of(&studio, "control_switch"), in_damage, "{what}");
        assert_eq!(on_and_why(&studio), (false, None), "{what}");
        assert_eq!(
            recorded(&studio, ControlChangeKind::RequiredOn),
            0,
            "{what}"
        );
        damaged.execute_batch(mend).unwrap();
        let after = (
            number_and_change(&mut phone),
            rows_of(&studio, "control_switch"),
        );
        assert_eq!(after, before, "{what}");
        assert_eq!(send_code(&studio, &mut phone), "runs", "{what}");
        assert_eq!(stored(&studio), Some(("not_required".into(), 1)), "{what}");
        set(&studio, true).unwrap();
        assert_eq!(stored(&studio), Some(("required".into(), 2)), "{what}");
    }
}

// Off.

#[test]
fn off_works_from_each_problem_and_a_write_that_the_store_takes_is_off_after_a_restart() {
    for (why, damage) in [
        (Missing, NO_ROW),
        (NotSealed, "UPDATE control_switch SET tag = x'00';"),
        (
            Unreadable,
            "ALTER TABLE control_switch RENAME COLUMN tag TO other;",
        ),
    ] {
        for meanwhile in [
            String::new(),
            trigger("INSERT ON control_switch"),
            "CREATE TRIGGER no BEFORE INSERT ON control_switch BEGIN SELECT RAISE(IGNORE); END"
                .into(),
            "DROP TABLE control_switch; CREATE TABLE control_switch (a, b)".into(),
        ] {
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            let studio = edited(studio, sql(damage));
            assert_eq!(on_and_why(&studio), (true, Some(why)));
            phone.reconnect(&studio);
            assert_eq!(number_and_change(&mut phone), (0, None));
            store(&studio).execute_batch(&meanwhile).unwrap();
            set(&studio, false).unwrap_or_else(|e| panic!("{why:?}, {meanwhile}: {e}"));
            assert_eq!(on_and_why(&studio), (false, None), "{why:?}, {meanwhile}");
            let (number, change) = number_and_change(&mut phone);
            assert_eq!(number, 1, "no good row was left");
            assert_eq!(stored(&studio), Some(("not_required".into(), 1)));
            assert_eq!(switch_row(&studio).map(|row| hex(&row.3)), change);
            assert_eq!(send_code(&studio, &mut phone), "runs");
            let studio = restart(studio);
            assert_eq!(on_and_why(&studio), (false, None), "{why:?}, {meanwhile}");
        }
    }
}

#[test]
fn off_that_cannot_be_written_is_off_until_the_restart_and_says_so() {
    for (what, damage, mend) in unwritable() {
        let studio = studio();
        let mut phone = required(&studio, "iPhone");
        let mut bare = Phone::pair(&studio, "iPad");
        phone.check(&studio);
        let before = number_and_change(&mut phone);
        let damaged = store(&studio);
        damaged.execute_batch(damage).unwrap();
        for _ in 0..2 {
            assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF, "{what}");
            assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "{what}");
        }
        assert_eq!(number_and_change(&mut phone), before, "{what}: as before");
        assert!(
            phone.status().ends_in_ms.is_some(),
            "{what}: the checks stay"
        );
        damaged.execute_batch(mend).unwrap();
        assert_eq!(send_code(&studio, &mut bare), "runs", "{what}");
        // Raised once, though it was asked for twice, once the store takes it.
        let off = ControlChangeKind::RequiredOff;
        until_saved("the note", || noted(&studio, off) == 1);
        assert_eq!(recorded(&studio, off), 1, "{what}");
        // Nothing tries it again, and nothing reads it again.
        std::thread::sleep(Duration::from_secs(6));
        assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "{what}");
        assert_eq!(stored(&studio), Some(("required".into(), 2)), "{what}");
        let studio = restart(studio);
        assert_eq!(on_and_why(&studio), (true, None), "{what}: what is stored");
        bare.reconnect(&studio);
        assert_eq!(
            send_code(&studio, &mut bare),
            "face_id_not_set_up",
            "{what}"
        );
        assert_eq!(
            noted(&studio, off),
            1,
            "{what}: a note is not raised by a start"
        );
    }
}

#[test]
fn off_from_each_problem_that_cannot_be_written_is_off_until_the_restart_and_says_so() {
    for (why, damage) in [
        (Missing, NO_ROW),
        (NotSealed, "UPDATE control_switch SET tag = x'00';"),
        (
            Unreadable,
            "ALTER TABLE control_switch RENAME COLUMN tag TO other;",
        ),
    ] {
        let [lock, view, ..] = unwritable();
        for (what, meanwhile, mend) in [lock, view] {
            let what = format!("{why:?}, {what}");
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            let studio = edited(studio, sql(damage));
            phone.reconnect(&studio);
            let before = number_and_change(&mut phone);
            let damaged = store(&studio);
            damaged.execute_batch(meanwhile).unwrap();
            assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF, "{what}");
            assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "{what}");
            assert_eq!(number_and_change(&mut phone), before, "{what}");
            damaged.execute_batch(mend).unwrap();
            assert_eq!(send_code(&studio, &mut phone), "runs", "{what}");
            let studio = restart(studio);
            assert_eq!(on_and_why(&studio), (true, Some(why)), "{what}");
        }
    }
}

#[test]
fn clicked_again_once_the_lock_is_gone_off_is_saved() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let locked = store(&studio);
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF);
    locked.execute_batch("ROLLBACK").unwrap();
    set(&studio, false).unwrap();
    assert_eq!(on_and_why(&studio), (false, None));
    assert_eq!(number_and_change(&mut phone).0, 3);
    assert_eq!(stored(&studio), Some(("not_required".into(), 3)));
    let off = ControlChangeKind::RequiredOff;
    until_saved("the note", || noted(&studio, off) == 1);
    assert_eq!(recorded(&studio, off), 1, "off to off is no change");
    // Off already: nothing is written.
    let row = dump(&studio, "control_switch");
    set(&studio, false).unwrap();
    assert_eq!(dump(&studio, "control_switch"), row);
    assert_eq!(recorded(&studio, off), 1);
}

#[test]
fn on_after_an_off_that_was_not_saved_is_written_one_above() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let locked = store(&studio);
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF);
    assert_eq!(set(&studio, true).unwrap_err(), STILL_OFF);
    assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "as it was");
    locked.execute_batch("ROLLBACK").unwrap();
    set(&studio, true).unwrap();
    assert_eq!(on_and_why(&studio), (true, None));
    assert_eq!(number_and_change(&mut phone).0, 3);
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
}

/// No other transaction saves an off that was not saved.
#[test]
fn while_off_is_not_saved_a_row_that_another_change_writes_says_required() {
    let changes: [(&str, Change); 6] = [
        ("Forget", |studio, phone| {
            forget(studio, &phone.id()).map(drop)
        }),
        ("Allow", |studio, phone| {
            give(studio, phone, "Allow").map(drop)
        }),
        ("an exemption", |studio, phone| {
            give(studio, phone, "exemption").map(drop)
        }),
        ("an ended exemption", |studio, phone| {
            exempt(studio, &phone.id(), false).map(drop)
        }),
        ("a recovery", recovers),
        ("the last key forgotten", |studio, phone| {
            for device in access(studio).devices {
                exempt(studio, &device.device_id, false)?;
                forget(studio, &device.device_id)?;
            }
            drop(phone.status());
            Ok(())
        }),
    ];
    for missing in [true, false] {
        for (name, change) in changes {
            let what = format!("{name}, from missing: {missing}");
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            exempt(&studio, &phone.id(), true).unwrap();
            Phone::enrolled(&studio, "iPad");
            let row = match missing {
                true => NO_ROW.to_owned(),
                false => numbered(&studio.key, "required", 9),
            };
            let studio = edited(studio, sql(row));
            phone.reconnect(&studio);
            tamper(&studio, NO_ROW);
            let locked = store(&studio);
            locked.execute_batch("BEGIN IMMEDIATE").unwrap();
            assert_eq!(set(&studio, false).unwrap_err(), NOT_OFF, "{what}");
            locked.execute_batch("ROLLBACK").unwrap();
            change(&studio, &mut phone).unwrap_or_else(|e| panic!("{what}: {e}"));
            let number = if missing { 1 } else { 9 };
            assert_eq!(stored(&studio), Some(("required".into(), number)), "{what}");
            assert_eq!(on_and_why(&studio), (false, Some(NotSaved)), "{what}");
            let mut bare = Phone::pair(&studio, "Bare");
            assert_eq!(send_code(&studio, &mut bare), "runs", "{what}: still off");
            let studio = restart(studio);
            assert_eq!(
                on_and_why(&studio),
                (true, None),
                "{what}: on after a restart"
            );
        }
    }
}

// The number.

#[test]
fn the_number_rises_above_both_memorys_and_a_good_rows_and_the_change_id_is_new() {
    for (what, put, next) in [
        ("a higher one put there", 9, 10),
        ("a lower one put there", 5, 8),
    ] {
        for (state, set_to) in [("not_required", true), ("required", false)] {
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            make_code(&studio, &phone.id()).unwrap();
            let row = numbered(&studio.key, state, 7);
            let studio = edited(studio, sql(row));
            phone.reconnect(&studio);
            assert_eq!(number_and_change(&mut phone), (7, Some("07".repeat(16))));
            tamper(&studio, &numbered(&studio.key, state, put));
            assert_eq!(number_and_change(&mut phone).0, 7, "{what}: memory's");
            set(&studio, set_to).unwrap();
            assert_eq!(number_and_change(&mut phone).0, next, "{what}");
            let state = if set_to { "required" } else { "not_required" };
            assert_eq!(stored(&studio), Some((state.into(), next)), "{what}");
        }
    }
    // One that is not good counts for nothing.
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    make_code(&studio, &phone.id()).unwrap();
    tamper(&studio, &numbered(&studio.key, "required", 200));
    tamper(&studio, "UPDATE control_switch SET tag = x'00'");
    set(&studio, true).unwrap();
    assert_eq!(number_and_change(&mut phone).0, 2);
    // One up and a new id at each change, and neither at one that is none.
    let mut seen = vec![number_and_change(&mut phone)];
    for to in [false, true, false, true] {
        set(&studio, to).unwrap();
        let now = number_and_change(&mut phone);
        assert_eq!(now.0, seen.last().unwrap().0 + 1);
        assert!(
            !seen.iter().any(|before| before.1 == now.1),
            "a new change id"
        );
        set(&studio, to).unwrap();
        assert_eq!(number_and_change(&mut phone), now, "no change");
        seen.push(now);
    }
}

// Notes.

#[test]
fn switch_lost_is_told_once_for_a_run_by_a_start_that_finds_it_and_only_the_mac_dismisses_it() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let mut studio = edited(studio, sql(NO_ROW));
    let lost = ControlChangeKind::SwitchLost;
    for start in 1..=2 {
        phone.reconnect(&studio);
        for _ in 0..3 {
            access(&studio);
            phone.status();
        }
        let found: Vec<_> = (notes(&studio).into_iter())
            .filter(|note| note.kind == lost)
            .collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "switch_lost");
        let names = (found[0].device_name.as_str(), found[0].short_id.as_str());
        assert_eq!((names, found[0].more), (("", ""), None));
        assert_eq!(
            recorded(&studio, lost),
            start,
            "again by each start that finds it"
        );
        let dismiss = json!({"type": "control_dismiss_note", "note_id": "switch_lost"});
        assert_eq!(phone.call(dismiss.clone()).unwrap_err(), ONLY_THE_HOST);
        host(&studio, dismiss).unwrap();
        assert_eq!(noted(&studio, lost), 0);
        studio = restart(studio);
    }
    // Once it is turned off there is a row, and no start finds it lost.
    set(&studio, false).unwrap();
    let told = recorded(&studio, lost);
    let studio = restart(studio);
    assert_eq!(recorded(&studio, lost), told);
}

#[test]
fn the_switchs_notes_are_only_for_a_client_that_knows_them() {
    let studio = studio();
    let phone = required(&studio, "iPhone");
    set(&studio, false).unwrap();
    let studio = edited(studio, sql(NO_ROW));
    let _listener = listen(&studio);
    let kinds = |snapshot: &Value| -> Vec<String> {
        let notes = snapshot["workspace_notes"].as_array().unwrap();
        let kind = |note: &Value| Some(note["kind"].as_str()?.to_owned());
        let of_control = notes.iter().filter(|note| note["note"] == "control");
        of_control.filter_map(kind).collect()
    };
    for (capabilities, knows) in [(&[][..], false), (&["control-check"][..], true)] {
        let mut local = Local::connect(&studio, Some("secret"), capabilities);
        let read = local.call(json!({"type": "snapshot"})).unwrap();
        let mut line = studio.connect_listing(&phone.device, capabilities).unwrap();
        let of_device = line.call(command(json!({"type": "snapshot"}))).unwrap();
        for read in [read, of_device] {
            for kind in ["required_off", "switch_lost"] {
                assert_eq!(kinds(&read).contains(&kind.into()), knows, "{kind}");
            }
        }
    }
    let mut script = host(&studio, json!({"type": "snapshot"})).unwrap();
    socket::leave_out_what_scripts_may_not_know(&mut script);
    assert!(kinds(&script).is_empty());
}

#[test]
fn a_note_of_the_switch_that_the_store_refuses_undoes_nothing_and_comes_once_it_takes_it() {
    let no_notes = trigger("INSERT ON control_notes");
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    store(&studio).execute_batch(&no_notes).unwrap();
    set(&studio, false).unwrap();
    assert_eq!(on_and_why(&studio), (false, None));
    assert_eq!(send_code(&studio, &mut phone), "runs");
    let off = ControlChangeKind::RequiredOff;
    assert_eq!((noted(&studio, off), recorded(&studio, off)), (0, 0));
    store(&studio).execute_batch("DROP TRIGGER no").unwrap();
    until_saved("the note", || noted(&studio, off) == 1);
    assert_eq!(recorded(&studio, off), 1);
    let note = notes(&studio)
        .into_iter()
        .find(|note| note.kind == off)
        .unwrap();
    let parts = (
        note.id.as_str(),
        note.device_name.as_str(),
        note.short_id.as_str(),
    );
    assert_eq!(parts, ("required_off", "", ""));
    let dismiss = json!({"type": "control_dismiss_note", "note_id": "required_off"});
    assert_eq!(phone.call(dismiss.clone()).unwrap_err(), ONLY_THE_HOST);
    host(&studio, dismiss).unwrap();
    assert_eq!(noted(&studio, off), 0);

    let studio = edited(studio, sql(NO_ROW.to_owned() + &no_notes));
    let lost = ControlChangeKind::SwitchLost;
    assert_eq!(on_and_why(&studio), (true, Some(Missing)));
    assert_eq!(noted(&studio, lost), 0);
    store(&studio).execute_batch("DROP TRIGGER no").unwrap();
    until_saved("the note", || noted(&studio, lost) == 1);
    assert_eq!(recorded(&studio, lost), 1);
}

// The update, and what no row can tell.

#[test]
fn a_store_that_a_build_before_the_check_wrote_is_off() {
    for what in ["Allow", "exemption", "neither"] {
        let studio = studio();
        let mut phone = Phone::pair(&studio, "iPhone");
        if what != "neither" {
            give(&studio, &mut phone, what).unwrap();
            assert_sealed_not_required(&studio, what);
        }
        let studio = restart(studio);
        assert_eq!(on_and_why(&studio), (false, None), "{what}");
        phone.reconnect(&studio);
        assert_eq!(send_code(&studio, &mut phone), "runs", "{what}");
        assert_eq!(noted(&studio, ControlChangeKind::SwitchLost), 0, "{what}");
    }
}

#[test]
fn the_switch_on_and_the_last_key_forgotten_with_the_row_deleted_meanwhile_is_on_after_the_restart()
{
    let studio = studio();
    let phone = required(&studio, "iPhone");
    tamper(&studio, NO_ROW);
    forget(&studio, &phone.id()).unwrap();
    assert_eq!(given(&studio), (0, 0));
    let studio = restart(studio);
    assert_eq!(on_and_why(&studio), (true, None));
}

/// A way off that the contract's section 10 numbers: after it an unchecked send runs, and the Mac
/// says nothing of the switch. A limit, pinned as what it is.
fn assert_off_unseen(studio: &Studio, phone: &mut Phone, what: &str) {
    phone.reconnect(studio);
    assert_eq!(on_and_why(studio), (false, None), "{what}");
    assert_eq!(send_code(studio, phone), "runs", "{what}");
    for kind in [
        ControlChangeKind::SwitchLost,
        ControlChangeKind::RequiredOff,
    ] {
        assert_eq!(noted(studio, kind), 0, "{what}");
        assert_eq!(recorded(studio, kind), 0, "{what}");
    }
}
/// What is in the three tables, to put back.
fn kept(studio: &Studio) -> String {
    tamper(
        studio,
        "CREATE TABLE kept_keys AS SELECT * FROM control_keys;
         CREATE TABLE kept_exempt AS SELECT * FROM control_exempt;
         CREATE TABLE kept_switch AS SELECT * FROM control_switch;
         CREATE TABLE kept_devices AS SELECT * FROM devices;",
    );
    "INSERT INTO control_keys SELECT * FROM kept_keys;
     INSERT INTO control_exempt SELECT * FROM kept_exempt;"
        .into()
}

#[test]
fn way_1_off_an_older_good_row_put_back() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    make_code(&studio, &phone.id()).unwrap();
    kept(&studio);
    set(&studio, true).unwrap();
    let older = "DELETE FROM control_switch; INSERT INTO control_switch SELECT * FROM kept_switch;";
    let studio = edited(studio, sql(older));
    assert_off_unseen(&studio, &mut phone, "way 1");
    assert_eq!(
        number_and_change(&mut phone).0,
        1,
        "the number is the older one"
    );
}

#[test]
fn way_2_off_the_whole_store_from_before_put_back() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    make_code(&studio, &phone.id()).unwrap();
    let copy = tempfile::tempdir().unwrap();
    let before = copy.path().join("before.sqlite3");
    let backup = format!("VACUUM INTO '{}'", before.display());
    store(&studio).execute_batch(&backup).unwrap();
    set(&studio, true).unwrap();
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    let key = studio.key.clone();
    let Studio {
        data,
        service,
        coordinator,
        ..
    } = studio;
    service.shutdown();
    drop(service);
    for end in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(data.path().join(format!("workspace.sqlite3{end}")));
    }
    std::fs::copy(&before, data.path().join("workspace.sqlite3")).unwrap();
    let options = control::Options { available: true };
    let studio = Studio::with_key(data, 0, coordinator, LIMITS, true, key, options);
    assert_off_unseen(&studio, &mut phone, "way 2");
}

#[test]
fn way_3_off_the_row_deleted_with_every_key_and_exemption_also_put_back_once_it_started() {
    for put_back in [false, true] {
        let studio = studio();
        let mut phone = required(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        exempt(&studio, &phone.id(), false).unwrap();
        let before = phone.status();
        let back = kept(&studio);
        let all =
            "DELETE FROM control_switch; DELETE FROM control_keys; DELETE FROM control_exempt;";
        let studio = edited(studio, sql(all));
        if put_back {
            tamper(&studio, &back);
        }
        assert_off_unseen(&studio, &mut phone, "way 3");
        if put_back {
            assert_same_but_required(&before, &phone.status());
        }
    }
}
fn assert_same_but_required(before: &ControlStatus, after: &ControlStatus) {
    let seen = |status: &ControlStatus| (status.standing, status.key_id.clone(), status.code_made);
    assert_eq!(seen(before), seen(after), "nothing else looks different");
    assert!(before.required && !after.required);
}

#[test]
fn way_4_off_the_row_deleted_and_every_tag_damaged_or_made_not_to_fit_also_mended_once_it_started()
{
    for (damage, mend) in [
        (
            "UPDATE control_keys SET tag = x'00';",
            "DELETE FROM control_keys; INSERT INTO control_keys SELECT * FROM kept_keys;",
        ),
        (
            "UPDATE devices SET public_key = x'00';",
            "UPDATE devices SET public_key =
             (SELECT public_key FROM kept_devices WHERE kept_devices.id = devices.id);",
        ),
    ] {
        for mended in [false, true] {
            let studio = studio();
            let mut phone = required(&studio, "iPhone");
            let mut other = Phone::pair(&studio, "iPad");
            let before = phone.status();
            kept(&studio);
            // The other's row is as it was, or it could not sign in to ask.
            let other_id = other.id();
            let damage = match damage.contains("devices") {
                true => format!("{} WHERE id != '{other_id}';", damage.trim_end_matches(';')),
                false => damage.to_owned(),
            };
            let studio = edited(studio, sql(NO_ROW.to_owned() + &damage));
            if mended {
                tamper(&studio, mend);
                assert_off_unseen(&studio, &mut phone, &damage);
                assert_same_but_required(&before, &phone.status());
            }
            assert_off_unseen(&studio, &mut other, &damage);
        }
    }
}

#[test]
fn way_5_off_the_row_alone_lost_once_no_key_or_exemption_is_left() {
    let goes: [(&str, Change); 5] = [
        ("Forget", |studio, phone| {
            forget(studio, &phone.id()).map(drop)
        }),
        ("Remove", |studio, phone| {
            remove(studio, &phone.id()).map(drop)
        }),
        ("View only", |studio, phone| {
            level(studio, &phone.id(), "view_only").map(drop)
        }),
        ("paired again", |studio, phone| {
            DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
            pair_again(studio, &phone.id()).map(drop)
        }),
        ("an ended exemption", |studio, phone| {
            exempt(studio, &phone.id(), true)?;
            forget(studio, &phone.id())?;
            exempt(studio, &phone.id(), false).map(drop)
        }),
    ];
    for (what, goes) in goes {
        let studio = studio();
        let mut phone = required(&studio, "iPhone");
        let mut other = Phone::pair(&studio, "iPad");
        goes(&studio, &mut phone).unwrap();
        assert_eq!(given(&studio), (0, 0), "{what}");
        let studio = restart(studio);
        assert_eq!(on_and_why(&studio), (true, None), "{what}: the row says so");
        let studio = edited(studio, sql(NO_ROW));
        assert_off_unseen(&studio, &mut other, what);
    }
}

/// Objects in the table's place that have its five columns and keep no row, each not an ordinary
/// table of those columns alone.
fn other_tables() -> [(&'static str, &'static str); 5] {
    [
        (
            "the tag generated",
            "DROP TABLE control_switch;
             CREATE TABLE control_switch (id INTEGER PRIMARY KEY, state TEXT NOT NULL,
                 number BLOB NOT NULL, change BLOB NOT NULL, tag BLOB AS (x'00') VIRTUAL);",
        ),
        (
            "the tag generated and stored",
            "DROP TABLE control_switch;
             CREATE TABLE control_switch (id INTEGER PRIMARY KEY, state TEXT NOT NULL,
                 number BLOB NOT NULL, change BLOB NOT NULL, tag BLOB AS (x'00') STORED);",
        ),
        (
            "a generated column",
            "DROP TABLE control_switch;
             CREATE TABLE control_switch (id INTEGER PRIMARY KEY, state TEXT NOT NULL,
                 number BLOB NOT NULL, change BLOB NOT NULL, tag BLOB NOT NULL,
                 more AS (NULL) NOT NULL ON CONFLICT IGNORE);",
        ),
        (
            "a virtual table with hidden columns",
            "DROP TABLE control_switch;
             CREATE VIRTUAL TABLE control_switch
             USING fts5(id, state, number, change, tag, content='other');",
        ),
        (
            "a virtual table with none",
            "DROP TABLE control_switch;
             CREATE VIRTUAL TABLE control_switch USING rtree(id, state, number, change, tag);",
        ),
    ]
}
/// Triggers that take the switch's row as it is written, or with the delete of a key or exemption.
fn taking_triggers() -> [(&'static str, String); 3] {
    let ignored = "CREATE TRIGGER no BEFORE INSERT ON control_switch
                   BEGIN SELECT RAISE(IGNORE); END;";
    let with_delete = ["control_keys", "control_exempt"].map(|table| {
        format!(
            "CREATE TRIGGER no_{table} AFTER DELETE ON {table}
             BEGIN DELETE FROM control_switch; END;"
        )
    });
    let with_delete = with_delete.concat();
    [
        ("the write ignored", format!("{NO_ROW} {ignored}")),
        ("with the delete", with_delete.clone()),
        (
            "with the delete, the row gone",
            NO_ROW.to_owned() + &with_delete,
        ),
    ]
}
const MEND: &str = "DROP TRIGGER IF EXISTS no; DROP TRIGGER IF EXISTS no_control_keys;
                    DROP TRIGGER IF EXISTS no_control_exempt;";
fn forgets_itself(studio: &Studio, phone: &mut Phone) -> Result<(), String> {
    phone.check(studio);
    phone.call(json!({"type": "control_forget"})).map(drop)
}
/// What takes away, the phone's own Forget too.
fn all_takes() -> Vec<(&'static str, &'static str, Change)> {
    let own: Change = forgets_itself;
    let own = ("control_forget", "control_keys", own);
    takes().into_iter().chain([own]).collect()
}
/// A host that is on, whose one device has only what is in the table.
fn on_with_only(table: &str) -> (Studio, Phone) {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    exempt(&studio, &phone.id(), true).unwrap();
    if table == "control_exempt" {
        forget(&studio, &phone.id()).unwrap();
    } else {
        exempt(&studio, &phone.id(), false).unwrap();
    }
    phone.reconnect(&studio);
    (studio, phone)
}

/// What was way 6 of the contract's section 10, and the trigger that was one of way 5.
#[test]
fn a_change_whose_row_is_not_there_at_its_end_has_not_happened() {
    std::thread::scope(|scope| {
        for (what, damage) in taking_triggers() {
            scope.spawn(move || {
                for (name, table, take) in all_takes() {
                    let what = format!("{what}: {name} {table}");
                    let (studio, mut phone) = on_with_only(table);
                    tamper(&studio, &damage);
                    let refused = take(&studio, &mut phone).expect_err(&what);
                    assert!(refused.contains(NOT_SAVED), "{what}: {refused}");
                    assert_eq!(count(&studio, table), 1, "{what}: it has not happened");
                    assert_eq!(noted(&studio, ControlChangeKind::NotSaved), 1, "{what}");
                    if studio.devices().len() == 1
                        && studio.devices()[0].level == AccessLevel::Control
                    {
                        let standing = device(&studio, &phone.id()).standing;
                        assert_eq!(standing, ControlStanding::NoKey, "{what}: denied");
                    }
                    let studio = restart(studio);
                    assert!(on_and_why(&studio).0, "{what}: after a restart");
                    // Once the trigger is gone, it is taken and the row stays.
                    tamper(&studio, MEND);
                    let _ = forget(&studio, &phone.id());
                    let _ = exempt(&studio, &phone.id(), false);
                    assert_eq!(given(&studio), (0, 0), "{what}");
                    let studio = restart(studio);
                    assert!(on_and_why(&studio).0, "{what}: with none left");
                }
            });
        }
    });
}

/// The delete that the device's row takes along, alone.
#[test]
fn a_cascade_that_takes_the_row_has_not_happened() {
    for pairs in [true, false] {
        let (studio, phone) = on_with_only("control_keys");
        tamper(
            &studio,
            "CREATE TRIGGER no BEFORE DELETE ON control_keys
             WHEN (SELECT count(*) FROM devices WHERE id = OLD.device_id) > 0
             BEGIN SELECT RAISE(IGNORE); END;
             CREATE TRIGGER taken AFTER DELETE ON control_keys
             BEGIN DELETE FROM control_switch; END;",
        );
        let refused = match pairs {
            true => {
                DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
                pair_again(&studio, &phone.id()).map(drop)
            }
            false => remove(&studio, &phone.id()).map(drop),
        };
        refused.expect_err("it takes the row");
        assert_eq!(given(&studio), (1, 0), "pairs: {pairs}");
        let studio = restart(studio);
        assert_eq!(on_and_why(&studio), (true, None), "pairs: {pairs}");
    }
}

#[test]
fn what_gives_stores_nothing_where_the_row_it_writes_is_not_there_at_its_end() {
    for (name, change) in gives() {
        let (studio, mut phone) = without_row(0);
        let (_, damage) = &taking_triggers()[0];
        tamper(&studio, damage);
        if name == "exemption" {
            tamper(&studio, "DELETE FROM control_exempt");
        }
        let stored = |studio: &Studio| (rows_in_keys(studio), rows_of(studio, "control_exempt"));
        let before = stored(&studio);
        change(&studio, &mut phone).expect_err(name);
        assert_eq!(stored(&studio), before, "{name}");
        assert_eq!(switch_row(&studio), None, "{name}");
    }
}
/// The keys, without their codes.
fn rows_in_keys(studio: &Studio) -> Vec<(String, Vec<u8>)> {
    let store = store(studio);
    let mut statement = store
        .prepare("SELECT device_id, public_key FROM control_keys")
        .unwrap();
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

/// What is written in place of the row is not the row.
#[test]
fn a_row_changed_as_it_is_written_is_not_the_one_that_was_written() {
    for (what, instead) in [
        (
            "not sealed",
            (|_| "UPDATE control_switch SET tag = x'00';".into()) as fn(&KeyPair) -> String,
        ),
        ("an older good row", |key| numbered(key, "required", 3)),
        ("the same one, off", |key| numbered(key, "not_required", 9)),
    ] {
        let (studio, phone) = without_row(0);
        let instead = instead(&studio.key);
        tamper(
            &studio,
            &format!("CREATE TRIGGER no AFTER INSERT ON control_switch BEGIN {instead} END;"),
        );
        let refused = forget(&studio, &phone.id()).expect_err(what);
        assert!(refused.contains(NOT_SAVED), "{what}: {refused}");
        assert_eq!(given(&studio), (1, 1), "{what}");
    }
}

/// They are left like any other columns, so what is changed over them is saved and the next start
/// is on.
#[test]
fn a_table_with_more_than_its_columns_is_on_and_off_works_over_it() {
    std::thread::scope(|scope| {
        for (what, damage) in other_tables() {
            scope.spawn(move || {
                for (name, table, take) in all_takes() {
                    let what = format!("{what}: {name} {table}");
                    let (studio, mut phone) = on_with_only(table);
                    tamper(&studio, damage);
                    take(&studio, &mut phone).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(given(&studio), (0, 0), "{what}");
                    let studio = restart(studio);
                    assert_eq!(on_and_why(&studio), (true, Some(Unreadable)), "{what}");
                }
                // At a start, with a key and with nothing, and off from there.
                for left in ["", "DELETE FROM control_keys;"] {
                    let studio = studio();
                    Phone::enrolled(&studio, "iPhone");
                    let studio = edited(studio, sql(format!("{damage} {left}")));
                    let on = (true, Some(Unreadable));
                    assert_eq!(on_and_why(&studio), on, "{what}, {left}");
                    set(&studio, false).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(stored(&studio), Some(("not_required".into(), 1)), "{what}");
                    let studio = restart(studio);
                    assert_eq!(on_and_why(&studio), (false, None), "{what}, {left}");
                }
                // And in the place of a row that was read.
                let studio = studio();
                required(&studio, "iPhone");
                tamper(&studio, damage);
                set(&studio, false).unwrap_or_else(|e| panic!("{what}: {e}"));
                let studio = restart(studio);
                assert_eq!(on_and_why(&studio), (false, None), "{what}");
            });
        }
    });
}

#[test]
fn a_limit_off_and_todays_row_put_back_leaves_no_trace_in_the_status() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let before = phone.call(json!({"type": "control_status"})).unwrap();
    tamper(
        &studio,
        "CREATE TABLE todays AS SELECT * FROM control_switch",
    );
    let older = numbered(&studio.key, "not_required", 1);
    let studio = edited(studio, sql(older));
    assert_off_unseen(&studio, &mut phone, "an older row");
    let back = "DELETE FROM control_switch; INSERT INTO control_switch SELECT * FROM todays;";
    let studio = edited(studio, sql(back));
    phone.reconnect(&studio);
    let after = phone.call(json!({"type": "control_status"})).unwrap();
    assert_eq!(after.to_string(), before.to_string());
}

// The gate.

#[test]
fn with_the_gate_closed_the_check_is_made_and_off_works_and_on_does_not() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let mut other = Phone::enrolled(&studio, "iPad");
    let mut exempted = Phone::pair(&studio, "Mac");
    exempt(&studio, &exempted.id(), true).unwrap();
    let code = make_code(&studio, &other.id()).unwrap();
    let studio = closed(studio);
    for phone in [&mut phone, &mut other, &mut exempted] {
        phone.reconnect(&studio);
    }
    assert!(!phone.status().available);
    assert_eq!(on_and_why(&studio), (true, None));
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert_eq!(send_code(&studio, &mut exempted), "runs");
    let token = phone.check(&studio);
    assert_eq!(send_code(&studio, &mut phone), "runs");
    phone.reconnect(&studio);
    assert!(phone.resume(&token));
    assert_eq!(send_code(&studio, &mut phone), "runs");
    let new = KeyPair::generate().unwrap();
    let recover = json!({"type": "control_recover", "code": BASE64.encode(code),
                         "public_key": BASE64.encode(new.public_key())});
    assert_eq!(
        other.call(recover).unwrap(),
        json!({"recovered": {"key_id": new.id()}})
    );
    assert_eq!(phone.call(json!({"type": "control_forget"})), Ok(json!({})));
    assert_eq!(send_code(&studio, &mut phone), "face_id_not_set_up");
    assert_eq!(set(&studio, true).unwrap_err(), CONTROL_UNAVAILABLE);
    set(&studio, false).unwrap();
    assert_eq!(on_and_why(&studio), (false, None));
    assert_eq!(send_code(&studio, &mut phone), "runs");
    assert_eq!(set(&studio, true).unwrap_err(), CONTROL_UNAVAILABLE);
    assert_eq!(on_and_why(&studio), (false, None));
    assert_eq!(problem(&studio), None);
}
