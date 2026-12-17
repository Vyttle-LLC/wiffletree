//! Every command, given by each kind of device and by the host, gets what section 12 of the
//! contract says. The lists are the contract's, and not read from `control_class`.
use super::*;
use crate::socket::{Outbox, Peer, Session};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Instant;

/// Each with its fields: a name alone is the text `x`, and `name:json` is that.
const READ: &str = r#"
snapshot
archive
quotas
usage days:7 project_id:null provider:null timezone
messages session_id before:null limit:1
steps session_id run_id:null after:0
files session_id
progress after:0
run_summaries session_id run_ids:[]
logs project_id before:null limit:1
activity project_id before:null limit:1
git_history repository_id skip:0 limit:1
settings
disk_use
compare_paused_file path
skill_history skill:"implementing"
council_history slug
skill_merge_review skill:"implementing" entry
behavior_catalog
layer_values scope:{"layer":"workspace"}
space_models space_id
effective_settings project_id
skill_stock_changes skill:"implementing"
leftover_worktrees
processes session_id
subscribe
ping
core_instructions
new_project_defaults
suggest_repository_space repository
repository_suggestions
brains
brain_logs repository
brain_notes repository
brain_note repository path
brain_conflicts repository
brain_status repository
brain_compile_runs repository limit:1
search_brain repository query
origin_branches repository_id
issues
issue id:"VYT-1"
issue_project_defaults id:"VYT-1"
search_threads query
conversation_cards
proposals thread_id
evaluations project_id
resolve_paths references:[] bases:[]
read_file path max_bytes:1
"#;

/// The reads that reach further, of which View only may give all but the last.
const REACHING: &str = r#"
inspect_provider provider:"claude"
measure_context session_id profile:{"provider":"claude","model":"m","effort":"low"}
check_settings_repository repository
check_storage_repository repository
check_storage_move space_id
space_storage space_id
issue_people space_id
discover_repositories folders:[]
"#;

const CHANGES: &str = r#"
send id sender:null recipient body
send_to_assistant id body
resolve_attention id answer
dismiss_attention id
answer_decision card_id answer
dismiss_decision card_id
apply_proposal thread_id proposal_id
discard_proposal thread_id proposal_id
apply_loop_card card_id
decline_loop_card card_id
undo_loop_change card_id
run_action card_id
decline_action card_id
approve_job_output run_id title share:false
move_routed_message message_id
dismiss_thread_card thread_id card_id
upload_attachment upload_id name offset:0 bytes
rule_conflict repository conflict_id ruling:{"ruling":"defer"}
answer_skill_question skill:"implementing" wordings:[]
share_board board_id space_id

set_status session_id status:"paused"
stop_work project_id
stop_processes session_id
stop_job_run run_id
stop_evaluation run_id
run_job_now job
set_job_enabled space_id job_id enabled:false
save_job recipe:{"id":"j","name":"J","space_id":"s","prompt":"p","schedule":{"cron":"0_8_*_*_1","timezone":"UTC"},"enabled":false}
delete_job space_id job_id
take_over_job space_id job_id
preview_job recipe:{"id":"j","name":"J","space_id":"s","prompt":"p","schedule":{"cron":"0_8_*_*_1","timezone":"UTC"},"enabled":false}
see_job_runs job
set_live project_id enabled:false
compact_context session_id instructions:null
cancel_compaction session_id
dismiss_compaction session_id
reconcile_session session_id retry:false
set_evaluator_permission project_id permission:"off"
run_brain_compile repository

