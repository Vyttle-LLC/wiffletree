//! A council's or method's commands reach only its own folder: what a device or the Mac's own client names
//! is refused unless it is a council's folder name, and no link is followed.
mod remote_support;

use remote_support::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::unix::fs::symlink;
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
const NAME_REFUSED: &str = "That is not a council's folder name";
const LINK_REFUSED: &str = "A link is in its folder, which is not followed";
const STOCK_RULES: &str = "Only a stock council takes rules; edit your own council's text instead";
const STOCK_RESET: &str = "Only a stock council can be reset; delete your own instead";
const VIEW_ONLY: &str = "View only: Studio Mac refuses changes from this device";
const TOO_LONG: &str = "The council's name is too long for a folder's name; use a shorter one";
const ENTRY_UNREADABLE: &str = "This entry could not be read";
/// What the planted files hold, which no answer may.
const PLANTED: &str = "planted text";
const ENTRY: &str = "2026-11-30T09-30-00.000Z";

/// A host with UX council saved and a folder beside the councils' that looks like one, and
/// three clients: the Mac's own, a Control device and a View only device.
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
        clients.studio.host(save(None)).unwrap();
        plant(&clients.planted());
        clients
    }
    fn shared(&self) -> PathBuf {
        self.studio.data.path().join("shared")
    }
    fn skills(&self) -> PathBuf {
        self.shared().join("skills")
    }
    fn council(&self) -> PathBuf {
        self.skills().join("councils/ux-council")
    }
    fn planted(&self) -> PathBuf {
        self.skills().join("planted")
    }
    /// Each client's answer to the history and to every change, with `slug` named: every
    /// client is refused, with `refusal` where its access allows the command, and nothing on
    /// disk changes.
    fn refused(&mut self, slug: &str, refusal: &str) {
        let before = files(self.studio.data.path());
        for command in commands(slug) {
            let is_read = matches!(command, Command::CouncilHistory { .. });
            let mut answers = vec![
                self.studio.host(command.clone()),
                self.control.call(command.clone()),
            ];
            let viewed = self.view_only.call(command.clone());
            match is_read {
                true => answers.push(viewed),
                false => assert_eq!(viewed.unwrap_err(), VIEW_ONLY),
            }
            for answer in answers {
                assert_eq!(answer.unwrap_err(), refusal, "{slug:?}: {command:?}");
            }
        }
        assert_eq!(files(self.studio.data.path()), before, "{slug:?}");
    }
    /// Every client's whole snapshot.
    fn snapshots(&mut self) -> Vec<Value> {
        vec![
            self.studio.host(Command::Snapshot).unwrap(),
            self.control.call(Command::Snapshot).unwrap(),
            self.view_only.call(Command::Snapshot).unwrap(),
        ]
    }
}
fn save(slug: Option<&str>) -> Command {
    Command::SaveCouncil {
        slug: slug.map(Into::into),
        text: COUNCIL.into(),
    }
}
/// The history and every change a client may name a slug in. A council's rules and reset take a
/// stock council only, so another test asks them.
fn commands(slug: &str) -> Vec<Command> {
    vec![
        Command::CouncilHistory { slug: slug.into() },
        // Renamed, so a save isn't refused for the name it shares with the saved council.
        Command::SaveCouncil {
            slug: Some(slug.into()),
            text: COUNCIL.replace("UX council", "Other council"),
        },
        Command::RestoreCouncil {
            slug: slug.into(),
            entry: ENTRY.into(),
        },
        Command::DeleteCouncil { slug: slug.into() },
    ]
}
/// A folder holding what a council's does.
fn plant(folder: &Path) {
    std::fs::create_dir_all(folder.join("history")).unwrap();
    let text = COUNCIL.replace("Judge only", PLANTED);
    for file in ["rewrite.md", "base.md", "additions.md"] {
        std::fs::write(folder.join(file), &text).unwrap();
    }
    let entry = json!({
        "change": {"kind": "saved_rewrite"},
        "stock_version": "",
        "rules": "",
        "rewrite": {"text": text, "base": ""},
    });
    let entry = serde_json::to_vec(&entry).unwrap();
    std::fs::write(folder.join(format!("history/{ENTRY}.json")), entry).unwrap();
}
/// Every file of the settings and the planted folders, with what it holds.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for part in ["shared", "elsewhere"] {
        collect(&folder.join(part), &mut found);
    }
    found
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

