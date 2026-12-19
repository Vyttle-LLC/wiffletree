//! Remote access: the listener, pairing, the challenge and pinning, advertising and the access
//! table, against a host in this process and devices over the network on this Mac.
mod remote_support;

use remote_support::*;
use serde_json::Value;
use std::{
    net::{Ipv4Addr, TcpListener},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use workspace_core::{
    pairing::{KeyPair, short_id},
    remote_client::{self, RemoteError},
    remote_launch::{self, Discovered, RemoteLaunch},
    *,
};

#[test]
fn turning_remote_access_on_binds_47821() {
    // Wiffletree's own remote access, or another program, may hold the port on this Mac.
    if TcpListener::bind((Ipv4Addr::UNSPECIFIED, REMOTE_PORT)).is_err() {
        eprintln!("Skipped: port {REMOTE_PORT} is taken by another process on this machine");
        return;
    }
    let studio = Studio::start(REMOTE_PORT);
    assert_eq!(studio.on(), REMOTE_PORT);
    assert!(
        TcpListener::bind((Ipv4Addr::UNSPECIFIED, REMOTE_PORT)).is_err(),
        "the host holds 47821"
    );
}

#[test]
fn off_by_default_binds_nothing_and_off_closes_a_live_connection() {
    let studio = Studio::start(0);
    let state = studio.state();
    assert!(!state.enabled && state.port.is_none(), "{state:?}");
    assert!(studio.advertised.lock().unwrap().is_none());
    let port = studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    client.call(Command::Snapshot).unwrap();

    studio
        .host(Command::SetRemoteAccess { enabled: false })
        .unwrap();

    assert!(client.closed(), "the live connection closes at once");
    // The listener is closed. Another test may already listen on the freed port, so this host
    // is told apart by its key.
    assert_eq!(studio.state().port, None);
    let address = format!("127.0.0.1:{port}");
    assert!(remote_client::connect(&address, &studio.key.public_key(), &device).is_err());
    assert_eq!(studio.devices().len(), 1, "the device stays paired");
    assert!(studio.advertised.lock().unwrap().is_none());
    assert!(
        !studio.host(Command::Settings).unwrap()["remote_access"]
            .as_bool()
            .unwrap()
    );
}

#[test]
fn the_setting_is_kept_and_listens_again_when_the_host_restarts() {
    let studio = Studio::start(0);
    studio.on();
    studio.service.shutdown();
    let Studio {
        data, coordinator, ..
    } = studio;
    let restarted = Studio::from(data, 0, coordinator);
    assert!(restarted.state().enabled);
    assert!(restarted.state().port.is_some());
}

#[test]
fn pairing_with_the_code_stores_the_device_with_control_and_closes_pairing() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    let code = studio.open_pairing();

    let host =
        remote_client::pair(&studio.address(), &code, &device, "Michael's MacBook Air").unwrap();

    assert_eq!(host.name, "Studio Mac");
    assert_eq!(host.public_key, studio.key.public_key());
    assert_eq!(host.id, studio.key.id());
    let state = studio.state();
    assert!(state.pairing.is_none(), "pairing mode closes");
    let [paired] = &state.devices[..] else {
        panic!("{:?}", state.devices)
    };
    assert_eq!(
        (paired.name.as_str(), paired.level, paired.id.as_str()),
        (
            "Michael's MacBook Air",
            AccessLevel::Control,
            device.id().as_str()
        )
    );
    // The code is used once.
    let second = KeyPair::generate().unwrap();
    let reused = remote_client::pair(&studio.address(), &code, &second, "Office iMac");
    assert!(matches!(reused, Err(RemoteError::Refused(_))), "{reused:?}");
    assert_eq!(studio.devices().len(), 1);
}

#[test]
fn the_third_wrong_code_closes_pairing_and_an_unoffered_method_counts_no_try() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    let code = studio.open_pairing();
    let wrong = format!("{:04}", (code.parse::<u32>().unwrap() + 1) % 10_000);
    // A method the host does not offer is refused without counting a wrong try.
    for _ in 0..3 {
        let nfc = unoffered_start(&studio.address(), &device);
        assert!(nfc.contains("does not offer pairing by nfc"), "{nfc}");
    }
    for _ in 0..2 {
        let failed = remote_client::pair(&studio.address(), &wrong, &device, "MacBook");
        assert!(matches!(failed, Err(RemoteError::Refused(_))), "{failed:?}");
        assert!(
            studio.state().pairing.is_some(),
            "still open after a wrong try"
        );
    }
    let third = remote_client::pair(&studio.address(), &wrong, &device, "MacBook");
    assert!(matches!(third, Err(RemoteError::Refused(_))), "{third:?}");
    assert!(
        studio.state().pairing.is_none(),
        "the third wrong try closes pairing"
    );
    let late = remote_client::pair(&studio.address(), &code, &device, "MacBook");
    assert!(late.is_err(), "the right code no longer works");
    assert!(studio.devices().is_empty());
}

/// Starts pairing by a method no host offers and returns the host's refusal.
fn unoffered_start(address: &str, device: &KeyPair) -> String {
    let mut socket = raw_pair_socket(address);
    let start = PairStart {
        method: "nfc".into(),
        device_name: "iPhone".into(),
        device_key: base64(&device.public_key()),
        spake: None,
        proof: None,
    };
    socket
        .send(tungstenite::Message::text(
            serde_json::to_string(&start).unwrap(),
        ))
        .unwrap();
    let reply = socket.read().unwrap().into_text().unwrap();
    match serde_json::from_str::<PairReply>(&reply).unwrap() {
        PairReply::Refused { reason } => reason,
        other => panic!("{other:?}"),
    }
}

/// The `attention` event with `count`, as a client reads it.
fn attention(count: usize) -> EventKind {
    EventKind::Attention {
        count,
        method_questions: 0,
    }
}

/// A WebSocket on the host's `/pair`, trusting any certificate.
type RawSocket =
    tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>;

fn raw_pair_socket(address: &str) -> RawSocket {
    raw_socket(address, PAIR_PATH)
}

/// A WebSocket on the host's `path`, trusting any certificate.
fn raw_socket(address: &str, path: &str) -> RawSocket {
    let tcp = std::net::TcpStream::connect(address).unwrap();
    let tls = rustls::StreamOwned::new(trusting_client(), tcp);
    tungstenite::client::client(format!("ws://{address}{path}").as_str(), tls)
        .unwrap()
        .0
}

