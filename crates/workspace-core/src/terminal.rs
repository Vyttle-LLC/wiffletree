//! Terminals on a host, driven from a paired device: the replies, the messages a device gets
//! unasked and what the human sees of them at the host, as `docs/remote-protocol.md` describes.
use crate::AccessLevel;
use serde::{Deserialize, Serialize};

/// The label of what a terminal's Face ID key signs.
pub const TERMINAL_SIGNATURE_LABEL: &str = "wiffletree-terminal-v1";
/// The label of what setup's proof covers.
pub const TERMINAL_SETUP_LABEL: &str = "wiffletree-terminal-enroll-v1";
/// The signed actions.
pub const TERMINAL_OPEN: &str = "open";
pub const TERMINAL_ATTACH: &str = "attach";
/// The most raw bytes one `terminal_output` or `terminal_input` carries.
pub const TERMINAL_PIECE_BYTES: usize = 64 * 1024;
/// The most rows or columns a terminal has.
pub const MAX_TERMINAL_SIDE: u16 = 1000;

/// Whether releases have terminals, a decision of its own.
pub const TERMINALS_IN_RELEASES: bool = false;
// Not before they set Face ID for Control up: a build that would have them without it does not
// compile.
const _: () = assert!(!TERMINALS_IN_RELEASES || crate::face_id::FACE_ID_IN_RELEASES);
/// Whether this build is a release. The beta is one too.
pub(crate) const RELEASE: bool =
    option_env!("WIFFLETREE_VERSION").is_some() || option_env!("WIFFLETREE_CHANNEL").is_some();
/// Whether a build has terminals. It guards against a mistake, not against a program running as
/// the user: a local build has them.
pub const fn terminals_on(release: bool) -> bool {
    !release || TERMINALS_IN_RELEASES
}
/// Whether this build does.
pub const TERMINALS_ON: bool = terminals_on(RELEASE);
/// What a host without terminals answers a command about them.
pub const TERMINALS_OFF: &str = "Terminal is not available in this version of Wiffletree";

/// Why a terminal ended, or left a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalEndReason {
    /// The shell ended by itself.
    Exited,
    /// The device closed it.
    Closed,
    /// Stopped at the host or from another device.
    Stopped,
    /// Its device's Terminal, level, pairing or network was taken away.
    Revoked,
    AwayTooLong,
    HostQuit,
    /// Another connection attached to it; the session lives on there.
    TakenOver,
}

/// An open terminal. Times are Unix milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSummary {
    pub terminal_id: String,
    pub opened_at: i64,
    pub attached: bool,
    /// When it ends unless a connection attaches; `None` while one is.
    pub ends_at: Option<i64>,
}

/// `TerminalStatus`'s reply: what the asking device may do, and its open terminals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalStatus {
    pub enabled: bool,
    /// The key of this device's request that waits for the human at the host.
    pub pending_key_id: Option<String>,
    /// The key in force, never the pending one.
    pub key_id: Option<String>,
    pub network_allowed: bool,
    pub sessions: Vec<TerminalSummary>,
}

/// `TerminalEnroll`'s reply to a right proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalEnrolled {
    /// The host has this key, and its human may allow it.
    Waiting {},
    /// The secret was spent on another key.
    AlreadyUsed {},
}

/// `TerminalNonce`'s reply: 32 random bytes, base64, for one attempt on this connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNonce {
    pub nonce: String,
}

/// `TerminalOpen`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalOpened {
    Opened {
        terminal_id: String,
        /// Base64.
        resume_token: String,
    },
    FaceIdNeeded {},
}

/// `TerminalAttach`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalAttached {
    Attached {
        /// Where replay starts: later than asked when output was lost.
        from: u64,
        /// The end of the output when it was answered: what comes below it is a replay.
        to: u64,
        next_input: u64,
        resume_token: String,
    },
    /// It ended while no connection was attached.
    Ended {
        reason: TerminalEndReason,
        exit_status: Option<i32>,
    },
    FaceIdNeeded {},
}

/// `TerminalInput`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInputTaken {
    pub next_input: u64,
    /// There was no room, and nothing was taken.
    pub full: bool,
}

/// What the attached connection gets unasked, beside `event`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalMessage {
    TerminalOutput {
        terminal_id: String,
        /// Where the first byte is, counted from the session's start.
        offset: u64,
        /// Base64.
        bytes: String,
    },
    TerminalClosed {
        terminal_id: String,
        reason: TerminalEndReason,
        /// Only for `exited`.
        exit_status: Option<i32>,
    },
}

/// `TerminalDevices`' reply: what another Control device may stop or turn off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalDevices {
    pub devices: Vec<TerminalDevice>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalDevice {
    pub device_id: String,
    pub name: String,
    pub enabled: bool,
    pub sessions: Vec<TerminalSummary>,
}

/// What the QR code of Set up Terminal holds, as one JSON value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalQrPayload {
    /// Base64.
    pub terminal_secret: String,
    /// Hex.
    pub host_id: String,
    pub device_id: String,
}
impl std::fmt::Debug for TerminalQrPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TerminalQrPayload")
    }
}
/// `TerminalEnrollOpen`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalQr {
    pub payload: TerminalQrPayload,
    /// In Unix milliseconds.
    pub expires_at: i64,
}