create_project name
rename_project project_id name
move_projects project_ids:[]
set_project_parent project_id
set_project_standing project_id standing:false
move_project_to_space project_id space_id
create_ticket coordinator_id repository_id title brief
assign_ticket ticket_id role:"implementer" profile:{"provider":"claude","model":"m","effort":"low"} instruction
create_session project_id parent_id repository_id:null name role:"tester" profile:{"provider":"claude","model":"m","effort":"low"}
configure_session session_id profile:{"provider":"claude","model":"m","effort":"low"}
set_archived session_id archived:true
rename_thread thread_id title
set_thread_open thread_id open:true
order_threads thread_ids:[]
delete_thread thread_id
open_issue_thread attached:{"kind":"issues"}
append_log input:{"session_id":"s","kind":"decision","title":"t","changed":"c","why":"w","state":"s","reference":"r"}
set_assistant_name name
boards
board_versions board_id
board_version_folder board_id commit
source_candidates
probe_source kind:"cli" name
remove_leftover_worktrees ticket_ids:[]
start_project_from_issue id:"VYT-1" space_id

import_repositories project_id:null paths:[]
refresh_repositories
remove_repository_root path
set_added_repositories project_id repository_ids:[]
remove_repository repository_id
attach_repository project_id:null path base
set_repository_checks repository_id checks:null
set_repository_base repository_id base
set_protected_branches repository_id entry protected:true
set_owner_allowed entry allowed:false
set_keeper keeper:{}
set_verification verification:{"verifiers":[],"max_rounds":1}
set_model_selection selection:{"revision":1}
dismiss_model_notes
refresh_codex_quota
set_workspaces_dir path
set_builds_at_once builds:1
set_disk_settings disk:{}
reclaim_build_output ticket_id:null
retry_delete path
set_check_ins child_turns:1 human_turns:1
set_layer_values scope:{"layer":"workspace"} values:{"behaviors":{},"additions":""}
set_space_models space_id settings:{"rows":[],"reviews":{}}
save_skill_rules skill:"implementing" rules
reset_skill skill:"implementing"
restore_skill skill:"implementing" entry
start_skill_rewrite skill:"implementing"
save_skill_rewrite skill:"implementing" text
mark_skill_up_to_date skill:"implementing"
undo_skill_merge skill:"implementing" entry
merge_skill_update skill:"implementing"
dismiss_skill_merge skill:"implementing" entry
save_council text
save_council_rules slug rules
reset_council slug
restore_council slug entry
delete_council slug
refresh_installed_skills

set_up_settings_repository repository
join_settings_repository repository with:"repository"
sync_now
stop_settings_sync
settle_paused_file path settle:"keep_this_machines"
create_space name
update_space space:{"id":"s","name":"S","storage":{"repository":{"kind":"local","id":"s"},"folder":"s"}}
remove_space space_id
set_repository_spaces repository space_ids:[]
set_followed_roots space_id roots:[]
confirm_repository_suggestions choices:[]
join_spaces repository spaces:[]
move_storage space_id
set_tracker_prefix space_id prefix
set_up_issues space_id prefix
move_into_folder space_id
space_form_defaults
protect_history repository
preview_bring_in space_id from folder
bring_in space_id from folder
set_compile_here space_id compiles:false
set_compile_time space_id
fix_held_log log_id fix:{"kind":"decision","title":"t","repository":"r","reference":"r","changed":"c","why":"w","state":"s"}
release_held_log log_id
held_entry_text repository path
edit_held_entry repository path text
mark_entry_not_sensitive repository path reason
mark_alert_not_sensitive repository path check rule reason
discard_held_entry repository path
sync_issues
create_issue space_id issue:{"title":"t"}
edit_issue issue:{"id":"VYT-1","title":"t","state":"todo","author":"a","created":"2026-11-30T00:00:00Z"}
comment id:"VYT-1" body
move_issue id:"VYT-1" state:"todo"
mark_issue_read id:"VYT-1"
link_issue id:"VYT-1" project_id
unlink_issue id:"VYT-1" project_id
follow_issue id:"VYT-1" follow:true
linear_teams space_id key
preview_linear_import space_id team_id
import_from_linear space_id
cancel_linear_import space_id
"#;

