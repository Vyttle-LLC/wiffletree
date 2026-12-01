//! What the app says about terminals opened from paired devices. Nothing here says what was typed
//! or shown, nor who else can see it.
use crate::{
    device_name::{ShownName, plain_name},
    wording,
};
use chrono::{Local, NaiveDate};
use std::{net::Ipv4Addr, time::Duration};
use workspace_core::*;

/// How long a terminal may be away, as the host allows.
const AWAY_LIFE_MS: i64 = 10 * 60 * 1000;
const MINUTE_MS: i64 = 60 * 1000;
/// The longest a host refuses Allow after a request comes.
const WAIT_MS: i64 = 6000;
/// How close a recorded stop is to the end of the terminal it stopped: the host writes both at
/// once, each with its own reading of the clock.
const SAME_MOMENT_MS: i64 = 1000;

/// An open terminal and the device it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Opened {
    device_id: String,
    pub(crate) device: ShownName,
    pub(crate) terminal: OpenTerminal,
}
impl Opened {
    pub(crate) fn id(&self) -> &str {
        &self.terminal.summary.terminal_id
    }
    /// "Opened 09:38 · from 192.168.2.7", or with how long it has been away and has left.
    pub(crate) fn detail(&self, now: i64) -> String {
        let summary = &self.terminal.summary;
        let opened = wording::local(summary.opened_at).map(wording::time_of_day);
        let opened = opened.unwrap_or_default();
        let Some(ends_at) = summary.ends_at.filter(|_| !summary.attached) else {
            let from = self.terminal.address.as_deref();
            let from = from.map_or(String::new(), |address| format!(" · from {address}"));
            return format!("Opened {opened}{from}");
        };
        let left = (ends_at - now).clamp(0, AWAY_LIFE_MS);
        let away = (AWAY_LIFE_MS - left) / MINUTE_MS;
        let ends = match left {
            0 => "ending now".into(),
            left => format!("ends in {} min", (left + MINUTE_MS - 1) / MINUTE_MS),
        };
        format!("Opened {opened} · away {away} min, {ends}")
    }
}

/// Whether `access` holds a key, a code or request, an open terminal, a network, or anything not
/// allowed on this Mac.
pub(crate) fn something_to_clear(access: &TerminalAccess) -> bool {
    let of_device = |device: &TerminalAccessDevice| {
        device.enabled || device.setup.is_some() || !device.sessions.is_empty()
    };
    access.devices.iter().any(of_device)
        || !access.networks.is_empty()
        || !access.not_allowed.is_empty()
        || access.not_allowed_more > 0
}

/// Every open terminal, the oldest first.
pub(crate) fn open_terminals(access: &TerminalAccess) -> Vec<Opened> {
    let of_device = access.devices.iter().flat_map(|device| {
        (device.sessions.iter()).map(|terminal| Opened {
            device_id: device.device_id.clone(),
            device: ShownName::of(&device.name, &device.device_id),
            terminal: terminal.clone(),
        })
    });
    let mut open: Vec<_> = of_device.collect();
    open.sort_by_key(|opened| (opened.terminal.summary.opened_at, opened.id().to_owned()));
    open
}

/// The title bar's mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) words: String,
    /// The one device they are all open on.
    pub(crate) device: Option<ShownName>,
}

/// "Terminal open on" a device, "2 terminals open on" one, or "3 terminals open" on several.
/// `None` while none is.
pub(crate) fn mark(open: &[Opened]) -> Option<Mark> {
    let first = open.first()?;
    // Two devices may have one name.
    let one_device = (open.iter()).all(|opened| opened.device_id == first.device_id);
    let words = match (open.len(), one_device) {
        (1, _) => "Terminal open on".into(),
        (count, true) => format!("{count} terminals open on"),
        (count, false) => format!("{count} terminals open"),
    };
    Some(Mark {
        words,
        device: one_device.then(|| first.device.clone()),
    })
}

/// The start of a key's id, which names it on a screen. Nothing is decided by it.
pub(crate) fn short_key(key_id: &str) -> String {
    format!("key {}", start_of_key(key_id))
}

/// "3f2a·91c0".
pub(crate) fn start_of_key(key_id: &str) -> String {
    let start: Vec<_> = key_id.chars().take(8).collect();
    let (first, second) = start.split_at(start.len().min(4));
    format!("{}·{}", String::from_iter(first), String::from_iter(second))
}