#[test]
fn a_name_that_is_no_councils_folder_name_is_refused_to_every_client() {
    let mut clients = Clients::new();
    let absolute = clients.planted().display().to_string();
    let long = "a".repeat(256);
    for slug in [
        "",
        ".",
        "..",
        "../planted",
        "../../skills/planted",
        "ux-council/",
        "./ux-council",
        "ux-council/../../planted",
        &absolute,
        ".hidden",
        "..\\planted",
        "ux-council\\planted",
        "c:planted",
        "C:",
        "C:planted",
        "ux-council\0",
        "ux-council\n",
        "ux-council\u{7f}",
        "ux-council\u{202e}",
        "ux-council\u{200f}",
        " ux-council",
        "UX-council",
        "ux_council",
        "ux-cöuncil",
        &long,
    ] {
        clients.refused(slug, NAME_REFUSED);
    }
}

#[test]
fn a_stock_councils_rules_and_reset_take_no_other_name() {
    let mut clients = Clients::new();
    let before = files(clients.studio.data.path());
    for slug in ["../planted", "..", ""] {
        let rules = Command::SaveCouncilRules {
            slug: slug.into(),
            rules: "Rules".into(),
        };
        let reset = Command::ResetCouncil { slug: slug.into() };
        for (command, refusal) in [(rules, STOCK_RULES), (reset, STOCK_RESET)] {
            let own = clients.studio.host(command.clone()).unwrap_err();
            let device = clients.control.call(command.clone()).unwrap_err();
            assert_eq!([own.as_str(), device.as_str()], [refusal, refusal]);
            let viewed = clients.view_only.call(command).unwrap_err();
            assert_eq!(viewed, VIEW_ONLY);
        }
    }
    assert_eq!(files(clients.studio.data.path()), before);
}

#[test]
fn a_linked_councils_folder_is_not_followed() {
    let mut clients = Clients::new();
    let elsewhere = clients.studio.data.path().join("elsewhere");
    plant(&elsewhere);
    symlink(&elsewhere, clients.skills().join("councils/linked")).unwrap();
    clients.refused("linked", LINK_REFUSED);
    for snapshot in clients.snapshots() {
        assert!(!snapshot.to_string().contains(PLANTED));
        let councils = snapshot["councils"].as_array().unwrap();
        let linked = (councils.iter()).find(|c| c["slug"] == "linked").unwrap();
        assert_eq!(linked["unreadable"], LINK_REFUSED);
    }
}

#[test]
fn a_linked_file_in_a_councils_folder_is_not_followed() {
    for file in ["rewrite.md", "base.md", "additions.md", "history"] {
        let mut clients = Clients::new();
        let elsewhere = clients.studio.data.path().join("elsewhere");
        plant(&elsewhere);
        let at = clients.council().join(file);
        match at.is_dir() {
            true => std::fs::remove_dir_all(&at).unwrap(),
            false => drop(std::fs::remove_file(&at)),
        }
        symlink(elsewhere.join(file), &at).unwrap();
        clients.refused("ux-council", LINK_REFUSED);
        for snapshot in clients.snapshots() {
            assert!(!snapshot.to_string().contains(PLANTED), "{file}");
        }
    }
}

#[test]
fn a_linked_history_entry_is_not_followed() {
    let mut clients = Clients::new();
    let elsewhere = clients.studio.data.path().join("elsewhere");
    plant(&elsewhere);
    let entry = format!("history/{ENTRY}.json");
    symlink(elsewhere.join(&entry), clients.council().join(&entry)).unwrap();
    let before = files(clients.studio.data.path());
    let [history, .., restore, _] = &commands("ux-council")[..] else {
        unreachable!()
    };
    for answer in [
        clients.studio.host(history.clone()),
        clients.control.call(history.clone()),
        clients.view_only.call(history.clone()),
    ] {
        let listed = answer.unwrap();
        assert!(!listed.to_string().contains(PLANTED));
        let entries = listed["entries"].as_array().unwrap();
        let linked = entries.iter().find(|e| e["name"] == ENTRY).unwrap();
        assert_eq!(linked["entry"]["Err"], ENTRY_UNREADABLE);
    }
    let own = clients.studio.host(restore.clone()).unwrap_err();
    let device = clients.control.call(restore.clone()).unwrap_err();
    assert_eq!([own, device], [ENTRY_UNREADABLE, ENTRY_UNREADABLE]);
    let viewed = clients.view_only.call(restore.clone()).unwrap_err();
    assert_eq!(viewed, VIEW_ONLY);
    assert_eq!(files(clients.studio.data.path()), before);
}