/// `TerminalAccess`'s reply, and that of every command that changes who may use a terminal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalAccess {
    pub devices: Vec<TerminalAccessDevice>,
    /// The networks terminals work from, in CIDR form.
    pub networks: Vec<String>,
    /// What the store holds that this host did not allow, and treats as absent.
    pub not_allowed: Vec<TerminalNotAllowed>,
    /// How many more there are than are listed.
    pub not_allowed_more: u64,
}
/// A key or a network the store holds that this host did not put there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNotAllowed {
    /// What `TerminalRemoveNotAllowed` names it by.
    pub id: String,
    /// The device a key is for, as the store says, with its short id and name; all `None` for a
    /// network.
    pub device_id: Option<String>,
    pub short_id: Option<String>,
    pub device_name: Option<String>,
    /// The network, as the store says; `None` for a key.
    pub network: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalAccessDevice {
    pub device_id: String,
    /// The first 8 characters of the id, to show beside the name.
    pub short_id: String,
    pub name: String,
    pub level: AccessLevel,
    pub enabled: bool,
    pub key_id: Option<String>,
    pub setup: Option<TerminalSetup>,
    pub sessions: Vec<OpenTerminal>,
}
/// A setup code the host shows, or what was scanned from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSetup {
    /// When the code was shown, in Unix milliseconds.
    pub shown_at: i64,
    /// When the code, or the request once there is one, is forgotten.
    pub expires_at: i64,
    pub request: Option<TerminalRequest>,
}
/// A device's request to use a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRequest {
    pub key_id: String,
    /// The address it came from.
    pub address: String,
    pub asked_at: i64,
    /// Until when, in Unix milliseconds, it cannot be allowed: what the device says may still be
    /// about another request.
    pub allow_at: i64,
    /// Another key was offered with the same code, so it can only be declined.
    pub another_key: bool,
}
/// An open terminal as the host shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTerminal {
    #[serde(flatten)]
    pub summary: TerminalSummary,
    /// Where the attached connection comes from.
    pub address: Option<String>,
}

/// `TerminalHistory`'s reply, newest first. It holds nothing that was typed or shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalHistory {
    pub sessions: Vec<TerminalRecord>,
    pub changes: Vec<TerminalChange>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalRecord {
    pub terminal_id: String,
    pub device_id: String,
    pub short_id: String,
    pub device_name: String,
    pub opened_at: i64,
    /// `None` while it is open.
    pub closed_at: Option<i64>,
    pub reason: Option<TerminalEndReason>,
    pub exit_status: Option<i32>,
    pub bytes_in: u64,
    pub bytes_out: u64,
}
/// A change to who may use a terminal, or a session that was stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalChange {
    pub at: i64,
    pub kind: TerminalChangeKind,
    /// The device it is about; `None` for a network.
    pub device_id: Option<String>,
    pub short_id: Option<String>,
    pub device_name: Option<String>,
    pub network: Option<String>,
    /// For `NotAllowed` about more keys and networks than are listed, and for `NotRecorded`, how
    /// many.
    pub more: Option<u64>,
    /// The device that did it; `None` when it was done at the host.
    pub by: Option<String>,
    pub by_short_id: Option<String>,
    pub by_name: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalChangeKind {
    /// A terminal was opened, in notes and events only.
    Opened,
    /// A key was allowed, which turns the device's switch on.
    KeyAllowed,
    Declined,
    /// A request no one answered in time.
    Expired,
    /// A request forgotten because its code was closed or replaced.
    Withdrawn,
    TurnedOff,
    Stopped,
    NetworkAdded,
    NetworkRemoved,
    /// The store held a key or network this host did not allow.
    NotAllowed,
    /// One that was removed.
    NotAllowedRemoved,
    /// What was taken away could not be saved, so it is refused only until the host restarts.
    NotSaved,
    /// The store took nothing for so long that some records were lost; `more` says how many.
    NotRecorded,
    /// One of a later version, of which nothing is shown.
    #[serde(other)]
    Unknown,
}

/// An Inbox note about terminals. A client shows nothing for a kind it does not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalNote {
    pub id: String,
    /// The device it is about; empty for a network, as its short id is.
    pub device_name: String,
    pub short_id: String,
    /// In Unix milliseconds.
    pub at: i64,
    /// `Opened`, `TurnedOff` by another device, `KeyAllowed`, `NetworkAdded`, `NotAllowed`
    /// or `NotSaved`.
    pub kind: TerminalChangeKind,
    pub network: Option<String>,
    /// For `NotAllowed` about more keys and networks than are listed, how many.
    pub more: Option<u64>,
    /// The device that turned it off.
    pub turned_off_by: Option<String>,
    pub by_short_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only who decides that releases have terminals changes this.
    #[test]
    fn a_release_has_no_terminals_and_a_local_build_does() {
        assert!(!terminals_on(true));
        assert!(terminals_on(false));
    }

    /// The release workflow runs it built as a release is.
    #[test]
    fn this_build_has_terminals_as_its_kind_of_build_does() {
        let (version, channel) = (
            option_env!("WIFFLETREE_VERSION"),
            option_env!("WIFFLETREE_CHANNEL"),
        );
        let local = version.is_none() && channel.is_none();
        assert_eq!(TERMINALS_ON, local || TERMINALS_IN_RELEASES);
    }
}
