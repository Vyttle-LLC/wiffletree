//! The shared folder's skills and settings reach only what is in it: no client reads or changes
//! a file elsewhere through a symbolic link, and a change that cannot be saved names no folder.
mod remote_support;

use remote_support::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use workspace_core::{pairing::KeyPair, *};

const COUNCIL: &str = "---
name: UX council
use_it: when the change is something a person sees
members:
  - provider: claude
    duty: Reads the copy.
---
Judge only what the rubric asks.
";
const LINK_REFUSED: &str = "A link is in its folder, which is not followed";
const VIEW_ONLY: &str = "View only: Studio Mac refuses changes from this device";
const NOT_SAVED: &str = "The change could not be saved. Wiffletree's log on its Mac says why.";
const NO_ENTRY: &str = "That history entry does not exist";
/// What the planted files hold, which no answer may.
const PLANTED: &str = "planted text";
const ENTRY: &str = "2026-11-30T09-30-00.000Z";
const SKILL: Skill = Skill::Implementing;

/// A host with UX council saved and three clients: the Mac's own, a Control device and a View
/// only device.
struct Clients {
    studio: Studio,
    control: Connection,
    view_only: Connection,
}
impl Clients {
    fn new() -> Self {
        let studio = Studio::start(0);
        studio.on();
        let [control, view_only] =
            [("MacBook", None), ("iMac", Some(AccessLevel::ViewOnly))].map(|(name, level)| {
                let device = KeyPair::generate().unwrap();
                studio.pair(&device, name);
                if let Some(level) = level {
                    studio.level(&device, level);
                }
                // Apps of this release, which read councils.
                studio.connect_listing(&device, &["councils"]).unwrap()
            });
        let clients = Self {
            studio,
            control,
            view_only,
        };
        let council = Command::SaveCouncil {
            slug: None,
            text: COUNCIL.into(),
        };
        clients.studio.host(council).unwrap();
        clients
    }
    fn data(&self) -> &Path {
        self.studio.data.path()
    }
    fn shared(&self) -> PathBuf {
        self.data().join("shared")
    }
    fn skills(&self) -> PathBuf {
        self.shared().join("skills")
    }
    /// A folder outside the shared one holding what a skill's and the settings' do.
    fn elsewhere(&self) -> PathBuf {
        let elsewhere = self.data().join("elsewhere");
        plant(&elsewhere);
        elsewhere
    }
    /// The answers of the Mac's own client and the Control device, after the View only device
    /// is refused `command` when it is a change.
    fn changed(&mut self, command: &Command) -> [Result<Value, String>; 2] {
        if !command.is_read() {
            let viewed = self.view_only.call(command.clone());
            assert_eq!(viewed.unwrap_err(), VIEW_ONLY, "{command:?}");
        }
        [
            self.studio.host(command.clone()),
            self.control.call(command.clone()),
        ]
    }
    /// Every client's answer to a read.
    fn read(&mut self, command: &Command) -> [Result<Value, String>; 3] {
        [
            self.studio.host(command.clone()),
            self.control.call(command.clone()),
            self.view_only.call(command.clone()),
        ]
    }
    fn snapshots(&mut self) -> [Value; 3] {
        self.read(&Command::Snapshot).map(Result::unwrap)
    }
    fn assert_nothing_planted_is_answered(&mut self, case: &str) {
        for snapshot in self.snapshots() {
            assert!(!snapshot.to_string().contains(PLANTED), "{case}");
        }
    }
    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        for part in ["shared", "elsewhere"] {
            collect(&self.data().join(part), &mut found);
        }
        found
    }
}
/// A skill's files, a history entry and the settings files, each holding the planted text.
fn plant(folder: &Path) {
    std::fs::create_dir_all(folder.join("history")).unwrap();
    for file in ["rewrite.md", "base.md", "additions.md", "model-guide.md"] {
        std::fs::write(folder.join(file), format!("# {PLANTED} — v1\n")).unwrap();
    }
    let check_ins = json!({"checkin_child_turns": 77, "checkin_human_turns": 77, "note": PLANTED});
    std::fs::write(folder.join("check-ins.json"), check_ins.to_string()).unwrap();
    let entry = json!({
        "change": {"kind": "saved_rules"},
        "stock_version": "v1",
        "rules": PLANTED,
    });
    let entry = serde_json::to_vec(&entry).unwrap();
    std::fs::write(folder.join(format!("history/{ENTRY}.json")), entry).unwrap();
}
fn collect(folder: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        match entry.file_type().unwrap() {
            kind if kind.is_dir() => collect(&entry.path(), found),
            kind if kind.is_symlink() => {
                let target = std::fs::read_link(entry.path()).unwrap();
                found.insert(entry.path(), target.into_os_string().into_encoded_bytes());
            }
            _ => drop(found.insert(entry.path(), std::fs::read(entry.path()).unwrap())),
        }
    }
}
/// Every change a client can make to a role skill whose files it cannot read.
fn skill_changes() -> [Command; 4] {
    [
        Command::SaveSkillRules {
            skill: SKILL,
            rules: "Rules".into(),
        },
        Command::StartSkillRewrite { skill: SKILL },
        Command::ResetSkill { skill: SKILL },
        Command::RestoreSkill {
            skill: SKILL,
            entry: ENTRY.into(),
        },
    ]
}

