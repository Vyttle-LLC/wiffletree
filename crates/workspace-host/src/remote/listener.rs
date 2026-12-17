//! The TCP listener: TLS 1.3 with a self-signed certificate carrying the host's key, then a
//! WebSocket on `/pair` or `/v1`.
use super::{Identity, Shared, ToActor, pairing, slots::Holder, websocket};
use anyhow::{Context, Result, ensure};
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    os::fd::AsRawFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tungstenite::{
    WebSocket,
    handshake::server::{Request, Response},
    protocol::WebSocketConfig,
};
use workspace_core::{MAX_LINE_BYTES, PAIR_PATH, V1_PATH};

/// How long the TLS and WebSocket handshakes, and each step before the host protocol, may take.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the listener waits before it accepts again when it could not.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
/// How often the actor looks for uploads to expire while the host listens.
const TICK: Duration = Duration::from_secs(60);

pub(super) type ServerSocket = WebSocket<StreamOwned<ServerConnection, Paced>>;

/// A device's connection, each step of which must end within `STEP_TIMEOUT`, however many reads
/// and writes the device spreads it over.
pub(super) struct Paced {
    stream: Arc<TcpStream>,
    /// How many bytes the network took, so a device that collects nothing is told from a slow one.
    pub(super) written: u64,
    /// When the step the device is in must end; `None` once the host protocol begins.
    ends: Option<Instant>,
}
impl Paced {
    fn new(stream: Arc<TcpStream>) -> Self {
        let mut paced = Self {
            stream,
            written: 0,
            ends: None,
        };
        paced.begin_step(STEP_TIMEOUT);
        paced
    }
    fn begin_step(&mut self, limit: Duration) {
        self.ends = Some(Instant::now() + limit);
    }
    /// The steps are over: the stream no longer blocks, and has no limit.
    pub(super) fn end_steps(&mut self) -> std::io::Result<()> {
        self.ends = None;
        self.stream.set_nonblocking(true)
    }
    /// The rest of the step, as the stream's timeouts; an error once it is over.
    fn limit(&self) -> std::io::Result<()> {
        let Some(ends) = self.ends else { return Ok(()) };
        let left = ends.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                "The device took too long",
            ));
        }
        // macOS refuses both once the device has closed its end. Nothing blocks then, and what
        // it sent before can still be read.
        let _ = self.stream.set_read_timeout(Some(left));
        let _ = self.stream.set_write_timeout(Some(left));
        Ok(())
    }
}
impl Read for Paced {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.limit()?;
        (&*self.stream).read(buffer)
    }
}
impl Write for Paced {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.limit()?;
        let count = (&*self.stream).write(bytes)?;
        self.written += count as u64;
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        (&*self.stream).flush()
    }
}
impl AsRawFd for Paced {
    fn as_raw_fd(&self) -> i32 {
        self.stream.as_raw_fd()
    }
}

/// Begins the next step of the device's connection.
pub(super) fn begin_step(socket: &mut ServerSocket) {
    socket.get_mut().sock.begin_step(STEP_TIMEOUT);
}

/// Accepts connections until dropped; the port is free again once it is.
pub(crate) struct Listening {
    pub port: u16,
    stopping: Arc<AtomicBool>,
    wake: File,
    accepting: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Listening {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        // Wakes the accepting thread, which then stops and closes the listener.
        let _ = self.wake.write(&[1]);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}

/// Listens on every interface at `port`, or a free one for `0`.
pub(super) fn listen(port: u16, identity: Arc<Identity>, shared: Arc<Shared>) -> Result<Listening> {
    let config = Arc::new(tls_config(&identity)?);
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .with_context(|| format!("Listen on port {port}"))?;
    let port = listener.local_addr()?.port();
    let stopping = Arc::new(AtomicBool::new(false));
    let (stop, requests) = (stopping.clone(), shared.requests.clone());
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) && requests.tell(ToActor::Tick).is_ok() {
            std::thread::sleep(TICK);
        }
    });
    listener.set_nonblocking(true)?;
    let (woken, wake) = websocket::pipe()?;
    let stop = stopping.clone();
    let accepting = std::thread::Builder::new()
        .name("remote-listener".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, peer)) => admit(stream, peer.ip(), &config, &identity, &shared),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        let idle = websocket::IDLE_POLL;
                        websocket::wait(listener.as_raw_fd(), true, false, &woken, idle);
                    }
                    Err(_) => std::thread::sleep(ACCEPT_RETRY),
                }
            }
        })?;
    Ok(Listening {
        port,
        stopping,
        wake,
        accepting: Some(accepting),
    })
}