/// A device's Terminal column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Column {
    /// The host has not said.
    Unknown,
    NeedsControl,
    NotSetUp,
    On {
        key: String,
    },
}
impl Column {
    /// What `access` says of the device, whose row shows `level`.
    pub(crate) fn of(access: Option<&TerminalAccess>, id: &str, level: AccessLevel) -> Self {
        let Some(access) = access else {
            return Self::Unknown;
        };
        let device = access.devices.iter().find(|device| device.device_id == id);
        let Some(device) = device else {
            return Self::Unknown;
        };
        if level != AccessLevel::Control || device.level != AccessLevel::Control {
            return Self::NeedsControl;
        }
        match device.key_id.as_deref().filter(|_| device.enabled) {
            Some(key) => Self::On {
                key: short_key(key),
            },
            None => Self::NotSetUp,
        }
    }
    pub(crate) fn caption(&self) -> &str {
        match self {
            Self::Unknown => "…",
            Self::NeedsControl => "Needs Control",
            Self::NotSetUp => "Not set up",
            Self::On { key } => key,
        }
    }
}

/// The networks a request from `address` may offer to add, the narrowest first: the address by
/// itself and, unless it is this Mac's own, the 256 addresses around it. None for one the host
/// would refuse or that a listed network holds.
pub(crate) fn networks_to_offer(address: &str, listed: &[String]) -> Vec<String> {
    let Ok(address) = address.parse::<Ipv4Addr>() else {
        return vec![];
    };
    let [a, b, c, _] = address.octets();
    let shared = a == 100 && (64..128).contains(&b);
    let usable = address.is_private() || address.is_link_local() || address.is_loopback() || shared;
    if !usable || listed.iter().any(|network| holds(network, address)) {
        return vec![];
    }
    let mut offered = vec![format!("{address}/32")];
    if !address.is_loopback() {
        offered.push(format!("{a}.{b}.{c}.0/24"));
    }
    offered
}

/// The address and prefix length of a network in CIDR form.
fn network(text: &str) -> Option<(Ipv4Addr, u32)> {
    let (address, prefix) = text.split_once('/')?;
    let prefix = prefix.parse().ok().filter(|prefix| *prefix <= 32)?;
    Some((address.parse().ok()?, prefix))
}

fn holds(text: &str, address: Ipv4Addr) -> bool {
    network(text).is_some_and(|(first, prefix)| {
        let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
        u32::from(address) & mask == u32::from(first) & mask
    })
}

/// Why a listed network deserves a second look.
pub(crate) fn network_warning(text: &str) -> Option<String> {
    let (address, prefix) = network(text)?;
    if address.is_loopback() {
        return Some("This Mac itself: lets in whatever any program here forwards.".into());
    }
    let addresses = 1u64 << (32 - prefix);
    (prefix < 24).then(|| format!("Larger than a /24: {addresses} addresses pass this check."))
}

/// A row of Terminal history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryRow {
    pub(crate) at: i64,
    pub(crate) device: ShownName,
    pub(crate) opened: String,
    pub(crate) closed: String,
    pub(crate) ended: String,
    pub(crate) open_now: bool,
}

/// All the host keeps, newest first: each terminal and how it ended, and each change to who may
/// use one. A stop shows in its terminal's row, with who stopped it.
pub(crate) fn history_rows(history: &TerminalHistory) -> Vec<HistoryRow> {
    let today = Local::now().date_naive();
    let mut changes: Vec<_> = history.changes.iter().collect();
    let mut rows: Vec<_> = (history.sessions.iter())
        .map(|session| {
            let stop = stop_of(session, &changes);
            let ended = how_it_ended(session, stop.map(|at| changes.remove(at)));
            HistoryRow {
                at: session.opened_at,
                device: ShownName::of(&session.device_name, &session.device_id),
                opened: moment(session.opened_at, today),
                closed: session.closed_at.map_or("—".into(), |at| moment(at, today)),
                ended,
                open_now: session.closed_at.is_none(),
            }
        })
        .collect();
    rows.extend(changes.into_iter().filter_map(|change| {
        Some(HistoryRow {
            at: change.at,
            device: device_of(change),
            opened: moment(change.at, today),
            closed: "—".into(),
            ended: what_changed(change)?,
            open_now: false,
        })
    }));
    rows.sort_by_key(|row| std::cmp::Reverse(row.at));
    rows
}

