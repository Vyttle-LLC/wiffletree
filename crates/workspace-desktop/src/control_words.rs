//! What the app says about Face ID for Control, and which of its states a Mac's page shows, as
//! `openspec/changes/control-face-id/contract.md` and the approved screens have them. Nothing here
//! says that the switch protects from a program on the Mac.
use crate::{
    device_name::ShownName,
    terminal_words::{spelled, start_of_key},
    wording,
};
use std::ops::Range;
use workspace_core::*;

/// A sentence's parts, bold where `true`.
pub(crate) type Runs = Vec<(String, bool)>;

/// The sentence, and where in it the bold parts are.
pub(crate) fn joined(runs: &Runs) -> (String, Vec<Range<usize>>) {
    let (mut text, mut bold) = (String::new(), vec![]);
    for (part, is_bold) in runs {
        if *is_bold {
            bold.push(text.len()..text.len() + part.len());
        }
        text.push_str(part);
    }
    (text, bold)
}

fn plain(text: impl Into<String>) -> (String, bool) {
    (text.into(), false)
}
fn bold(text: impl Into<String>) -> (String, bool) {
    (text.into(), true)
}

pub(crate) const TITLE: &str = "Require Face ID for Control";
pub(crate) const REMOTE_TITLE: &str = "Let other devices use this Mac's Wiffletree";
pub(crate) const ON: &str = "On. Messages, answers, approvals and changes need a Face ID check, which covers 5 minutes, or a device set to Not required. Reading doesn't.";
pub(crate) const OFF: &str = "Off. Every Control device, and anyone with a copy of its pairing key, can message agents, which is the same as running commands on this Mac.";
pub(crate) const CANNOT_TURN_ON: &str = "This version of Wiffletree can't turn it on.";
pub(crate) const REMOTE_ACCESS_THEN: &str =
    "Turn on remote access first. Then set up Face ID for a device.";
pub(crate) const RETRY: &str = "Wiffletree doesn't try again by itself.";
const NEEDS_NO_FACE: &str =
    "It is set to Not required, so it needs no face. A recovery code is for its Face ID key.";
/// What an Allow or an exemption that was not stored says.
pub(crate) const NOTHING_CHANGED: &str = "Nothing was changed. It could not be saved.";
/// What a code whose answer was lost says. It was never shown, so a new one takes its place.
pub(crate) const CODE_LOST: &str =
    "A recovery code may have been made, and can't be shown. Make a new code.";

pub(crate) fn what_it_stops() -> Runs {
    vec![
        plain("It is for someone with your unlocked iPhone, or a copy of its pairing key. "),
        bold("It doesn't stop a program on this Mac."),
        plain(
            " A program running as you, an agent included, can act without it and can turn it off, and nothing here may show that it did.",
        ),
    ]
}

/// Why it is on although no one may have turned it on.
pub(crate) fn on_because(problem: ControlSwitchProblem) -> Runs {
    let why = match problem {
        ControlSwitchProblem::Missing => "its saved setting is missing",
        ControlSwitchProblem::NotSealed => "its saved setting is damaged, or doesn't fit this Mac",
        ControlSwitchProblem::Unreadable | ControlSwitchProblem::NotSaved => {
            "its saved setting can't be read"
        }
    };
    vec![
        bold(format!("On because {why}.")),
        plain(
            " You may not have turned it on. Damage can do this, and so can a program on this Mac.",
        ),
    ]
}

/// What works while it is so. `reachable`: a paired device could connect.
pub(crate) fn what_works(reachable: bool) -> String {
    let devices =
        "Paired devices can read. Changes need Face ID, or a device set to Not required. ";
    format!(
        "{}This Mac's own app works as always.",
        if reachable { devices } else { "" }
    )
}

/// How to have it off. `available`: this build could turn it on again.
pub(crate) fn turn_it_off(problem: ControlSwitchProblem, available: bool) -> String {
    let after = match (problem, available) {
        (ControlSwitchProblem::Unreadable | ControlSwitchProblem::NotSaved, _) => {
            "If that can't be saved, it is off only until Wiffletree restarts."
        }
        (_, true) => {
            "That writes the setting anew. To have it on with the setting written anew, turn it off and then on again, which needs a recovery code."
        }
        (_, false) => "That writes the setting anew.",
    };
    format!("Didn't want it? Turn it off here. {after}")
}

pub(crate) fn off_for_now() -> Runs {
    vec![
        bold(format!("{SWITCH_OFF_FOR_NOW}.")),
        plain(" Then what is stored counts again, and it may be on."),
    ]
}

pub(crate) fn key_unread() -> Runs {
    vec![
        bold("Remote access isn't working: this Mac's key can't be read."),
        plain(
            " Turn it off and on to try again, or restart Wiffletree. If macOS asks whether Wiffletree may use its key, answer it on this screen.",
        ),
    ]
}

