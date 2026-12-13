//! The socket protocol around `Request` and `Response`: the handshake that opens a connection,
//! the event stream and the replies of the host-file commands. `docs/host-protocol.md` is its
//! reference.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The host's client socket, in its data folder.
pub const SOCKET_FILE: &str = "host.sock";
/// The protocol this build speaks on the host socket.
pub const PROTOCOL_VERSION: u32 = 2;
/// Scripts on the host's standard input speak version 1, with no handshake.
pub const STDIN_PROTOCOL: u32 = 1;
/// A host accepts its own protocol and the one before it.
pub const PROTOCOLS: [u32; 2] = [PROTOCOL_VERSION - 1, PROTOCOL_VERSION];
/// The longest line a host reads, a request or a `Hello`, in bytes.
pub const MAX_LINE_BYTES: usize = 256 * 1024;
/// The most `ReadFile` returns of one file, as for an attachment.
pub const MAX_ATTACHMENT_BYTES: u64 = 50 * 1024 * 1024;

/// This build's version, as `Hello` and `Welcome` report it and the versioned host copies are
/// named: the release's, or the crate's in a local build.
pub fn build_version() -> &'static str {
    option_env!("WIFFLETREE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// One short string per optional feature a side supports.
pub mod capability {
    /// `Subscribe` and its events.
    pub const EVENTS: &str = "events";
    /// `ResolvePaths` and `ReadFile`.
    pub const FILES: &str = "files";
    /// `ListFolder`.
    pub const FOLDERS: &str = "folders";
    /// `RestartHost { when: Idle }`.
    pub const RESTART_WHEN_IDLE: &str = "restart-when-idle";
    /// `UploadAttachment` and `Send`'s `uploads`.
    pub const UPLOADS: &str = "uploads";
    /// `Subscribe`'s `kinds` and the `attention` event.
    pub const ATTENTION: &str = "attention";
    /// `Subscribe` again on a subscribed connection, which changes its kinds in place.
    pub const RESUBSCRIBE: &str = "resubscribe";
    /// `SetArchived`'s `discard_uncommitted` and its `ArchiveOutcome` reply.
    pub const DISCARD_UNCOMMITTED: &str = "discard-uncommitted";
    /// `SendToAssistant`'s `uploads`, which an older host would drop unread.
    pub const ASSISTANT_UPLOADS: &str = "assistant-uploads";
    /// The terminal commands, listed only for a Control device. In a client's `Hello` it asks
    /// for the `terminal` event.
    pub const TERMINAL: &str = "terminal";
    /// Face ID for Control's check, listed only for a Control device, by every host that makes it.
    /// In a client's `Hello` it asks for Control's Inbox notes.
    pub const CONTROL_CHECK: &str = "control-check";
    /// Only in a client's `Hello`: it reads councils, their members' sessions, the Council row
    /// and the method skills. A client that does not list it, such as v0.27.0's, is sent none of
    /// them, and its saves keep the Council row it was not sent.
    pub const COUNCILS: &str = "councils";
}

/// The newest protocol both ranges, each `[oldest, newest]`, include.
pub fn choose_protocol(host: [u32; 2], client: [u32; 2]) -> Option<u32> {
    let newest = host[1].min(client[1]);
    (newest >= host[0].max(client[0])).then_some(newest)
}

/// The first line of a connection, `{"hello": {...}}`. Its shape never changes between
/// protocol versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloLine {
    pub hello: Hello,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    /// The oldest and newest protocol versions the client speaks.
    pub protocols: [u32; 2],
    pub app_version: String,
    pub client: Client,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// The app's client credential; without it the human-only commands are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub name: String,
    /// What the client is, such as `desktop` or `script`; the host only reports it.
    pub kind: String,
}
/// The host's answer to `Hello`: `{"welcome": {...}}` or `{"refused": {...}}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelloAnswer {
    Welcome(Welcome),
    Refused(Refusal),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    /// The protocol every later request and reply on the connection uses.
    pub protocol: u32,
    /// Stays the same for a data folder across restarts.
    pub host_id: String,
    pub host_version: String,
    /// New each time the host starts; event cursors of another epoch cannot resume.
    pub epoch: String,
    pub capabilities: Vec<String>,
    /// The binary the host runs from.
    pub binary: PathBuf,
}
/// No protocol in common. After it the connection may send only `RestartHost`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub host_protocols: [u32; 2],
    pub client_protocols: [u32; 2],
    pub host_version: String,
    /// How many agents are in a turn.
    pub working: usize,
}