fn moment(at: i64, today: NaiveDate) -> String {
    wording::local(at).map_or("—".into(), |at| wording::when(at, today))
}

/// Which of `changes` is the stop that ended `session`.
fn stop_of(session: &TerminalRecord, changes: &[&TerminalChange]) -> Option<usize> {
    let closed_at = session.closed_at?;
    if session.reason != Some(TerminalEndReason::Stopped) {
        return None;
    }
    (changes.iter().enumerate())
        .filter(|(_, change)| {
            change.kind == TerminalChangeKind::Stopped
                && change.device_id.as_ref() == Some(&session.device_id)
        })
        .map(|(at, change)| (at, (change.at - closed_at).abs()))
        .filter(|(_, apart)| *apart <= SAME_MOMENT_MS)
        .min_by_key(|(_, apart)| *apart)
        .map(|(at, _)| at)
}

fn how_it_ended(session: &TerminalRecord, stop: Option<&TerminalChange>) -> String {
    use TerminalEndReason::*;
    if session.closed_at.is_none() {
        return "Open now".into();
    }
    if let Some(stop) = stop {
        return format!("Stopped {}", done_by(stop));
    }
    let ended = match session.reason {
        Some(Exited) => "The shell exited",
        Some(Closed) => "Closed on the device",
        Some(Stopped) => "Stopped",
        Some(Revoked) => "Its access was taken away",
        Some(AwayTooLong) => "Away more than 10 min",
        Some(HostQuit) => "Wiffletree's host stopped",
        Some(TakenOver) | None => "Ended",
    };
    ended.into()
}

/// The device a change is about, or a dash for a network.
fn device_of(change: &TerminalChange) -> ShownName {
    match &change.device_id {
        Some(id) => ShownName::of(change.device_name.as_deref().unwrap_or_default(), id),
        None => ShownName {
            name: "—".into(),
            id: String::new(),
        },
    }
}

/// `None` for a kind of a later version, or one that is no change.
fn what_changed(change: &TerminalChange) -> Option<String> {
    use TerminalChangeKind::*;
    let by = done_by(change);
    // As the store says it, which something else may have written.
    let network = change.network.as_deref().map(plain_name);
    let what = match &network {
        Some(network) => format!("network {network}"),
        None => "key".into(),
    };
    Some(match change.kind {
        KeyAllowed => format!("Terminal allowed {by}"),
        Declined => format!("Request declined {by}"),
        Expired => "Request not answered in time".into(),
        Withdrawn => "Request forgotten: its code was closed or replaced".into(),
        TurnedOff => format!("Terminal turned off {by}"),
        Stopped => format!("A terminal stopped {by}"),
        NetworkAdded => format!("Network {} added {by}", network.unwrap_or_default()),
        NetworkRemoved => format!("Network {} removed {by}", network.unwrap_or_default()),
        NotAllowed => match change.more {
            Some(more) => format!("Found {} not allowed on this Mac", more_found(more)),
            None => format!("Found a {what} that was not allowed on this Mac"),
        },
        NotAllowedRemoved => format!("Removed a {what} that was not allowed on this Mac"),
        NotSaved => match network {
            Some(network) => format!("Removing network {network} was not saved at once"),
            None => "Taking Terminal away was not saved at once".into(),
        },
        NotRecorded => {
            let lost = change.more.unwrap_or_default();
            let lost = wording::counted(lost as usize, "record");
            format!("{lost} could not be written and will not be shown here")
        }
        Opened | Unknown => return None,
    })
}

/// "1 more key or network", "12 more keys and networks".
pub(crate) fn more_found(more: u64) -> String {
    wording::counted_as(
        more as usize,
        "more key or network",
        "more keys and networks",
    )
}

/// What the access said of a key once Allow of it had failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllowFailed {
    /// It was allowed all the same.
    Allowed,
    /// The host refused it.
    Refused,
    /// The reply was lost and the key was not allowed yet, though the host may still get to it.
    NotListed,
    /// The access could not be read.
    Unknown,
}
impl AllowFailed {
    pub(crate) fn text(self, error: &str) -> String {
        let error = error.trim_end_matches('.');
        match self {
            Self::Allowed => format!("The device was allowed. {error}."),
            Self::Refused => format!("Nothing was allowed. {error}."),
            Self::NotListed => {
                format!("{error}. Asked again, this Mac does not list this key as allowed.")
            }
            Self::Unknown => format!("It is not known whether the device was allowed. {error}."),
        }
    }
}