/// What is known of this Mac besides its access.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mac {
    /// The host told of remote access. Otherwise what follows is not so, but not known.
    pub(crate) known: bool,
    /// What it and the access say was asked for on this connection, and so of this host.
    pub(crate) current: bool,
    pub(crate) remote_on: bool,
    /// Remote access is on, and the host has not read its own key.
    pub(crate) key_unread: bool,
    /// The host has read its own key, whether remote access is on or not.
    pub(crate) key_known: bool,
    pub(crate) has_devices: bool,
}
impl Mac {
    /// Whether it can be told of a device whether it has a key, which the host's own key tells. A
    /// host that answers without its key and with neither problem keeps nothing of Face ID, and so
    /// has no key of a device's to tell.
    pub(crate) fn tells_keys(self, access: &ControlAccess) -> bool {
        use ControlSwitchProblem::{NotSaved, Unreadable};
        let could_not = matches!(access.switch_problem, Some(NotSaved | Unreadable));
        self.current && (self.key_known || !(self.remote_on || could_not))
    }
    /// A paired device could connect, or it is not known that none could.
    pub(crate) fn may_be_reached(self) -> bool {
        !self.known || (self.remote_on && !self.key_unread)
    }
    /// A device can be set up now.
    pub(crate) fn sets_up(self, access: &ControlAccess) -> bool {
        access.available && self.remote_on && !self.key_unread
    }
}

/// A title that names a device: the start of its id comes after its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Heading {
    before: String,
    device: Option<ShownName>,
    after: &'static str,
}
impl Heading {
    pub(crate) fn of(before: &str, device: &Named, after: &'static str) -> Self {
        Self {
            before: before.into(),
            device: Some(device.name.clone()),
            after,
        }
    }
    pub(crate) fn plain(text: &str) -> Self {
        Self {
            before: text.into(),
            device: None,
            after: "",
        }
    }
    /// Its text, and where in it the id is.
    pub(crate) fn text(&self) -> (String, Range<usize>) {
        let Some(device) = &self.device else {
            return (self.before.clone(), 0..0);
        };
        let start = self.before.len() + device.name.len() + 1;
        let text = format!("{}{} {}{}", self.before, device.name, device.id, self.after);
        (text, start..start + device.id.len())
    }
}

/// A device a button is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) id: String,
    pub(crate) name: ShownName,
}
impl Named {
    pub(crate) fn of(device: &ControlDevice) -> Self {
        Self {
            id: device.device_id.clone(),
            name: ShownName::of(&device.name, &device.device_id),
        }
    }
    pub(crate) fn text(&self) -> String {
        self.name.text()
    }
}

fn controls(device: &ControlDevice) -> bool {
    device.level == AccessLevel::Control
}
/// Its key is in force, as the switch counts it.
fn has_key(device: &ControlDevice) -> bool {
    controls(device) && device.key_id.is_some()
}
fn named(access: &ControlAccess, which: impl Fn(&ControlDevice) -> bool) -> Vec<Named> {
    let picked = access.devices.iter().filter(|device| which(device));
    picked.map(Named::of).collect()
}

/// The devices that lack a recovery code for their key: those that need a face, and those that
/// need none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WithoutCode {
    pub(crate) by_face: Vec<Named>,
    pub(crate) exempt: Vec<Named>,
}
impl WithoutCode {
    pub(crate) fn of(access: &ControlAccess) -> Self {
        let lacking = |standing| {
            named(access, |device| {
                has_key(device) && !device.code_made && device.standing == standing
            })
        };
        Self {
            by_face: lacking(ControlStanding::FaceId),
            exempt: lacking(ControlStanding::NotRequired),
        }
    }
    fn is_empty(&self) -> bool {
        self.by_face.is_empty() && self.exempt.is_empty()
    }
    /// The one a single button is for.
    pub(crate) fn first(&self) -> Option<&Named> {
        self.by_face.first().or(self.exempt.first())
    }
}

/// What has to be done before the switch can go on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    RemoteAccess,
    /// Any of these could be set up.
    SetUp(Vec<Named>),
    MakeCode(WithoutCode),
}

/// What stands where the switch is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Nothing,
    On,
    OnBecause(ControlSwitchProblem),
    Off,
    /// It is off and can't be turned on yet.
    Next(Next),
    /// It is off, with something stored, in a build that does not turn it on.
    Unavailable,
    /// It is off only until the host restarts.
    OffForNow {
        /// Turning it on would not be refused.
        switch: bool,
        retry: bool,
        next: Option<Next>,
    },
}

/// Whether this host has anything of Face ID for Control that a person may want to take away.
fn something_stored(access: &ControlAccess) -> bool {
    (access.devices.iter())
        .any(|device| device.key_id.is_some() || device.standing != ControlStanding::NoKey)
}

/// Setting it up is not refused for what it is: it has Control and nothing in force, and nothing
/// that was taken from it and not saved.
fn can_be_set_up(device: &ControlDevice) -> bool {
    controls(device) && device.standing == ControlStanding::NoKey && device.not_saved.is_empty()
}

/// What keeps the switch from going on, if anything does.
fn next(access: &ControlAccess, mac: Mac) -> Option<Next> {
    if !access.devices.iter().any(has_key) {
        return Some(match mac.remote_on {
            true => Next::SetUp(named(access, can_be_set_up)),
            false => Next::RemoteAccess,
        });
    }
    let code = |device: &ControlDevice| has_key(device) && device.code_made;
    match access.devices.iter().any(code) {
        true => None,
        false => Some(Next::MakeCode(WithoutCode::of(access))),
    }
}

