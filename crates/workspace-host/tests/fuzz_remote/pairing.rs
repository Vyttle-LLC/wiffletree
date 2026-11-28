//! Sequences of pairing steps, checked against a model of what pairing mode allows: a device is
//! stored only when it proved the code or the QR code's secret, within its time and tries.
use crate::fuzz_support::*;
use crate::remote_support::{Studio, base64};
use ::base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use proptest::{prelude::*, sample::Index, test_runner::TestCaseError};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use workspace_core::{
    Command, PAIR_PATH, PAIRING_MS, PAIRING_TRIES,
    pairing::{self, CodeExchange, KeyPair, Side},
};

#[derive(Clone, Debug)]
enum Guess {
    Right,
    /// The code or secret of the pairing mode before this one.
    Old,
    Wrong(u16),
}
#[derive(Clone, Debug)]
enum Confirm {
    Right,
    /// The confirmation the host would send.
    HostSide,
    /// For another device's key.
    AnotherKey,
    /// For another name.
    AnotherName,
    Flipped(Index, u8),
    Cut(Index),
    Text(String),
    Leave,
}
#[derive(Clone, Debug)]
enum Step {
    Open,
    Cancel,
    Wait(i64),
    Code(Guess, Confirm),
    Qr(Guess, Confirm),
    /// Starts an exchange and leaves it waiting while the steps after it run.
    Stall,
    /// Finishes the waiting exchange.
    Finish(Confirm),
    /// A first message with changes made to it, which can never pair: it knows no secret.
    Message(bool, Vec<Change>),
    /// A first message with a key or SPAKE2 message the peer chose.
    Chosen(Vec<u8>, Vec<u8>),
}

fn guess() -> impl Strategy<Value = Guess> {
    prop_oneof![
        3 => Just(Guess::Right),
        1 => Just(Guess::Old),
        2 => (1u16..10_000).prop_map(Guess::Wrong),
    ]
}
fn confirm() -> impl Strategy<Value = Confirm> {
    prop_oneof![
        4 => Just(Confirm::Right),
        1 => Just(Confirm::HostSide),
        1 => Just(Confirm::AnotherKey),
        1 => Just(Confirm::AnotherName),
        1 => (any::<Index>(), 1u8..).prop_map(|(at, bits)| Confirm::Flipped(at, bits)),
        1 => any::<Index>().prop_map(Confirm::Cut),
        1 => any::<String>().prop_map(Confirm::Text),
        1 => Just(Confirm::Leave),
    ]
}
fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => Just(Step::Open),
        1 => Just(Step::Cancel),
        1 => prop::sample::select(vec![1, 60_000, PAIRING_MS - 1, PAIRING_MS]).prop_map(Step::Wait),
        5 => (guess(), confirm()).prop_map(|(g, c)| Step::Code(g, c)),
        5 => (guess(), confirm()).prop_map(|(g, c)| Step::Qr(g, c)),
        1 => Just(Step::Stall),
        1 => confirm().prop_map(Step::Finish),
        2 => (any::<bool>(), changes()).prop_map(|(qr, c)| Step::Message(qr, c)),
        1 => (prop::collection::vec(any::<u8>(), 0..70), prop::collection::vec(any::<u8>(), 0..40))
            .prop_map(|(key, message)| Step::Chosen(key, message)),
    ]
}

/// Pairing mode as the peer and the human at the host know it.
struct Mode {
    code: String,
    secret: Vec<u8>,
    closes_at: i64,
    wrong: u32,
    /// How many of the tries since it opened may or may not have counted.
    unsure: u32,
}
/// A `code` exchange waiting for its confirmation.
struct Waiting {
    socket: Socket,
    device: KeyPair,
    key: Vec<u8>,
    /// Begun with the right code.
    right: bool,
    /// Which pairing mode it began under.
    mode: u32,
}
struct Model<'a> {
    studio: &'a Studio,
    port: u16,
    mode: Option<Mode>,
    /// The code and secret of the mode before.
    old: Option<(String, Vec<u8>)>,
    modes: u32,
    waiting: Option<Waiting>,
    paired: usize,
}
const NAME: &str = "Fuzzed iPhone";

type Checked<T = ()> = Result<T, TestCaseError>;
fn fail<T>(why: impl Into<String>) -> Checked<T> {
    Err(TestCaseError::fail(why.into()))
}