/// What a `NotSaved` note says, of a device's Terminal or of a network. The note outlives a
/// restart of the host, after which it is allowed again and nothing tries to save it.
pub(crate) fn not_saved(note: &TerminalNote) -> String {
    match note.network.as_deref().map(plain_name) {
        Some(network) => format!(
            "Removing the network {network} was not saved. If it is still listed, remove it again."
        ),
        None => {
            let device = ShownName::of(&note.device_name, &note.short_id).text();
            format!(
                "Taking Terminal away from {device} was not saved. If it is still allowed, take it away again."
            )
        }
    }
}

/// "on this Mac", "on the device itself" or "from MacBook Air (81c3f09a)".
fn done_by(change: &TerminalChange) -> String {
    match &change.by {
        None => "on this Mac".into(),
        Some(by) if change.device_id.as_ref() == Some(by) => "on the device itself".into(),
        Some(by) => {
            let name = change.by_name.as_deref().unwrap_or_default();
            format!("from {}", ShownName::of(name, by).text())
        }
    }
}

/// What a request's card asks of the human.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asks {
    /// Nothing yet but to wait these seconds, so that what the human reads on the phone is about
    /// this request. The host refuses Allow until then, whatever this clock says.
    Waiting(i64),
    Question,
    /// Another key was offered for the code: only to decline.
    Decline,
}
impl Asks {
    /// What to ask by the host's answer, received at `received_at` by this Mac's clock and
    /// `since` ago by one that setting it does not move. Only an answer ends the wait: `since`
    /// counts it down on the screen.
    pub(crate) fn of(request: &TerminalRequest, received_at: i64, since: Duration) -> Self {
        let left = (request.allow_at - received_at).min(WAIT_MS);
        match request.another_key {
            true => Self::Decline,
            false if left > 0 => {
                let left = left - since.as_millis() as i64;
                Self::Waiting((left.max(1) + 999) / 1000)
            }
            false => Self::Question,
        }
    }
    /// What the card says in place of its question, if it asks none.
    pub(crate) fn instead(self) -> Option<String> {
        match self {
            Self::Waiting(left) => Some(format!("Wait, then look at the iPhone. {left} s")),
            Self::Question => None,
            Self::Decline => Some(
                "Another device offered a key for this code. Choose Decline, then show a new code."
                    .into(),
            ),
        }
    }
    /// Allow's label and whether it can be clicked. `None` when there is no Allow.
    pub(crate) fn allow(self) -> Option<(String, bool)> {
        match self {
            Self::Waiting(left) => Some((format!("Allow in {left} s"), false)),
            Self::Question => Some(("The iPhone says that: Allow".into(), true)),
            Self::Decline => None,
        }
    }
}

