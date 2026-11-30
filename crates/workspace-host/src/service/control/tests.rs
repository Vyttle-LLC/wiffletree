//! What only the actor can be asked: a command that is already on its way when something ends.
//! The rest is tested over the network, in `tests/control.rs`.
use super::super::tests::idle_actor;
use super::*;
use crate::remote::{self, ToActor};
use crate::service::Event;
use std::sync::Arc;

type Answer = std::result::Result<Value, String>;

fn command(json: Value) -> Command {
    serde_json::from_value(json).unwrap()
}

/// A host that listens, with a key of its own.
struct Rig {
    actor: Actor,
    _home: tempfile::TempDir,
}
impl Rig {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let (mut actor, ..) = idle_actor(Host::open_set_up(home.path()).unwrap());
        let key = pairing::KeyPair::generate().unwrap();
        let options = remote::Options {
            port: 0,
            key: Box::new(move || Ok(key.clone())),
            name: Some("Studio Mac".into()),
            control: control::Options { available: true },
            ..Default::default()
        };
        actor.remote = remote::Remote::new(options, crate::service::Requests::stopped());
        actor.remote.apply(true);
        Self { actor, _home: home }
    }
    /// A paired device's connection.
    fn pair(&self, connection: u64) -> Arc<DeviceConnection> {
        let key = pairing::KeyPair::generate().unwrap().public_key();
        let device = self.actor.host.add_device(&key, "iPhone", 1).unwrap();
        DeviceConnection::for_tests(connection, &device.id)
    }
    /// What a device asks, and the answer, if it has one at once.
    fn asked(&mut self, line: &Arc<DeviceConnection>, json: Value) -> Option<Answer> {
        let (reply, answer) = async_channel::bounded(1);
        self.actor.process(Event::Remote(ToActor::Command {
            connection: line.clone(),
            command: command(json),
            reply,
            sent: async_channel::bounded(1).1,
        }));
        answer.try_recv().ok()
    }
    fn ask(&mut self, line: &Arc<DeviceConnection>, json: Value) -> Answer {
        self.asked(line, json).expect("it is answered at once")
    }
    fn host(&mut self, json: Value) -> Answer {
        let answer = self.actor.remote_access(&command(json));
        answer.map_err(|error| format!("{error:#}"))
    }
}

const CLOSED: &str = "The connection closed";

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
        let phone = rig.pair(1);
        assert!(rig.ask(&phone, json!({"type": "control_status"})).is_ok());
        match off {
            true => drop(rig.host(json!({"type": "set_remote_access", "enabled": false}))),
            false => phone.close(),
        }
        for command in &commands {
            let refused = rig.ask(&phone, command.clone()).unwrap_err();
            assert_eq!(refused, CLOSED, "{command}, remote access off: {off}");
        }
        // Forgetting only takes away, so it is asked all the same.
        let forget = rig.ask(&phone, json!({"type": "control_forget"}));
        assert_ne!(forget.unwrap_err(), CLOSED);
    }
}