#[test]
fn a_linked_folder_above_the_councils_is_not_followed() {
    for above in ["skills/councils", "skills"] {
        let mut clients = Clients::new();
        let elsewhere = clients.studio.data.path().join("elsewhere");
        let at = clients.shared().join(above);
        std::fs::rename(&at, &elsewhere).unwrap();
        symlink(&elsewhere, &at).unwrap();
        clients.refused("ux-council", LINK_REFUSED);
        for snapshot in clients.snapshots() {
            let councils = snapshot["councils"].as_array().unwrap();
            let slugs: Vec<&str> = (councils.iter())
                .map(|c| c["slug"].as_str().unwrap())
                .collect();
            assert_eq!(slugs, ["code-council", "second-opinion"]);
            assert!(councils.iter().all(|c| c["unreadable"] == LINK_REFUSED));
        }
        // A new council and a stock one's changes go nowhere either.
        let before = files(clients.studio.data.path());
        let stock = || String::from("code-council");
        let rules = String::from("Rules");
        for command in [
            save(None),
            Command::SaveCouncilRules {
                slug: stock(),
                rules,
            },
            Command::ResetCouncil { slug: stock() },
            Command::CouncilHistory { slug: stock() },
        ] {
            let own = clients.studio.host(command.clone()).unwrap_err();
            let device = clients.control.call(command).unwrap_err();
            assert_eq!(
                (own.as_str(), device.as_str()),
                (LINK_REFUSED, LINK_REFUSED)
            );
        }
        assert_eq!(files(clients.studio.data.path()), before);
    }
}

#[test]
fn a_folder_no_council_is_saved_under_is_not_listed() {
    let mut clients = Clients::new();
    for made_by_hand in ["UX copy", ".hidden"] {
        plant(&clients.skills().join("councils").join(made_by_hand));
    }
    for snapshot in clients.snapshots() {
        assert!(!snapshot.to_string().contains(PLANTED));
        let councils = snapshot["councils"].as_array().unwrap();
        let slugs: Vec<&str> = (councils.iter())
            .map(|c| c["slug"].as_str().unwrap())
            .collect();
        assert_eq!(slugs, ["code-council", "second-opinion", "ux-council"]);
    }
}

#[test]
fn every_client_still_reads_and_changes_a_council_by_its_folder_name() {
    let mut clients = Clients::new();
    let history = Command::CouncilHistory {
        slug: "ux-council".into(),
    };
    let listed = clients.view_only.call(history.clone()).unwrap();
    let entry = listed["entries"][0]["name"].as_str().unwrap().to_owned();
    let changes = [
        save(Some("ux-council")),
        Command::DeleteCouncil {
            slug: "ux-council".into(),
        },
        Command::RestoreCouncil {
            slug: "ux-council".into(),
            entry,
        },
    ];
    for command in &changes {
        clients.studio.host(command.clone()).unwrap();
    }
    for command in &changes {
        clients.control.call(command.clone()).unwrap();
    }
    let listed = clients.view_only.call(history).unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 7, "{listed}");
    let rewrite = std::fs::read_to_string(clients.council().join("rewrite.md")).unwrap();
    assert_eq!(rewrite, COUNCIL);
}

#[test]
fn a_history_entry_that_cannot_be_read_is_answered_without_its_text_or_path() {
    let mut clients = Clients::new();
    let slug = || String::from("ux-council");
    for bad in [
        json!({"change": {"kind": PLANTED}, "stock_version": "", "rules": ""}).to_string(),
        format!("{PLANTED:?}"),
        String::new(),
    ] {
        let entry = format!("history/{ENTRY}.json");
        std::fs::write(clients.council().join(entry), bad).unwrap();
        let history = Command::CouncilHistory { slug: slug() };
        for answer in [
            clients.studio.host(history.clone()),
            clients.control.call(history.clone()),
            clients.view_only.call(history.clone()),
        ] {
            let listed = answer.unwrap();
            let entries = listed["entries"].as_array().unwrap();
            let bad = entries.iter().find(|e| e["name"] == ENTRY).unwrap();
            assert_eq!(bad["entry"], json!({"Err": ENTRY_UNREADABLE}));
        }
        let restore = Command::RestoreCouncil {
            slug: slug(),
            entry: ENTRY.into(),
        };
        let own = clients.studio.host(restore.clone()).unwrap_err();
        let device = clients.control.call(restore).unwrap_err();
        assert_eq!([own, device], [ENTRY_UNREADABLE, ENTRY_UNREADABLE]);
    }
}

