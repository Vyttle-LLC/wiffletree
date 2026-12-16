//! TLS, the WebSocket upgrade, path routing and framing, by an unauthenticated peer.
use crate::fuzz_support::*;
use proptest::prelude::*;
use std::{
    io::{Read, Write},
    net::Shutdown,
};

/// A genuine first flight, to change.
fn client_hello() -> Vec<u8> {
    let mut client = trusting_client();
    let mut hello = vec![];
    while client.wants_write() {
        client.write_tls(&mut hello).unwrap();
    }
    hello
}

#[derive(Clone, Debug)]
enum Bytes {
    Any(Vec<u8>),
    Hello(Vec<Change>),
    /// After a genuine handshake, under TLS's own record layer.
    AfterHandshake(Vec<u8>),
}

#[test]
fn open_tls_bytes() {
    let host = Fuzzed::new();
    let record = (
        prop::sample::select(vec![20u8, 21, 22, 23, 24, 0, 255]),
        prop::collection::vec(any::<u8>(), 0..600),
        any::<Option<u16>>(),
    );
    let input = prop_oneof![
        1 => prop::collection::vec(any::<u8>(), 0..600).prop_map(Bytes::Any),
        3 => changes().prop_map(Bytes::Hello),
        2 => record.prop_map(|(kind, body, length)| {
            let length = length.unwrap_or(body.len() as u16).to_be_bytes();
            Bytes::AfterHandshake([&[kind, 3, 3][..], &length, &body].concat())
        }),
    ];
    let hello = client_hello();
    fuzz("open_tls_bytes", input, move |input| {
        host.case(|_, port| {
            let mut stream = match input {
                Bytes::AfterHandshake(ref bytes) => {
                    let Some(mut tls) = tls(port) else {
                        return Err(TestCaseError::fail("a genuine handshake failed"));
                    };
                    let _ = tls.sock.write_all(bytes);
                    tls.sock
                }
                Bytes::Any(ref bytes) => written(port, bytes),
                Bytes::Hello(ref changes) => written(port, &changed(&hello, changes)),
            };
            let _ = stream.shutdown(Shutdown::Write);
            let (closed, _) = until_closed(&mut stream);
            prop_assert!(closed, "the host kept a connection whose peer was done");
            Ok(())
        })
    });
    fn written(port: u16, bytes: &[u8]) -> std::net::TcpStream {
        let mut stream = tcp(port);
        let _ = stream.write_all(bytes);
        stream
    }
}

const UPGRADE: &str = "GET /v1 HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
const PATHS: [&str; 22] = [
    "/v1",
    "/pair",
    "/",
    "",
    "/v1/",
    "//v1",
    "/v1?a=b",
    "/v1#a",
    "/V1",
    "/%761",
    "/v1%00",
    "/./v1",
    "/x/../v1",
    "/pair/../v1",
    "http://other/v1",
    "*",
    "v1",
    "/v1;a",
    "/v2",
    "/é",
    "/pair ",
    "/v1\t",
];

#[test]
fn open_upgrade_and_routing() {
    let host = Fuzzed::new();
    let request = prop_oneof![
        2 => (prop::sample::select(PATHS.to_vec()), prop::collection::vec("[A-Za-z-]{1,12}: [ -~]{0,40}", 0..4))
            .prop_map(|(path, headers)| {
                let headers: String = headers.iter().map(|h| format!("{h}\r\n")).collect();
                let upgrade = UPGRADE.replacen("/v1", path, 1);
                upgrade.replacen("\r\n\r\n", &format!("\r\n{headers}\r\n"), 1).into_bytes()
            }),
        3 => changes().prop_map(|c| changed(UPGRADE.as_bytes(), &c)),
        1 => (1usize..300, 0usize..600).prop_map(|(count, length)| {
            let headers: String = (0..count).map(|i| format!("x-{i}: {}\r\n", "a".repeat(length))).collect();
            UPGRADE.replacen("\r\n\r\n", &format!("\r\n{headers}\r\n"), 1).into_bytes()
        }),
    ];
    let input = (request, prop::collection::vec(any::<u8>(), 0..64));
    fuzz(
        "open_upgrade_and_routing",
        input,
        move |(request, after)| {
            host.case(|_, port| {
                let Some(mut stream) = tls(port) else {
                    return Err(TestCaseError::fail("a genuine handshake failed"));
                };
                let _ = stream.write_all(&request);
                let _ = stream.write_all(&after);
                stream.conn.send_close_notify();
                let _ = stream.flush();
                let _ = stream.sock.shutdown(Shutdown::Write);
                let (closed, sent) = until_closed(&mut stream);
                prop_assert!(closed, "the host kept a connection whose peer was done");
                let sent = String::from_utf8_lossy(&sent);
                let first = String::from_utf8_lossy(&request);
                let target = first.split_whitespace().nth(1).unwrap_or_default();
                if sent.contains("\"challenge\"") {
                    prop_assert!(sent.starts_with("HTTP/1.1 101"), "{}", sent);
                    let path = target.strip_prefix("http://other").unwrap_or(target);
                    prop_assert_eq!(path.split(['?', '#']).next(), Some("/v1"));
                }
                prop_assert!(!sent.contains("accepted"), "{}", sent);
                Ok(())
            })
        },
    );
}