pub(crate) fn shown(access: &ControlAccess, mac: Mac) -> Shown {
    use ControlSwitchProblem::NotSaved;
    match (access.required, access.switch_problem) {
        (true, Some(problem)) => Shown::OnBecause(problem),
        (true, None) => Shown::On,
        (false, Some(NotSaved)) => {
            // Without remote access and a device nothing can be said of what comes next.
            let known = mac.tells_keys(access) && (mac.remote_on || mac.has_devices);
            let next = (access.available && known).then(|| next(access, mac));
            Shown::OffForNow {
                switch: next == Some(None),
                retry: !mac.key_unread,
                next: next.flatten(),
            }
        }
        (false, _) if mac.key_unread => Shown::Nothing,
        // Nor are the devices known, so it is said that it is off and no more.
        (false, _) if !mac.known => match access.available {
            true => Shown::Off,
            false => Shown::Unavailable,
        },
        (false, _) if !access.available => match something_stored(access) {
            true => Shown::Unavailable,
            false => Shown::Nothing,
        },
        (false, _) => match next(access, mac) {
            None => Shown::Off,
            Some(_) if !mac.remote_on && !mac.has_devices => Shown::Nothing,
            Some(next) => Shown::Next(next),
        },
    }
}

/// Whether the paired devices' table has the Face ID column.
pub(crate) fn has_column(access: &ControlAccess, mac: Mac) -> bool {
    access.required
        || access.switch_problem.is_some()
        || (!mac.key_unread && (access.available || something_stored(access)))
}

/// What is said below the switch while it is on, of recovery codes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Codes {
    AllMade,
    /// These lack one, and another device has one.
    Lacking(WithoutCode),
    /// No device has one. With no key in force either, these could be set up.
    None {
        lacking: WithoutCode,
        set_up: Vec<Named>,
    },
}
pub(crate) fn codes(access: &ControlAccess, mac: Mac) -> Codes {
    // Nothing is offered that this build refuses, and a problem is said before anything else.
    if !access.available || !access.required || access.switch_problem.is_some() {
        return Codes::AllMade;
    }
    let lacking = WithoutCode::of(access);
    let made = |device: &ControlDevice| has_key(device) && device.code_made;
    if access.devices.iter().any(made) {
        return match lacking.is_empty() {
            true => Codes::AllMade,
            false => Codes::Lacking(lacking),
        };
    }
    if !access.devices.iter().any(controls) {
        return Codes::AllMade;
    }
    let set_up = named(access, |device| {
        mac.sets_up(access) && can_be_set_up(device)
    });
    Codes::None {
        set_up: if lacking.is_empty() { set_up } else { vec![] },
        lacking,
    }
}

pub(crate) const NO_CODE_TITLE: &str = "No device has a recovery code";
pub(crate) const NO_CODE: &str =
    "Face ID works as before. If you turn Require Face ID off, it needs a code to go on again.";

/// A device without a code, where others have one.
pub(crate) fn no_code(device: &Named, exempt: bool) -> Runs {
    let after = match exempt {
        true => NEEDS_NO_FACE,
        false => {
            "Face ID works as before. If its faces change, only Screen Sharing brings its Control back."
        }
    };
    vec![
        bold(format!("{} has no recovery code.", device.text())),
        plain(format!(" {after}")),
    ]
}
/// The same, below a title that says that none has one.
pub(crate) fn none_has_code(device: &Named, exempt: bool) -> Runs {
    let after = match exempt {
        true => NEEDS_NO_FACE,
        false => "If its faces change, only Screen Sharing brings its Control back.",
    };
    vec![
        bold(format!("{}.", device.text())),
        plain(format!(" {after}")),
    ]
}
pub(crate) fn needs_no_face(device: &Named) -> Runs {
    none_has_code(device, true)
}

/// "A", "A and B", "A, B and C".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// Who has Control with no face while the switch is on.
pub(crate) fn exempt_devices(access: &ControlAccess) -> Option<Runs> {
    let exempt = named(access, |device| {
        controls(device) && device.standing == ControlStanding::NotRequired
    });
    let names: Vec<_> = exempt.iter().map(Named::text).collect();
    let (have, which) = match names.len() {
        0 => return None,
        1 => ("has", "it"),
        _ => ("have", "one of them"),
    };
    Some(vec![
        bold(format!("{} {have} Control with no face.", listed(&names))),
        plain(format!(
            " Anyone using {which}, or with a copy of its pairing key, has it too."
        )),
    ])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Warning,
    Quiet,
}
/// What a device's row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    SetUp,
    SetUpAgain,
    MakeCode,
    MakeNewCode,
    Exempt,
    ExemptAgain,
    Require,
    Forget,
}
impl Act {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::SetUp => "Set up Face ID…",
            Self::SetUpAgain => "Set up again…",
            Self::MakeCode => "Make a recovery code…",
            Self::MakeNewCode => "Make a new code…",
            Self::Exempt => "Not required…",
            Self::ExemptAgain => "Try again",
            Self::Require => "Require it again",
            Self::Forget => "Forget key…",
        }
    }
    /// What its button is named by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::SetUp | Self::SetUpAgain => "control-set-up",
            Self::MakeCode | Self::MakeNewCode => "control-code",
            Self::Exempt | Self::ExemptAgain => "control-exempt",
            Self::Require => "control-require",
            Self::Forget => "control-forget",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    Text(String),
    Bold(&'static str),
    Acts(Vec<Act>),
}
/// A device's Face ID column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) tone: Tone,
    pub(crate) icon: Option<&'static str>,
    pub(crate) text: String,
    pub(crate) lines: Vec<Line>,
}

