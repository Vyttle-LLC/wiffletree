//! The bounds of a connection before its device is authenticated: how long a message may be, what
//! stays open once remote access is off, and what an exchange that is not finished costs.
mod fuzz_support;
mod remote_support;

use fuzz_support::{Got, put, take, tcp, tls, until_closed, web_socket};
use remote_support::*;
use serde_json::{Value, json};
use std::{io::Write, time::Duration};
use tungstenite::{
    Message,
    protocol::frame::{
        Frame,
        coding::{Data, OpCode},
    },
};
use workspace_core::{
    pairing::{CodeExchange, KeyPair, Side},
    *,
};

/// How long a test waits for the host on a busy machine.
const WAIT: Duration = Duration::from_secs(60);

fn studio() -> (Studio, u16) {
    let studio = Studio::start(0);
    let port = studio.on();
    (studio, port)
}
/// A first message the host answers, padded with spaces to `length` bytes.
fn padded(message: &Value, length: usize) -> String {
    let message = message.to_string();
    message.clone() + &" ".repeat(length - message.len())
}
/// What the host answers to a first message, past its challenge.
fn answer(socket: &mut fuzz_support::Socket) -> Got {
    match take(socket) {
        Got::Text(challenge) if challenge["challenge"].is_string() => take(socket),
        got => got,
    }
}
/// The paths a peer reaches before it is authenticated, with a first message the host answers.
fn first_messages() -> [(&'static str, Value); 2] {
    let pair = json!({"method": "none", "device_name": "iPhone", "device_key": ""});
    let answer = json!({"device_id": "none", "signature": ""});
    [(PAIR_PATH, pair), (V1_PATH, answer)]
}

#[test]
fn a_message_over_the_bound_closes_the_connection_unanswered_and_one_at_it_is_answered() {
    let (_studio, port) = studio();
    for (path, message) in first_messages() {
        for (length, answered) in [(MAX_LINE_BYTES, true), (MAX_LINE_BYTES + 1, false)] {
            let mut socket = web_socket(port, path).unwrap();
            put(&mut socket, &padded(&message, length));
            let got = answer(&mut socket);
            let as_expected = match answered {
                true => matches!(got, Got::Text(_)),
                false => matches!(got, Got::Closed),
            };
            assert!(as_expected, "{path}, {length} bytes: {got:?}");
        }
    }
}

#[test]
fn a_message_in_pieces_is_bound_as_a_whole() {
    let (_studio, port) = studio();
    for (path, message) in first_messages() {
        let text = padded(&message, MAX_LINE_BYTES + 1).into_bytes();
        let (first, rest) = text.split_at(MAX_LINE_BYTES / 2);
        let mut socket = web_socket(port, path).unwrap();
        for (piece, kind, last) in [(first, Data::Text, false), (rest, Data::Continue, true)] {
            let frame = Frame::message(piece.to_vec(), OpCode::Data(kind), last);
            let _ = socket.send(Message::Frame(frame));
        }
        let got = answer(&mut socket);
        assert!(matches!(got, Got::Closed), "{path}: {got:?}");
    }
}

#[test]
fn a_frame_that_claims_more_than_the_bound_closes_the_connection_before_its_bytes_come() {
    let (_studio, port) = studio();
    for (path, _) in first_messages() {
        let mut socket = web_socket(port, path).unwrap();
        // A masked text frame's header alone, its length in eight bytes.
        let claimed = ((MAX_LINE_BYTES + 1) as u64).to_be_bytes();
        let header = [&[0x81, 0xff][..], &claimed, &[0; 4]].concat();
        socket.get_mut().write_all(&header).unwrap();
        let (closed, _) = until_closed(socket.get_mut());
        assert!(closed, "{path}: the host waits for the frame");
    }
}

/// How many of this process's sockets are the host's: those at its port.
fn host_sockets(port: u16) -> usize {
    (0..4096)
        .filter(|descriptor| {
            // SAFETY: an all-zero address is valid, and its size is given.
            let (asked, address) = unsafe {
                let mut address: libc::sockaddr_in = std::mem::zeroed();
                let mut size = size_of_val(&address) as libc::socklen_t;
                let to = (&raw mut address).cast();
                (libc::getsockname(*descriptor, to, &mut size), address)
            };
            asked == 0
                && i32::from(address.sin_family) == libc::AF_INET
                && u16::from_be(address.sin_port) == port
        })
        .count()
}

#[test]
fn turning_off_remote_access_leaves_no_descriptor_of_a_connection() {
    let (studio, port) = studio();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "iPhone");
    until_within(WAIT, "the pairing connection to end", || {
        host_sockets(port) == 1
    });
    // One at each stage, all kept open by the peer.
    let _connected = tcp(port);
    let _handshaken = tls(port).unwrap();
    let mut pairing = web_socket(port, PAIR_PATH).unwrap();
    let mut challenged = web_socket(port, V1_PATH).unwrap();
    assert!(matches!(take(&mut challenged), Got::Text(_)));
    let mut silent = studio.connect_silently(&device).unwrap();
    let mut welcomed = studio.connect(&device).unwrap();
    until_within(WAIT, "the host to take all six", || host_sockets(port) == 7);

    studio
        .host(Command::SetRemoteAccess { enabled: false })
        .unwrap();

    until_within(WAIT, "the host to close them", || host_sockets(port) == 0);
    assert!(matches!(take(&mut pairing), Got::Closed));
    assert!(matches!(take(&mut challenged), Got::Closed));
    assert!(silent.closed() && welcomed.closed());
}

#[test]
fn an_exchange_that_ends_unfinished_counts_no_try() {
    let (studio, port) = studio();
    let code = studio.open_pairing();
    for _ in 0..=PAIRING_TRIES {
        let device = KeyPair::generate().unwrap();
        let (_, message) = CodeExchange::start(Side::Device, "0000").unwrap();
        let start = json!({
            "method": PAIR_METHOD_CODE,
            "device_name": "iPhone",
            "device_key": base64(&device.public_key()),
            "spake": base64(&message),
        });
        let mut socket = web_socket(port, PAIR_PATH).unwrap();
        put(&mut socket, &start.to_string());
        let got = take(&mut socket);
        assert!(
            matches!(&got, Got::Text(reply) if reply["spake"].is_object()),
            "{got:?}"
        );
        // The host's end closes only once it is done with the exchange.
        let _ = socket.close(None);
        assert!(until_closed(socket.get_mut()).0, "the exchange goes on");
    }
    assert!(studio.state().pairing.is_some(), "pairing closed");
    let device = KeyPair::generate().unwrap();
    remote_client::pair(&studio.address(), &code, &device, "iPhone").unwrap();
}
