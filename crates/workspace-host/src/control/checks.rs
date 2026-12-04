//! Which connections are checked, in memory only: one of each device, for five minutes from its
//! signature, which nothing extends.
use crate::remote::nonce::NonceSlot;
use anyhow::Result;
use std::{collections::HashMap, time::Duration};
use workspace_core::face_id::{NONCE_BYTES, same_bytes};

/// How long after the host verified a signature the device is checked.
pub(crate) const LIFE: Duration = Duration::from_secs(5 * 60);

struct Check {
    /// The one connection that is checked. A token moves it to another.
    connection: Option<u64>,
    token: Vec<u8>,
    until: Duration,
}

/// Says which of a device's revocations had been when something was decided.
pub(crate) type Revocations = u64;

#[derive(Default)]
pub(crate) struct Checks {
    /// By device.
    of: HashMap<String, Check>,
    /// Each connection's slot, with its device.
    nonces: HashMap<u64, (String, NonceSlot)>,
    /// How often each device's access was taken away, and every device's.
    revoked: HashMap<String, Revocations>,
    all_revoked: Revocations,
}
impl Checks {
    /// A new nonce for the connection, in place of one not yet spent.
    pub(crate) fn issue_nonce(
        &mut self,
        connection: u64,
        device: &str,
        now: Duration,
    ) -> Result<Vec<u8>> {
        let (_, slot) = (self.nonces.entry(connection))
            .or_insert_with(|| (device.into(), NonceSlot::default()));
        slot.issue(now)
    }
    /// Spends the connection's nonce, whatever was given, and says whether that was it, still
    /// alive.
    pub(crate) fn spend_nonce(&mut self, connection: u64, given: &[u8], now: Duration) -> bool {
        let slot = self.nonces.remove(&connection);
        slot.is_some_and(|(_, slot)| slot.spend(given, now))
    }
    /// The connection, and no other of its device, is checked from now. Returns the token.
    pub(crate) fn begin(
        &mut self,
        connection: u64,
        device: &str,
        now: Duration,
    ) -> Result<Vec<u8>> {
        let token = crate::remote::random_bytes(NONCE_BYTES)?;
        let check = Check {
            connection: Some(connection),
            token: token.clone(),
            until: now + LIFE,
        };
        self.of.insert(device.into(), check);
        Ok(token)
    }
    /// Moves the device's check to the connection that has its token, and returns what is left.
    pub(crate) fn resume(
        &mut self,
        connection: u64,
        device: &str,
        token: &[u8],
        now: Duration,
    ) -> Option<Duration> {
        let check = (self.of.get_mut(device))
            .filter(|check| now < check.until && same_bytes(token, &check.token))?;
        check.connection = Some(connection);
        Some(check.until - now)
    }
    /// What is left of the connection's check.
    pub(crate) fn left(&self, connection: u64, device: &str, now: Duration) -> Option<Duration> {
        let check = self.of.get(device)?;
        let checked = check.connection == Some(connection) && now < check.until;
        checked.then(|| check.until - now)
    }
    /// What is left of the check of whichever connection of the device is checked.
    pub(crate) fn left_of(&self, device: &str, now: Duration) -> Option<Duration> {
        let connection = self.of.get(device)?.connection?;
        self.left(connection, device, now)
    }
    /// Ends the device's check, token and nonces, and says whether it had a check.
    pub(crate) fn end(&mut self, device: &str) -> bool {
        self.nonces.retain(|_, (of, _)| of != device);
        *self.revoked.entry(device.into()).or_default() += 1;
        self.of.remove(device).is_some()
    }
    /// Ends every device's.
    pub(crate) fn end_all(&mut self) {
        self.nonces.clear();
        self.of.clear();
        self.revoke_all();
    }
    /// Counts as taken from every device what it gave and still waits. No check ends.
    pub(crate) fn revoke_all(&mut self) {
        self.all_revoked += 1;
    }
    /// A number that rises whenever the device's access is taken away.
    pub(crate) fn revocations(&self, device: &str) -> Revocations {
        self.all_revoked + self.revoked.get(device).copied().unwrap_or_default()
    }
    /// The connection closed. Its device may resume on another.
    pub(crate) fn closed(&mut self, connection: u64) {
        self.nonces.remove(&connection);
        for check in self.of.values_mut() {
            check.connection = check.connection.filter(|checked| *checked != connection);
        }
    }
    /// Forgets what is past its time.
    pub(crate) fn expire(&mut self, now: Duration) {
        self.of.retain(|_, check| now < check.until);
    }
}