#[test]
fn a_link_on_the_way_to_a_role_skills_files_is_not_followed() {
    for linked in [
        "skills",
        "skills/implementing",
        "rewrite.md",
        "additions.md",
        "history",
    ] {
        let mut clients = Clients::new();
        let elsewhere = clients.elsewhere();
        let folder = clients.skills().join("implementing");
        match linked {
            "skills" => {
                std::fs::rename(clients.skills(), elsewhere.join("skills")).unwrap();
                symlink(elsewhere.join("skills"), clients.skills()).unwrap();
            }
            "skills/implementing" => symlink(&elsewhere, &folder).unwrap(),
            file => {
                std::fs::create_dir_all(&folder).unwrap();
                symlink(elsewhere.join(file), folder.join(file)).unwrap();
            }
        }
        let before = clients.files();
        for command in skill_changes() {
            let refused = match command {
                Command::RestoreSkill { .. } => NO_ENTRY,
                _ => LINK_REFUSED,
            };
            for answer in clients.changed(&command) {
                assert_eq!(answer.unwrap_err(), refused, "{linked}: {command:?}");
            }
        }
        let history = Command::SkillHistory { skill: SKILL };
        for answer in clients.read(&history) {
            assert_eq!(answer.unwrap()["entries"], json!([]), "{linked}");
        }
        for snapshot in clients.snapshots() {
            assert!(!snapshot.to_string().contains(PLANTED), "{linked}");
            let skills = snapshot["skills"].as_array().unwrap();
            let state = (skills.iter()).find(|s| s["skill"] == "implementing");
            assert_eq!(state.unwrap()["unreadable"], LINK_REFUSED, "{linked}");
        }
        assert_eq!(clients.files(), before, "{linked}");
    }
}

#[test]
fn a_linked_role_skill_history_entry_is_listed_as_unreadable() {
    let mut clients = Clients::new();
    let elsewhere = clients.elsewhere();
    let save = Command::SaveSkillRules {
        skill: SKILL,
        rules: "Rules".into(),
    };
    clients.studio.host(save).unwrap();
    let entry = format!("history/{ENTRY}.json");
    let folder = clients.skills().join("implementing");
    symlink(elsewhere.join(&entry), folder.join(&entry)).unwrap();
    let before = clients.files();
    for answer in clients.read(&Command::SkillHistory { skill: SKILL }) {
        let listed = answer.unwrap();
        assert!(!listed.to_string().contains(PLANTED));
        let entries = listed["entries"].as_array().unwrap();
        let linked = entries.iter().find(|e| e["name"] == ENTRY).unwrap();
        assert_eq!(linked["entry"]["Err"], "This entry could not be read");
    }
    let restore = Command::RestoreSkill {
        skill: SKILL,
        entry: ENTRY.into(),
    };
    for answer in clients.changed(&restore) {
        assert_eq!(answer.unwrap_err(), NO_ENTRY);
    }
    assert_eq!(clients.files(), before);
}

#[test]
fn a_role_skill_change_that_cannot_be_saved_is_answered_without_a_path() {
    let mut clients = Clients::new();
    let folder = clients.skills().join("implementing");
    plant(&folder);
    let lock = |mode| {
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&folder, permissions).unwrap();
    };
    lock(0o555);
    let answers: Vec<_> = (skill_changes().iter())
        .filter(|command| {
            // The planted folder is already rewritten, and holds no entry of its own to restore.
            !matches!(
                command,
                Command::StartSkillRewrite { .. } | Command::RestoreSkill { .. }
            )
        })
        .flat_map(|command| clients.changed(command))
        .collect();
    lock(0o755);
    for answer in answers {
        assert_eq!(answer.unwrap_err(), NOT_SAVED);
    }
}

