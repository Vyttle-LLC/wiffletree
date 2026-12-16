//! Which connections the host keeps. Each counts against the peer behind it, and every peer has
//! a share. A connection that enters a stage over its peer's share takes the place of that peer's
//! oldest there, and one that enters a full stage takes that of the oldest of the peer holding
//! most. Age counts from when it was accepted, so with as many peers as places, one that moves to
//! its next stage may itself be the oldest. A new one is refused only while too many are ending.
use std::{
    collections::HashMap,
    net::{IpAddr, Shutdown, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// The stage a connection is in, with the peer it counts against. A connection whose device has
/// not passed the challenge counts only against its address, whatever device it names, so it
/// never takes a place from one whose device has.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Holder {
    /// Until the TLS handshake ends.
    Arriving(IpAddr),
    /// Until the challenge, or the pairing exchange, ends.
    Answering(IpAddr),
    /// A device that passed the challenge.
    Device(String),
}
impl Holder {
    /// The most connections one holder may have in its stage, and all holders together.
    fn limits(&self) -> (usize, usize) {
        match self {
            Self::Arriving(_) | Self::Answering(_) => (16, 24),
            Self::Device(_) => (8, 48),
        }
    }
    fn same_stage(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}
/// The most connections told to close and still ending, for one address and for all together. Over
/// either, a new connection is refused, so a peer whose connections end slowly takes none of the
/// stages' places and holds up only itself.
const MAX_ENDING: (usize, usize) = (24, 48);

/// An open remote connection.
///
/// Nothing may be decided by `device`: it is set before the device's signature is checked, so
/// any peer can set it. It only finds what to close when that device is changed or removed.
/// `holder` is what tells a device that passed the challenge.
pub(super) struct Open {
    pub(super) device: Option<String>,
    holder: Holder,
    address: IpAddr,
    stream: Arc<TcpStream>,
    closing: bool,
    /// Set as it is told to close, whatever for, so the actor runs nothing more of it that would
    /// attach a terminal. Its own end sets it too, which takes it no place here.
    pub(super) closed: Arc<AtomicBool>,
}
impl Open {
    /// The device that passed the challenge on it, if one has.
    pub(super) fn signed_in(&self) -> Option<&str> {
        match &self.holder {
            Holder::Device(device) => Some(device),
            Holder::Arriving(_) | Holder::Answering(_) => None,
        }
    }
    pub(super) fn close(&mut self) {
        self.closing = true;
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[derive(Default)]
pub(super) struct Slots(HashMap<u64, Open>);
impl Slots {
    /// Adds a connection just accepted, unless too many are still ending; whether it did. Ids
    /// rise, so a lower one is older.
    pub(super) fn add(&mut self, id: u64, address: IpAddr, stream: Arc<TcpStream>) -> bool {
        let ending = || self.0.values().filter(|open| open.closing);
        let its = ending().filter(|open| open.address == address).count();
        if its >= MAX_ENDING.0 || ending().count() >= MAX_ENDING.1 {
            return false;
        }
        let holder = Holder::Arriving(address);
        self.0.insert(
            id,
            Open {
                device: None,
                holder: holder.clone(),
                address,
                stream,
                closing: false,
                closed: Arc::default(),
            },
        );
        self.make_room(&holder);
        true
    }
    /// Moves a connection to its next stage; `false` when it was told to close.
    pub(super) fn advance(&mut self, id: u64, holder: Holder) -> bool {
        match self.0.get_mut(&id) {
            Some(open) if !open.closing => open.holder = holder.clone(),
            _ => return false,
        }
        self.make_room(&holder);
        // With as many peers as places, the one just moved may be the oldest.
        self.is_open(id)
    }
    pub(super) fn is_open(&self, id: u64) -> bool {
        self.0.get(&id).is_some_and(|open| !open.closing)
    }
    pub(super) fn remove(&mut self, id: u64) {
        self.0.remove(&id);
    }
    pub(super) fn get_mut(&mut self, id: u64) -> Option<&mut Open> {
        self.0.get_mut(&id)
    }
    pub(super) fn values(&self) -> impl Iterator<Item = &Open> {
        self.0.values()
    }
    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut Open> {
        self.0.values_mut()
    }
    /// Closes one connection of `holder`'s stage when the newest put it over a limit.
    fn make_room(&mut self, holder: &Holder) {
        let mut oldest: HashMap<&Holder, (usize, u64)> = HashMap::new();
        for (id, open) in &self.0 {
            if !open.closing && open.holder.same_stage(holder) {
                let (count, first) = oldest.entry(&open.holder).or_insert((0, *id));
                *count += 1;
                *first = (*first).min(*id);
            }
        }
        let (share, all) = holder.limits();
        let held: usize = oldest.values().map(|(count, _)| count).sum();
        let closed = if oldest.get(holder).is_some_and(|(count, _)| *count > share) {
            oldest.get(holder)
        } else if held > all {
            oldest
                .values()
                .max_by_key(|(count, first)| (*count, std::cmp::Reverse(*first)))
        } else {
            None
        };
        if let Some((_, id)) = closed.copied()
            && let Some(open) = self.0.get_mut(&id)
        {
            open.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    struct Peers {
        slots: Slots,
        stream: Arc<TcpStream>,
        next: u64,
    }
    impl Peers {
        fn new() -> Self {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            Self {
                slots: Slots::default(),
                stream: Arc::new(stream),
                next: 0,
            }
        }
        fn add(&mut self, address: u8) -> u64 {
            self.next += 1;
            let address = Ipv4Addr::new(192, 168, 1, address).into();
            assert!(self.slots.add(self.next, address, self.stream.clone()));
            self.next
        }
        /// Every connection told to close has ended.
        fn end(&mut self) {
            self.slots.0.retain(|_, open| !open.closing);
        }
        fn device(&mut self, address: u8, name: &str) -> u64 {
            let id = self.add(address);
            assert!(self.slots.advance(id, Holder::Device(name.into())));
            id
        }
        fn open(&self) -> usize {
            self.slots.values().filter(|open| !open.closing).count()
        }
    }

    #[test]
    fn a_peer_keeps_its_share_and_its_newest_connections() {
        let mut peers = Peers::new();
        let ids: Vec<u64> = (0..20).map(|_| peers.add(1)).collect();
        assert_eq!(peers.open(), 16);
        assert!(!peers.slots.is_open(ids[0]));
        assert!(peers.slots.is_open(ids[19]));
    }

    #[test]
    fn another_peer_is_admitted_and_kept_while_one_holds_its_share() {
        let mut peers = Peers::new();
        for _ in 0..20 {
            peers.add(1);
        }
        let other = peers.add(2);
        for address in 3..30 {
            peers.add(address);
            peers.add(1);
            peers.end();
        }
        assert_eq!(peers.open(), 24);
        assert!(peers.slots.values().any(|open| !open.closing
            && open.holder == Holder::Arriving(Ipv4Addr::new(192, 168, 1, 1).into())));
        // With more peers than places, the oldest of those that hold one goes.
        assert!(!peers.slots.is_open(other));
        let newest = peers.add(40);
        assert!(peers.slots.is_open(newest));
    }

    #[test]
    fn connections_still_ending_hold_up_only_their_own_address() {
        let mut peers = Peers::new();
        for _ in 0..16 + MAX_ENDING.0 {
            peers.add(1);
        }
        let address = Ipv4Addr::new(192, 168, 1, 1).into();
        assert!(!peers.slots.add(1000, address, peers.stream.clone()));
        let other = peers.add(2);
        assert!(peers.slots.is_open(other));
        peers.end();
        assert!(peers.slots.add(1001, address, peers.stream.clone()));
    }

    #[test]
    fn a_full_stage_takes_its_place_from_the_peer_with_most() {
        let mut peers = Peers::new();
        let others: Vec<u64> = (2..10).map(|address| peers.add(address)).collect();
        for _ in 0..40 {
            peers.add(1);
            peers.end();
        }
        let last = peers.add(20);
        assert!(others.iter().all(|id| peers.slots.is_open(*id)));
        assert!(peers.slots.is_open(last));
    }

    #[test]
    fn a_device_that_passed_the_challenge_is_not_closed_for_one_that_has_not() {
        let mut peers = Peers::new();
        let device = peers.device(1, "a");
        for _ in 0..40 {
            peers.end();
            let id = peers.add(1);
            peers.slots.get_mut(id).unwrap().device = Some("a".into());
            let address = Ipv4Addr::new(192, 168, 1, 1).into();
            peers.slots.advance(id, Holder::Answering(address));
            peers.add(1);
        }
        assert!(peers.slots.is_open(device));
    }

    #[test]
    fn a_device_keeps_its_share_whatever_another_device_opens() {
        let mut peers = Peers::new();
        let one = peers.device(1, "a");
        for _ in 0..100 {
            peers.device(1, "b");
            peers.end();
        }
        assert!(peers.slots.is_open(one));
        // Devices that share an address each have their own share.
        for n in 0..30 {
            peers.device(1, &format!("shared {n}"));
        }
        assert_eq!(peers.open(), 1 + 8 + 30);
    }
}