/// What a cell depends on besides its device.
pub(crate) struct Around<'a> {
    pub(crate) access: &'a ControlAccess,
    pub(crate) mac: Mac,
    /// Not required was chosen for it and not saved.
    pub(crate) exempt_unsaved: bool,
    /// A code was asked for and may have been made, and was not seen.
    pub(crate) code_unseen: bool,
    /// The milliseconds left of its check.
    pub(crate) left: Option<u64>,
}

fn key_name(key_id: &str) -> String {
    format!("Key {}", start_of_key(key_id))
}

/// The cell of a paired device, which the access may not list yet.
pub(crate) fn cell(device: Option<&ControlDevice>, around: &Around) -> Cell {
    let quiet = |icon, text: &str| Cell {
        tone: Tone::Quiet,
        icon,
        text: text.into(),
        lines: vec![],
    };
    if !around.mac.tells_keys(around.access) {
        return quiet(None, "Can't be told now");
    }
    let Some(device) = device else {
        return quiet(None, "…");
    };
    if !controls(device) {
        return quiet(None, "View only");
    }
    let access = around.access;
    let sets_up = around.mac.sets_up(access);
    let offers = |act, offered: bool| offered.then_some(act);
    let acts = |found: Vec<Option<Act>>| {
        let acts: Vec<_> = found.into_iter().flatten().collect();
        (!acts.is_empty()).then_some(Line::Acts(acts))
    };
    let reads_only = || access.required.then(|| Line::Text("Reads only".into()));
    let key = device.key_id.as_deref().map(key_name);
    let code = match device.code_made {
        true => [
            Some(Line::Text(match around.code_unseen {
                true => CODE_LOST.into(),
                false => "Recovery code made".into(),
            })),
            acts(vec![offers(Act::MakeNewCode, access.available)]),
        ],
        false => [
            Some(Line::Bold("No recovery code")),
            acts(vec![offers(Act::MakeCode, access.available)]),
        ],
    };
    let forget = offers(Act::Forget, key.is_some());
    let (tone, icon, text, lines) = match device.standing {
        ControlStanding::FaceId => {
            let left = around
                .left
                .map(|left| left.div_ceil(60_000))
                .filter(|left| *left > 0);
            let checked = left.map(|left| Line::Text(format!("Checked, {left} min left")));
            let mut lines = vec![checked];
            lines.extend(code);
            lines.push(acts(vec![offers(Act::SetUpAgain, sets_up)]));
            lines.push(acts(vec![offers(Act::Exempt, access.available), forget]));
            (Tone::Good, "check", key.unwrap_or_default(), lines)
        }
        ControlStanding::NotRequired => {
            let no_face = || Line::Text("Full Control with no face".into());
            let mut lines = vec![];
            lines.push(key.clone().map(Line::Text));
            lines.push(access.required.then(no_face));
            if key.is_some() {
                lines.extend(code);
                lines.push(acts(vec![offers(Act::SetUpAgain, sets_up)]));
            }
            lines.push(acts(vec![Some(Act::Require), forget]));
            (Tone::Warning, "alert", "Not required".into(), lines)
        }
        // All that gives is refused.
        ControlStanding::NoKey if !device.not_saved.is_empty() => {
            (Tone::Quiet, "eye", "No key".into(), vec![reads_only()])
        }
        ControlStanding::NoKey if around.exempt_unsaved => {
            let again = acts(vec![offers(Act::ExemptAgain, access.available)]);
            let text = "Not required was not saved".into();
            let lines = vec![Some(Line::Text("No key".into())), reads_only(), again];
            (Tone::Warning, "alert", text, lines)
        }
        ControlStanding::NoKey
            if access.switch_problem == Some(ControlSwitchProblem::Unreadable) =>
        {
            (Tone::Quiet, "eye", "No key found".into(), vec![])
        }
        ControlStanding::NoKey => {
            let exempt = offers(Act::Exempt, access.available && access.required);
            let offered = acts(vec![offers(Act::SetUp, sets_up), exempt]);
            (
                Tone::Quiet,
                "eye",
                "No key".into(),
                vec![reads_only(), offered],
            )
        }
    };
    Cell {
        tone,
        icon: Some(icon),
        text,
        lines: lines.into_iter().flatten().collect(),
    }
}

/// A question with what it explains and its one button besides Cancel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) asks: Heading,
    pub(crate) explains: Runs,
    pub(crate) act: &'static str,
}

