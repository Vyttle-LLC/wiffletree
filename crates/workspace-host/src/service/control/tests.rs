//! What only the actor can be asked: a command that is already on its way when something ends, and
//! what becomes of every command, none of which is run. The rest is tested over the network, in
//! `tests/control.rs`.
mod held_back;
mod listening;
mod queued;
mod resume;
mod second_phase;
mod sign_in;
mod table;
mod unsaved;

use super::super::tests::idle_actor;
use super::*;
use crate::remote::{self, RefusalCode, ToActor};
use crate::service::Event;
use std::sync::{
    Arc,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

const CHECK_LIFE: Duration = Duration::from_secs(5 * 60);
const MOMENT: Duration = Duration::from_millis(1);
const NEEDED: &str = "Face ID is needed for this on Studio Mac";
const NOT_SET_UP: &str = "Studio Mac needs Face ID for this, and this device isn't set up for it. Set it up on Studio Mac";
const VIEW_ONLY: &str = "View only: Studio Mac refuses changes from this device";

fn command(json: Value) -> Command {
    serde_json::from_value(json.clone()).unwrap_or_else(|error| panic!("{json}: {error}"))
}

/// What becomes of a command.
#[derive(Clone, Debug, PartialEq)]
enum Outcome {
    /// It may run, which the actor then does as the host's own.
    Runs(Value),
    Answered(Value),
    Refused(String, Option<&'static str>),
}
fn refused(error: &str) -> Outcome {
    Outcome::Refused(error.into(), None)
}
fn needed() -> Outcome {
    Outcome::Refused(NEEDED.into(), Some("face_id_needed"))
}
fn not_set_up() -> Outcome {
    Outcome::Refused(NOT_SET_UP.into(), Some("face_id_not_set_up"))
}

/// A host that listens, with a key of its own and a clock the test moves.
struct Rig {
    actor: Actor,
    key: pairing::KeyPair,
    /// In milliseconds.
    clock: Arc<AtomicU64>,
    home: tempfile::TempDir,
}
impl Rig {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open_set_up(home.path()).unwrap();
        Self::over(host, home)
    }
    fn over(host: Host, home: tempfile::TempDir) -> Self {
        Self::start(host, home, pairing::KeyPair::generate().unwrap(), 0, true)
    }
    /// A host whose key cannot be read the first `unreadable` times, with remote access on or off.
    fn start(
        host: Host,
        home: tempfile::TempDir,
        key: pairing::KeyPair,
        unreadable: usize,
        remote_on: bool,
    ) -> Self {
        let (mut actor, ..) = idle_actor(host);
        let options = remote::Options {
            port: 0,
            key: Box::new({
                let key = key.clone();
                let reads = AtomicUsize::new(0);
                move || {
                    let read = reads.fetch_add(1, Ordering::SeqCst);
                    ensure!(read >= unreadable, "The key cannot be read");
                    Ok(key.clone())
                }
            }),
            name: Some("Studio Mac".into()),
            control: control::Options { available: true },
            ..Default::default()
        };
        actor.remote = remote::Remote::new(options, crate::service::Requests::stopped());
        let clock = Arc::new(AtomicU64::new(1_000_000));
        actor.terminals.options.uptime = Arc::new({
            let clock = clock.clone();
            move || Duration::from_millis(clock.load(Ordering::SeqCst))
        });
        actor.apply_remote_access(remote_on);
        Self {
            actor,
            key,
            clock,
            home,
        }
    }
    /// The same data under another start, whose key cannot be read the first `unreadable` times.
    fn restart(self, unreadable: usize) -> Self {
        self.restart_with(unreadable, true)
    }
    fn restart_with(self, unreadable: usize, remote_on: bool) -> Self {
        let Self {
            actor, key, home, ..
        } = self;
        drop(actor);
        let host = Host::open_set_up(home.path()).unwrap();
        Self::start(host, home, key, unreadable, remote_on)
    }
    fn store(&self) -> Connection {
        Connection::open(self.home.path().join(STORE_FILE)).unwrap()
    }
    fn pass(&self, time: Duration) {
        let time = time.as_millis() as u64;
        self.clock.fetch_add(time, Ordering::SeqCst);
    }
    /// What becomes of a command of the device's. It is not run.
    fn given(&mut self, line: &Arc<DeviceConnection>, command: Command) -> Outcome {
        let (reply, answer) = async_channel::bounded(1);
        let code = RefusalCode::default();
        let message = ToActor::Command {
            connection: line.clone(),
            command,
            reply,
            sent: async_channel::bounded(1).1,
            code: code.clone(),
        };
        match self.actor.remote_message(message) {
            Some(Event::Command(command, _)) => {
                Outcome::Runs(serde_json::to_value(command).unwrap())
            }
            Some(_) => panic!("a command is all that is handed back"),
            // What reads folders answers from a thread of its own.
            None => match answer.recv_blocking().expect("it is answered") {
                Ok(answer) => Outcome::Answered(answer),
                Err(error) => Outcome::Refused(error, code.get().copied()),
            },
        }
    }
    fn ask(&mut self, line: &Arc<DeviceConnection>, json: Value) -> Outcome {
        self.given(line, command(json))
    }
    fn answer(&mut self, line: &Arc<DeviceConnection>, json: Value) -> Value {
        match self.ask(line, json.clone()) {
            Outcome::Answered(answer) => answer,
            other => panic!("{json}: {other:?}"),
        }
    }
    fn host(&mut self, json: Value) -> std::result::Result<Value, String> {
        let answer = self.actor.remote_access(&command(json));
        answer.map_err(|error| format!("{error:#}"))
    }
    /// Turns the switch on, by a device of its own that could be checked.
    fn require(&mut self) -> Phone {
        let phone = Phone::enrolled(self, 1000);
        let make = json!({"type": "control_make_code", "device_id": phone.id()});
        self.host(make).unwrap();
        let on = json!({"type": "control_set_required", "required": true});
        let access = self.host(on).unwrap();
        assert_eq!(access["required"], true);
        phone
    }
    fn exempt(&mut self, phone: &Phone, exempt: bool) -> std::result::Result<Value, String> {
        let id = phone.id();
        self.host(json!({"type": "control_exempt", "device_id": id, "exempt": exempt}))
    }
    fn revocations(&self, phone: &Phone) -> u64 {
        self.actor.remote.control.checks.revocations(&phone.id())
    }
}

/// A paired device with a Face ID key, and its connection.
struct Phone {
    device: pairing::KeyPair,
    face: pairing::KeyPair,
    line: Arc<DeviceConnection>,
}
impl Phone {
    fn pair(rig: &Rig, connection: u64) -> Self {
        let [device, face] = [(); 2].map(|()| pairing::KeyPair::generate().unwrap());
        (rig.actor.host)
            .add_device(&device.public_key(), "iPhone", 1)
            .unwrap();
        let line = DeviceConnection::for_tests(connection, &device.id());
        Self { device, face, line }
    }
    /// Its key is in force.
    fn enrolled(rig: &mut Rig, connection: u64) -> Self {
        let phone = Self::pair(rig, connection);
        let device = rig.actor.host.device(&phone.id()).unwrap().unwrap();
        let (host, key) = (rig.key.clone(), phone.face.public_key());
        rig.actor
            .with_switch(|store, seal| {
                let kept = store.allow_control_key(&host, &device, &key, seal.switch)?;
                Ok(((), kept))
            })
            .unwrap();
        phone
    }
    fn id(&self) -> String {
        self.device.id()
    }
    /// Another connection of the same device.
    fn another(&self, connection: u64) -> Arc<DeviceConnection> {
        DeviceConnection::for_tests(connection, &self.id())
    }
    fn nonce(&self, rig: &mut Rig, line: &Arc<DeviceConnection>) -> Vec<u8> {
        let nonce = rig.answer(line, json!({"type": "control_nonce"}));
        BASE64.decode(nonce["nonce"].as_str().unwrap()).unwrap()
    }
    fn signed(&self, rig: &Rig, nonce: &[u8]) -> Value {
        let message = face_id::signed_message(
            CONTROL_SIGNATURE_LABEL,
            CONTROL_CHECK,
            nonce,
            &rig.key.id(),
            &self.id(),
            "",
        );
        json!({"type": "control_check", "nonce": BASE64.encode(nonce),
               "signature": BASE64.encode(self.face.sign(&message.unwrap()))})
    }
    /// Checks the connection, and returns its token.
    fn check(&self, rig: &mut Rig, line: &Arc<DeviceConnection>) -> String {
        let nonce = self.nonce(rig, line);
        let check = self.signed(rig, &nonce);
        let checked = rig.answer(line, check);
        let token = checked["checked"]["resume_token"].as_str();
        token.unwrap_or_else(|| panic!("{checked}")).to_owned()
    }
    fn resume(&self, rig: &mut Rig, line: &Arc<DeviceConnection>, token: &str) -> Value {
        rig.answer(
            line,
            json!({"type": "control_resume", "resume_token": token}),
        )
    }
    /// What becomes of a change it asks for, which is not run.
    fn change(&self, rig: &mut Rig) -> Outcome {
        rig.ask(&self.line, change())
    }
}

/// A command of the Check class.
fn change() -> Value {
    json!({"type": "dismiss_attention", "id": "q"})
}
fn runs() -> Outcome {
    Outcome::Runs(change())
}

#[test]
fn a_device_command_of_a_closed_connection_or_with_remote_access_off_is_refused() {
    let commands = [
        json!({"type": "control_status"}),
        json!({"type": "control_enroll", "public_key": "", "proof": ""}),
        json!({"type": "control_nonce"}),
        json!({"type": "control_check", "nonce": "", "signature": ""}),
        json!({"type": "control_resume", "resume_token": ""}),
        json!({"type": "control_recover", "code": "", "public_key": ""}),
    ];
    for off in [false, true] {
        let mut rig = Rig::new();
        let phone = Phone::pair(&rig, 1);
        rig.answer(&phone.line, json!({"type": "control_status"}));
        match off {
            true => drop(rig.host(json!({"type": "set_remote_access", "enabled": false}))),
            false => phone.line.close(),
        }
        for command in &commands {
            let answer = rig.ask(&phone.line, command.clone());
            assert_eq!(answer, refused(CLOSED), "{command}, off: {off}");
        }
        // Forgetting only takes away, so it is asked all the same.
        let forget = rig.ask(&phone.line, json!({"type": "control_forget"}));
        assert_eq!(forget, not_set_up());
    }
}
