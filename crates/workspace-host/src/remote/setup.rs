//! Setting a device's Face ID key up: the host shows a one-time secret as a QR code, and the
//! device proves it scanned that code with an HMAC over the key it offers. Held in memory only.
use anyhow::{Result, ensure};
use std::{collections::HashMap, net::Ipv4Addr, time::Duration};
use workspace_core::{face_id, pairing};

const SECRET_BYTES: usize = 16;
pub(crate) const CODE_LIFE: Duration = Duration::from_secs(2 * 60);
pub(crate) const ANSWER_LIFE: Duration = Duration::from_secs(10 * 60);
/// How old a request must be to be allowed: what a device shows is at most 5 seconds old.
pub(crate) const SETTLE: Duration = Duration::from_secs(6);

/// Each device's setup, for one use of Face ID, whose proofs carry its label.
pub(crate) struct Setups {
    label: &'static str,
    of: HashMap<String, Setup>,
}

/// A code shown, until it is voided, forgotten or answered: the secret is kept even once spent,
/// to tell a right proof from a wrong one.
pub(crate) struct Setup {
    secret: Vec<u8>,
    pub(crate) shown_at: Duration,
    pub(crate) request: Option<Request>,
}
pub(crate) struct Request {
    pub(crate) public_key: Vec<u8>,
    pub(crate) address: Ipv4Addr,
    pub(crate) asked_at: Duration,
    /// Another key came with a right proof.
    pub(crate) another_key: bool,
}
impl Request {
    pub(crate) fn allow_at(&self) -> Duration {
        self.asked_at + SETTLE
    }
}
impl Setup {
    /// When the code, or the request once there is one, is forgotten.
    pub(crate) fn expires_at(&self) -> Duration {
        match &self.request {
            Some(request) => request.asked_at + ANSWER_LIFE,
            None => self.shown_at + CODE_LIFE,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Offered {
    /// The proof was right, and this is the key of the request.
    Waiting,
    AlreadyUsed,
    Wrong,
}

impl Setups {
    pub(crate) fn new(label: &'static str) -> Self {
        Self {
            label,
            of: HashMap::new(),
        }
    }
    /// A new secret for the device, in place of the last with any request made with it.
    pub(crate) fn open(&mut self, device: &str, now: Duration) -> Result<Vec<u8>> {
        let secret = super::random_bytes(SECRET_BYTES)?;
        let setup = Setup {
            secret: secret.clone(),
            shown_at: now,
            request: None,
        };
        self.of.insert(device.into(), setup);
        Ok(secret)
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.of.is_empty()
    }
    pub(crate) fn get(&self, device: &str) -> Option<&Setup> {
        self.of.get(device)
    }
    /// Forgets the device's code and any request, and returns them if they had not expired.
    pub(crate) fn forget(&mut self, device: &str, now: Duration) -> Option<Setup> {
        (self.of.remove(device)).filter(|setup| now < setup.expires_at())
    }
    /// Forgets every code and request, and returns the devices whose request had not expired.
    pub(crate) fn forget_all(&mut self, now: Duration) -> Vec<String> {
        (self.of.drain())
            .filter(|(_, setup)| setup.request.is_some() && now < setup.expires_at())
            .map(|(device, _)| device)
            .collect()
    }
    /// Forgets what is past its time, and returns the devices that had a request.
    pub(crate) fn expire(&mut self, now: Duration) -> Vec<String> {
        let mut expired = vec![];
        self.of.retain(|device, setup| {
            let alive = now < setup.expires_at();
            if !alive && setup.request.is_some() {
                expired.push(device.clone());
            }
            alive
        });
        expired
    }
    /// Whether the device proves it scanned the code it was shown, with a key that can be one.
    pub(crate) fn proves(
        &self,
        host_id: &str,
        device: &str,
        public_key: &[u8],
        proof: &[u8],
        now: Duration,
    ) -> bool {
        let Some(setup) = (self.of.get(device)).filter(|setup| now < setup.expires_at()) else {
            return false;
        };
        let message = face_id::setup_message(self.label, public_key, host_id, device);
        message.is_ok_and(|message| face_id::setup_proves(&setup.secret, &message, proof))
            && pairing::is_public_key(public_key)
    }
    /// A key the device offers from `address`. A wrong proof changes nothing.
    pub(crate) fn offer(
        &mut self,
        host_id: &str,
        device: &str,
        public_key: &[u8],
        proof: &[u8],
        address: Ipv4Addr,
        now: Duration,
    ) -> Offered {
        if !self.proves(host_id, device, public_key, proof, now) {
            return Offered::Wrong;
        }
        let Some(setup) = self.of.get_mut(device) else {
            return Offered::Wrong;
        };
        match &mut setup.request {
            None => {
                setup.request = Some(Request {
                    public_key: public_key.into(),
                    address,
                    asked_at: now,
                    another_key: false,
                });
                Offered::Waiting
            }
            Some(request) if request.public_key == public_key => Offered::Waiting,
            Some(request) => {
                request.another_key = true;
                Offered::AlreadyUsed
            }
        }
    }
    /// Takes the request the human allows. Beside what `take` refuses, not before the device's
    /// words are sure to be about this request, and never once the code had another key.
    pub(crate) fn allow(&mut self, device: &str, key_id: &str, now: Duration) -> Result<Vec<u8>> {
        let setup = self.of.get(device);
        if let Some(request) = setup.and_then(|setup| setup.request.as_ref())
            && pairing::key_id(&request.public_key) == key_id
        {
            ensure!(
                !request.another_key,
                "Another key was offered with this code. Decline, and show a new code"
            );
            ensure!(
                now >= request.allow_at(),
                "This request only just came. Check what the device says, then allow it"
            );
        }
        self.take(device, key_id, now)
    }
    /// Takes the request the human answered, refusing if it is no longer for that key.
    pub(crate) fn take(&mut self, device: &str, key_id: &str, now: Duration) -> Result<Vec<u8>> {
        let asked = (self.of.get(device))
            .filter(|setup| now < setup.expires_at())
            .and_then(|setup| setup.request.as_ref());
        ensure!(
            asked.is_some_and(|asked| pairing::key_id(&asked.public_key) == key_id),
            "That request is no longer waiting"
        );
        let setup = self.of.remove(device).and_then(|setup| setup.request);
        Ok(setup.map(|asked| asked.public_key).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use workspace_core::pairing::KeyPair;

    const LABEL: &str = "test-enroll-v1";
    const HOME: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 7);

    struct Fixture {
        setups: Setups,
        host: String,
        device: String,
        secret: Vec<u8>,
        at: Duration,
    }
    impl Fixture {
        fn new() -> Self {
            let [host, device] = [(); 2].map(|_| KeyPair::generate().unwrap().id());
            let mut setups = Setups::new(LABEL);
            let at = Duration::from_secs(5000);
            let secret = setups.open(&device, at).unwrap();
            Self {
                setups,
                host,
                device,
                secret,
                at,
            }
        }
        fn offer_with(&mut self, label: &str, key: &[u8], at: Duration) -> Offered {
            let message = face_id::setup_message(label, key, &self.host, &self.device).unwrap();
            let proof = face_id::setup_proof(&self.secret, &message);
            let (host, device) = (self.host.clone(), self.device.clone());
            self.setups.offer(&host, &device, key, &proof, HOME, at)
        }
        fn offer(&mut self, key: &[u8], at: Duration) -> Offered {
            self.offer_with(LABEL, key, at)
        }
    }
    fn key() -> Vec<u8> {
        KeyPair::generate().unwrap().public_key()
    }

    #[test]
    fn the_first_right_proof_is_the_request_and_another_key_warns() {
        let mut fixture = Fixture::new();
        let (first, second, at) = (key(), key(), fixture.at);
        assert_eq!(fixture.offer(&first, at), Offered::Waiting);
        // Spent, the secret still tells a right proof from a wrong one, past the code's own life.
        let later = at + CODE_LIFE * 2;
        assert_eq!(fixture.offer(&first, later), Offered::Waiting);
        assert_eq!(
            fixture.offer_with("another-use-v1", &second, later),
            Offered::Wrong
        );
        let request = |fixture: &Fixture| {
            let setup = fixture.setups.get(&fixture.device).unwrap();
            let request = setup.request.as_ref().unwrap();
            (request.public_key.clone(), request.another_key)
        };
        assert_eq!(request(&fixture), (first.clone(), false));
        assert_eq!(fixture.offer(&second, later), Offered::AlreadyUsed);
        assert_eq!(request(&fixture), (first, true));
    }

    #[test]
    fn a_code_lasts_two_minutes_and_a_request_ten() {
        let mut fixture = Fixture::new();
        let (key, at) = (key(), fixture.at);
        assert_eq!(fixture.offer(&key, at + CODE_LIFE), Offered::Wrong);
        let just_in_time = at + CODE_LIFE - Duration::from_millis(1);
        assert_eq!(fixture.offer(&key, just_in_time), Offered::Waiting);
        let end = just_in_time + ANSWER_LIFE;
        assert!(
            fixture
                .setups
                .take(&fixture.device, &pairing::key_id(&key), end)
                .is_err()
        );
        assert_eq!(fixture.offer(&key, end), Offered::Wrong);
        assert_eq!(fixture.setups.expire(end), [fixture.device]);
    }

    #[test]
    fn allowing_another_key_than_the_human_saw_is_refused() {
        let mut fixture = Fixture::new();
        let (seen, swapped, at) = (key(), key(), fixture.at);
        fixture.offer(&seen, at);
        fixture.secret = fixture.setups.open(&fixture.device, at).unwrap();
        fixture.offer(&swapped, at);
        let device = fixture.device.clone();
        let mut take = |key: &[u8]| fixture.setups.take(&device, &pairing::key_id(key), at);
        assert!(take(&seen).is_err());
        assert_eq!(take(&swapped).unwrap(), swapped);
        assert!(take(&swapped).is_err());
    }

    #[test]
    fn a_new_code_voids_the_last_and_a_closed_one_forgets_its_request() {
        let mut fixture = Fixture::new();
        let (key, at) = (key(), fixture.at);
        fixture.offer(&key, at);
        let old = fixture.secret.clone();
        fixture.secret = fixture.setups.open(&fixture.device, at).unwrap();
        assert!(
            fixture
                .setups
                .get(&fixture.device)
                .unwrap()
                .request
                .is_none()
        );
        let new = std::mem::replace(&mut fixture.secret, old);
        assert_eq!(fixture.offer(&key, at), Offered::Wrong);
        fixture.secret = new;
        assert_eq!(fixture.offer(b"not a key", at), Offered::Wrong);
        assert_eq!(fixture.offer(&key, at), Offered::Waiting);
        let device = fixture.device.clone();
        assert!(fixture.setups.forget(&device, at).is_some());
        assert_eq!(fixture.offer(&key, at), Offered::Wrong);
        // A code no one used yet is one too, until it expires.
        fixture.setups.open(&device, at).unwrap();
        assert!(fixture.setups.forget(&device, at).is_some());
        fixture.setups.open(&device, at).unwrap();
        assert!(fixture.setups.forget(&device, at + CODE_LIFE).is_none());
        assert!(fixture.setups.forget(&device, at).is_none());
    }

    #[test]
    fn a_request_is_allowed_only_once_it_settled_and_if_its_code_had_no_other_key() {
        let mut fixture = Fixture::new();
        let (first, second, at) = (key(), key(), fixture.at);
        let device = fixture.device.clone();
        let moment = Duration::from_millis(1);
        fixture.offer(&first, at);
        let mut allow = |at| fixture.setups.allow(&device, &pairing::key_id(&first), at);
        assert!(allow(at + SETTLE - moment).is_err());
        assert_eq!(allow(at + SETTLE).unwrap(), first);

        fixture.secret = fixture.setups.open(&device, at).unwrap();
        fixture.offer(&first, at);
        fixture.offer(&second, at + moment);
        let mut allow = |key: &[u8], at| fixture.setups.allow(&device, &pairing::key_id(key), at);
        let refused = allow(&first, at + SETTLE * 10).unwrap_err().to_string();
        assert!(refused.contains("Another key"), "{refused}");
        assert!(allow(&second, at + SETTLE * 10).is_err());
        // Refusing changed nothing: it can still be declined.
        let taken = (fixture.setups).take(&device, &pairing::key_id(&first), at + SETTLE);
        assert_eq!(taken.unwrap(), first);
    }
}