/// One frame as it is on the wire, right or wrong in each part.
#[derive(Clone, Debug)]
struct Frame {
    first: u8,
    masked: bool,
    /// The length it claims, when not its own.
    claims: Option<u64>,
    body: Vec<u8>,
}
impl Frame {
    fn bytes(&self) -> Vec<u8> {
        let mask = if self.masked { 0x80 } else { 0 };
        let mut bytes = vec![self.first];
        match self.claims.unwrap_or(self.body.len() as u64) {
            short @ 0..126 if self.claims.is_none() => bytes.push(mask | short as u8),
            long if long <= 0xffff => {
                bytes.push(mask | 126);
                bytes.extend((long as u16).to_be_bytes());
            }
            long => {
                bytes.push(mask | 127);
                bytes.extend(long.to_be_bytes());
            }
        }
        if self.masked {
            bytes.extend([0; 4]);
        }
        bytes.extend(&self.body);
        bytes
    }
}

#[test]
fn open_frames() {
    let host = Fuzzed::new();
    let frame = (
        prop_oneof![
            4 => prop::sample::select(vec![0x81u8, 0x01, 0x00, 0x80, 0x82, 0x88, 0x89, 0x8a]),
            1 => any::<u8>(),
        ],
        prop::bool::weighted(0.9),
        prop::option::weighted(
            0.3,
            prop::sample::select(vec![
                0u64,
                125,
                126,
                65_535,
                65_536,
                262_144,
                262_145,
                u64::MAX >> 1,
                u64::MAX,
            ]),
        ),
        prop_oneof![
            4 => prop::collection::vec(any::<u8>(), 0..200),
            2 => json_value().prop_map(|value| value.to_string().into_bytes()),
            1 => (0usize..300_000).prop_map(|length| vec![b' '; length]),
        ],
    )
        .prop_map(|(first, masked, claims, body)| Frame {
            first,
            masked,
            claims,
            body,
        });
    let input = (any::<bool>(), prop::collection::vec(frame, 1..8));
    fuzz("open_frames", input, move |(pairing, frames)| {
        host.case(|_, port| {
            let path = if pairing { "/pair" } else { "/v1" };
            let Some(mut socket) = web_socket(port, path) else {
                return Err(TestCaseError::fail("a genuine upgrade failed"));
            };
            let stream = socket.get_mut();
            for frame in &frames {
                if stream.write_all(&frame.bytes()).is_err() {
                    break;
                }
            }
            stream.conn.send_close_notify();
            let _ = stream.flush();
            let _ = stream.sock.shutdown(Shutdown::Write);
            let mut sent = vec![];
            let mut buffer = [0u8; 4096];
            let closed = loop {
                match stream.read(&mut buffer) {
                    Ok(0) => break true,
                    Ok(count) => sent.extend(&buffer[..count]),
                    Err(error) => break !timed_out(&error),
                }
            };
            prop_assert!(closed, "the host kept a connection whose peer was done");
            prop_assert!(!String::from_utf8_lossy(&sent).contains("accepted"));
            Ok(())
        })
    });
}