/// What turning the switch off asks.
pub(crate) fn turn_off(access: &ControlAccess, mac: Mac) -> Question {
    let opens = "very Control device, and anyone with a copy of its pairing key, can then change things here with no face.";
    let opens = match mac.may_be_reached() {
        true => format!("E{opens}"),
        false => format!("Once remote access works, e{opens}"),
    };
    let again = match access.available {
        true => "To turn it on again needs at least one device with a key and a recovery code.",
        false => "This version of Wiffletree can't turn it on again.",
    };
    let explains = match mac.known && mac.current && !mac.tells_keys(access) {
        true => format!(
            "If this Mac's key still can't be read, it is off only until Wiffletree restarts. {opens}"
        ),
        false => format!("{opens} Keys and recovery codes stay. {again}"),
    };
    Question {
        asks: Heading::plain("Turn off Require Face ID for Control?"),
        explains: vec![plain(explains)],
        act: "Turn off",
    }
}

/// What is asked before something is taken from a device, or given with no face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Take {
    Forget,
    ViewOnly,
    Remove,
    Exempt,
}
pub(crate) fn question(take: Take, device: &Named) -> Question {
    let (asks, explains, act) = match take {
        Take::Forget => (
            Heading::of("Forget the Face ID key of ", device, "?"),
            vec![
                bold("Its recovery code goes with it,"),
                plain(
                    " and Screen Sharing is then the only way back: set up Face ID again here. While Require Face ID is on, the iPhone can then only read, unless it is set to Not required. It stays paired, and Terminal isn't changed.",
                ),
            ],
            "Forget key",
        ),
        Take::ViewOnly => (
            Heading::of("Change ", device, " to View only?"),
            vec![plain(
                "Its key goes, and its recovery code if it has one. Not required goes too, if it was set. It can then only read. To undo it, set Control and set up Face ID again.",
            )],
            "View only",
        ),
        Take::Remove => (
            Heading::of("Remove ", device, "?"),
            vec![plain(
                "Its pairing and key go, and its recovery code if it has one. To undo it, pair again and set up Face ID again.",
            )],
            "Remove",
        ),
        Take::Exempt => (
            Heading::of("Set ", device, " to Not required?"),
            vec![plain(
                "Anyone using it, or with a copy of its pairing key, can run agents here with no face, so the iPhone's check protects little. The Inbox then says that this was done.",
            )],
            "Not required",
        ),
    };
    Question {
        asks,
        explains,
        act,
    }
}
pub(crate) fn new_code(device: &Named) -> Question {
    Question {
        asks: Heading::of("Make a new recovery code for ", device, "?"),
        explains: vec![plain("The code it has now stops working. Destroy it.")],
        act: "Make a new code",
    }
}
pub(crate) fn code_not_made(device: &Named) -> Question {
    Question {
        asks: no_code_made(device),
        explains: vec![plain(
            "It could not be saved. A code made before is as it was.",
        )],
        act: "Try again",
    }
}
pub(crate) fn still_off() -> Question {
    Question {
        asks: Heading::plain(SWITCH_STILL_OFF),
        explains: vec![plain("Nothing changed for any device.")],
        act: "Try again",
    }
}
pub(crate) const REFUSED_AT_THE_CLICK: &str = "The code was used, or went with its key, while this page was open. Require Face ID is still off. Nothing else changed for any device.";

/// A device in the sheet that turns the switch on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chosen {
    pub(crate) device: Named,
    pub(crate) caption: String,
    /// `NoKey` is to be chosen for.
    pub(crate) standing: ControlStanding,
}
/// `unseen`: a code of the device's may have been made, and was not seen.
pub(crate) fn choices(access: &ControlAccess, unseen: impl Fn(&str) -> bool) -> Vec<Chosen> {
    // One that is refused what gives has no choice to make.
    let devices = access.devices.iter();
    devices
        .filter(|device| controls(device) && device.not_saved.is_empty())
        .map(|device| Chosen {
            device: Named::of(device),
            caption: match &device.key_id {
                Some(key) => {
                    let code = match device.code_made {
                        true if unseen(&device.device_id) => CODE_LOST,
                        true => "recovery code made",
                        false => "no recovery code",
                    };
                    format!("{} · {code}", key_name(key))
                }
                None => "Control · no key".into(),
            },
            standing: device.standing,
        })
        .collect()
}
pub(crate) const TURN_ON: &str = "Require Face ID for Control?";
pub(crate) const TURN_ON_CHOOSE: &str = "Devices without an allowed key can only read until you allow one here. Choose any that shouldn't need it.";
/// What turning it on warns of.
pub(crate) fn turn_on_warnings(access: &ControlAccess) -> Vec<Runs> {
    let stops: String = what_it_stops().into_iter().map(|(text, _)| text).collect();
    let mut said = vec![
        vec![bold("What it doesn't stop."), plain(format!(" {stops}"))],
        vec![
            bold("Not required leaves the door open."),
            plain(
                " Anyone using that device, or with a copy of its pairing key, can run agents here with no face.",
            ),
        ],
    ];
    let lacking = WithoutCode::of(access);
    said.extend(lacking.by_face.iter().map(|device| {
        vec![
            bold(format!("{} has no recovery code.", device.text())),
            plain(
                " If its faces change while this is on, only Screen Sharing brings its Control back.",
            ),
        ]
    }));
    said.extend(lacking.exempt.iter().map(|device| no_code(device, true)));
    said.push(vec![plain(
        "Keep this session open until the iPhone has sent one message.",
    )]);
    said
}