const TERMINAL: &str = r#"
terminal_status
terminal_enroll public_key proof
terminal_forget
terminal_nonce
terminal_open nonce signature cols:80 rows:24
terminal_attach terminal_id from:0 cols:80 rows:24 resume_token
terminal_input terminal_id seq:1 bytes
terminal_resize terminal_id cols:80 rows:24
terminal_ack terminal_id offset:0
terminal_close terminal_id
terminal_devices
terminal_turn_off device_id terminal_id:null
"#;

const REMOTE_ACCESS: &str = r#"
remote_access
set_remote_access enabled:true
open_pairing
cancel_pairing
pairing_qr
dismiss_paired_notice device_id
set_device_level device_id level:"control"
remove_device device_id
terminal_access
terminal_history
terminal_enroll_open device_id
terminal_enroll_close device_id
terminal_allow device_id key_id
terminal_decline device_id key_id
terminal_disable device_id
terminal_stop terminal_id
terminal_set_network network allowed:true
terminal_dismiss_note note_id
terminal_remove_not_allowed id
"#;

const CONTROL_ACCESS: &str = r#"
control_access
control_history
control_enroll_open device_id
control_enroll_close device_id
control_allow device_id key_id
control_decline device_id key_id
control_disable device_id
control_exempt device_id exempt:true
control_make_code device_id
control_set_required required:false
control_dismiss_note note_id
control_remove_not_allowed id
"#;

const CONTROL: &str = r#"
control_status
control_enroll public_key proof
control_nonce
control_check nonce signature
control_resume resume_token
control_recover code public_key
control_forget
"#;

fn listed(list: &str) -> Vec<Value> {
    (list.lines().filter(|line| !line.trim().is_empty()))
        .map(|line| {
            let mut words = line.split(' ');
            let mut json = json!({"type": words.next().unwrap()});
            for field in words {
                let (name, value) = match field.split_once(':') {
                    // A space in a value is written `_`.
                    Some((name, value)) => (name, serde_json::from_str(value).unwrap()),
                    None => (field, json!("x")),
                };
                json[name] = value;
            }
            json
        })
        .collect()
}

/// All but Control's own seven, which change what the next is asked.
fn others() -> Vec<Value> {
    let mut all = [
        READ,
        REACHING,
        CHANGES,
        TERMINAL,
        REMOTE_ACCESS,
        CONTROL_ACCESS,
    ]
    .map(listed)
    .concat();
    all.push(json!({"type": "list_folder", "path": "/nowhere"}));
    all.push(json!({"type": "inspect_attachments", "paths": []}));
    all.push(json!({"type": "stop_agents_and_quit"}));
    all.push(json!({"type": "restart_host", "when": "idle"}));
    all
}

fn name(command: &Value) -> &str {
    command["type"].as_str().unwrap()
}