/// Serves `stream` on a thread of its own. Its slot is taken here, before the next connection is
/// looked at.
fn admit(
    stream: TcpStream,
    address: IpAddr,
    config: &Arc<ServerConfig>,
    identity: &Arc<Identity>,
    shared: &Arc<Shared>,
) {
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let Ok(caller) = super::caller_of(&stream) else {
        return;
    };
    let stream = Arc::new(stream);
    let id = shared.next.fetch_add(1, Ordering::Relaxed);
    if !shared.connections().add(id, address, stream.clone()) {
        return;
    }
    // Forgotten however serving ends, a panic or a thread that never starts included, so no slot
    // is kept.
    let tracked = Tracked {
        shared: shared.clone(),
        id,
        address,
        caller,
    };
    let (config, identity) = (config.clone(), identity.clone());
    let _ = std::thread::Builder::new().spawn(move || {
        if let Err(error) = serve(stream, config, &identity, &tracked) {
            tracked.shared.log_failure(&error);
        }
    });
}

/// A server configuration for TLS 1.3 only, with a self-signed certificate for the host's key.
fn tls_config(identity: &Identity) -> Result<ServerConfig> {
    let pkcs8 = identity.key.pkcs8_der()?;
    let key_pair = rcgen::KeyPair::try_from(pkcs8.as_slice())?;
    let certificate =
        rcgen::CertificateParams::new(vec!["wiffletree-host".into()])?.self_signed(&key_pair)?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate.der().to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8)),
        )?)
}

/// The most a connection buffers for the device: more than the largest message queued for it.
const MAX_WRITE_BUFFER: usize = super::held::REPLY_BYTES + (1 << 20);

/// The WebSocket limits: requests are bounded as on the socket, replies only by the buffer.
fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_LINE_BYTES))
        .max_frame_size(Some(MAX_LINE_BYTES))
        .max_write_buffer_size(MAX_WRITE_BUFFER)
}

fn serve(
    stream: Arc<TcpStream>,
    config: Arc<ServerConfig>,
    identity: &Identity,
    tracked: &Tracked,
) -> Result<()> {
    let mut tls = StreamOwned::new(ServerConnection::new(config)?, Paced::new(stream));
    while tls.conn.is_handshaking() {
        tls.conn.complete_io(&mut tls.sock)?;
    }
    tracked.advance(Holder::Answering(tracked.address))?;
    tls.sock.begin_step(STEP_TIMEOUT);
    let mut path = String::new();
    // tungstenite's handshake callback fixes the error type.
    #[allow(clippy::result_large_err)]
    let route = |request: &Request, response: Response| {
        path = request.uri().path().to_owned();
        Ok(response)
    };
    let socket = tungstenite::accept_hdr_with_config(tls, route, Some(websocket_config()))
        .map_err(|error| anyhow::anyhow!("The WebSocket handshake failed: {error}"))?;
    ensure!(
        path == PAIR_PATH || path == V1_PATH,
        "No WebSocket at that path"
    );
    match path.as_str() {
        PAIR_PATH => pairing::serve(socket, identity, tracked),
        _ => websocket::serve(socket, identity, tracked),
    }
}

/// A connection's slot, given back when dropped.
pub(super) struct Tracked {
    pub(super) shared: Arc<Shared>,
    pub(super) id: u64,
    pub(super) address: IpAddr,
    /// Where it counts as coming from for a terminal, as it was when it was accepted.
    pub(super) caller: Ipv4Addr,
}
impl Tracked {
    pub(super) fn advance(&self, holder: Holder) -> Result<()> {
        let open = self.shared.connections().advance(self.id, holder);
        ensure!(open, "The connection made room for another");
        Ok(())
    }
}
impl Drop for Tracked {
    fn drop(&mut self) {
        self.shared.connections().remove(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_ends_at_its_limit() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let sending = std::thread::spawn(move || {
            let mut device = TcpStream::connect(address).unwrap();
            while device.write_all(&[0]).is_ok() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let mut paced = Paced::new(Arc::new(listener.accept().unwrap().0));
        let began = Instant::now();
        paced.begin_step(Duration::from_millis(300));
        let ended = loop {
            if let Err(error) = paced.read(&mut [0]) {
                break error.kind();
            }
            assert!(began.elapsed() < Duration::from_secs(20), "still reading");
        };
        assert!(matches!(ended, ErrorKind::TimedOut | ErrorKind::WouldBlock));
        drop(paced);
        sending.join().unwrap();
    }
}
