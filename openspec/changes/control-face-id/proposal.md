## Why

A paired device with Control can do all that the person at the Mac can, and proves only that it has its pairing key. Whoever holds an unlocked iPhone, or a copy of that key, can message agents, which run commands as the user. Michael approved a check by Face ID that the Mac itself makes, after Terminal's host part, which merged as `27b92117` (#320). It was checked against `6dc0f91c`.

This change is the contract that the host's and the iPhone's tickets are built from. It has no code.

## What Changes

- **A check for changes.** With **Require Face ID for Control** on, a command that changes something needs a signature by that device's Control key on that connection, within 5 minutes. Reading does not. It is off until the human turns it on at the Mac, or its row is damaged or lost.
- **The switch is a sealed row in the store**, which counts as on when it is damaged or lost. A program that edits the store can still turn it off, and the phone says when it was on and no longer is, or is an older one. The host key's Keychain item is not touched.
- **A key for each device and Mac**, enrolled by a one-time QR code and allowed at the Mac, with Terminal's method and none of its values.
- **A resume token** in memory only, so that reconnecting does not ask again.
- **A recovery code**, for one device on one Mac, shown once and spent once, without which the human cannot turn the switch on; and notes that only the Mac dismisses.
- **Exemptions**, chosen for each device and shown as what they are.
- **Taking access away acts on memory first.** A level the store did not lower counts as View only, and a row it did not remove as unpaired, where today either denies only Terminal's commands; a key or exemption it refused denies Control.
- **Two release decisions,** one for Control and one for Terminal, whose own does not compile without Control's, with a test that fails if terminals are on and the check is not made.

## Capabilities

### New Capabilities

- `control-face-id`: the check, setup, recovery, the switch, exemptions, and what each device may do.

### Modified Capabilities

- `remote-access`: levels per command, what an unchecked device may list, and signing in.
- `remote-terminal`: the release decision, and what a change that was not saved denies. It is a pending change of its own (`remote-terminal`), archived before this one.

## Impact

- `workspace-core`: `control.rs`, `face_id.rs` (the gate), `pairing.rs`, 19 commands, `Response.code`, the `control-check` capability, a workspace note, vectors.
- `workspace-host`: `control.rs` and its store, `service/control.rs`, a second table beside `remote/access.rs`, `service/remote_access.rs`, `service.rs` (commands held back), `socket.rs`. What was taken away and not saved, and the clock, move out of Terminal to be shared.
- `workspace-desktop`: Remote access and the Inbox note; what it sends by itself fails quietly.
- `wiffletree-ios`: K1, A2, A3.
- `docs/remote-protocol.md`, `docs/host-protocol.md`.
- The store's tables are additive. A host from before the check checks nothing while the switch is on, and an older app can read.