#[test]
fn the_lists_name_every_command_once() {
    let counts = [
        READ,
        REACHING,
        CHANGES,
        TERMINAL,
        REMOTE_ACCESS,
        CONTROL,
        CONTROL_ACCESS,
    ]
    .map(|list| listed(list).len());
    // 49 reads beside `list_folder`, 152 to check, 12 of Terminal's, 22 refused, and 19.
    assert_eq!(counts, [49, 8, 144, 12, 19, 7, 12]);
    let all = [others(), listed(CONTROL)].concat();
    let names: BTreeSet<_> = all.iter().map(|it| name(it).to_owned()).collect();
    assert_eq!((all.len(), names.len()), (236 + 19, 236 + 19));
    let core = include_str!("../../../../../workspace-core/src/lib.rs");
    let start = core.find("pub enum Command {").unwrap();
    let end = start + core[start..].find("\nimpl Command {").unwrap();
    let source: BTreeSet<_> = (core[start..end].lines())
        .filter(|line| line.starts_with("    ") && !line.starts_with("     "))
        .map(|line| line.trim().trim_end_matches([',', '{', ' ']))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|variant| {
            let mut snake = String::new();
            for letter in variant.chars() {
                if letter.is_ascii_uppercase() && !snake.is_empty() {
                    snake.push('_');
                }
                snake.push(letter.to_ascii_lowercase());
            }
            snake
        })
        .collect();
    assert_eq!(names, source);
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Giver {
    Checked,
    FaceId,
    NoKey,
    NotRequired,
    ViewOnly,
}
const GIVERS: [Giver; 5] = [
    Giver::Checked,
    Giver::FaceId,
    Giver::NoKey,
    Giver::NotRequired,
    Giver::ViewOnly,
];
impl Giver {
    fn pair(self, rig: &mut Rig, connection: u64) -> Phone {
        let phone = match self {
            Self::Checked | Self::FaceId => Phone::enrolled(rig, connection),
            _ => Phone::pair(rig, connection),
        };
        match self {
            Self::Checked => drop(phone.check(rig, &phone.line)),
            Self::NotRequired => drop(rig.exempt(&phone, true).unwrap()),
            Self::ViewOnly => {
                let set = json!({"type": "set_device_level", "device_id": phone.id(),
                                 "level": "view_only"});
                rig.host(set).unwrap();
            }
            Self::FaceId | Self::NoKey => {}
        }
        phone
    }
    /// What a command of the Check class gets while the switch is on.
    fn on_a_change(self, command: &Value) -> Outcome {
        match self {
            Self::Checked | Self::NotRequired => Outcome::Runs(command.clone()),
            Self::FaceId => needed(),
            Self::NoKey => not_set_up(),
            Self::ViewOnly => refused(VIEW_ONLY),
        }
    }
}

/// Whether a command the giver may give would run, or is answered by the actor itself.
fn goes_on(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Runs(_) | Outcome::Answered(_))
}

const ONLY_THE_HOST: &str = "Only Studio Mac itself can change remote access";
const ONLY_IT_STOPS: &str = "Only Studio Mac itself can stop or restart Wiffletree's host";
const UPLOADS: &str = "Remote devices attach files by uploading them";

/// What a command that may run comes out as: fields it leaves out are filled in.
fn filled(command: &Value) -> Value {
    serde_json::to_value(super::command(command.clone())).unwrap()
}

#[test]
fn each_command_gets_what_the_contracts_table_says_with_the_switch_on_and_off() {
    let mut given = 0;
    for required in [true, false] {
        for giver in GIVERS {
            let mut rig = Rig::new();
            if required {
                rig.require();
            }
            let phone = giver.pair(&mut rig, 1);
            for command in others() {
                let what = format!("{giver:?}, on: {required}, {command}");
                let outcome = rig.ask(&phone.line, command.clone());
                let listed_in = |list: &str| listed(list).contains(&command);
                given += 1;
                if listed_in(READ) {
                    assert!(goes_on(&outcome), "{what}: {outcome:?}");
                } else if listed_in(REACHING) || listed_in(CHANGES) {
                    let reaches = listed_in(REACHING) && name(&command) != "discover_repositories";
                    let expected = match giver {
                        Giver::ViewOnly if reaches => Outcome::Runs(command.clone()),
                        Giver::ViewOnly => refused(VIEW_ONLY),
                        _ if !required => Outcome::Runs(command.clone()),
                        giver => giver.on_a_change(&command),
                    };
                    let expected = match expected {
                        Outcome::Runs(command) => Outcome::Runs(filled(&command)),
                        other => other,
                    };
                    assert_eq!(outcome, expected, "{what}");
                } else if listed_in(TERMINAL) {
                    let expected = terminal(&mut Rig::new(), giver, &command);
                    match (name(&command), giver) {
                        // It lists the devices, which are not the same on both.
                        ("terminal_devices", giver) if giver != Giver::ViewOnly => {
                            assert!(matches!(outcome, Outcome::Answered(_)), "{what}")
                        }
                        _ => assert_eq!(outcome, expected, "{what}"),
                    }
                } else if listed_in(REMOTE_ACCESS) || listed_in(CONTROL_ACCESS) {
                    assert_eq!(outcome, refused(ONLY_THE_HOST), "{what}");
                } else {
                    let words = match name(&command) {
                        "inspect_attachments" => UPLOADS,
                        "stop_agents_and_quit" | "restart_host" => ONLY_IT_STOPS,
                        "list_folder" => continue,
                        other => panic!("{other} is in no list"),
                    };
                    assert_eq!(outcome, refused(words), "{what}");
                }
            }
        }
    }
    assert_eq!(given, 2 * 5 * (236 + 12));
}