impl Model<'_> {
    fn now(&self) -> i64 {
        self.studio.clock.load(Ordering::Relaxed)
    }
    fn open(&self) -> Option<&Mode> {
        self.mode.as_ref().filter(|m| self.now() < m.closes_at)
    }
    fn transcript(&self, device: &KeyPair, name: &str) -> Vec<u8> {
        pairing::transcript(
            &self.studio.key.public_key(),
            &device.public_key(),
            name,
            "Studio Mac",
        )
    }
    /// The bytes `confirm` sends under `key`, and whether they are the genuine ones; `None` to
    /// leave.
    fn confirmation(
        &self,
        confirm: &Confirm,
        key: &[u8],
        device: &KeyPair,
    ) -> Option<(String, bool)> {
        let transcript = self.transcript(device, NAME);
        let right = pairing::confirmation(key, Side::Device, &transcript);
        let given = match confirm {
            Confirm::Right => right.clone(),
            Confirm::HostSide => pairing::confirmation(key, Side::Host, &transcript),
            Confirm::AnotherKey => {
                let other = self.transcript(&KeyPair::generate().unwrap(), NAME);
                pairing::confirmation(key, Side::Device, &other)
            }
            Confirm::AnotherName => {
                pairing::confirmation(key, Side::Device, &self.transcript(device, "Another"))
            }
            Confirm::Flipped(at, bits) => {
                let mut flipped = right.clone();
                flipped[at.index(right.len())] ^= bits;
                flipped
            }
            Confirm::Cut(at) => right[..at.index(right.len())].to_vec(),
            Confirm::Text(text) => {
                let genuine = BASE64.decode(text).is_ok_and(|given| given == right);
                return Some((text.clone(), genuine));
            }
            Confirm::Leave => return None,
        };
        let genuine = given == right;
        Some((base64(&given), genuine))
    }
    /// Sends `start` on a new connection until no exchange that just ended holds the host's
    /// turn. Returns the socket and the answer.
    fn begin(&self, start: &str) -> Checked<(Socket, Value)> {
        let give_up = std::time::Instant::now() + HANG;
        loop {
            let Some(mut socket) = web_socket(self.port, PAIR_PATH) else {
                return fail("a genuine upgrade failed");
            };
            put(&mut socket, start);
            let answer = match take(&mut socket) {
                Got::Text(answer) => answer,
                Got::Closed => Value::Null,
                Got::Nothing => return fail("no answer to a first message"),
            };
            let busy = answer["refused"]["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("Another device is pairing"));
            if !busy || self.waiting.is_some() || std::time::Instant::now() > give_up {
                return Ok((socket, answer));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    fn busy(&self) -> bool {
        self.waiting
            .as_ref()
            .is_some_and(|waiting| waiting.mode == self.modes)
    }
    fn wrong_try(&mut self) {
        if let Some(mode) = &mut self.mode {
            mode.wrong += 1;
            if mode.wrong >= PAIRING_TRIES {
                self.mode = None;
            }
        }
    }
    /// What the host must answer when `genuine`: a paired device and a closed mode.
    fn settle(&mut self, answer: &Value, genuine: bool, key: &[u8], device: &KeyPair) -> Checked {
        let paired = answer["paired"].is_object();
        prop_assert_eq!(paired, genuine, "answered {}", answer);
        if paired {
            self.paired += 1;
            self.mode = None;
            let ours = pairing::confirmation(key, Side::Host, &self.transcript(device, NAME));
            prop_assert_eq!(answer["paired"]["confirm"].as_str(), Some(&*base64(&ours)));
            prop_assert_eq!(
                answer["paired"]["host_id"].as_str(),
                Some(&*self.studio.key.id())
            );
        }
        Ok(())
    }
    fn code_for(&self, guess: &Guess) -> String {
        let right = self.mode.as_ref().map(|m| m.code.clone());
        match guess {
            Guess::Right => right.unwrap_or_else(|| "0000".into()),
            Guess::Old => self
                .old
                .as_ref()
                .map_or("0000".into(), |(code, _)| code.clone()),
            Guess::Wrong(by) => {
                let right: u16 = right.unwrap_or_default().parse().unwrap_or(0);
                format!("{:04}", (right + by) % 10_000)
            }
        }
    }
    /// Runs a code exchange up to the host's SPAKE2 answer.
    fn start_code(
        &self,
        code: &str,
        device: &KeyPair,
    ) -> Checked<(Socket, Value, Option<Vec<u8>>)> {
        let (exchange, message) = CodeExchange::start(Side::Device, code).unwrap();
        let start = json!({
            "method": "code",
            "device_name": NAME,
            "device_key": base64(&device.public_key()),
            "spake": base64(&message),
        });
        let (socket, answer) = self.begin(&start.to_string())?;
        let theirs = answer["spake"]["spake"].as_str();
        let key = match theirs.and_then(|theirs| BASE64.decode(theirs).ok()) {
            Some(theirs) => Some(
                exchange
                    .finish(&theirs)
                    .map_err(|e| TestCaseError::fail(format!("{e:#}")))?,
            ),
            None => None,
        };
        Ok((socket, answer, key))
    }
    fn run(&mut self, step: &Step) -> Checked {
        match step {
            Step::Open => {
                if let Some(mode) = self.mode.take() {
                    self.old = Some((mode.code, mode.secret));
                }
                self.modes += 1;
                let code = self.studio.open_pairing();
                let qr = self.studio.qr();
                self.mode = Some(Mode {
                    code,
                    secret: BASE64.decode(qr.payload.secret).unwrap(),
                    closes_at: qr.expires_at,
                    wrong: 0,
                    unsure: 0,
                });
            }
            Step::Cancel => {
                if let Some(mode) = self.mode.take() {
                    self.old = Some((mode.code, mode.secret));
                }
                self.studio.host(Command::CancelPairing).unwrap();
            }
            Step::Wait(ms) => {
                self.studio.clock.fetch_add(*ms, Ordering::Relaxed);
            }
            Step::Code(guess, confirm) => {
                let device = KeyPair::generate().unwrap();
                let code = self.code_for(guess);
                let (mut socket, _, key) = self.start_code(&code, &device)?;
                let expected = self.open().is_some() && !self.busy();
                prop_assert_eq!(key.is_some(), expected, "an exchange began, or did not");
                let Some(key) = key else { return Ok(()) };
                let right = self.mode.as_ref().is_some_and(|m| m.code == code);
                let Some((given, genuine)) = self.confirmation(confirm, &key, &device) else {
                    return Ok(());
                };
                put(&mut socket, &json!({ "confirm": given }).to_string());
                self.answered(&mut socket, genuine && right, &key, &device)?;
            }
            Step::Qr(guess, confirm) => {
                let device = KeyPair::generate().unwrap();
                let right = self.mode.as_ref().map(|m| m.secret.clone());
                let secret = match guess {
                    Guess::Right => right.clone().unwrap_or_default(),
                    Guess::Old => self.old.as_ref().map_or(vec![], |(_, s)| s.clone()),
                    Guess::Wrong(by) => by.to_be_bytes().repeat(8),
                };
                let Some((proof, genuine)) = self.confirmation(confirm, &secret, &device) else {
                    return Ok(());
                };
                let start = json!({
                    "method": "qr",
                    "device_name": NAME,
                    "device_key": base64(&device.public_key()),
                    "proof": proof,
                });
                let (_, answer) = self.begin(&start.to_string())?;
                let tried = self.open().is_some() && !self.busy();
                let genuine = tried && genuine && right == Some(secret.clone());
                // Text that is not base64 is refused before it can be a try.
                let malformed = BASE64.decode(&proof).is_err();
                self.settle(&answer, genuine, &secret, &device)?;
                if tried && !genuine && !malformed {
                    self.wrong_try();
                }
            }
            Step::Stall => {
                if self.waiting.is_some() || self.open().is_none() {
                    return Ok(());
                }
                let device = KeyPair::generate().unwrap();
                let code = self.code_for(&Guess::Right);
                let (socket, answer, key) = self.start_code(&code, &device)?;
                let Some(key) = key else {
                    return fail(format!("an exchange did not begin: {answer}"));
                };
                self.waiting = Some(Waiting {
                    socket,
                    device,
                    key,
                    right: true,
                    mode: self.modes,
                });
            }
            Step::Finish(confirm) => {
                let Some(mut waiting) = self.waiting.take() else {
                    return Ok(());
                };
                let given = self.confirmation(confirm, &waiting.key, &waiting.device);
                let Some((given, genuine)) = given else {
                    return Ok(());
                };
                put(
                    &mut waiting.socket,
                    &json!({ "confirm": given }).to_string(),
                );
                let current = waiting.mode == self.modes && self.mode.is_some();
                let answer = match take(&mut waiting.socket) {
                    Got::Text(answer) => answer,
                    Got::Closed => Value::Null,
                    Got::Nothing => return fail("no answer to a confirmation"),
                };
                let expected = genuine && waiting.right && current && self.open().is_some();
                self.settle(&answer, expected, &waiting.key, &waiting.device)?;
                if current && !genuine {
                    self.wrong_try();
                }
            }
            Step::Message(qr, changes) => {
                let device = KeyPair::generate().unwrap();
                let (_, message) = CodeExchange::start(Side::Device, "0000").unwrap();
                let start = match qr {
                    true => {
                        json!({"method": "qr", "device_name": NAME, "device_key": base64(&device.public_key()), "proof": base64(&[7; 32])})
                    }
                    false => {
                        json!({"method": "code", "device_name": NAME, "device_key": base64(&device.public_key()), "spake": base64(&message)})
                    }
                };
                self.unknown(&changed_json(&start, changes))?;
            }
            Step::Chosen(key, message) => {
                let start = json!({"method": "code", "device_name": NAME, "device_key": base64(key), "spake": base64(message)});
                self.unknown(&start.to_string())?;
            }
        }
        Ok(())
    }
    /// A first message from a peer that knows no secret: it may cost a try, never pair.
    fn unknown(&mut self, start: &str) -> Checked {
        let (mut socket, answer) = self.begin(start)?;
        prop_assert!(!answer["paired"].is_object(), "paired: {}", answer);
        if answer["spake"].is_object() {
            put(&mut socket, r#"{"confirm":"AAAA"}"#);
            match take(&mut socket) {
                Got::Text(answer) => prop_assert!(!answer["paired"].is_object()),
                Got::Closed => {}
                Got::Nothing => return fail("no answer to a confirmation"),
            }
        }
        if let Some(mode) = &mut self.mode {
            mode.unsure += 1;
        }
        Ok(())
    }
    fn answered(
        &mut self,
        socket: &mut Socket,
        genuine: bool,
        key: &[u8],
        device: &KeyPair,
    ) -> Checked {
        let answer = match take(socket) {
            Got::Text(answer) => answer,
            Got::Closed => Value::Null,
            Got::Nothing => return fail("no answer to a confirmation"),
        };
        self.settle(&answer, genuine, key, device)?;
        if !genuine {
            self.wrong_try();
        }
        Ok(())
    }
    /// The host's own state is the model's.
    fn check(&mut self) -> Checked {
        let state = self.studio.state();
        prop_assert_eq!(state.devices.len(), self.paired, "devices stored");
        let unsure = self.mode.as_ref().is_some_and(|m| m.unsure > 0);
        match (state.pairing.is_some(), self.open().is_some()) {
            (open, expected) if open == expected => {}
            // The tries that may have counted closed it.
            (false, true) if unsure => {
                let mode = self.mode.take().unwrap();
                prop_assert!(mode.wrong + mode.unsure >= PAIRING_TRIES, "closed early");
                self.old = Some((mode.code, mode.secret));
            }
            (open, _) => return fail(format!("pairing open: {open}")),
        }
        if self.open().is_none()
            && let Some(mode) = self.mode.take()
        {
            self.old = Some((mode.code, mode.secret));
        }
        Ok(())
    }
}

#[test]
fn open_pairing_sequences() {
    let host = Fuzzed::new();
    let steps = prop::collection::vec(step(), 1..10);
    fuzz("open_pairing_sequences", steps, move |steps| {
        host.case(|studio, port| {
            let mut model = Model {
                studio,
                port,
                mode: None,
                old: None,
                modes: 0,
                waiting: None,
                paired: 0,
            };
            for step in std::iter::once(&Step::Open).chain(&steps) {
                model.run(step)?;
                model.check()?;
            }
            drop(model.waiting.take());
            studio.host(Command::CancelPairing).unwrap();
            for device in studio.devices() {
                let device_id = device.id;
                studio.host(Command::RemoveDevice { device_id }).unwrap();
            }
            Ok(())
        })
    });
}