fn put(socket: &mut RawSocket, value: &impl serde::Serialize) {
    let text = serde_json::to_string(value).unwrap();
    socket.send(tungstenite::Message::text(text)).unwrap();
}

fn take<T: serde::de::DeserializeOwned>(socket: &mut RawSocket) -> T {
    let text = socket.read().unwrap().into_text().unwrap();
    serde_json::from_str(&text).unwrap()
}

fn trusting_client() -> rustls::ClientConnection {
    #[derive(Debug)]
    struct Anything;
    impl rustls::client::danger::ServerCertVerifier for Anything {
        fn verify_server_cert(
            &self,
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &[rustls::pki_types::CertificateDer<'_>],
            _: &rustls::pki_types::ServerName<'_>,
            _: &[u8],
            _: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &rustls::pki_types::CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            vec![rustls::SignatureScheme::ECDSA_NISTP256_SHA256]
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Anything))
        .with_no_client_auth();
    rustls::ClientConnection::new(Arc::new(config), "wiffletree-host".try_into().unwrap()).unwrap()
}

#[test]
fn a_code_typed_after_two_minutes_finds_pairing_closed() {
    let studio = Studio::start(0);
    studio.on();
    let code = studio.open_pairing();
    studio
        .clock
        .fetch_add(PAIRING_MS + 1_000, Ordering::Relaxed);
    let device = KeyPair::generate().unwrap();
    let expired = remote_client::pair(&studio.address(), &code, &device, "MacBook");
    match expired {
        Err(RemoteError::Refused(reason)) => assert!(reason.contains("not open"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(studio.state().pairing.is_none());
    assert!(studio.devices().is_empty());
}

#[test]
fn pairing_by_qr_stores_the_device_with_control_and_notes_it_in_the_inbox() {
    let studio = Studio::start(0);
    let port = studio.on();
    let qr = studio.open_qr();
    let state = studio.state();
    assert_eq!(qr.expires_at, state.pairing.unwrap().expires_at);
    assert_eq!(
        (qr.payload.host_key.as_str(), qr.payload.host_name.as_str()),
        (base64(&studio.key.public_key()).as_str(), "Studio Mac")
    );
    assert_eq!(qr.payload.port, port);
    assert_eq!(decode(&qr.payload.secret).len(), QR_SECRET_BYTES);
    let device = KeyPair::generate().unwrap();

    let host = remote_client::pair_qr(&qr.payload, &device, "Michael's iPhone").unwrap();

    assert_eq!(
        (host.id.as_str(), host.name.as_str()),
        (studio.key.id().as_str(), "Studio Mac")
    );
    let state = studio.state();
    assert!(state.pairing.is_none(), "pairing mode closes");
    let [paired] = &state.devices[..] else {
        panic!("{:?}", state.devices)
    };
    assert_eq!(
        (paired.name.as_str(), paired.level, paired.id.as_str()),
        (
            "Michael's iPhone",
            AccessLevel::Control,
            device.id().as_str()
        )
    );
    let mut client = studio.connect(&device).unwrap();
    client.call(Command::Snapshot).unwrap();
    let notices = || paired_notices(&studio);
    assert_eq!(notices(), [("Michael's iPhone".to_string(), device.id())]);
    studio
        .host(Command::DismissPairedNotice {
            device_id: device.id(),
        })
        .unwrap();
    assert!(notices().is_empty());
}

#[test]
fn pairing_by_code_notes_nothing_in_the_inbox() {
    let studio = Studio::start(0);
    studio.on();
    studio.pair(&KeyPair::generate().unwrap(), "MacBook");
    assert!(paired_notices(&studio).is_empty());
}

/// The devices the Inbox notes as paired by QR code: name and id.
fn paired_notices(studio: &Studio) -> Vec<(String, String)> {
    let snapshot: Snapshot =
        serde_json::from_value(studio.host(Command::Snapshot).unwrap()).unwrap();
    let notices = snapshot
        .workspace_notes
        .into_iter()
        .filter_map(|note| match note {
            WorkspaceNote::DevicePaired(notice) => Some((notice.device_name, notice.device_id)),
            _ => None,
        });
    notices.collect()
}

fn decode(text: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap()
}

#[test]
fn a_spent_qr_code_is_refused_and_after_pairing_reopens_counts_a_wrong_try() {
    let studio = Studio::start(0);
    studio.on();
    let qr = studio.open_qr();
    remote_client::pair_qr(&qr.payload, &KeyPair::generate().unwrap(), "iPhone").unwrap();

    let second = KeyPair::generate().unwrap();
    match remote_client::pair_qr(&qr.payload, &second, "Stranger's iPhone") {
        Err(RemoteError::Refused(reason)) => assert!(reason.contains("not open"), "{reason}"),
        other => panic!("{other:?}"),
    }
    studio.open_pairing();
    match remote_client::pair_qr(&qr.payload, &second, "Stranger's iPhone") {
        Err(RemoteError::Refused(reason)) => assert_eq!(reason, "The QR code did not match"),
        other => panic!("{other:?}"),
    }
    assert_eq!(studio.devices().len(), 1, "only the first phone paired");
    assert!(studio.state().pairing.is_some(), "one wrong try of three");
}

#[test]
fn the_third_wrong_proof_closes_pairing_and_the_right_one_no_longer_works() {
    let studio = Studio::start(0);
    studio.on();
    let qr = studio.open_qr();
    let mut wrong = qr.payload.clone();
    wrong.secret = base64(&[7; QR_SECRET_BYTES]);
    let device = KeyPair::generate().unwrap();
    for left_open in [true, true, false] {
        match remote_client::pair_qr(&wrong, &device, "iPhone") {
            Err(RemoteError::Refused(reason)) => {
                assert_eq!(reason, "The QR code did not match")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(studio.state().pairing.is_some(), left_open);
    }
    assert!(remote_client::pair_qr(&qr.payload, &device, "iPhone").is_err());
    assert!(studio.devices().is_empty());
    assert!(
        studio.host(Command::PairingQr).is_err(),
        "no QR code to show"
    );
}

#[test]
fn a_qr_code_scanned_after_two_minutes_finds_pairing_closed() {
    let studio = Studio::start(0);
    studio.on();
    let qr = studio.open_qr();
    studio
        .clock
        .fetch_add(PAIRING_MS + 1_000, Ordering::Relaxed);
    let device = KeyPair::generate().unwrap();
    match remote_client::pair_qr(&qr.payload, &device, "iPhone") {
        Err(RemoteError::Refused(reason)) => assert!(reason.contains("not open"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(studio.devices().is_empty());
    assert!(studio.host(Command::PairingQr).is_err());
}

#[test]
fn a_qr_code_pins_the_host_key_so_another_machine_gets_nothing() {
    let studio = Studio::start(0);
    studio.on();
    let mut qr = studio.open_qr().payload;
    qr.host_key = base64(&KeyPair::generate().unwrap().public_key());
    let device = KeyPair::generate().unwrap();
    let pinned = remote_client::pair_qr(&qr, &device, "iPhone");
    assert!(matches!(pinned, Err(RemoteError::KeyChanged)), "{pinned:?}");
    assert!(studio.devices().is_empty());
    assert!(studio.state().pairing.is_some(), "nothing reached /pair");
}

#[test]
fn a_relaying_machine_with_its_own_certificate_fails_confirmation_on_both_sides() {
    let studio = Studio::start(0);
    studio.on();
    let code = studio.open_pairing();
    let relay = Relay::start(studio.address());
    let device = KeyPair::generate().unwrap();

    let relayed = remote_client::pair(&relay.address, &code, &device, "MacBook");

    // The host's confirmation check fails, so it refuses and the device stores nothing.
    match relayed {
        Err(RemoteError::Refused(reason)) => assert!(reason.contains("did not match"), "{reason}"),
        other => panic!("{other:?}"),
    }
    assert!(studio.devices().is_empty(), "the host stores nothing");
}

/// A machine in the middle: it answers TLS with its own key and relays the WebSocket messages
/// of one pairing exchange to the host.
struct Relay {
    address: String,
}
impl Relay {
    fn start(host: String) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let relay_key = KeyPair::generate().unwrap();
        let pkcs8 = relay_key.pkcs8_der().unwrap();
        let key_pair = rcgen::KeyPair::try_from(pkcs8.as_slice()).unwrap();
        let certificate = rcgen::CertificateParams::new(vec!["wiffletree-host".into()])
            .unwrap()
            .self_signed(&key_pair)
            .unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(
                    vec![certificate.der().clone()],
                    rustls::pki_types::PrivateKeyDer::Pkcs8(pkcs8.into()),
                )
                .unwrap(),
        );
        std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), tcp);
            let mut device = tungstenite::accept(tls).unwrap();
            let mut host = raw_pair_socket(&host);
            // Device, host, device, host: the four messages of the exchange.
            for turn in 0..4 {
                let (from, to) = match turn % 2 {
                    0 => (
                        &mut device as &mut dyn Relayed,
                        &mut host as &mut dyn Relayed,
                    ),
                    _ => (
                        &mut host as &mut dyn Relayed,
                        &mut device as &mut dyn Relayed,
                    ),
                };
                let Some(message) = from.next() else { return };
                to.put(message);
            }
        });
        Self { address }
    }
}
trait Relayed {
    fn next(&mut self) -> Option<tungstenite::Message>;
    fn put(&mut self, message: tungstenite::Message);
}
impl<S: std::io::Read + std::io::Write> Relayed for tungstenite::WebSocket<S> {
    fn next(&mut self) -> Option<tungstenite::Message> {
        loop {
            match self.read().ok()? {
                message @ tungstenite::Message::Text(_) => return Some(message),
                tungstenite::Message::Close(_) => return None,
                _ => {}
            }
        }
    }
    fn put(&mut self, message: tungstenite::Message) {
        let _ = self.send(message);
    }
}

#[test]
fn an_unknown_device_is_unpaired_and_a_changed_host_key_is_refused_before_any_request() {
    let studio = Studio::start(0);
    studio.on();
    let stranger = KeyPair::generate().unwrap();
    assert!(matches!(
        studio.connect(&stranger),
        Err(RemoteError::Unpaired)
    ));
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let other_host = KeyPair::generate().unwrap();
    let refused = remote_client::connect(&studio.address(), &other_host.public_key(), &device);
    assert!(
        matches!(refused, Err(RemoteError::KeyChanged)),
        "{:?}",
        refused.err()
    );
    let device_state = &studio.devices()[0];
    assert_eq!(
        device_state.last_connected_at, None,
        "the host never got as far as the challenge"
    );
    let connected = studio.connect(&device).unwrap();
    assert_eq!(
        connected.socket.level,
        AccessLevel::Control,
        "the verdict names the level"
    );
    assert!(studio.devices()[0].last_connected_at.is_some());
    studio.level(&device, AccessLevel::ViewOnly);
    let lowered = studio.connect(&device).unwrap();
    assert_eq!(lowered.socket.level, AccessLevel::ViewOnly);
}

#[test]
fn the_advertisement_has_its_fields_and_says_when_pairing_is_open() {
    let studio = Studio::start(0);
    let port = studio.on();
    let txt = || {
        let advertised = studio.advertised.lock().unwrap().clone().unwrap();
        assert_eq!((advertised.0.as_str(), advertised.1), ("Studio Mac", port));
        advertised
            .2
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let fields = txt();
    assert_eq!(fields["id"], short_id(&studio.key.id()));
    assert_eq!(fields["id"].len(), 16, "the first 8 bytes in hex");
    assert_eq!(fields["name"], "Studio Mac");
    assert_eq!(fields["version"], build_version());
    assert_eq!(fields["pairing"], "0");
    studio.open_pairing();
    assert_eq!(txt()["pairing"], "1");
    studio.host(Command::CancelPairing).unwrap();
    assert_eq!(txt()["pairing"], "0");
    studio
        .host(Command::SetRemoteAccess { enabled: false })
        .unwrap();
    assert!(
        studio.advertised.lock().unwrap().is_none(),
        "nothing while off"
    );
}

#[test]
fn view_only_reads_but_refuses_a_send_and_stores_nothing() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "Office iMac");
    studio.level(&device, AccessLevel::ViewOnly);
    let mut client = studio.connect(&device).unwrap();
    let coordinator = studio.coordinator.clone();

    let refused = client.call(send("view-only", &coordinator)).unwrap_err();

    assert_eq!(
        refused,
        "View only: Studio Mac refuses changes from this device"
    );
    for read in [
        Command::Snapshot,
        Command::Messages {
            session_id: coordinator.clone(),
            before: None,
            limit: 50,
        },
        Command::Settings,
    ] {
        client.call(read).unwrap();
    }
    let messages = studio
        .host(Command::Messages {
            session_id: coordinator,
            before: None,
            limit: 50,
        })
        .unwrap();
    assert!(
        !messages.to_string().contains("view-only"),
        "nothing is stored: {messages}"
    );
}

#[test]
fn a_control_device_cannot_call_mark_ticket() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "iPhone");
    let mut client = studio.connect(&device).unwrap();
    let arguments = serde_json::json!({"ticket_id": "t", "word": "ready", "number": 4,
        "head": "h", "base": "main"});
    let coordinator = &studio.coordinator;
    for command in [
        serde_json::json!({"type": "mark_ticket", "ticket_id": "t", "word": "ready"}),
        serde_json::json!({"type": "tool", "token": coordinator, "name": "mark_ticket",
            "args": arguments}),
        serde_json::json!({"type": "agent_tool", "session_id": coordinator,
            "name": "mark_ticket", "arguments": arguments}),
    ] {
        let call = serde_json::json!({"version": 2, "id": "x", "command": command});
        client.socket.send(&call).unwrap();
        let answer: Value = client.socket.receive().unwrap();
        let error = answer["error"].as_str().unwrap();
        assert!(
            error.starts_with("Invalid command: unknown variant"),
            "{error}"
        );
    }
}

