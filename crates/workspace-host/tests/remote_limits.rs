//! What one peer may hold of the host, and that other devices are served meanwhile.
mod remote_support;

use remote_support::*;
use serde_json::Value;
use std::{
    net::TcpStream,
    time::{Duration, Instant},
};
use workspace_core::{
    pairing::KeyPair,
    remote_client::{RemoteError, connect, pair},
    *,
};
use workspace_host::remote::Limits;

/// A file of `bytes` in the project's folder, which a device may read.
fn file(studio: &Studio, bytes: usize) -> Command {
    let snapshot: Snapshot =
        serde_json::from_value(studio.host(Command::Snapshot).unwrap()).unwrap();
    let project = &snapshot.projects[0];
    let home = (project.home.clone().map(Into::into))
        .unwrap_or_else(|| studio.data.path().join("projects").join(&project.id));
    std::fs::create_dir_all(&home).unwrap();
    let path = home.join(format!("{bytes}.bin"));
    std::fs::write(&path, vec![7u8; bytes]).unwrap();
    Command::ReadFile {
        path,
        max_bytes: MAX_ATTACHMENT_BYTES,
    }
}
fn paired(studio: &Studio) -> KeyPair {
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    device
}

#[test]
fn a_paired_device_connects_and_stays_connected_beside_other_peers() {
    let studio = Studio::start(0);
    let port = studio.on();
    let device = paired(&studio);
    let mut connected = studio.connect(&device).unwrap();
    let _others: Vec<_> = (0..80)
        .map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap())
        .collect();
    until("the device to connect", || studio.connect(&device).is_ok());
    connected.call(Command::Settings).unwrap();
}

#[test]
fn devices_sharing_one_address_connect_at_once_and_are_all_served() {
    let studio = Studio::start(0);
    studio.on();
    let devices: Vec<_> = (0..12).map(|_| paired(&studio)).collect();
    std::thread::scope(|scope| {
        let studio = &studio;
        let connecting: Vec<_> = (devices.iter())
            .map(|device| scope.spawn(move || studio.connect(device).unwrap()))
            .collect();
        for connection in connecting {
            connection.join().unwrap().call(Command::Settings).unwrap();
        }
    });
}

#[test]
fn large_replies_asked_for_together_all_reach_a_device_that_collects_them() {
    let studio = Studio::start(0);
    studio.on();
    let mut client = studio.connect(&paired(&studio)).unwrap();
    client.socket.socket.set_config(|config| {
        config.max_message_size = None;
        config.max_frame_size = None;
    });
    let sizes = [MAX_ATTACHMENT_BYTES as usize, 8 << 20, 8 << 20];
    let asked = sizes.map(|size| client.send(file(&studio, size)));
    for _ in &asked {
        let reply: Response = client.socket.receive().unwrap();
        assert!(asked.contains(&reply.id));
        let read: FileContents = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert!(read.data.len() > 8 << 20);
    }
    client.call(Command::Settings).unwrap();
}

#[test]
fn a_connection_that_collects_nothing_closes_and_others_go_on() {
    let limits = Limits {
        collect: Duration::from_secs(1),
        ..LIMITS
    };
    let studio = Studio::start_within(0, limits);
    studio.on();
    let mut other = studio.connect(&paired(&studio)).unwrap();
    let device = paired(&studio);
    let mut client = studio.connect(&device).unwrap();
    client.send(file(&studio, MAX_ATTACHMENT_BYTES as usize));
    until("the host to close the connection", || {
        let devices = studio.devices();
        !devices.iter().any(|d| d.id == device.id() && d.connected)
    });
    assert!(client.closed());
    other.call(Command::Settings).unwrap();
}

#[test]
fn a_device_shares_what_it_may_hold_among_its_connections_and_another_has_its_own() {
    let studio = Studio::start(0);
    studio.on();
    let device = paired(&studio);
    let [mut one, mut two] = [0, 1].map(|_| studio.connect(&device).unwrap());
    let mut other = studio.connect(&paired(&studio)).unwrap();
    for client in [&mut one, &mut other] {
        client.socket.socket.set_config(|config| {
            config.max_message_size = None;
            config.max_frame_size = None;
        });
    }
    let (large, small) = (
        file(&studio, MAX_ATTACHMENT_BYTES as usize),
        file(&studio, 1),
    );
    one.send(large.clone());
    // Another device is served meanwhile, in time for the first reply to be held.
    other.call(large).unwrap();
    two.send(small);
    let stream = two.socket.socket.get_ref().sock.try_clone().unwrap();
    (stream.set_read_timeout(Some(Duration::from_secs(2)))).unwrap();
    let early = two.socket.receive::<Value>();
    assert!(early.is_err(), "answered before the first was collected");
    stream.set_read_timeout(None).unwrap();
    let read: Response = one.socket.receive().unwrap();
    assert!(read.result.is_some(), "{:?}", read.error);
    let read: Response = two.socket.receive().unwrap();
    assert!(read.result.is_some(), "{:?}", read.error);
}

#[test]
fn large_replies_on_two_connections_of_one_device_are_both_collected() {
    let studio = Studio::start(0);
    studio.on();
    let device = paired(&studio);
    let read = file(&studio, MAX_ATTACHMENT_BYTES as usize);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let mut client = studio.connect(&device).unwrap();
            client.socket.socket.set_config(|config| {
                config.max_message_size = None;
                config.max_frame_size = None;
            });
            let read = read.clone();
            scope.spawn(move || client.call(read).unwrap());
        }
    });
}

#[test]
fn tries_from_one_address_are_spaced_and_the_third_wrong_one_still_closes_pairing() {
    let wrong_try = Duration::from_secs(1);
    let studio = Studio::start_within(
        0,
        Limits {
            wrong_try,
            ..LIMITS
        },
    );
    studio.on();
    let code = studio.open_pairing();
    let wrong = format!("{:04}", (code.parse::<u32>().unwrap() + 1) % 10_000);
    let device = KeyPair::generate().unwrap();
    let began = Instant::now();
    for left_open in [true, true, false] {
        let tried = pair(&studio.address(), &wrong, &device, "iPhone");
        assert!(matches!(tried, Err(RemoteError::Refused(_))), "{tried:?}");
        assert_eq!(studio.state().pairing.is_some(), left_open);
    }
    assert!(began.elapsed() >= 2 * wrong_try);
}

#[test]
fn a_connection_without_hello_closes_and_one_with_it_stays() {
    let limits = Limits {
        hello: Duration::from_millis(500),
        ..LIMITS
    };
    let studio = Studio::start_within(0, limits);
    studio.on();
    let device = paired(&studio);
    let mut welcomed = studio.connect(&device).unwrap();
    let address = studio.address();
    let mut silent = connect(&address, &studio.key.public_key(), &device).unwrap();
    let stream = &silent.socket.get_ref().sock;
    let wait = Some(Duration::from_secs(10));
    stream.set_read_timeout(wait).unwrap();
    let began = Instant::now();
    assert!(silent.receive::<Value>().is_err());
    assert!(began.elapsed() < Duration::from_secs(8), "still open");
    // Past the limit from its own challenge too.
    std::thread::sleep(Duration::from_millis(600));
    welcomed.call(Command::Settings).unwrap();
}
