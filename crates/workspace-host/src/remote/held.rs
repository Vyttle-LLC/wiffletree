//! What the host holds for a device until the device collects it: a bound for each connection,
//! and one for the device's connections together.
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak},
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

/// The devices that have something held, by id.
#[derive(Default)]
pub(super) struct Devices(Mutex<HashMap<String, Weak<Device>>>);
impl Devices {
    /// The share of a connection of `device`, until it is closed.
    pub(super) fn open(&self, device: &str, connection: u64) -> Share {
        let mut devices = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        devices.retain(|_, device| device.strong_count() > 0);
        let shared = (devices.get(device).and_then(Weak::upgrade)).unwrap_or_default();
        devices.insert(device.into(), Arc::downgrade(&shared));
        shared.held().connections.insert(connection, 0);
        Share {
            device: shared,
            connection,
        }
    }
}

#[derive(Default)]
struct Device {
    held: Mutex<Held>,
    room: Condvar,
}
#[derive(Default)]
struct Held {
    /// What each open connection holds.
    connections: HashMap<u64, usize>,
    /// A request whose reply can be large is being answered.
    large: bool,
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
    /// Waits for the device's turn to have a request with a large reply answered; `None` once
    /// the connection has closed.
    pub(super) fn begin_large(&self) -> Option<Large> {
        let waits = |held: &mut Held| {
            let all = held.all();
            (held.connections.get(&self.connection))
                .is_some_and(|own| held.large || *own > IDLE_BYTES || all > DEVICE_WAITS_BYTES)
        };
        let held = self.device.room.wait_while(self.device.held(), waits);
        let mut held = held.unwrap_or_else(PoisonError::into_inner);
        if !held.connections.contains_key(&self.connection) {
            return None;
        }
        held.large = true;
        drop(held);
        Some(Large(self.device.clone()))
    }
}
/// A connection that ends without closing its part, as by a panic, gives it back too.
impl Drop for Share {
    fn drop(&mut self) {
        self.close();
    }
}

/// A large reply is being made; dropped once its size is counted, however that ends. A connection
/// that closes meanwhile does not end it.
pub(super) struct Large(Arc<Device>);
impl Drop for Large {
    fn drop(&mut self) {
        self.0.held().large = false;
        self.0.room.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn a_devices_connections_together_hold_what_the_device_may_and_another_device_its_own() {
        let devices = Devices::default();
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
        let share = Devices::default().open("a", 1);
        assert!(share.reserve(REPLY_BYTES));
        assert!(!share.reserve(1));
        share.release(1);
        assert!(share.reserve(1));
    }

    /// Whether `share` gets its turn soon.
    fn begins(share: Share) -> (bool, mpsc::Receiver<bool>) {
        let (begun, turn) = mpsc::channel();
        std::thread::spawn(move || begun.send(share.begin_large().is_some()));
        match turn.recv_timeout(Duration::from_millis(100)) {
            Ok(began) => (began, turn),
            Err(_) => (false, turn),
        }
    }

    #[test]
    fn a_devices_large_replies_are_made_one_at_a_time() {
        let devices = Devices::default();
        let one = devices.open("a", 1);
        let making = one.begin_large().unwrap();
        let (began, turn) = begins(devices.open("a", 2));
        assert!(!began);
        assert!(begins(devices.open("b", 3)).0, "another device's turn");
        // One still being made goes on when its connection closes.
        one.close();
        assert!(turn.recv_timeout(Duration::from_millis(100)).is_err());
        drop(making);
        assert!(turn.recv().unwrap());
    }

    #[test]
    fn a_large_reply_waits_until_the_device_has_collected_enough() {
        let devices = Devices::default();
        let one = devices.open("a", 1);
        assert!(one.reserve(DEVICE_WAITS_BYTES + 1));
        let (began, turn) = begins(devices.open("a", 2));
        assert!(!began);
        one.release(1);
        assert!(turn.recv().unwrap());
    }

    #[test]
    fn a_large_reply_waits_for_its_own_connection_and_ends_with_it() {
        let devices = Devices::default();
        let share = devices.open("a", 1);
        assert!(share.reserve(IDLE_BYTES + 1));
        let ended = devices.open("a", 1);
        ended.add(IDLE_BYTES + 1);
        let (began, turn) = begins(ended);
        assert!(!began);
        share.close();
        assert!(!turn.recv().unwrap(), "the connection closed");
    }
}
