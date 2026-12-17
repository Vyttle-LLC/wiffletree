//! A paired device whose `Hello` offers no protocol the host speaks is answered once and
//! disconnected, and nothing it sends after is read.
mod remote_support;

use remote_support::*;
use serde_json::{Value, json};
use std::time::Duration;
use workspace_core::{pairing::KeyPair, *};
use workspace_host::remote::Limits;

fn hello(protocols: Value) -> String {
    json!({"hello": {"protocols": protocols, "app_version": "test",
        "client": {"name": "test", "kind": "script"}}})
    .to_string()
}

fn paired(studio: &Studio) -> KeyPair {
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    device
}

/// What a host that was left alone still says, which any command it ran would change.
fn host_state(studio: &Studio) -> Value {
    studio.host(Command::Snapshot).unwrap()
}

/// The next text the host sends, if it sends one before the connection ends.
fn next_text(client: &mut Connection) -> Option<String> {
    assert!(client.set_read_timeout(Some(Duration::from_secs(10))));
    loop {
        match client.socket.socket.read() {
            Ok(tungstenite::Message::Text(text)) => return Some(text.to_string()),
            Ok(tungstenite::Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Sends the first text and reads what the host says; for a refusal, that is all it says.
fn say(client: &mut Connection, text: &str) -> Option<String> {
    client
        .socket
        .socket
        .send(tungstenite::Message::text(text))
        .unwrap();
    next_text(client)
}

const NO_SHARED_PROTOCOL: [[u32; 2]; 6] = [
    [PROTOCOL_VERSION + 1, PROTOCOL_VERSION + 1],
    [PROTOCOL_VERSION + 1, PROTOCOL_VERSION + 9],
    [0, 0],
    [u32::MAX, u32::MAX],
    // Newest before oldest.
    [PROTOCOL_VERSION, PROTOCOL_VERSION - 1],
    [PROTOCOL_VERSION + 5, 0],
];

#[test]
fn a_device_with_no_protocol_in_common_is_refused_once_and_disconnected() {
    let studio = Studio::start(0);
    studio.on();
    let device = paired(&studio);
    let before = host_state(&studio);
    for protocols in NO_SHARED_PROTOCOL {
        let mut client = studio.connect_silently(&device).unwrap();
        let answer = say(&mut client, &hello(json!(protocols))).expect("an answer");
        let answer: HelloAnswer = serde_json::from_str(&answer).unwrap();
        assert_eq!(
            answer,
            HelloAnswer::Refused(Refusal {
                host_protocols: PROTOCOLS,
                client_protocols: protocols,
                host_version: workspace_host::socket::host_version().into(),
                working: 0,
            }),
            "{protocols:?}"
        );
        // A request after it is neither answered nor run, and the connection ends.
        let create = Request {
            version: protocols[1],
            id: "late".into(),
            command: Command::CreateProject {
                name: "Late".into(),
                space_id: None,
            },
        };
        let _ = client.socket.send(&create);
        assert_eq!(next_text(&mut client), None, "{protocols:?}");
        assert!(client.closed(), "{protocols:?}");
    }
    assert_eq!(host_state(&studio), before);
}

#[test]
fn a_hello_sent_with_a_request_behind_it_runs_nothing() {
    let studio = Studio::start(0);
    studio.on();
    let device = paired(&studio);
    let before = host_state(&studio);
    let mut client = studio.connect_silently(&device).unwrap();
    let create = json!({"version": PROTOCOL_VERSION, "id": "late",
        "command": {"type": "create_project", "name": "Late"}});
    for text in [hello(json!([9, 9])), create.to_string()] {
        client
            .socket
            .socket
            .send(tungstenite::Message::text(text))
            .unwrap();
    }
    let mut said = vec![];
    while let Some(text) = next_text(&mut client) {
        said.push(text);
    }
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("\"refused\""), "{said:?}");
    assert_eq!(host_state(&studio), before);
}

/// Lists that are not two numbers never reach the choice of a protocol: the host answers that it
/// needs a `Hello`, runs nothing, and ends the connection when the time for one is over.
#[test]
fn a_hello_with_a_malformed_list_runs_nothing_and_its_connection_ends_with_the_time_for_one() {
    let limits = Limits {
        hello: Duration::from_millis(500),
        ..LIMITS
    };
    let studio = Studio::start_within(0, limits);
    studio.on();
    let device = paired(&studio);
    let before = host_state(&studio);
    let too_long: Vec<u32> = vec![PROTOCOL_VERSION; 10_000];
    let malformed = [
        json!([]),
        json!([PROTOCOL_VERSION]),
        json!([PROTOCOL_VERSION, PROTOCOL_VERSION, PROTOCOL_VERSION]),
        json!(too_long),
        json!([-1, PROTOCOL_VERSION]),
        json!([1.5, PROTOCOL_VERSION]),
        json!(["1", "2"]),
        json!(PROTOCOL_VERSION),
        json!(null),
    ];
    for protocols in malformed {
        let mut client = studio.connect_silently(&device).unwrap();
        let answer = say(&mut client, &hello(protocols.clone())).expect("an answer");
        let answer: Response = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer.error.as_deref(), Some("Send Hello first"));
        assert_eq!(next_text(&mut client), None, "{protocols}");
    }
    assert_eq!(host_state(&studio), before);
}