/// The sheet that shows a recovery code.
pub(crate) fn save_code(device: &Named) -> Heading {
    Heading::of("Save the recovery code for ", device, "")
}
pub(crate) const CODE_IS_FOR: &str = "If this iPhone's faces change, this gives it a new Face ID key here, from anywhere, once. It's shown only now.";
pub(crate) fn keep_code() -> [Runs; 3] {
    [
        vec![
            bold("Keep it where your iPhone's passcode alone doesn't open it,"),
            plain(
                " such as on paper. Someone with this code and your iPhone, or a copy of its pairing key, can control your agents.",
            ),
        ],
        vec![plain(
            "Anyone who sees this screen can read it. It is for this iPhone on this Mac, and stops working if you forget its key, set it up again, change it to View only or remove it. It doesn't help with a replaced iPhone, and it doesn't restore Terminal.",
        )],
        vec![bold("Once used, destroy it.")],
    ]
}

/// The code as its sheet shows it: four groups in the first line, and the rest in the second.
pub(crate) fn code_lines(code: &str) -> [String; 2] {
    let groups: Vec<_> = code.split('-').collect();
    let (first, rest) = groups.split_at(groups.len().min(4));
    [first.join("-"), rest.join("-")]
}

/// What keeps the switch from going on, as the host refuses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NeedsFirst {
    FaceId,
    RecoveryCode,
}
impl NeedsFirst {
    pub(crate) fn of(refusal: &str) -> Option<Self> {
        let all = [Self::FaceId, Self::RecoveryCode];
        all.into_iter().find(|first| first.title() == refusal)
    }
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::FaceId => FACE_ID_FIRST,
            Self::RecoveryCode => RECOVERY_CODE_FIRST,
        }
    }
    /// The button that does it, for one device.
    pub(crate) fn label(self, device: &Named) -> String {
        match self {
            Self::FaceId => format!("Set up {}…", device.text()),
            Self::RecoveryCode => format!("Make one for {}…", device.text()),
        }
    }
}
pub(crate) const CHOOSE_DEVICE: &str = "Choose a device…";
pub(crate) const SAVE_AS_OFF: &str = "Try to save it as off";
pub(crate) const OFF_WORD: &str = "Off";
pub(crate) const REMOVE: &str = "Remove";
pub(crate) const REMOVE_IPHONE: &str = "Remove this iPhone…";
pub(crate) const DECLINE: &str = "Decline";
pub(crate) const CANCEL: &str = "Cancel";
pub(crate) const CLOSE: &str = "Close";
pub(crate) const NEW_CODE: &str = "New code";
pub(crate) const SHOW_NEW_CODE: &str = "Show a new code";
pub(crate) const SCAN: &str = "Scan this with that iPhone";
pub(crate) const REQUIRE: &str = "Require Face ID";
pub(crate) const READ_ONLY: &str = "Read only";
pub(crate) const NOT_REQUIRED: &str = "Not required";
pub(crate) const FACE_ID: &str = "Face ID";
pub(crate) const SAVED_IT: &str = "I saved it";
pub(crate) const NOT_PAIRED: &str = "Not paired";
pub(crate) const HIDDEN: &str = "The code is hidden while this app is driven for testing.";

pub(crate) fn set_up_title(device: &Named) -> Heading {
    Heading::of("Set up Face ID for ", device, "")
}
pub(crate) fn code_used(device: &Named) -> Heading {
    Heading::of("The code was used for ", device, "")
}
pub(crate) fn what_does_it_say(device: &Named) -> Heading {
    let asks = ". What does the iPhone in your hand say?";
    Heading::of("The code was used for ", device, asks)
}
pub(crate) fn allow(host: &str) -> String {
    format!("It says {host} has its key, Allow")
}
pub(crate) fn another_key_title(device: &Named) -> Heading {
    Heading::of("Another key was offered with the code for ", device, "")
}
pub(crate) fn is_set_up(device: &Named) -> Heading {
    Heading::of("Face ID is set up for ", device, "")
}
/// Over what is not known to be refused, and what is not allowed on this Mac.
pub(crate) fn face_id_for(device: &Named) -> Heading {
    Heading::of("Face ID for ", device, "")
}
pub(crate) fn nothing_allowed(device: &Named) -> Heading {
    Heading::of("Nothing was allowed for ", device, "")
}
pub(crate) fn no_code_made(device: &Named) -> Heading {
    Heading::of("No recovery code was made for ", device, "")
}

/// The setup card's lines.
pub(crate) fn scan_where(host: &str) -> String {
    format!(
        "In Wiffletree on the iPhone: Settings › {host} › Set up Face ID. The code works once, only for that iPhone, and only while this shows. Anyone who sees this screen can scan it."
    )
}
pub(crate) const OWN_SCREEN: &str = "A phone can't scan its own screen. If that iPhone shows this Mac, show it on another screen too.";
pub(crate) const CANNOT_TELL: &str =
    "This Mac can't tell whether the key needs a face. It trusts the app you set up.";