#[test]
fn only_a_device_at_control_settles_a_hand_check() {
    let studio = Studio::start(0);
    let coordinator = studio.coordinator.clone();
    let Studio { data, service, .. } = studio;
    drop(service);
    let mut host = workspace_host::Host::open_set_up(data.path()).unwrap();
    let project = host.session(&coordinator).unwrap().project_id;
    let ids: Vec<String> = ["hand-check:t1:w", "hand-check:t2:w"]
        .map(|operation| {
            let raised = host.request_attention(&coordinator, "local", operation, "Try it", &[]);
            raised.unwrap().id
        })
        .into();
    drop(host);
    // Each is asked by its ticket's mark, or the start would withdraw it.
    let db = rusqlite::Connection::open(data.path().join("workspace.sqlite3")).unwrap();
    for (ticket, id) in ["t1", "t2"].iter().zip(&ids) {
        let pr = serde_json::json!({"number": 4, "url": "", "state": "open", "draft": false,
            "base": "main", "head": "h", "merge_state": "clean", "checks": "success",
            "unresolved_threads": 0, "comments": {}});
        let word = serde_json::json!({"id": "w", "kind": "held", "number": 4, "head": "h",
            "base": "main", "reason": "It waits", "at": 1, "hand_check": "Try it"});
        let row = serde_json::json!({"id": ticket, "project_id": project,
            "coordinator_id": coordinator, "repository_id": "r", "title": "T", "brief": "",
            "worktree": "", "branch": "", "state": "closed", "pull_request": pr,
            "merge_word": word});
        let insert = "INSERT INTO tickets (id,coordinator_id,data) VALUES (?1,?2,?3)";
        db.execute(insert, [*ticket, &coordinator, &row.to_string()])
            .unwrap();
        let check = serde_json::json!({"ticket_id": ticket, "number": 4, "head": "h",
            "base": "main", "text": "Try it"});
        let set = "UPDATE attention SET data=json_set(data,'$.hand_check',json(?2)) WHERE id=?1";
        db.execute(set, [id, &check.to_string()]).unwrap();
    }
    drop(db);
    let studio = Studio::from(data, 0, coordinator.clone());
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "iPhone");
    let settles = || {
        let answer = Command::ResolveAttention {
            id: ids[0].clone(),
            answer: "It works".into(),
            revision: None,
        };
        let dismiss = Command::DismissAttention { id: ids[1].clone() };
        [answer, dismiss]
    };
    // The hand checks that wait, by their data.
    let open = |studio: &Studio| {
        let snapshot = studio.host(Command::Snapshot).unwrap();
        let items: Vec<Attention> = serde_json::from_value(snapshot["attention"].clone()).unwrap();
        (items.iter())
            .filter(|item| ids.contains(&item.id) && item.hand_check.is_some())
            .count()
    };
    let messages = |studio: &Studio| -> Vec<Message> {
        let read = Command::Messages {
            session_id: coordinator.clone(),
            before: None,
            limit: 50,
        };
        serde_json::from_value(studio.host(read).unwrap()).unwrap()
    };
    assert_eq!(open(&studio), 2);
    studio.level(&device, AccessLevel::ViewOnly);
    let mut client = studio.connect(&device).unwrap();
    for command in settles() {
        let refused = client.call(command).unwrap_err();
        assert!(refused.starts_with("View only"), "{refused}");
    }
    // Not paired at all, and no longer paired.
    let stranger = KeyPair::generate().unwrap();
    assert!(studio.connect(&stranger).is_err());
    let removed = KeyPair::generate().unwrap();
    studio.pair(&removed, "iPad");
    let mut gone = studio.connect(&removed).unwrap();
    let device_id = removed.id();
    (studio.host(Command::RemoveDevice { device_id })).unwrap();
    for command in settles() {
        let request = serde_json::json!({"version": 2, "id": "x", "command": command});
        let _ = gone.socket.send(&request);
        assert!(gone.socket.receive::<Value>().is_err());
    }
    assert_eq!(open(&studio), 2);
    assert!(messages(&studio).is_empty());
    studio.level(&device, AccessLevel::Control);
    let mut client = studio.connect(&device).unwrap();
    for command in settles() {
        client.call(command).unwrap();
    }
    assert_eq!(open(&studio), 0);
    // Settled as hand checks: the mark's wake tells of each, and nothing else does.
    let told = messages(&studio);
    let by = |ticket: &str| {
        let id = format!("pr:{ticket}:look:w:1");
        &told.iter().find(|m| m.id == id).unwrap().body
    };
    assert!(by("t1").contains("answered its hand check: \"It works\""));
    assert!(by("t2").contains("dismissed, not answered"));
    assert!(told.iter().all(|m| !m.id.starts_with("answer:")));
}

