//! A paired device whose `Hello` offers no protocol the host speaks is answered once and
//! disconnected, and nothing it sends after is read.
mod remote_support;

use remote_support::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
use workspace_core::{
    pairing::KeyPair,
    remote_launch::{Discovered, RemoteLaunch},
    *,
};
use workspace_host::remote::Limits;

/// The time the host gives a device for its `Hello` in the tests that wait for it.
const HELLO_TIME: Duration = Duration::from_millis(500);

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

/// The next text the host sends, `None` once it has closed the connection. A connection still
/// open and silent after ten seconds fails the test.
fn next_text(client: &mut Connection) -> Option<String> {
    // A connection the host has shut down refuses a timeout, and is closed.
    if !client.set_read_timeout(Some(Duration::from_secs(10))) {
        return None;
    }
    loop {
        match client.socket.socket.read() {
            Ok(tungstenite::Message::Text(text)) => return Some(text.to_string()),
            Ok(tungstenite::Message::Close(_)) => return None,
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                panic!("the connection stayed open")
            }
            Err(_) => return None,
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
        hello: HELLO_TIME,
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
        let connected = Instant::now();
        let mut client = studio.connect_silently(&device).unwrap();
        let answer = say(&mut client, &hello(protocols.clone())).expect("an answer");
        let answer: Response = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer.error.as_deref(), Some("Send Hello first"));
        // The connection closes when the time for a Hello is over, and not before.
        assert_eq!(next_text(&mut client), None, "{protocols}");
        assert!(connected.elapsed() >= HELLO_TIME, "{protocols}");
    }
    assert_eq!(host_state(&studio), before);
}

/// A device that sends a refused `Hello` and then floods the host without reading anything is
/// disconnected.
#[test]
fn a_refused_device_that_reads_nothing_is_disconnected() {
    let limits = Limits {
        hello: Duration::from_millis(500),
        ..LIMITS
    };
    let studio = Studio::start_within(0, limits);
    studio.on();
    let device = paired(&studio);
    let mut client = studio.connect_silently(&device).unwrap();
    let stream = &client.socket.socket.get_ref().sock;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let text = tungstenite::Message::text(hello(json!([9, 9])));
    let junk = tungstenite::Message::text("x".repeat(64 << 10));
    let _ = client.socket.socket.send(text);
    // The host closes with this unread, and then the writes fail.
    let mut sent = 0;
    let began = Instant::now();
    while client.socket.socket.send(junk.clone()).is_ok() && sent < 1024 {
        sent += 1;
    }
    assert!(sent < 1024, "the host went on reading");
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(client.closed());
}

/// The app reaches a paired host through a relay, which gives the client each message the host
/// sent before the close that follows it, so the client sees the refusal and not only a close.
#[test]
fn the_relay_hands_over_a_refusal_before_the_close_that_follows_it() {
    let studio = Studio::start(0);
    studio.on();
    let device = paired(&studio);
    let mut launch = RemoteLaunch::new(
        studio.key.public_key(),
        device,
        vec![studio.address()],
        Box::new(Discovered::default),
    );
    // The refusal and the close may arrive together or apart, so it is tried repeatedly.
    for _ in 0..20 {
        let (mut stream, _) = launch.connect(&AtomicBool::new(false)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        writeln!(stream, "{}", hello(json!([9, 9]))).unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let answer: HelloAnswer = serde_json::from_str(&line).expect(&line);
        assert!(matches!(answer, HelloAnswer::Refused(_)), "{line}");
        line.clear();
        assert_eq!(reader.read_line(&mut line).unwrap(), 0, "then it ends");
    }
}