pub(crate) fn replaces() -> Runs {
    vec![
        bold("Allowing a new key replaces this iPhone's key and ends its recovery code."),
        plain(" Until you allow it, the key and the code stay as they are."),
    ]
}
pub(crate) fn wait(seconds: i64) -> String {
    format!(
        "Read what the iPhone in your hand says. In {} you're asked about it here.",
        wording::counted(seconds as usize, "second")
    )
}
/// What another key for the code means, if the phone says that it was used already.
const COMPROMISED: &str = "something else may have this iPhone's pairing key: remove the iPhone, pair it again, and treat this Mac as possibly compromised.";
/// What the phone may say, and what to do then.
pub(crate) fn phone_says(host: &str) -> [Runs; 2] {
    [
        vec![
            bold(format!("\"{host} has this iPhone's key\"")),
            plain("\nAllow."),
        ],
        vec![
            bold("\"This code was already used\", or anything else"),
            plain(format!("\nDecline. If it says already used, {COMPROMISED}")),
        ],
    ]
}
pub(crate) fn used(request: &TerminalRequest, now: i64) -> String {
    format!(
        "Used {} ago from {}. Its key is {}…",
        spelled(now - request.asked_at),
        request.address,
        start_of_key(&request.key_id)
    )
}
pub(crate) fn another_key() -> String {
    format!(
        "Nothing can be allowed with this code. Decline. If the iPhone says already used, {COMPROMISED}"
    )
}
pub(crate) const NOT_ALLOWED_UNSAVED: &str = "It could not be saved. A key and a recovery code this iPhone already had are as they were. The request is gone.";
pub(crate) const NEXT_CODE: &str =
    "Next, make its recovery code. Without one, after a change of faces it is set up again here.";

/// The host's words as a sentence of a card.
pub(crate) fn sentence(error: &str) -> String {
    match error {
        HOST_KEY_UNREAD => "This Mac's key can't be read.".into(),
        error => format!("{}.", error.trim_end_matches('.')),
    }
}
/// Whether the answer is of a host that does not know `ControlAccess`. The host's own socket lists
/// no capability for it.
pub(crate) fn is_before_face_id(error: &str) -> bool {
    error.starts_with("Invalid command: unknown variant `control_access`")
}
/// Whether what gives could not be stored, rather than being refused.
pub(crate) fn was_not_stored(error: &str) -> bool {
    error == CONTROL_NOT_STORED
}
/// Whether what takes away could not be stored, so that it holds only while the host runs.
pub(crate) fn is_not_saved(error: &str) -> bool {
    error == ACCESS_NOT_SAVED
}
/// Whether a new code would not be refused for the reason Allow was.
pub(crate) fn a_new_code_helps(error: &str) -> bool {
    error == REQUEST_GONE
}

/// What was taken away and holds only until the host restarts, as one card says it. `key` and
/// `exemption`: that one's deletion was not saved either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsaved {
    Forget,
    Exemption,
    /// Its level.
    ViewOnly {
        key: bool,
        exemption: bool,
    },
    /// Its level was stored.
    Kept {
        key: bool,
        exemption: bool,
    },
    Remove {
        exemption: bool,
    },
}
impl Unsaved {
    /// The cards of what the host says it denies the device, whose row says View only if
    /// `view_only`.
    pub(crate) fn of(not_saved: &[ControlUnsaved], view_only: bool) -> Vec<Self> {
        let has = |what| not_saved.contains(&what);
        let key = has(ControlUnsaved::Key);
        let exemption = has(ControlUnsaved::Exemption);
        if has(ControlUnsaved::Row) {
            return vec![Self::Remove { exemption }];
        }
        if has(ControlUnsaved::Level) {
            return vec![Self::ViewOnly { key, exemption }];
        }
        if view_only && (key || exemption) {
            return vec![Self::Kept { key, exemption }];
        }
        let each = [(key, Self::Forget), (exemption, Self::Exemption)];
        let listed = each.into_iter().filter(|(listed, _)| *listed);
        listed.map(|(_, what)| what).collect()
    }
    pub(crate) fn title(self, device: &Named) -> Heading {
        let (before, after) = match self {
            Self::Forget => ("Forgetting the key of ", " was not saved"),
            Self::ViewOnly { .. } => ("Changing ", " to View only was not saved"),
            Self::Kept { .. } => ("", " is View only."),
            Self::Remove { .. } => ("Removing ", " was not saved"),
            Self::Exemption => ("Requiring Face ID again for ", " was not saved"),
        };
        Heading::of(before, device, after)
    }
    pub(crate) fn lines(self) -> Vec<&'static str> {
        const KEY_KEPT: &str =
            "Its key could not be deleted: it is refused only until Wiffletree restarts.";
        const NO_FACE: &str = "After a restart Not required may count again, with no face.";
        let (lines, then): (Vec<_>, _) = match self {
            Self::Forget => (
                vec!["The key is refused only until Wiffletree restarts. It keeps trying to save it."],
                vec!["After a restart it may count again, with its face."],
            ),
            // Whether it has a key can't be told while this is denied.
            Self::Exemption => (
                vec![
                    "Not required doesn't count for it, and a key it has doesn't either, but only until Wiffletree restarts. It keeps trying to save it.",
                ],
                vec![NO_FACE],
            ),
            Self::ViewOnly { key, exemption } => (
                vec![
                    "It counts as View only, but only until Wiffletree restarts. It keeps trying to save it.",
                    "After a restart it may have Control again.",
                ],
                [(key, KEY_KEPT), (exemption, NO_FACE)]
                    .into_iter()
                    .filter_map(|(listed, line)| listed.then_some(line))
                    .collect(),
            ),
            Self::Kept { key, exemption } => (
                vec![],
                [
                    (key, KEY_KEPT),
                    (
                        key,
                        "The key may still be stored. It counts again only if you set Control.",
                    ),
                    (
                        exemption,
                        "Not required could not be deleted: it counts for nothing, but only until Wiffletree restarts.",
                    ),
                    (
                        exemption,
                        "Not required may still be stored. If you set Control after a restart, it needs no face.",
                    ),
                ]
                .into_iter()
                .filter_map(|(listed, line)| listed.then_some(line))
                .collect(),
            ),
            Self::Remove { exemption } => (
                vec![
                    "It counts as unpaired, but only until Wiffletree restarts. It keeps trying to save it.",
                    "After a restart it may be paired again, with what it had.",
                ],
                if exemption { vec![NO_FACE] } else { vec![] },
            ),
        };
        lines.into_iter().chain(then).collect()
    }
    /// What Again is named by: a device can have two of these cards.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Exemption => "control-again-require",
            _ => "control-again",
        }
    }
    pub(crate) fn again(self) -> &'static str {
        match self {
            Self::Forget => "Forget it again",
            Self::ViewOnly { .. } | Self::Kept { .. } => "View only again",
            Self::Remove { .. } => "Remove again",
            Self::Exemption => Act::Require.label(),
        }
    }
    /// The other way out it offers.
    pub(crate) fn remove(self) -> Option<&'static str> {
        match self {
            Self::Forget => Some(REMOVE_IPHONE),
            Self::Exemption => Some("Remove this device…"),
            Self::ViewOnly { .. } | Self::Kept { .. } | Self::Remove { .. } => None,
        }
    }
}