#[test]
fn no_remote_device_can_grant_access_or_stop_the_host() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    for command in [
        Command::OpenPairing,
        Command::SetDeviceLevel {
            device_id: device.id(),
            level: AccessLevel::Control,
        },
        Command::RemoveDevice {
            device_id: device.id(),
        },
        Command::SetRemoteAccess { enabled: false },
        Command::RemoteAccess,
    ] {
        assert_eq!(
            client.call(command).unwrap_err(),
            "Only Studio Mac itself can change remote access"
        );
    }
    for command in [
        Command::StopAgentsAndQuit,
        Command::RestartHost {
            when: RestartWhen::Now,
        },
    ] {
        assert!(client.call(command).is_err());
    }
    assert!(studio.state().pairing.is_none());
    client.call(Command::Snapshot).unwrap();
}

#[test]
fn path_rules_bound_what_a_device_reads_and_lists() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    let home = std::env::var("HOME").unwrap();
    // Control may list the home folder, to choose a repository.
    client
        .call(Command::ListFolder {
            path: home.clone().into(),
        })
        .unwrap();
    // No device reads host paths as attachments.
    let inspect = client.call(Command::InspectAttachments {
        paths: vec![Path::new(&home).join(".ssh/id_ed25519")],
    });
    assert!(inspect.is_err());
    // A symlink out of a project folder is refused.
    let workspace = studio.host(Command::Settings).unwrap()["workspaces_dir"]
        .as_str()
        .unwrap()
        .to_owned();
    let worktree = tempfile::tempdir_in(&workspace).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", worktree.path().join("creds")).unwrap();
    let read = client.call(Command::ReadFile {
        path: worktree.path().join("creds"),
        max_bytes: 1024,
    });
    assert!(read.is_err(), "{read:?}");
    let resolved = client
        .call(Command::ResolvePaths {
            references: vec!["creds".into(), "/etc/hosts".into()],
            bases: vec![worktree.path().into()],
        })
        .unwrap();
    assert_eq!(
        resolved,
        serde_json::json!([null, null]),
        "outside the roots"
    );

    studio.level(&device, AccessLevel::ViewOnly);
    let mut client = studio.connect(&device).unwrap();
    let listed = client.call(Command::ListFolder { path: home.into() });
    assert!(listed.is_err(), "View only cannot list the home folder");
    let scan = client.call(Command::DiscoverRepositories {
        folders: vec![workspace],
    });
    assert_eq!(
        scan.unwrap_err(),
        "View only: Studio Mac refuses changes from this device"
    );
}