/// Where a subscriber is in the host's event stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub epoch: String,
    /// Grows by one per event within an epoch; `0` is before the first.
    pub seq: u64,
}
/// What to fetch again. Events carry no workspace state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    /// Reload the snapshot.
    State,
    /// Fetch these sessions' steps.
    Steps { sessions: Vec<String> },
    /// Fetch progress.
    Progress,
    /// Fetch usage and quotas.
    Usage,
    /// How many things need the human on this host: its attention items and workspace notes,
    /// as the Inbox counts them. Sent when the count changes.
    Attention {
        count: usize,
        /// Set by the host, never sent: how many of `count` are questions about a method skill,
        /// which a client that does not list `councils` is sent neither in its list nor here.
        #[serde(skip)]
        method_questions: usize,
    },
    /// Fetch `TerminalAccess`, for the Inbox notes just raised, by kind, or with none for
    /// anything else that changed. Sent only to a connection with the app's credential whose
    /// `Hello` lists the `terminal` capability.
    Terminal {
        noted: Vec<crate::TerminalChangeKind>,
    },
    /// Events were lost: take a fresh snapshot, then continue from this event's cursor.
    Resync,
}
impl EventKind {
    /// Its name in `Subscribe`'s `kinds`; `Resync` reaches every subscriber.
    pub fn name(&self) -> Option<EventKindName> {
        match self {
            Self::State => Some(EventKindName::State),
            Self::Steps { .. } => Some(EventKindName::Steps),
            Self::Progress => Some(EventKindName::Progress),
            Self::Usage => Some(EventKindName::Usage),
            Self::Attention { .. } => Some(EventKindName::Attention),
            Self::Terminal { .. } => Some(EventKindName::Terminal),
            Self::Resync => None,
        }
    }
}
/// An event kind, as `Subscribe` names the kinds it wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKindName {
    State,
    Steps,
    Progress,
    Usage,
    Attention,
    Terminal,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub cursor: Cursor,
    #[serde(flatten)]
    pub kind: EventKind,
}
/// An event as a connection carries it, `{"event": {...}}`, beside replies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventLine {
    pub event: Event,
}
/// `Subscribe`'s reply: the cursor of the host's latest event when the subscription began.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscribed {
    pub cursor: Cursor,
}

/// A reference `ResolvePaths` found as a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPath {
    pub path: PathBuf,
    /// Opening it would run it: an executable, or a script Terminal runs.
    pub runs_when_opened: bool,
}
/// Whether opening `path` on this Mac would run it instead of showing it: an executable, or a
/// script Terminal runs. A host decides it for its own files, and a client for a copy it made.
pub fn runs_when_opened(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    const LAUNCHERS: [&str; 3] = ["command", "tool", "terminal"];
    let executable = path
        .metadata()
        .is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0);
    let launcher = path.extension().is_some_and(|extension| {
        LAUNCHERS
            .iter()
            .any(|launcher| extension.eq_ignore_ascii_case(launcher))
    });
    executable || launcher
}
/// `ReadFile`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContents {
    /// The path once symlinks and `..` are resolved.
    pub path: PathBuf,
    /// The file's bytes, base64-encoded.
    pub data: String,
}
/// `ListFolder`'s reply: the folders inside `path`, by name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderListing {
    pub path: PathBuf,
    pub folders: Vec<FolderEntry>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    /// The folder is a Git repository.
    pub repository: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartWhen {
    /// Once no turn and no compaction runs.
    Idle,
    /// At once, stopping running turns as a quit does.
    Now,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_common_protocol_is_chosen() {
        assert_eq!(
            choose_protocol(PROTOCOLS, PROTOCOLS),
            Some(PROTOCOL_VERSION)
        );
        let ahead = [PROTOCOL_VERSION, PROTOCOL_VERSION + 1];
        assert_eq!(choose_protocol(PROTOCOLS, ahead), Some(PROTOCOL_VERSION));
        let behind = [PROTOCOL_VERSION - 1, PROTOCOL_VERSION - 1];
        assert_eq!(
            choose_protocol(PROTOCOLS, behind),
            Some(PROTOCOL_VERSION - 1)
        );
        let far_ahead = [PROTOCOL_VERSION + 1, PROTOCOL_VERSION + 2];
        assert_eq!(choose_protocol(PROTOCOLS, far_ahead), None);
    }

    #[test]
    fn events_flatten_their_kind_beside_the_cursor() {
        let event = Event {
            cursor: Cursor {
                epoch: "e".into(),
                seq: 3,
            },
            kind: EventKind::Steps {
                sessions: vec!["s".into()],
            },
        };
        let line = serde_json::to_value(EventLine {
            event: event.clone(),
        })
        .unwrap();
        assert_eq!(
            line,
            serde_json::json!({"event":{"cursor":{"epoch":"e","seq":3},"kind":"steps","sessions":["s"]}})
        );
        assert_eq!(
            serde_json::from_value::<EventLine>(line).unwrap().event,
            event
        );
    }
}