/// What Terminal's own rules answer, on a host where the switch was never on: no Control check.
fn terminal(rig: &mut Rig, giver: Giver, command: &Value) -> Outcome {
    let phone = Phone::pair(rig, 1);
    if giver == Giver::ViewOnly {
        let set = json!({"type": "set_device_level", "device_id": phone.id(),
                         "level": "view_only"});
        rig.host(set).unwrap();
    }
    rig.ask(&phone.line, command.clone())
}

#[test]
fn list_folder_is_answered_as_view_only_is_and_never_with_a_code() {
    let home = tempfile::tempdir().unwrap();
    let real = home.path().canonicalize().unwrap();
    let served = real.join("dev");
    std::fs::create_dir(&served).unwrap();
    // SAFETY: nextest runs each test in a process of its own, and no thread runs here yet.
    unsafe { std::env::set_var("HOME", home.path()) };
    let of_view_only = "View only lists folders within what the host serves, not its home folder";
    for required in [true, false] {
        for giver in GIVERS {
            let mut rig = Rig::new();
            if required {
                rig.require();
            }
            let phone = giver.pair(&mut rig, 1);
            let list = |path: &std::path::Path| json!({"type": "list_folder", "path": path});
            let by_path = rig.ask(&phone.line, list(&real));
            let home = rig.ask(&phone.line, list("~".as_ref()));
            let may = match giver {
                Giver::Checked | Giver::NotRequired => true,
                Giver::FaceId | Giver::NoKey => !required,
                Giver::ViewOnly => false,
            };
            let what = format!("{giver:?}, on: {required}: {home:?}");
            match may {
                true => assert!(matches!(home, Outcome::Answered(_)), "{what}"),
                false => assert_eq!(home, refused(of_view_only), "{what}"),
            }
            let listed = matches!(by_path, Outcome::Answered(_));
            assert_eq!(listed, may, "{what}: {by_path:?}");
            let outside = rig.ask(&phone.line, list("/usr/bin".as_ref()));
            assert!(
                matches!(&outside, Outcome::Refused(error, None)
                    if error.contains("is outside what the host serves")),
                "{what}: {outside:?}"
            );
            // Within the roots, every device reads.
            let root = served.clone();
            let set = root.to_str().unwrap();
            rig.actor.host.set_workspaces_dir(set).unwrap();
            let within = rig.ask(&phone.line, list(&root));
            assert!(matches!(within, Outcome::Answered(_)), "{what}: {within:?}");
        }
    }
}