#[test]
fn changing_a_level_or_removing_a_device_closes_its_connection_at_once() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "Michael's MacBook Air");
    let mut client = studio.connect(&device).unwrap();
    until("the device to show as connected", || {
        studio.devices()[0].connected
    });

    studio.level(&device, AccessLevel::ViewOnly);

    assert!(client.closed());
    let mut client = studio.connect(&device).unwrap();
    assert!(
        client
            .call(send("lowered", &studio.coordinator))
            .unwrap_err()
            .starts_with("View only")
    );

    studio
        .host(Command::RemoveDevice {
            device_id: device.id(),
        })
        .unwrap();

    assert!(client.closed());
    assert!(matches!(
        studio.connect(&device),
        Err(RemoteError::Unpaired)
    ));
    assert!(studio.devices().is_empty());
}

#[test]
fn a_device_subscribed_to_attention_hears_only_the_count() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    let attention_only = Command::Subscribe {
        after: None,
        kinds: Some(vec![EventKindName::Attention]),
    };
    client.send(attention_only);
    let mut events = vec![];
    let mut next = |client: &mut Connection| loop {
        let message: Value = client.socket.receive().unwrap();
        if let Some(event) = message.get("event") {
            let event: Event = serde_json::from_value(event.clone()).unwrap();
            events.push(event.kind.clone());
            return event.kind;
        }
    };
    assert_eq!(next(&mut client), attention(1), "the count at once");
    // A rename changes state, which this subscriber does not hear about; answering the
    // question changes the count, which it does.
    let snapshot = client.call(Command::Snapshot).unwrap();
    let project = snapshot["projects"][0]["id"].as_str().unwrap().to_owned();
    studio
        .host(Command::RenameProject {
            project_id: project,
            name: "Tide alerts, renamed".into(),
        })
        .unwrap();
    let question = snapshot["attention"][0]["id"].as_str().unwrap().to_owned();
    client.send(Command::DismissAttention { id: question });
    assert_eq!(next(&mut client), attention(0));
    assert!(
        events
            .iter()
            .all(|kind| matches!(kind, EventKind::Attention { .. })),
        "{events:?}"
    );
}

#[test]
fn a_host_reached_by_name_is_reached_by_it_again_before_any_browsing() {
    let studio = Studio::start(0);
    let port = studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let browsed = Arc::new(AtomicUsize::new(0));
    let counted = browsed.clone();
    let discover = Box::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
        Discovered::default()
    });
    // A name, as typed for a host over Tailscale, where nothing is browsed.
    let by_name = format!("localhost:{port}");
    let launcher = RemoteLaunch::new(
        studio.key.public_key(),
        device,
        vec![by_name.clone()],
        discover,
    );
    let reached = launcher.state();
    let client = Client {
        name: "Wiffletree".into(),
        kind: "desktop".into(),
    };
    let client = HostClient::keep_connecting(Box::new(launcher), client, Box::new(|_| {})).unwrap();
    // The first try is the client's worker's, so the snapshot waits for it.
    let snapshot = client.request(Command::Snapshot).unwrap();
    snapshot.recv_blocking().unwrap().unwrap();
    assert_eq!(reached.lock().unwrap().address, Some(by_name));
    assert_eq!(browsed.load(Ordering::Relaxed), 0, "never browsed");
    client.stop();
}

