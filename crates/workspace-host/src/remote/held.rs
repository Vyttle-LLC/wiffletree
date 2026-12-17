//! What the host holds for a device until the device collects it: a bound for each connection,
//! and one for the device's connections together.
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

/// The most one connection holds of replies the device has not collected. It fits the largest, a
/// `ReadFile` of `MAX_ATTACHMENT_BYTES` in base64 (about 67 MiB), with room for others beside it.
pub(super) const REPLY_BYTES: usize = 96 << 20;
/// The most a device's connections hold together.
const DEVICE_BYTES: usize = 128 << 20;
/// What a device may leave uncollected on a connection for as long as it likes. Over it, the
/// connection's next request whose reply can be large waits, and the device must keep collecting.
pub(super) const IDLE_BYTES: usize = 4 << 20;
/// Over this on all its connections, the device's next request whose reply can be large waits, so
/// the largest fits with room for others beside it.
const DEVICE_WAITS_BYTES: usize = 48 << 20;

/// The most requests whose reply can be large that wait for a device's turn.
pub(super) const MAX_WAITING: usize = 32;
const BUSY: &str = "Many file requests from this device are waiting. Ask again in a moment.";
const CLOSED: &str = "The connection closed";

/// The devices that have something held, by id.
pub(super) struct Devices {
    devices: Mutex<HashMap<String, Weak<Device>>>,
    turn: Duration,
}
impl Devices {
    /// Devices of which a request with a large reply keeps the turn for `turn` at most.
    pub(super) fn new(turn: Duration) -> Self {
        Self {
            devices: Mutex::default(),
            turn,
        }
    }
    /// The share of a connection of `device`, until it is closed.
    pub(super) fn open(&self, device: &str, connection: u64) -> Share {
        let mut devices = self.devices.lock().unwrap_or_else(PoisonError::into_inner);
        devices.retain(|_, device| device.strong_count() > 0);
        let shared = (devices.get(device).and_then(Weak::upgrade)).unwrap_or_else(|| {
            Arc::new(Device {
                held: Mutex::default(),
                room: Condvar::new(),
                turn: self.turn,
            })
        });
        devices.insert(device.into(), Arc::downgrade(&shared));
        shared.held().connections.insert(connection, 0);
        Share {
            device: shared,
            connection,
        }
    }
}

struct Device {
    held: Mutex<Held>,
    room: Condvar,
    turn: Duration,
}
#[derive(Default)]
struct Held {
    /// What each open connection holds.
    connections: HashMap<u64, usize>,
    /// The turn of the request whose reply can be large that is being answered, and when it
    /// began.
    turn: Option<(u64, Instant)>,
    /// How many turns there have been.
    turns: u64,
    /// The requests that wait for a turn.
    waiting: usize,
}
impl Held {
    fn all(&self) -> usize {
        self.connections.values().sum()
    }
}
impl Device {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One connection's part of what is held for its device.
pub(super) struct Share {
    device: Arc<Device>,
    connection: u64,
}
impl Share {
    pub(super) fn bytes(&self) -> usize {
        let held = self.device.held();
        held.connections.get(&self.connection).copied().unwrap_or(0)
    }
    /// Counts `bytes`, unless that passes what the connection or the device may hold.
    pub(super) fn reserve(&self, bytes: usize) -> bool {
        let mut held = self.device.held();
        let all = held.all();
        match held.connections.get_mut(&self.connection) {
            Some(own) if *own + bytes <= REPLY_BYTES && all + bytes <= DEVICE_BYTES => {
                *own += bytes;
                true
            }
            _ => false,
        }
    }
    /// Counts `bytes`, whatever is held.
    pub(super) fn add(&self, bytes: usize) {
        if let Some(own) = self.device.held().connections.get_mut(&self.connection) {
            *own += bytes;
        }
    }
    /// The network took `bytes`.
    pub(super) fn release(&self, bytes: usize) {
        if let Some(own) = self.device.held().connections.get_mut(&self.connection) {
            *own -= bytes;
        }
        self.device.room.notify_all();
    }
    /// The connection closed and holds nothing: its part is the device's again, and its waits end.
    pub(super) fn close(&self) {
        self.device.held().connections.remove(&self.connection);
        self.device.room.notify_all();
    }
    /// Waits for the device's turn to have a request with a large reply answered, or says why
    /// there is none. A turn passes on after its time, and the request it was for runs on. One
    /// that waits for the device to collect what it holds waits that long at most.
    pub(super) fn begin_large(&self) -> Result<Large, &'static str> {
        let device = &self.device;
        let mut held = device.held();
        if held.waiting >= MAX_WAITING {
            return Err(BUSY);
        }
        held.waiting += 1;
        let until = Instant::now() + device.turn;
        let begun = loop {
            let Some(own) = held.connections.get(&self.connection) else {
                break Err(CLOSED);
            };
            let full = *own > IDLE_BYTES || held.all() > DEVICE_WAITS_BYTES;
            let left = (held.turn)
                .map(|(_, began)| device.turn.saturating_sub(began.elapsed()))
                .unwrap_or_default();
            if !full && left.is_zero() {
                break Ok(());
            }
            let full_for = until.saturating_duration_since(Instant::now());
            if full && full_for.is_zero() {
                break Err(BUSY);
            }
            let limit = if full { full_for } else { left };
            let waited = device.room.wait_timeout(held, limit);
            held = waited.unwrap_or_else(PoisonError::into_inner).0;
        };
        held.waiting -= 1;
        begun?;
        held.turns += 1;
        let turn = held.turns;
        held.turn = Some((turn, Instant::now()));
        drop(held);
        Ok(Large {
            device: device.clone(),
            turn,
        })
    }
}
/// A connection that ends without closing its part, as by a panic, gives it back too.
impl Drop for Share {
    fn drop(&mut self) {
        self.close();
    }
}