#[test]
fn controls_own_commands_get_what_the_contracts_table_says_with_the_switch_on_and_off() {
    let needed_again = || Outcome::Answered(json!({"face_id_needed": {}}));
    let mut given = 0;
    for required in [true, false] {
        for giver in GIVERS {
            for command in listed(CONTROL) {
                let mut rig = Rig::new();
                if required {
                    rig.require();
                }
                let phone = giver.pair(&mut rig, 1);
                let what = format!("{giver:?}, on: {required}, {command}");
                let outcome = rig.ask(&phone.line, command.clone());
                given += 1;
                if giver == Giver::ViewOnly {
                    assert_eq!(outcome, refused(VIEW_ONLY), "{what}");
                    continue;
                }
                let has_key = matches!(giver, Giver::Checked | Giver::FaceId);
                match name(&command) {
                    "control_status" => assert!(matches!(outcome, Outcome::Answered(_)), "{what}"),
                    "control_enroll" => {
                        let wrong = "That code no longer works. Show a new one on Studio Mac";
                        assert_eq!(outcome, refused(wrong), "{what}");
                    }
                    "control_nonce" if has_key => {
                        assert!(matches!(outcome, Outcome::Answered(_)), "{what}")
                    }
                    "control_nonce" => assert_eq!(outcome, not_set_up(), "{what}"),
                    "control_check" | "control_resume" => {
                        assert_eq!(outcome, needed_again(), "{what}")
                    }
                    "control_recover" => {
                        let used = "Use a new key for Face ID for Control";
                        assert_eq!(outcome, refused(used), "{what}");
                    }
                    "control_forget" => {
                        let expected = match giver {
                            Giver::Checked => Outcome::Answered(json!({})),
                            Giver::FaceId => needed(),
                            // An exempt device is not checked, and neither is one with no key.
                            _ => not_set_up(),
                        };
                        assert_eq!(outcome, expected, "{what}");
                    }
                    other => panic!("{other}"),
                }
            }
        }
    }
    assert_eq!(given, 2 * 5 * 7);
}

/// Keeps what is sent.
#[derive(Default)]
struct Kept(Mutex<Vec<Value>>);
impl Outbox for Kept {
    fn send(&self, message: Vec<u8>) -> Result<()> {
        let message = serde_json::from_slice(&message).unwrap();
        self.0.lock().unwrap().push(message);
        Ok(())
    }
}

/// On the host's own socket no command is checked: it goes straight to the actor, which is not told
/// of a device at all. Nothing is run here: what reaches the actor is answered `reached`.
#[test]
fn the_host_itself_may_give_every_command_but_those_a_device_gives() {
    let only_from_a_device = |command: &str| match command.starts_with("terminal_") {
        true => "A terminal can only be used from a paired device",
        false => "Face ID can only be checked on a paired device's own connection",
    };
    let device_gives = [listed(TERMINAL), listed(CONTROL)].concat();
    for credential in [true, false] {
        let mut given = 0;
        for command in [others(), listed(CONTROL)].concat() {
            let kept = Arc::new(Kept::default());
            let requests = crate::service::Requests::scripted(|_, reply| {
                drop(reply.try_send(Ok(json!({"reached": true}))))
            });
            let peer = Peer::Local {
                credential: "secret".into(),
            };
            let (binary, replying) = (PathBuf::new(), Arc::default());
            let mut session = Session::new(requests, peer, binary, kept.clone(), replying);
            let hello = json!({"hello": {
                "protocols": [2, 2], "app_version": "t", "client": {"name": "t", "kind": "script"},
                "capabilities": [], "credential": credential.then_some("secret")}});
            let mut say = |message: Value| {
                let message = serde_json::to_vec(&message).unwrap();
                session.receive(&message, Instant::now()).unwrap();
            };
            say(hello);
            say(json!({"version": 2, "id": "a", "command": command}));
            let deadline = Instant::now() + Duration::from_secs(10);
            let answer = loop {
                let found = (kept.0.lock().unwrap().iter())
                    .find(|message| message["id"] == "a")
                    .cloned();
                match found {
                    Some(answer) => break answer,
                    None => assert!(Instant::now() < deadline, "{command}"),
                }
                std::thread::sleep(MOMENT);
            };
            assert_eq!(answer.get("code"), None, "{command}");
            given += 1;
            let own = name(&command);
            if device_gives.contains(&command) {
                assert_eq!(answer["error"], only_from_a_device(own), "{command}");
            } else if !credential && super::command(command.clone()).is_human_only() {
                let error = answer["error"].as_str().unwrap();
                assert!(error.contains("client credential is missing"), "{command}");
            } else if matches!(own, "subscribe" | "ping") {
                assert_eq!(answer["error"], Value::Null, "answered by the connection");
            } else {
                assert_eq!(answer["result"]["reached"], true, "{command}: {answer}");
            }
        }
        assert_eq!(given, 236 + 19);
    }
}