#[test]
fn another_key_at_a_lan_address_is_passed_over_and_at_a_name_is_a_changed_key() {
    let (studio, office) = (Studio::start(0), Studio::start(0));
    studio.on();
    office.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    // Studio Mac's old LAN address now belongs to another Wiffletree Mac.
    let launch = |addresses: Vec<String>, same_name_other_id| {
        let discovered = Discovered {
            addresses,
            same_name_other_id,
        };
        let discover = Box::new(move || discovered.clone());
        let mut launcher = RemoteLaunch::new(
            studio.key.public_key(),
            device.clone(),
            vec![office.address()],
            discover,
        );
        let reached = launcher.state();
        let connected = launcher.connect(&std::sync::atomic::AtomicBool::new(false));
        let turnaway = reached.lock().unwrap().turnaway;
        (connected.map(|_| ()).map_err(|e| e.to_string()), turnaway)
    };

    let key_changed = Some(remote_launch::Turnaway::KeyChanged);
    assert_eq!(launch(vec![studio.address()], false), (Ok(()), None));
    // A host advertising Studio Mac's name under another id says nothing once Studio Mac answers.
    assert_eq!(launch(vec![studio.address()], true), (Ok(()), None));
    let (missing, turnaway) = launch(vec![], false);
    assert!(missing.unwrap_err().contains("another machine"));
    assert_eq!(
        turnaway, None,
        "another Mac at an old address is no key change"
    );
    // An address found under Studio Mac's id that shows another key is one.
    let (changed, turnaway) = launch(vec![office.address()], false);
    assert!(changed.is_err());
    assert_eq!(turnaway, key_changed);
    // So is Studio Mac's name advertised under another id, as after a reinstall.
    let (reinstalled, turnaway) = launch(vec![], true);
    assert!(reinstalled.is_err());
    assert_eq!(turnaway, key_changed);

    // A name, as typed over Tailscale where nothing is browsed, names one machine: another key
    // there is Studio Mac's key changed, at once.
    let port = office.address().rsplit_once(':').unwrap().1.to_owned();
    let browsed = Arc::new(AtomicUsize::new(0));
    let counted = browsed.clone();
    let mut by_name = RemoteLaunch::new(
        studio.key.public_key(),
        device.clone(),
        vec![format!("localhost:{port}")],
        Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            Discovered::default()
        }),
    );
    let reached = by_name.state();
    assert!(
        by_name
            .connect(&std::sync::atomic::AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(reached.lock().unwrap().turnaway, key_changed);
    assert_eq!(browsed.load(Ordering::Relaxed), 0, "never browsed");
}

#[test]
fn subscribing_again_changes_the_kinds_without_a_new_cursor_or_a_gap() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    let subscribe = |after: Option<Cursor>, kinds| Command::Subscribe { after, kinds };
    let narrow = Some(vec![EventKindName::Attention]);
    let subscribed = client.call(subscribe(None, narrow)).unwrap();
    let cursor: Cursor = serde_json::from_value(subscribed["cursor"].clone()).unwrap();
    let next = |client: &mut Connection| loop {
        let message: Value = client.socket.receive().unwrap();
        if let Some(event) = message.get("event") {
            return serde_json::from_value::<Event>(event.clone()).unwrap().kind;
        }
    };
    assert_eq!(next(&mut client), attention(1));

    let snapshot = client.call(Command::Snapshot).unwrap();
    let project = snapshot["projects"][0]["id"].as_str().unwrap().to_owned();
    let rename = |name: &str| Command::RenameProject {
        project_id: project.clone(),
        name: name.into(),
    };
    // While narrowed, a rename's state event is skipped and the count's arrives.
    studio.host(rename("Narrowed")).unwrap();
    let question = snapshot["attention"][0]["id"].as_str().unwrap().to_owned();
    client.send(Command::DismissAttention { id: question });
    assert_eq!(next(&mut client), attention(0));

    // Widened in place: answered with no cursor, and the next change arrives.
    assert_eq!(client.call(subscribe(None, None)), Ok(Value::Null));
    studio.host(rename("Widened")).unwrap();
    assert_eq!(next(&mut client), EventKind::State);

    let error = client.call(subscribe(Some(cursor), None)).unwrap_err();
    assert!(error.contains("without after"), "{error}");
}

#[test]
fn an_upload_resumes_after_a_drop_and_is_stored_once_with_its_message() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let file: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let upload = |client: &mut Connection, offset: usize| -> Uploaded {
        let end = (offset + UPLOAD_PIECE_BYTES).min(file.len());
        let piece = client.call(Command::UploadAttachment {
            upload_id: "u1".into(),
            name: "shot.png".into(),
            offset: offset as u64,
            bytes: base64(&file[offset..end]),
        });
        serde_json::from_value(piece.unwrap()).unwrap()
    };
    let mut client = studio.connect(&device).unwrap();
    assert_eq!(upload(&mut client, 0).stored, UPLOAD_PIECE_BYTES as u64);
    // The connection drops, and the device sends the first piece again.
    drop(client);
    let mut client = studio.connect(&device).unwrap();
    let mut stored = upload(&mut client, 0).stored as usize;
    assert_eq!(stored, UPLOAD_PIECE_BYTES, "the piece is stored once");
    while stored < file.len() {
        stored = upload(&mut client, stored).stored as usize;
    }
    let message = Command::Send {
        id: "with-shot".into(),
        sender: None,
        recipient: studio.coordinator.clone(),
        body: "Here is the screenshot".into(),
        attachments: vec![],
        uploads: vec!["u1".into()],
    };
    let sent: Message = serde_json::from_value(client.call(message.clone()).unwrap()).unwrap();
    let [attachment] = &sent.attachments[..] else {
        panic!("{:?}", sent.attachments)
    };
    assert_eq!(
        (attachment.name().as_str(), attachment.size),
        ("shot.png", 300_000)
    );
    assert_eq!(std::fs::read(&attachment.path).unwrap(), file);
    assert!(
        !studio.data.path().join("uploads/u1/shot.png").exists(),
        "the upload is used up"
    );
    // Its reply lost, the message is sent again with its id and stored once.
    client.call(message).unwrap();
    let messages = studio
        .host(Command::Messages {
            session_id: studio.coordinator.clone(),
            before: None,
            limit: 50,
        })
        .unwrap();
    let stored = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["id"] == "with-shot");
    assert_eq!(stored.count(), 1, "{messages}");
}