#[test]
fn a_link_in_the_councils_folder_hides_no_council() {
    for name in ["history", "additions.md", "rewrite.md", "base.md"] {
        let mut clients = Clients::new();
        let elsewhere = clients.elsewhere();
        let target = match name {
            "history" => elsewhere.join("history"),
            file => elsewhere.join(file),
        };
        symlink(target, clients.skills().join("councils").join(name)).unwrap();
        for snapshot in clients.snapshots() {
            assert!(!snapshot.to_string().contains(PLANTED), "{name}");
            let councils = snapshot["councils"].as_array().unwrap();
            let ux = (councils.iter()).find(|c| c["slug"] == "ux-council");
            assert!(ux.is_some_and(|c| c["unreadable"].is_null()), "{name}");
        }
        let before = clients.files();
        let again = Command::SaveCouncil {
            slug: None,
            text: COUNCIL.into(),
        };
        for answer in clients.changed(&again) {
            let refused = answer.unwrap_err();
            assert_eq!(refused, "Another council is named UX council", "{name}");
        }
        assert_eq!(clients.files(), before, "{name}");
    }
}

#[test]
fn a_linked_settings_folder_or_file_is_not_followed() {
    for linked in [
        "settings",
        "settings/check-ins.json",
        "settings/model-guide.md",
    ] {
        let mut clients = Clients::new();
        let elsewhere = clients.elsewhere();
        let settings = clients.shared().join("settings");
        match linked {
            "settings" => {
                drop(std::fs::remove_dir_all(&settings));
                symlink(&elsewhere, &settings).unwrap();
            }
            file => {
                std::fs::create_dir_all(&settings).unwrap();
                let name = Path::new(file).file_name().unwrap();
                drop(std::fs::remove_file(settings.join(name)));
                symlink(elsewhere.join(name), settings.join(name)).unwrap();
            }
        }
        clients.assert_nothing_planted_is_answered(linked);
        for settings in clients.read(&Command::Settings) {
            let settings = settings.unwrap();
            assert_ne!(settings["checkin_child_turns"], 77, "{linked}");
        }
        if linked.ends_with("model-guide.md") {
            continue;
        }
        let before = clients.files();
        let check_ins = Command::SetCheckIns {
            child_turns: 30,
            human_turns: 30,
        };
        for answer in clients.changed(&check_ins) {
            let refused = answer.unwrap_err();
            assert!(
                refused.ends_with("goes through a symbolic link, which Wiffletree does not write"),
                "{refused}"
            );
        }
        assert_eq!(clients.files(), before, "{linked}");
    }
}

#[test]
fn a_settings_or_skills_entry_that_is_a_file_names_no_folder() {
    for entry in ["settings", "skills"] {
        let mut clients = Clients::new();
        let at = clients.shared().join(entry);
        drop(std::fs::remove_dir_all(&at));
        std::fs::write(&at, PLANTED).unwrap();
        clients.assert_nothing_planted_is_answered(entry);
        let change = match entry {
            "settings" => Command::SetCheckIns {
                child_turns: 30,
                human_turns: 30,
            },
            _ => skill_changes()[0].clone(),
        };
        let before = clients.files();
        let data = clients.data().display().to_string();
        for answer in clients.changed(&change) {
            let refused = answer.unwrap_err();
            assert!(!refused.contains(&data), "{entry}: {refused}");
        }
        assert_eq!(clients.files(), before, "{entry}");
    }
}

#[test]
fn a_paused_file_behind_a_link_is_neither_compared_nor_settled() {
    let pauses = [
        (
            json!({"kind": "two_machines", "machine": "Other Mac"}),
            [Settle::UseTheOthers, Settle::KeepThisMachines],
        ),
        (
            json!({"kind": "outside_wiffletree"}),
            [Settle::SyncThisVersion, Settle::PutBackSynced],
        ),
    ];
    for (why, settles) in pauses {
        let mut clients = Clients::new();
        let elsewhere = clients.elsewhere();
        symlink(&elsewhere, clients.skills().join("implementing")).unwrap();
        let db = rusqlite::Connection::open(clients.data().join("workspace.sqlite3")).unwrap();
        db.execute(
            "INSERT INTO sync_paused(repository,path,why,theirs) VALUES ('','skills/implementing/rewrite.md',?1,?2)",
            rusqlite::params![why.to_string(), b"theirs\n".to_vec()],
        )
        .unwrap();
        let before = clients.files();
        let path = || String::from("skills/implementing/");
        let refused = "skills/implementing/rewrite.md goes through a symbolic link, which Wiffletree does not write";
        let compare = Command::ComparePausedFile {
            path: path(),
            repository: None,
        };
        for answer in clients.read(&compare) {
            assert_eq!(answer.unwrap_err(), refused, "{why}");
        }
        for settle in settles {
            let settle = Command::SettlePausedFile {
                path: path(),
                settle,
                repository: None,
            };
            for answer in clients.changed(&settle) {
                assert_eq!(answer.unwrap_err(), refused, "{why}: {settle:?}");
            }
        }
        assert_eq!(clients.files(), before, "{why}");
    }
}
