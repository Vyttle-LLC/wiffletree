//! The host's side of a pairing exchange on `/pair`. The code is checked only through SPAKE2
//! key confirmation, and the QR code's secret only through the device's proof; each failed
//! check is a wrong try, and the third closes pairing mode.
use super::{
    Identity, ToActor,
    listener::{ServerSocket, Tracked},
    websocket,
};
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::time::{Duration, Instant};
use workspace_core::{
    PAIR_METHOD_CODE, PAIR_METHOD_QR, PAIRING_TRIES, PairConfirm, PairReply, PairStart,
    pairing::{self, CodeExchange, Side},
};

/// How often a try that waits its turn looks again.
const TURN_POLL: Duration = Duration::from_millis(50);

pub(super) fn serve(
    mut socket: ServerSocket,
    identity: &Identity,
    tracked: &Tracked,
) -> Result<()> {
    let start: PairStart = websocket::receive(&mut socket)?;
    let reply = match exchange(&mut socket, start, identity, tracked) {
        Ok(reply) => reply,
        Err(error) => PairReply::Refused {
            reason: format!("{error:#}"),
        },
    };
    websocket::send(&mut socket, &reply)?;
    let _ = socket.close(None);
    let _ = socket.flush();
    Ok(())
}

/// Runs the exchange up to the host's last answer, which is a refusal on any error.
fn exchange(
    socket: &mut ServerSocket,
    start: PairStart,
    identity: &Identity,
    tracked: &Tracked,
) -> Result<PairReply> {
    let shared = &tracked.shared;
    let host = &identity.name;
    let by_qr = match start.method.as_str() {
        PAIR_METHOD_CODE => false,
        PAIR_METHOD_QR => true,
        method => anyhow::bail!("{host} does not offer pairing by {method}"),
    };
    let device_name = pairing::device_name(&start.device_name);
    anyhow::ensure!(!device_name.is_empty(), "Name this device");
    let device_key = BASE64
        .decode(&start.device_key)
        .context("Malformed device key")?;
    anyhow::ensure!(
        pairing::is_public_key(&device_key),
        "The device key is not a P-256 key"
    );
    // The SPAKE2 message for `code`, the proof for `qr`.
    let theirs = if by_qr { &start.proof } else { &start.spake };
    let theirs = BASE64
        .decode(theirs.as_deref().unwrap_or_default())
        .context("Malformed pairing message")?;
    let (code, secret, generation) = {
        let pairing = shared.open_pairing();
        let mode = pairing
            .as_ref()
            .with_context(|| format!("Pairing is not open on {host}. Turn it on there first."))?;
        (mode.code.clone(), mode.secret.clone(), mode.generation)
    };
    let transcript =
        pairing::transcript(&identity.key.public_key(), &device_key, &device_name, host);
    let (key, given) = match by_qr {
        true => (secret, theirs),
        false => {
            let (spake, ours) = CodeExchange::start(Side::Host, &code)?;
            let key = spake.finish(&theirs)?;
            websocket::send(
                socket,
                &PairReply::Spake {
                    spake: BASE64.encode(ours),
                    host_name: host.clone(),
                },
            )?;
            let confirm: PairConfirm = websocket::receive(socket)?;
            (key, BASE64.decode(&confirm.confirm).unwrap_or_default())
        }
    };
    let right = pairing::confirms(&key, Side::Device, &transcript, &given);
    if !take_try(tracked, generation, host, right)? {
        match by_qr {
            true => anyhow::bail!("The QR code did not match"),
            false => anyhow::bail!("The code did not match"),
        }
    }
    let (reply, stored) = async_channel::bounded(1);
    shared.requests.tell_first(ToActor::Paired {
        key: device_key,
        name: device_name,
        by_qr,
        reply,
    })?;
    stored
        .recv_blocking()
        .context("The host stopped")?
        .map_err(anyhow::Error::msg)?;
    Ok(PairReply::Paired {
        confirm: BASE64.encode(pairing::confirmation(&key, Side::Host, &transcript)),
        host_id: identity.key.id(),
    })
}

/// Counts a try against its pairing mode, in its turn, and answers whether it was right. A right
/// one takes the mode, so the code and QR code work once; the third wrong one closes it. After a
/// wrong try, the next from its address waits, and those from other addresses do not.
fn take_try(tracked: &Tracked, generation: u64, host: &str, right: bool) -> Result<bool> {
    let shared = &tracked.shared;
    loop {
        let mut pairing = shared.open_pairing();
        let mode = pairing
            .as_mut()
            .filter(|mode| mode.generation == generation)
            .with_context(|| format!("Pairing closed on {host} before the code was typed"))?;
        let waits = (mode.wrong.iter()).any(|(address, at)| {
            *address == tracked.address && at.elapsed() < shared.limits.wrong_try
        });
        if !waits {
            if right {
                *pairing = None;
                return Ok(true);
            }
            mode.wrong.push((tracked.address, Instant::now()));
            if mode.wrong.len() >= PAIRING_TRIES as usize {
                *pairing = None;
                drop(pairing);
                let _ = shared.requests.tell(ToActor::Changed);
            }
            return Ok(false);
        }
        drop(pairing);
        anyhow::ensure!(
            shared.connections().is_open(tracked.id),
            "The connection made room for another"
        );
        std::thread::sleep(TURN_POLL);
    }
}