#[test]
fn an_exchange_begun_before_pairing_reopened_cannot_complete() {
    use workspace_core::pairing::{CodeExchange, Side, confirmation, transcript};
    let studio = Studio::start(0);
    studio.on();
    let code = studio.open_pairing();
    let device = KeyPair::generate().unwrap();
    let mut socket = raw_pair_socket(&studio.address());
    let (exchange, message) = CodeExchange::start(Side::Device, &code).unwrap();
    put(
        &mut socket,
        &PairStart {
            method: PAIR_METHOD_CODE.into(),
            device_name: "MacBook".into(),
            device_key: base64(&device.public_key()),
            spake: Some(base64(&message)),
            proof: None,
        },
    );
    let PairReply::Spake { spake, host_name } = take(&mut socket) else {
        panic!("no SPAKE2 message")
    };
    // The human cancels and opens pairing again while the device is still typing.
    studio.host(Command::CancelPairing).unwrap();
    studio.open_pairing();
    use base64::Engine as _;
    let theirs = base64::engine::general_purpose::STANDARD
        .decode(spake)
        .unwrap();
    let key = exchange.finish(&theirs).unwrap();
    let transcript = transcript(
        &studio.key.public_key(),
        &device.public_key(),
        "MacBook",
        &host_name,
    );
    let confirm = base64(&confirmation(&key, Side::Device, &transcript));
    put(&mut socket, &PairConfirm { confirm });

    let reply: PairReply = take(&mut socket);

    assert!(matches!(reply, PairReply::Refused { .. }), "{reply:?}");
    assert!(studio.devices().is_empty());
    assert!(
        studio.state().pairing.is_some(),
        "the new pairing mode stays open"
    );
}

#[test]
fn a_device_pairs_while_another_exchange_is_unfinished() {
    let studio = Studio::start(0);
    studio.on();
    let code = studio.open_pairing();
    let (_, message) = pairing::CodeExchange::start(pairing::Side::Device, &code).unwrap();
    let waiting = KeyPair::generate().unwrap();
    let mut unfinished = raw_pair_socket(&studio.address());
    let start = PairStart {
        method: PAIR_METHOD_CODE.into(),
        device_name: "iPad".into(),
        device_key: base64(&waiting.public_key()),
        spake: Some(base64(&message)),
        proof: None,
    };
    put(&mut unfinished, &start);
    assert!(matches!(
        take::<PairReply>(&mut unfinished),
        PairReply::Spake { .. }
    ));
    let device = KeyPair::generate().unwrap();
    remote_client::pair(&studio.address(), &code, &device, "iPhone").unwrap();
    // The code works once: the exchange begun first no longer completes.
    let confirm = PairConfirm {
        confirm: base64(&[0; 32]),
    };
    put(&mut unfinished, &confirm);
    assert!(matches!(
        take::<PairReply>(&mut unfinished),
        PairReply::Refused { .. }
    ));
    assert_eq!(studio.devices().len(), 1);
}

#[test]
fn no_try_is_checked_after_the_third_wrong_one() {
    let studio = Studio::start(0);
    studio.on();
    let code = studio.open_pairing();
    let device = KeyPair::generate().unwrap();
    let (exchange, message) = pairing::CodeExchange::start(pairing::Side::Device, &code).unwrap();
    let mut begun = raw_pair_socket(&studio.address());
    let start = PairStart {
        method: PAIR_METHOD_CODE.into(),
        device_name: "iPad".into(),
        device_key: base64(&device.public_key()),
        spake: Some(base64(&message)),
        proof: None,
    };
    put(&mut begun, &start);
    let PairReply::Spake { spake, host_name } = take(&mut begun) else {
        panic!("no exchange began");
    };
    let wrong = format!("{:04}", (code.parse::<u32>().unwrap() + 1) % 10_000);
    let other = KeyPair::generate().unwrap();
    for _ in 0..PAIRING_TRIES {
        let tried = remote_client::pair(&studio.address(), &wrong, &other, "MacBook");
        assert!(matches!(tried, Err(RemoteError::Refused(_))), "{tried:?}");
    }
    // The right code, in an exchange begun while pairing was open.
    let key = exchange.finish(&decode(&spake)).unwrap();
    let transcript = pairing::transcript(
        &studio.key.public_key(),
        &device.public_key(),
        "iPad",
        &host_name,
    );
    let confirm = pairing::confirmation(&key, pairing::Side::Device, &transcript);
    let confirm = PairConfirm {
        confirm: base64(&confirm),
    };
    put(&mut begun, &confirm);
    let refused: PairReply = take(&mut begun);
    assert!(
        matches!(&refused, PairReply::Refused { reason } if reason.contains("Pairing closed")),
        "{refused:?}"
    );
    assert!(studio.devices().is_empty());
}

#[test]
fn a_device_answering_with_a_malformed_id_is_unpaired() {
    let studio = Studio::start(0);
    studio.on();
    for _ in 0..3 {
        let mut socket = raw_socket(&studio.address(), V1_PATH);
        let _: Challenge = take(&mut socket);
        put(
            &mut socket,
            &ChallengeAnswer {
                device_id: "aéa".into(),
                signature: base64(&[0; 64]),
            },
        );
        let verdict: ChallengeVerdict = take(&mut socket);
        assert_eq!(verdict, ChallengeVerdict::Unpaired);
    }
    // The host still serves a paired device.
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    studio.connect(&device).unwrap();
}

#[test]
fn a_burst_of_pings_sent_at_once_is_answered_in_full() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    let socket = &mut client.socket.socket;
    for n in 0..200 {
        let ping = Request {
            version: PROTOCOL_VERSION,
            id: format!("ping-{n}"),
            command: Command::Ping,
        };
        let text = serde_json::to_string(&ping).unwrap();
        socket.write(tungstenite::Message::text(text)).unwrap();
    }
    socket.flush().unwrap();
    socket
        .get_mut()
        .sock
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    let answered = (0..200)
        .filter(|_| matches!(socket.read(), Ok(tungstenite::Message::Text(_))))
        .count();
    assert_eq!(answered, 200);
    // Removing the device still closes the connection at once.
    studio
        .host(Command::RemoveDevice {
            device_id: device.id(),
        })
        .unwrap();
    assert!(client.closed());
}