#[test]
fn a_change_that_cannot_be_saved_is_answered_without_a_path() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut clients = Clients::new();
    let lock = |folder: &Path, mode| {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    plant(&clients.skills().join("bake-off"));
    plant(&clients.council());
    let slug = || String::from("ux-council");
    let method = Skill::BakeOff;
    let commands = [
        save(Some("ux-council")),
        Command::DeleteCouncil { slug: slug() },
        Command::RestoreCouncil {
            slug: slug(),
            entry: ENTRY.into(),
        },
        Command::SaveCouncilRules {
            slug: "code-council".into(),
            rules: "Rules".into(),
        },
        Command::ResetCouncil {
            slug: "code-council".into(),
        },
        Command::ResetSkill { skill: method },
    ];
    let locked = [
        clients.council(),
        clients.skills().join("councils"),
        clients.skills().join("bake-off"),
    ];
    locked.iter().for_each(|folder| lock(folder, 0o555));
    let answers: Vec<_> = (commands.iter())
        .flat_map(|command| {
            [
                clients.studio.host(command.clone()),
                clients.control.call(command.clone()),
            ]
        })
        .collect();
    locked.iter().for_each(|folder| lock(folder, 0o755));
    for answer in answers {
        assert_eq!(
            answer.unwrap_err(),
            "The change could not be saved. Wiffletree's log on its Mac says why."
        );
    }
}

#[test]
fn a_link_in_a_methods_folder_is_not_followed() {
    for file in ["", "rewrite.md", "base.md", "additions.md", "history"] {
        let mut clients = Clients::new();
        let elsewhere = clients.studio.data.path().join("elsewhere");
        plant(&elsewhere);
        let method = clients.skills().join("bake-off");
        if file.is_empty() {
            symlink(&elsewhere, &method).unwrap();
        } else {
            std::fs::create_dir_all(&method).unwrap();
            symlink(elsewhere.join(file), method.join(file)).unwrap();
        }
        let before = files(clients.studio.data.path());
        let skill = Skill::BakeOff;
        let entry = String::from(ENTRY);
        for command in [
            Command::SaveSkillRules {
                skill,
                rules: "Rules".into(),
            },
            Command::StartSkillRewrite { skill },
            Command::ResetSkill { skill },
            Command::RestoreSkill { skill, entry },
        ] {
            let refused = match command {
                Command::RestoreSkill { .. } => "That history entry does not exist",
                _ => LINK_REFUSED,
            };
            let own = clients.studio.host(command.clone()).unwrap_err();
            let device = clients.control.call(command.clone()).unwrap_err();
            let viewed = clients.view_only.call(command).unwrap_err();
            assert_eq!(viewed, VIEW_ONLY);
            assert_eq!(
                (own.as_str(), device.as_str()),
                (refused, refused),
                "{file}"
            );
        }
        let history = Command::SkillHistory { skill };
        for answer in [
            clients.studio.host(history.clone()),
            clients.control.call(history.clone()),
            clients.view_only.call(history),
        ] {
            assert_eq!(answer.unwrap()["entries"], json!([]), "{file}");
        }
        for snapshot in clients.snapshots() {
            assert!(!snapshot.to_string().contains(PLANTED), "{file}");
        }
        assert_eq!(files(clients.studio.data.path()), before, "{file}");
    }
}

#[test]
fn a_restore_names_only_an_entry_of_the_councils_own_history() {
    let mut clients = Clients::new();
    plant(&clients.skills().join("councils/other"));
    let absolute = clients.planted().join("history").join(ENTRY);
    let before = files(clients.studio.data.path());
    for entry in [
        "",
        "..",
        ENTRY,
        &format!("../../../planted/history/{ENTRY}"),
        &format!("../../other/history/{ENTRY}"),
        &absolute.display().to_string(),
    ] {
        let restore = Command::RestoreCouncil {
            slug: "ux-council".into(),
            entry: entry.into(),
        };
        let refusal = format!("The council has no history entry {entry}");
        let own = clients.studio.host(restore.clone()).unwrap_err();
        let device = clients.control.call(restore.clone()).unwrap_err();
        assert_eq!([&own, &device], [&refusal, &refusal]);
        let viewed = clients.view_only.call(restore).unwrap_err();
        assert_eq!(viewed, VIEW_ONLY);
    }
    assert_eq!(files(clients.studio.data.path()), before);
}

#[test]
fn a_councils_folder_name_is_at_most_255_letters() {
    let mut clients = Clients::new();
    let named = |length: usize| Command::SaveCouncil {
        slug: None,
        text: COUNCIL.replace("UX council", &"a".repeat(length)),
    };
    let saved = clients.control.call(named(255)).unwrap();
    assert_eq!(saved["slug"], "a".repeat(255));
    let history = Command::CouncilHistory {
        slug: "a".repeat(255),
    };
    let listed = clients.view_only.call(history).unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 1);

    let before = files(clients.studio.data.path());
    for length in [256, 300] {
        let own = clients.studio.host(named(length)).unwrap_err();
        let device = clients.control.call(named(length)).unwrap_err();
        assert_eq!([own, device], [TOO_LONG, TOO_LONG]);
        let viewed = clients.view_only.call(named(length)).unwrap_err();
        assert_eq!(viewed, VIEW_ONLY);
    }
    assert_eq!(files(clients.studio.data.path()), before);
}
