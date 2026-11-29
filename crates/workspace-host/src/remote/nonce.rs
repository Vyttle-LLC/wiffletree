//! A nonce for one signature on one connection.
use anyhow::Result;
use std::{sync::Mutex, time::Duration};
use workspace_core::face_id::{NONCE_BYTES, same_bytes};

const LIFE: Duration = Duration::from_secs(60);

/// The one nonce a connection holds, which goes with the connection.
#[derive(Default)]
pub(crate) struct NonceSlot(Mutex<Option<(Vec<u8>, Duration)>>);
impl NonceSlot {
    /// A new nonce, in place of one not yet spent.
    pub(crate) fn issue(&self, now: Duration) -> Result<Vec<u8>> {
        let nonce = super::random_bytes(NONCE_BYTES)?;
        *self.slot() = Some((nonce.clone(), now + LIFE));
        Ok(nonce)
    }
    /// Spends the nonce, whatever was given, and says whether that was it, still alive.
    pub(crate) fn spend(&self, given: &[u8], now: Duration) -> bool {
        let spent = self.slot().take();
        spent.is_some_and(|(nonce, until)| now < until && same_bytes(given, &nonce))
    }
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<(Vec<u8>, Duration)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_is_good_for_one_attempt_within_its_life() {
        let (slot, at) = (NonceSlot::default(), Duration::from_secs(1000));
        let nonce = slot.issue(at).unwrap();
        assert!(slot.spend(&nonce, at + LIFE - Duration::from_millis(1)));
        assert!(!slot.spend(&nonce, at), "it is spent");
        let nonce = slot.issue(at).unwrap();
        assert!(!slot.spend(&nonce, at + LIFE), "it has expired");
        let nonce = slot.issue(at).unwrap();
        assert!(!slot.spend(b"another", at));
        assert!(!slot.spend(&nonce, at), "a failed attempt spends it too");
        let first = slot.issue(at).unwrap();
        let second = slot.issue(at).unwrap();
        assert!(!slot.spend(&first, at), "one at a time");
        assert!(!slot.spend(&second, at));
    }
}