#[test]
fn a_reply_over_4_mib_reaches_the_device_and_later_replies_follow_it() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    let snapshot: Snapshot =
        serde_json::from_value(studio.host(Command::Snapshot).unwrap()).unwrap();
    let project = &snapshot.projects[0];
    let home = (project.home.clone().map(Into::into))
        .unwrap_or_else(|| studio.data.path().join("projects").join(&project.id));
    std::fs::create_dir_all(&home).unwrap();
    let image = home.join("screenshot.png");
    std::fs::write(&image, vec![7u8; 6 << 20]).unwrap();

    let read: FileContents = serde_json::from_value(
        client
            .call(Command::ReadFile {
                path: image,
                max_bytes: 8 << 20,
            })
            .unwrap(),
    )
    .unwrap();
    assert_eq!(decode(&read.data).len(), 6 << 20);
    client.call(Command::Ping).unwrap();
}

#[test]
fn an_unused_upload_is_deleted_after_an_hour_with_nothing_else_happening() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    client
        .call(Command::UploadAttachment {
            upload_id: "idle".into(),
            name: "note.txt".into(),
            offset: 0,
            bytes: base64(b"note"),
        })
        .unwrap();
    let staged = studio.data.path().join("uploads/idle/note.txt");
    assert!(staged.exists());

    studio
        .clock
        .fetch_add(UPLOAD_KEPT_MS + 1_000, Ordering::Relaxed);
    // Any event the host handles, such as a read or the listener's minute tick, expires it.
    client.call(Command::Snapshot).unwrap();

    assert!(!staged.exists(), "the upload is deleted");
    let send = Command::Send {
        id: "late".into(),
        sender: None,
        recipient: studio.coordinator.clone(),
        body: "The note".into(),
        attachments: vec![],
        uploads: vec!["idle".into()],
    };
    assert!(client.call(send).is_err());
}

#[test]
fn a_padded_name_over_100_characters_pairs_and_is_kept_trimmed() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    let long = format!("  Michael's {}  ", "MacBook Air ".repeat(12));
    let code = studio.open_pairing();

    remote_client::pair(&studio.address(), &code, &device, &long).unwrap();

    let [paired] = &studio.devices()[..] else {
        panic!("{:?}", studio.devices())
    };
    assert_eq!(paired.name, workspace_core::pairing::device_name(&long));
    assert_eq!(paired.name.chars().count(), 100);
    assert!(!paired.name.starts_with(' '));
}

#[test]
fn a_message_with_uploads_sent_again_after_a_restart_is_answered_from_the_store() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    client
        .call(Command::UploadAttachment {
            upload_id: "u1".into(),
            name: "shot.png".into(),
            offset: 0,
            bytes: base64(b"png"),
        })
        .unwrap();
    let message = Command::Send {
        id: "kept".into(),
        sender: None,
        recipient: studio.coordinator.clone(),
        body: "The screenshot".into(),
        attachments: vec![],
        uploads: vec!["u1".into()],
    };
    client.call(message.clone()).unwrap();
    drop(client);
    studio.service.shutdown();
    let Studio {
        data, coordinator, ..
    } = studio;
    let restarted = Studio::from(data, 0, coordinator);
    restarted.on();
    let mut client = restarted.connect(&device).unwrap();

    let again: Message = serde_json::from_value(client.call(message).unwrap()).unwrap();

    assert_eq!(again.id, "kept");
    assert_eq!(again.attachments[0].name(), "shot.png");
    let messages = restarted
        .host(Command::Messages {
            session_id: restarted.coordinator.clone(),
            before: None,
            limit: 50,
        })
        .unwrap();
    let stored = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["id"] == "kept");
    assert_eq!(stored.count(), 1);
}

#[test]
fn a_resend_naming_another_upload_is_refused_and_leaves_that_upload_alone() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    for (id, name) in [("first", "shot.png"), ("second", "notes.txt")] {
        client
            .call(Command::UploadAttachment {
                upload_id: id.into(),
                name: name.into(),
                offset: 0,
                bytes: base64(name.as_bytes()),
            })
            .unwrap();
    }
    let send = |id: &str, upload: &str| Command::Send {
        id: id.into(),
        sender: None,
        recipient: studio.coordinator.clone(),
        body: "Look".into(),
        attachments: vec![],
        uploads: vec![upload.into()],
    };
    client.call(send("look", "first")).unwrap();

    let reused = client.call(send("look", "second")).unwrap_err();

    assert_eq!(reused, "Message ID reused with a different payload");
    assert!(studio.data.path().join("uploads/second/notes.txt").exists());
    let own: Message =
        serde_json::from_value(client.call(send("notes", "second")).unwrap()).unwrap();
    assert_eq!(own.attachments[0].name(), "notes.txt");
    // The original message is still answered when sent again as it was.
    let again: Message =
        serde_json::from_value(client.call(send("look", "first")).unwrap()).unwrap();
    assert_eq!(again.attachments[0].name(), "shot.png");
}

#[test]
fn a_message_and_its_upload_ids_are_stored_together_or_not_at_all() {
    let studio = Studio::start(0);
    studio.on();
    let device = KeyPair::generate().unwrap();
    studio.pair(&device, "MacBook");
    let mut client = studio.connect(&device).unwrap();
    client
        .call(Command::UploadAttachment {
            upload_id: "u1".into(),
            name: "shot.png".into(),
            offset: 0,
            bytes: base64(b"png"),
        })
        .unwrap();
    let store = rusqlite::Connection::open(studio.data.path().join("workspace.sqlite3")).unwrap();
    store
        .execute_batch(
            "CREATE TRIGGER fail BEFORE INSERT ON message_uploads
             BEGIN SELECT RAISE(ABORT, 'injected storage failure'); END;",
        )
        .unwrap();
    let message = Command::Send {
        id: "kept".into(),
        sender: None,
        recipient: studio.coordinator.clone(),
        body: "The screenshot".into(),
        attachments: vec![],
        uploads: vec!["u1".into()],
    };
    let failed = client.call(message.clone()).unwrap_err();
    assert!(failed.contains("injected storage failure"), "{failed}");
    let stored = |id: &str| -> i64 {
        store
            .query_row("SELECT count(*) FROM messages WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .unwrap()
    };
    assert_eq!(
        stored("kept"),
        0,
        "the message is not stored without its upload ids"
    );

    store.execute_batch("DROP TRIGGER fail;").unwrap();
    let sent: Message = serde_json::from_value(client.call(message.clone()).unwrap()).unwrap();
    assert_eq!(sent.attachments[0].name(), "shot.png");
    client.call(message).unwrap();
    assert_eq!(stored("kept"), 1);
}