pub(crate) const NOT_ALLOWED_TITLE: &str = "Not allowed on this Mac";
pub(crate) const NOT_ALLOWED: &str = "They don't fit this Mac: it didn't allow them, they were damaged, or its key was made anew. They give nothing.";
pub(crate) fn more_not_allowed(more: u64) -> Option<String> {
    Some(match more {
        0 => return None,
        1 => "1 more isn't listed. Remove these to see them.".into(),
        more => format!("{more} more aren't listed. Remove these to see them."),
    })
}

/// "14:20 on 29 Nov", or "09:38 on 30 Nov".
fn moment(at: i64) -> String {
    wording::local(at).map_or_else(String::new, |at| at.format("%H:%M on %-d %b").to_string())
}

/// An Inbox note. One of a later version has only its place and Dismiss.
pub(crate) fn note(note: &ControlNote) -> Runs {
    let device = ShownName::of(&note.device_name, &note.short_id).text();
    match note.kind {
        ControlChangeKind::Recovered => vec![
            plain(format!(
                "A recovery code was used for {device}, and gave it a new Face ID key. "
            )),
            bold("Destroy this code:"),
            plain(
                " if an older copy of Wiffletree's store came back, it would work again. Not you? Remove the device in Remote access.",
            ),
        ],
        ControlChangeKind::KeyAllowed => vec![plain(format!(
            "Face ID for Control was allowed on {device}. Not you? Forget its key in Remote access."
        ))],
        ControlChangeKind::Exempted => vec![plain(format!(
            "{device} was set to Not required. While that is so, it needs no Face ID for Control. Not you? Look in Remote access."
        ))],
        ControlChangeKind::RequiredOff => vec![plain(format!(
            "Require Face ID for Control was turned off at {}. If you didn't expect this, look in Remote access.",
            moment(note.at)
        ))],
        ControlChangeKind::SwitchLost => vec![plain(format!(
            "Face ID was needed for Control from {}, because its setting was missing, damaged, didn't fit this Mac, or couldn't be read. You may not have turned it on. Remote access says what is so now, and turns it off.",
            moment(note.at)
        ))],
        ControlChangeKind::NotAllowed => vec![plain(match note.more {
            Some(1) => "1 more entry in Wiffletree's store about Face ID is not allowed on this Mac, and gives nothing.".into(),
            Some(more) => format!(
                "{more} more entries in Wiffletree's store about Face ID are not allowed on this Mac, and give nothing."
            ),
            None => format!(
                "Something in Wiffletree's store about Face ID for {device} is not allowed on this Mac, and gives it nothing. Damage, or this Mac's key made anew, can do this too."
            ),
        })],
        ControlChangeKind::NotSaved => vec![plain(format!(
            "Taking Face ID for Control away from {device} was not saved. After Wiffletree restarts it may count again, and an exemption needs no face. Do it again in Remote access, or remove the device."
        ))],
        _ => vec![plain(
            "Something about Face ID for Control changed. Look in Remote access.",
        )],
    }
}

#[cfg(test)]
mod tests;
