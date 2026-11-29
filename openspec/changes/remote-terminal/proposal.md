## Why

Michael's Mac is to sit in a closet, with no one at it. Small jobs there need a shell: setting up files, `claude` login, `aws sso login`. A Control device can already run anything through an agent, but has no shell of its own, and macOS Remote Login would open a second service with its own sign-in, outside Wiffletree's pairing and revoke.

On November 28, 2026 Michael approved the design, with two risks accepted: programs running as the same user, agents included, can read a session, and the host cannot verify that an enrolled key is in a Secure Enclave.

## What Changes

- **A terminal from a paired Control device**, over its existing connection: the capability `terminal`, its commands and its two unasked messages. The host's own socket refuses them all.
- **Off until allowed at the host.** The human shows a one-time QR code, the device proves it scanned it with an HMAC over its key, and the human allows that key.
- **A signature for each open**, from that key, which the iPhone keeps behind Face ID. A resume token covers reattaching for 5 minutes.
- **Only from networks listed at the host.** The list is empty at first.
- **Sessions that survive a dropped connection** for 10 minutes, with exact replay, backpressure and input that is never typed twice.
- **Cutting off:** every revoke ends a device's sessions at once, and any Control device can stop or turn off another's. A history and Inbox notes say what happened, never what was typed or shown.

## Capabilities

### New Capabilities

- `remote-terminal`: terminals on a host from a paired device.

### Modified Capabilities

- `remote-access`: the access table's two new rows, and what a level change, Remove and turning remote access off end.

## Impact

- `workspace-core`: `terminal.rs`, `face_id.rs`, the terminal commands, the `terminal` capability and event.
- `workspace-host`: `terminal.rs` and `terminal/`, `service/terminals.rs`, `remote/` (`setup.rs`, `nonce.rs`, `uptime.rs`), five new tables. The setup, nonce, signature check and clock take a label or a clock and know nothing of terminals, so another use of Face ID can share them.
- `workspace-desktop`: the Inbox notes' cards; in Settings › Remote access the Terminal column, setup and its request, the networks and the history; the title bar's mark with Stop and its list; and one notification for each terminal opened.
- `docs/remote-protocol.md`, `docs/host-protocol.md`.
- The store's tables are additive and an older build still opens it. An older client is sent no `terminal` event or workspace note, so it reads everything it is sent.