/// "10 seconds", "1 minute", "3 minutes".
pub(crate) fn spelled(ms: i64) -> String {
    match ms.max(0) / 1000 {
        seconds @ 0..60 => wording::counted(seconds as usize, "second"),
        seconds => wording::counted((seconds / 60) as usize, "minute"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn terminal(id: &str, opened_at: i64, ends_at: Option<i64>) -> OpenTerminal {
        OpenTerminal {
            summary: TerminalSummary {
                terminal_id: id.into(),
                opened_at,
                attached: ends_at.is_none(),
                ends_at,
            },
            address: ends_at.is_none().then(|| "192.168.2.7".into()),
        }
    }
    pub(crate) fn device(id: &str, name: &str) -> TerminalAccessDevice {
        TerminalAccessDevice {
            device_id: id.into(),
            short_id: id.into(),
            name: name.into(),
            level: AccessLevel::Control,
            enabled: true,
            key_id: Some("3f2a91c0".repeat(8)),
            setup: None,
            sessions: vec![],
        }
    }
    pub(crate) fn access(devices: Vec<TerminalAccessDevice>) -> TerminalAccess {
        TerminalAccess {
            devices,
            networks: vec![],
            not_allowed: vec![],
            not_allowed_more: 0,
        }
    }

    #[test]
    fn the_mark_names_the_device_and_counts_several() {
        let mut phone = device("a", "Michael’s iPhone");
        let mut tablet = device("b", "Kitchen\niPad\u{202e}");
        let marked = |devices: &[&TerminalAccessDevice]| {
            let devices = devices.iter().map(|d| (*d).clone()).collect();
            let mark = mark(&open_terminals(&access(devices)))?;
            let device = mark.device.map(|device| format!(" {}", device.text()));
            Some(mark.words + &device.unwrap_or_default())
        };
        assert_eq!(marked(&[&phone, &tablet]), None);
        phone.sessions = vec![terminal("1", 10, None)];
        let one = marked(&[&phone, &tablet]);
        assert_eq!(
            one.as_deref(),
            Some("Terminal open on Michael’s iPhone (a)")
        );
        phone.sessions.push(terminal("2", 20, Some(50)));
        let two = marked(&[&phone, &tablet]);
        assert_eq!(
            two.as_deref(),
            Some("2 terminals open on Michael’s iPhone (a)")
        );
        tablet.sessions = vec![terminal("3", 15, None)];
        let three = marked(&[&phone, &tablet]);
        assert_eq!(three.as_deref(), Some("3 terminals open"));
        let open = open_terminals(&access(vec![phone, tablet.clone()]));
        let ids: Vec<_> = open.iter().map(|opened| opened.id()).collect();
        assert_eq!(ids, ["1", "3", "2"], "the oldest first");
        let one = marked(&[&tablet]);
        assert_eq!(one.as_deref(), Some("Terminal open on Kitchen iPad (b)"));
    }

    #[test]
    fn a_request_is_allowed_only_from_allow_at_on_and_never_after_another_key() {
        let mut request = TerminalRequest {
            key_id: "k".into(),
            address: "192.168.2.7".into(),
            asked_at: 0,
            allow_at: 6000,
            another_key: false,
        };
        let face = |request: &TerminalRequest, received_at, since| {
            let asks = Asks::of(request, received_at, Duration::from_millis(since));
            (asks.instead(), asks.allow())
        };
        // The last is a clock set back an hour before the answer came.
        let waiting = [
            (0, 0, 6),
            (2000, 0, 4),
            (0, 2001, 4),
            (5999, 0, 1),
            (-3_600_000, 0, 6),
        ];
        // Nor does time that passes with no answer end the wait.
        for (received_at, since, left) in waiting.into_iter().chain([(0, 60_000, 1)]) {
            let says = format!("Wait, then look at the iPhone. {left} s");
            let allow = Some((format!("Allow in {left} s"), false));
            let shown = face(&request, received_at, since);
            assert_eq!(shown, (Some(says), allow), "{received_at} {since}");
        }
        let allow = Some(("The iPhone says that: Allow".to_owned(), true));
        assert_eq!(face(&request, 6000, 0), (None, allow));
        request.another_key = true;
        for received_at in [0, 5999, 6000, 60_000] {
            let (says, allow) = face(&request, received_at, 0);
            assert!(says.unwrap().contains("Choose Decline"));
            assert_eq!(allow, None, "{received_at}");
        }
    }

    #[test]
    fn a_terminal_says_where_it_is_from_or_how_long_it_is_away() {
        let opened = |terminal| Opened {
            device_id: "a".into(),
            device: ShownName::of("iPhone", "a"),
            terminal,
        };
        let now = 1_800_000_000_000;
        let at = wording::time_of_day(wording::local(now).unwrap());
        let attached = opened(terminal("1", now, None));
        let from = format!("Opened {at} · from 192.168.2.7");
        assert_eq!(attached.detail(now), from);
        let away = |left: i64| opened(terminal("1", now, Some(now + left))).detail(now);
        let says = |rest: &str| format!("Opened {at} · away {rest}");
        assert_eq!(away(6 * MINUTE_MS), says("4 min, ends in 6 min"));
        assert_eq!(away(AWAY_LIFE_MS), says("0 min, ends in 10 min"));
        assert_eq!(away(1), says("9 min, ends in 1 min"));
        assert_eq!(away(-1), says("10 min, ending now"));
        assert_eq!(away(AWAY_LIFE_MS * 5), says("0 min, ends in 10 min"));
    }

    #[test]
    fn the_switch_needs_control_on_both_sides_and_a_key() {
        use AccessLevel::*;
        let phone = device("a", "iPhone");
        let column = |device: &TerminalAccessDevice, level| {
            Column::of(Some(&access(vec![device.clone()])), "a", level)
        };
        let on = Column::On {
            key: "key 3f2a·91c0".into(),
        };
        assert_eq!(column(&phone, Control), on);
        assert_eq!(column(&phone, ViewOnly), Column::NeedsControl);
        let mut viewer = phone.clone();
        viewer.level = ViewOnly;
        assert_eq!(column(&viewer, Control), Column::NeedsControl);
        let mut fresh = phone.clone();
        (fresh.enabled, fresh.key_id) = (false, None);
        assert_eq!(column(&fresh, Control), Column::NotSetUp);
        assert_eq!(Column::of(None, "a", Control), Column::Unknown);
        let others = access(vec![device("b", "iPad")]);
        assert_eq!(Column::of(Some(&others), "a", Control), Column::Unknown);
    }

    #[test]
    fn a_request_offers_only_its_own_unlisted_private_network() {
        let offered = |address: &str, listed: &[&str]| {
            let listed: Vec<_> = listed.iter().map(|n| n.to_string()).collect();
            networks_to_offer(address, &listed)
        };
        let both = ["192.168.2.7/32", "192.168.2.0/24"];
        assert_eq!(offered("192.168.2.7", &[]), both);
        assert_eq!(offered("192.168.2.7", &["192.168.3.0/24"]), both);
        assert!(offered("192.168.2.7", &["192.168.0.0/16"]).is_empty());
        assert!(offered("192.168.2.7", &["192.168.2.7/32"]).is_empty());
        assert_eq!(offered("100.101.7.9", &[])[0], "100.101.7.9/32");
        assert_eq!(offered("127.0.0.1", &[]), ["127.0.0.1/32"]);
        for refused in ["8.8.8.8", "100.10.7.9", "::1", "", "192.168.2.7/24"] {
            assert!(offered(refused, &[]).is_empty(), "{refused}");
        }
    }

    #[test]
    fn a_wide_network_and_this_mac_itself_are_warned_of() {
        assert_eq!(network_warning("192.168.2.0/24"), None);
        assert_eq!(network_warning("192.168.2.7/32"), None);
        let wide = network_warning("10.0.0.0/8").unwrap();
        assert_eq!(
            wide,
            "Larger than a /24: 16777216 addresses pass this check."
        );
        assert!(network_warning("192.168.2.0/23").is_some());
        assert!(
            network_warning("127.0.0.1/32")
                .unwrap()
                .contains("forwards")
        );
    }

    fn session(id: &str, opened_at: i64, end: Option<TerminalEndReason>) -> TerminalRecord {
        TerminalRecord {
            terminal_id: id.into(),
            device_id: "a".into(),
            short_id: "a".into(),
            device_name: "iPhone".into(),
            opened_at,
            closed_at: end.map(|_| opened_at + MINUTE_MS),
            reason: end,
            exit_status: None,
            bytes_in: 0,
            bytes_out: 0,
        }
    }
    fn change(at: i64, kind: TerminalChangeKind, by: Option<(&str, &str)>) -> TerminalChange {
        TerminalChange {
            at,
            kind,
            device_id: Some("a".into()),
            short_id: Some("a".into()),
            device_name: Some("iPhone".into()),
            network: None,
            more: None,
            by: by.map(|(id, _)| id.into()),
            by_short_id: by.map(|(id, _)| id.into()),
            by_name: by.map(|(_, name)| name.into()),
        }
    }
    fn ended(sessions: Vec<TerminalRecord>, changes: Vec<TerminalChange>) -> Vec<String> {
        let history = TerminalHistory { sessions, changes };
        let rows = history_rows(&history).into_iter();
        rows.map(|row| row.ended).collect()
    }

    #[test]
    fn history_says_how_each_ended_and_who_stopped_it() {
        use TerminalChangeKind::*;
        let start = 1_800_000_000_000;
        let stopped = |id, minutes: i64| {
            session(
                id,
                start + minutes * MINUTE_MS,
                Some(TerminalEndReason::Stopped),
            )
        };
        let end = |minutes: i64| start + (minutes + 1) * MINUTE_MS;
        let changes = vec![
            change(end(30) + 2, TurnedOff, Some(("b", "MacBook\nAir"))),
            change(end(20) + 1, Stopped, Some(("b", "MacBook Air"))),
            change(end(10) + 1, Stopped, None),
            change(start - 5, KeyAllowed, None),
        ];
        let sessions = vec![
            session("5", start + 40 * MINUTE_MS, None),
            session(
                "4",
                start + 30 * MINUTE_MS,
                Some(TerminalEndReason::Revoked),
            ),
            stopped("3", 20),
            stopped("2", 10),
            stopped("1", 0),
        ];
        let said = [
            "Open now",
            "Terminal turned off from MacBook Air (b)",
            "Its access was taken away",
            "Stopped from MacBook Air (b)",
            "Stopped on this Mac",
            "Stopped",
            "Terminal allowed on this Mac",
        ];
        assert_eq!(ended(sessions, changes), said);
        let own = change(end(1), TurnedOff, Some(("a", "iPhone")));
        assert_eq!(
            ended(vec![], vec![own]),
            ["Terminal turned off on the device itself"]
        );
    }

    #[test]
    fn history_shows_networks_and_what_was_not_allowed_and_nothing_it_does_not_know() {
        use TerminalChangeKind::*;
        let of = |kind, network: Option<&str>| {
            let mut change = change(1_800_000_000_000, kind, None);
            change.network = network.map(str::to_owned);
            if network.is_some() {
                (change.device_id, change.device_name) = (None, None);
            }
            change
        };
        let hostile = "10.0.0.0/8\n\u{202e}allowed";
        let changes = vec![
            of(NetworkAdded, Some("10.0.0.0/24")),
            of(NetworkRemoved, Some("10.0.0.0/24")),
            of(NotAllowed, Some(hostile)),
            of(NotAllowed, None),
            of(NotAllowedRemoved, None),
            of(Unknown, None),
            of(Opened, None),
        ];
        let said = [
            "Network 10.0.0.0/24 added on this Mac",
            "Network 10.0.0.0/24 removed on this Mac",
            "Found a network 10.0.0.0/8 allowed that was not allowed on this Mac",
            "Found a key that was not allowed on this Mac",
            "Removed a key that was not allowed on this Mac",
        ];
        assert_eq!(ended(vec![], changes.clone()), said);
        assert_eq!(device_of(&changes[0]).name, "—");
        assert_eq!(device_of(&changes[3]).text(), "iPhone (a)");
        let counted = |kind, more| {
            let mut change = of(kind, Some("x"));
            (change.network, change.more) = (None, Some(more));
            change
        };
        let more = vec![
            counted(NotAllowed, 12),
            counted(NotAllowed, 1),
            counted(NotRecorded, 3),
            of(NotSaved, None),
            of(NotSaved, Some(hostile)),
        ];
        let said = [
            "Found 12 more keys and networks not allowed on this Mac",
            "Found 1 more key or network not allowed on this Mac",
            "3 records could not be written and will not be shown here",
            "Taking Terminal away was not saved at once",
            "Removing network 10.0.0.0/8 allowed was not saved at once",
        ];
        assert_eq!(ended(vec![], more.clone()), said);
        assert_eq!(device_of(&more[0]).text(), "—");
    }

    #[test]
    fn a_terminal_opened_long_ago_that_ended_is_listed() {
        let long = session("1", 0, Some(TerminalEndReason::Exited));
        assert_eq!(ended(vec![long], vec![]), ["The shell exited"]);
    }

    /// What this app says of terminals is in these files, up to their tests, and in the Inbox.
    fn every_string() -> Vec<String> {
        let files = [
            include_str!("terminal_words.rs"),
            include_str!("terminal_access.rs"),
            include_str!("terminal_mark.rs"),
            include_str!("settings/terminal.rs"),
        ];
        let inbox = include_str!("inbox.rs").split("fn terminal_text").nth(1);
        let inbox = inbox.unwrap().split("\n}\n").next().unwrap();
        let code = files.map(|file| file.split("#[cfg(test)]").next().unwrap());
        (code.into_iter().chain([inbox]))
            .flat_map(str::lines)
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .map(str::to_lowercase)
            .collect()
    }

    #[test]
    fn no_sentence_says_who_cannot_see_a_session_or_that_it_is_kept() {
        let said = every_string();
        assert!(said.len() > 100, "{} strings were read", said.len());
        let not_recorded = "wiffletree does not record what was typed or shown.";
        for said in &said {
            for word in ["agent", "private", "secure", "secret", "encrypt", "nobody"] {
                assert!(!said.contains(word), "{said}");
            }
            let rest = said.replace(not_recorded, "");
            assert!(!rest.contains("typed"), "{said}");
        }
        assert!(said.iter().any(|said| said.contains(not_recorded)));
    }
}