/// A large reply is being made; dropped once its size is counted, however that ends. A connection
/// that closes meanwhile does not end it, and a turn that passed on is no longer its own.
pub(super) struct Large {
    device: Arc<Device>,
    turn: u64,
}
impl Drop for Large {
    fn drop(&mut self) {
        let mut held = self.device.held();
        if held.turn.is_some_and(|(turn, _)| turn == self.turn) {
            held.turn = None;
        }
        drop(held);
        self.device.room.notify_all();
    }
}

#[cfg(test)]
impl Share {
    /// Waits until a request has had the device's turn.
    pub(super) fn until_begun(&self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.device.held().turns == 0 {
            assert!(Instant::now() < deadline, "no request had a turn");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Waits until `count` requests wait for the device's turn.
    pub(super) fn until_waiting(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.device.held().waiting != count {
            assert!(Instant::now() < deadline, "{count} requests never waited");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A turn no test outlives, so only what the test does ends a wait.
    const LONG: Duration = Duration::from_secs(3600);
    const DEADLINE: Duration = Duration::from_secs(60);

    #[test]
    fn a_devices_connections_together_hold_what_the_device_may_and_another_device_its_own() {
        let devices = Devices::new(LONG);
        let (one, two) = (devices.open("a", 1), devices.open("a", 2));
        let other = devices.open("b", 3);
        assert!(one.reserve(REPLY_BYTES));
        assert!(!two.reserve(DEVICE_BYTES - REPLY_BYTES + 1));
        assert!(two.reserve(DEVICE_BYTES - REPLY_BYTES));
        assert!(!two.reserve(1));
        assert!(other.reserve(REPLY_BYTES));
        // What is collected, or held by a connection that closes, is room again.
        two.release(1);
        assert!(two.reserve(1));
        one.close();
        assert!(!one.reserve(1), "a closed connection holds nothing");
        assert!(two.reserve(1));
    }

    #[test]
    fn a_connection_holds_no_more_than_its_own_bound() {
        let share = Devices::new(LONG).open("a", 1);
        assert!(share.reserve(REPLY_BYTES));
        assert!(!share.reserve(1));
        share.release(1);
        assert!(share.reserve(1));
    }

    /// Asks for `share`'s turn on a thread of its own, which keeps it until it is answered.
    fn begins(share: &Arc<Share>) -> mpsc::Receiver<Result<Large, &'static str>> {
        let (begun, turn) = mpsc::channel();
        let share = share.clone();
        std::thread::spawn(move || begun.send(share.begin_large()));
        turn
    }
    fn opened(devices: &Devices, device: &str, connection: u64) -> Arc<Share> {
        Arc::new(devices.open(device, connection))
    }

    #[test]
    fn a_devices_large_replies_are_made_one_at_a_time() {
        let devices = Devices::new(LONG);
        let (one, two) = (opened(&devices, "a", 1), opened(&devices, "a", 2));
        let making = one.begin_large().unwrap();
        let turn = begins(&two);
        two.until_waiting(1);
        assert!(turn.try_recv().is_err());
        assert!(
            devices.open("b", 3).begin_large().is_ok(),
            "another device's turn"
        );
        drop(making);
        assert!(turn.recv_timeout(DEADLINE).unwrap().is_ok());
    }

    #[test]
    fn a_turn_passes_on_after_its_time_and_is_then_the_next_ones() {
        let turn = Duration::from_millis(200);
        let devices = Devices::new(turn);
        let one = opened(&devices, "a", 1);
        let began = Instant::now();
        let outlived = one.begin_large().unwrap();
        // It passes on whether or not its connection is still open.
        one.close();
        let two = opened(&devices, "a", 2);
        let next = begins(&two).recv_timeout(DEADLINE).unwrap().unwrap();
        assert!(began.elapsed() >= turn);
        drop(outlived);
        assert!(two.device.held().turn.is_some(), "the next one's turn");
        drop(next);
        assert!(two.device.held().turn.is_none());
    }

    #[test]
    fn a_turn_ends_with_its_request() {
        let devices = Devices::new(LONG);
        let one = opened(&devices, "a", 1);
        drop(one.begin_large().unwrap());
        assert!(one.device.held().turn.is_none());
        // Also when its connection closed first.
        let making = one.begin_large().unwrap();
        one.close();
        drop(making);
        assert!(one.device.held().turn.is_none());
    }

    #[test]
    fn a_request_past_those_that_may_wait_is_told_so_and_waits_for_none() {
        let devices = Devices::new(LONG);
        let share = opened(&devices, "a", 1);
        let making = share.begin_large().unwrap();
        let waiting: Vec<_> = (0..MAX_WAITING)
            .map(|_| share.clone())
            .map(|share| std::thread::spawn(move || share.begin_large().is_ok()))
            .collect();
        share.until_waiting(MAX_WAITING);
        assert!(matches!(share.begin_large(), Err(BUSY)));
        drop(making);
        // Each takes its turn and gives it back as it is dropped.
        assert!(waiting.into_iter().all(|turn| turn.join().unwrap()));
        assert!(share.begin_large().is_ok());
    }

    #[test]
    fn a_large_reply_waits_until_the_device_has_collected_enough() {
        let devices = Devices::new(LONG);
        let (one, two) = (opened(&devices, "a", 1), opened(&devices, "a", 2));
        assert!(one.reserve(DEVICE_WAITS_BYTES + 1));
        let turn = begins(&two);
        two.until_waiting(1);
        assert!(turn.try_recv().is_err());
        one.release(1);
        assert!(turn.recv_timeout(DEADLINE).unwrap().is_ok());
    }

    #[test]
    fn a_large_reply_waits_for_what_is_held_to_be_collected_for_a_turn_at_most() {
        let turn = Duration::from_millis(200);
        let share = opened(&Devices::new(turn), "a", 1);
        assert!(share.reserve(IDLE_BYTES + 1));
        let began = Instant::now();
        let waited = begins(&share).recv_timeout(DEADLINE).unwrap();
        assert!(matches!(waited, Err(BUSY)));
        assert!(began.elapsed() >= turn);
        assert_eq!(share.device.held().waiting, 0);
    }

    #[test]
    fn a_large_reply_waits_for_its_own_connection_and_ends_with_it() {
        let devices = Devices::new(LONG);
        let share = opened(&devices, "a", 1);
        assert!(share.reserve(IDLE_BYTES + 1));
        let turn = begins(&share);
        share.until_waiting(1);
        assert!(turn.try_recv().is_err());
        share.close();
        let ended = turn.recv_timeout(DEADLINE).unwrap();
        assert!(matches!(ended, Err(CLOSED)));
        assert_eq!(share.device.held().waiting, 0);
    }
}
