# Remote protocol

How a device drives a Wiffletree host over the network: another Mac today, and later the iPhone client. This page covers what a client in any language needs: TLS and pinning, pairing, the challenge, the framing and what a device may do. The commands and events are those of `docs/host-protocol.md`, which this page does not repeat. The Rust types are in `workspace-core`: `remote.rs` for the messages, `pairing.rs` for the cryptography and `remote_client.rs` for the device's side.

Binary values are standard base64 with padding in JSON, unless this page says hex.

## Keys and ids

- Every host and every device has one long-term P-256 key pair. A public key travels as SEC1 uncompressed, 65 bytes starting `04`, which CryptoKit calls the X9.63 representation.
- A key's id is the SHA-256 of that public key, in lowercase hex. The first 16 hex characters are the short id that Bonjour and logs show.
- Signatures are ECDSA P-256 with SHA-256, raw `r ‖ s`, 64 bytes, which is CryptoKit's `rawRepresentation`.

## Finding a host

- While remote access is on, the host listens on TCP port 47821 on every IPv4 interface and advertises `_wiffletree._tcp` through DNS-SD. The TXT record holds `id` (the short host id), `name`, `version` and `pairing`, which is `1` while pairing mode is open and `0` otherwise.
- A typed address is `name`, `name:port`, `address:port` or `[ipv6]:port`; the port defaults to 47821. Over Tailscale or a VPN nothing is advertised, so the human types the host's name, such as `studio.tail4c2e.ts.net`. A client tries each address the name resolves to in turn.
- A client reconnects a paired host by the addresses it last answered at, newest first, and only then by browsing for its id. A DNS name, such as a typed Tailscale name or `studio.local`, and a Tailscale address (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`) name one machine, so another key there means the host's key has changed, at once. Any other IP address whose certificate shows another key is taken for another machine, since a LAN may hand the address on, and the next is tried. When nothing shows the pinned key, the host's key also counts as changed if an address found under the host's id shows another key, or a host advertises the paired host's name under another id, as after a reinstall.

## TLS and pinning

- TLS 1.3 only. The host's certificate is self-signed for the name `wiffletree-host` and carries the host's long-term key. Send `wiffletree-host` as the server name; no certificate authority is involved.
- **While pairing by code**, the device accepts any certificate but notes its public key, which goes into the pairing transcript. A machine in the middle shows another key, so the confirmations fail. **While pairing by QR code**, the device accepts only the key the QR code holds.
- **Once paired**, the device accepts the certificate only if its public key is the one stored at pairing. Another key is refused before anything is sent: "Studio Mac's key has changed. Wiffletree won't connect until you pair again." The client never replaces a stored key on its own.
- The handshake signature is checked against the certificate's key as usual, so only the holder of that key can complete it.

## WebSocket framing

- Over TLS, the device opens a WebSocket on one of two paths: `/pair` while pairing mode is open, and `/v1` for a paired device. Any other path is closed.
- Each message is one JSON value in one text frame. Binary frames are ignored.
- A message from the device is at most 256 KiB, as a line on the host's socket is. A longer one closes the connection. Messages from the host have no such bound: a `read_file` reply carries up to 50 MB as base64, so accept at least 70 MiB.
- Each step before `Hello` must end within 30 seconds, and so must `Hello` after the challenge.
- The host bounds what one peer holds. A connection over its peer's share takes the place of that peer's oldest, and one that finds every place taken takes that of the oldest of the peer holding most; a peer is an address before the challenge and a device after it. Age counts from when a connection was accepted, so one that has just passed the challenge may itself be the oldest. A new connection is refused only while too many are ending. A connection refused, or closed to make room, may be tried again. Before the challenge this protection is only partial for devices that share an address: one may be turned away, and trying again may not be enough. A request whose answer does not fit beside the replies the device has not collected answers "Too much is waiting to be read on this connection for this answer. Read it, then ask again." `read_file`, `resolve_paths` and `list_folder` are answered one at a time across a device's connections, each once the replies before it are mostly collected. One that takes longer than 30 seconds goes on, and the next no longer waits for it. A bounded number wait, and more answer "Many file requests from this device are waiting. Ask again in a moment.", as does one whose replies before it are still not collected after 30 seconds. Other requests are answered meanwhile. A device that stops collecting a large reply is disconnected.
- The host answers WebSocket pings. To tell a quiet host from one that is gone, send the `ping` command, which the connection answers without waiting for the host's work.

## Pairing

The human opens pairing mode at the host: Settings › Remote access › Pair a device, which shows the code, or Connect a phone, which shows the QR code. It stays open for 2 minutes, and either method works while it is open. The first message on `/pair` is `PairStart`, naming a method; a method the host does not offer is refused without counting a wrong try:

```json
{"method": "code", "device_name": "Michael's MacBook Air", "device_key": "BCLPdewVJEdcQR628…", "spake": "Qe7h3aCbmDx3IQJG…"}
```

Every method ends the same way: both sides hold each other's public key, the host stores the device with level Control, and pairing mode closes, so whatever was shown works once. Each failed check is a wrong try; the third closes pairing mode, and the human opens it again at the host. Exchanges may run side by side; tries are checked one at a time, and one that follows a wrong try from the same address is checked 5 seconds after it.

The host's messages are `PairReply`: `{"spake": {…}}`, `{"paired": {…}}` or `{"refused": {"reason": "…"}}`. A refusal's reason is a sentence for a person, and the host closes the connection after it.

### The transcript

Both methods confirm the same transcript: the bytes `wiffletree-pair-v1`, then four fields, each behind its length as 4 bytes big-endian:

1. the host's public key: as the device saw it in the TLS certificate, and its own key on the host;
2. the device's public key;
3. the device's name, UTF-8, trimmed and cut to 100 characters;
4. the host's name, UTF-8.

A confirmation is HMAC-SHA256 over the side's label, the bytes `device` or `host`, followed by the transcript. In CryptoKit:

```swift
HMAC<SHA256>.authenticationCode(for: Data("device".utf8) + transcript, using: SymmetricKey(data: key))
```

### The `code` method

For Macs. The host shows a random 4-digit code.

1. The device opens TLS to the host without a stored key and connects to `/pair`, noting the certificate's key.
2. Both sides run SPAKE2 in the Ed25519 group, as the RustCrypto `spake2` crate 0.4 implements it, with the code's 4 ASCII digits as the password, the device as side A with the identity `wiffletree-device` and the host as side B with `wiffletree-host`. A message is 33 bytes: `0x41` (A) or `0x42` (B), then a compressed Edwards point. The shared key is 32 bytes.
3. The device sends `PairStart` with `method: "code"`, its name, its key and its SPAKE2 message in `spake`.
4. The host answers `{"spake": {"spake": "…", "host_name": "Studio Mac"}}`.
5. The device sends `{"confirm": "…"}`: its confirmation under the shared key.
6. The host checks it. A wrong code gives a different key, so the confirmation fails; the host counts a wrong try and refuses with "The code did not match". Otherwise it stores the device and answers `{"paired": {"confirm": "…", "host_id": "…"}}` with its own confirmation.
7. The device checks the host's confirmation and that `host_id` is the id of the key it saw, then stores the host.

The code is never checked any other way. It is safe at 4 digits only because SPAKE2 gives one guess per exchange and the third wrong one closes pairing mode.

### The `qr` method

For the iPhone, which has no SPAKE2 in CryptoKit.

1. The host's Remote access page shows a QR code holding one JSON value: `{"host_key": "…", "host_name": "Studio Mac", "addresses": ["192.168.1.20", "100.101.7.9", "studio.tail4c2e.ts.net"], "port": 47821, "secret": "…"}`. `host_key` and `secret` are base64. `secret` is a new one-time secret of 16 random bytes, valid once and for 2 minutes: each new pairing mode, and New code, makes a new one. The host command `pairing_qr` answers with the same value.
2. The device opens TLS pinned to `host_key` from the QR code, so no machine in the middle can answer, and connects to `/pair`. It tries `addresses` in order, each at `port`, and pairs at the first that shows that key.
3. The device sends `PairStart` with `method: "qr"`, its name and key, and `proof`: its confirmation keyed with the secret, base64.
4. The host checks the proof. A wrong one counts as a wrong try and is refused with "The QR code did not match", as is a QR code from a pairing mode since replaced. A spent or expired QR code finds pairing mode closed. Otherwise it stores the device and answers `{"paired": {"confirm": "…", "host_id": "…"}}`, where `confirm` is the host's confirmation keyed with the secret.
5. The device checks the host's confirmation and that `host_id` is the id of `host_key`, then stores the host.

`addresses` lists the host's private LAN IPv4 addresses first, then its Tailscale IPv4 addresses (`100.64.0.0/10`), then its Tailscale MagicDNS name when the Tailscale CLI is installed and connected. The host reads that name in the background when remote access starts and whenever pairing opens, so a QR code never waits for it and may leave it out until the first read ends. Away from home the device reaches the host over Tailscale or another VPN the human already uses; nothing is relayed. Tailscale's IPv6 addresses are left out, since the host listens on IPv4 only; the MagicDNS name resolves to both.

Anyone who photographs the QR code within its 2 minutes can pair with it, so a device paired by QR code raises a note in every project's Inbox until the human dismisses it or removes the device: "A phone was paired: Michael's iPhone. Not you? Remove it in Remote access."

### Test vectors

The complete vectors, with the keys' secrets and the random bytes each SPAKE2 side drew, are in `crates/workspace-core/tests/fixtures/pairing_vectors.json`. A Rust test regenerates them and fails if they change. `swift scripts/check_pairing_vectors.swift crates/workspace-core/tests/fixtures/pairing_vectors.json` checks every HMAC, the host's id and the challenge signature below with CryptoKit; all match.

Keys, from secret scalars that are the SHA-256 of `wiffletree device key` and `wiffletree host key`:

| | Hex |
| --- | --- |
| Device public key | `0422cf75ec1524475c411eb6f8c62e7cc7bf4c4d03196974bdfc425d0c21cca1f70fe85cf36525bc54d39fb9120c0451a47e889f5c9912c8544b72ca81da48f438` |
| Device id | `6d23aaa2769b03ede587f79616627e40ba12f88ef0d9033a767195266ce007c2` |
| Host public key | `04f9cfa2481609a2edab1b2f1f5c1968a3acf99f5ee98850cc8945f8a97ddc4886dd9240dba9c252083dd79389bf1a8224948a302e62353c00080a1e4de4e72f13` |
| Host id | `bb5287baa8da8c4e9f995cdb6de312e4b9b7f2571af61f116cf0118d124843d3` |

The transcript, for the device `Michael's MacBook Air` and the host `Studio Mac`:

```
776966666c65747265652d706169722d76310000004104f9cfa2481609a2edab1b2f1f5c1968a3acf99f5ee98850cc8945f8a97ddc4886dd9240dba9c252083dd79389bf1a8224948a302e62353c00080a1e4de4e72f13000000410422cf75ec1524475c411eb6f8c62e7cc7bf4c4d03196974bdfc425d0c21cca1f70fe85cf36525bc54d39fb9120c0451a47e889f5c9912c8544b72ca81da48f438000000154d69636861656c2773204d6163426f6f6b204169720000000a53747564696f204d6163
```

`code`, with the code `4817`:

| | Hex |
| --- | --- |
| Device message (A) | `41eee1dda09b983c772102465a4bb7ab8635ff1d58a711cc6c4b0c06d1fdd4bd64` |
| Host message (B) | `42f3fc108418f5ca637f45b494384963ab498ef754a1356d732366e471e067eac4` |
| Shared key | `494c77dacfa5119f01ddbc4d411e16ff7af326e9b5514aa1942adf85916ad85c` |
| Device confirmation | `f26ce7a917260defc5a3356ac0cb79e4252c1a67f0cf654cffc99b729d5ff414` |
| Host confirmation | `c6370810f33096d04a406ab6c1150a7c6eeb88a1846eac8bdfd33a0f2fbcdbc9` |

`qr`, with the first 16 bytes of the SHA-256 of `wiffletree qr secret` as the secret:

| | Hex |
| --- | --- |
| Secret | `011099c6bde34934f959faa21b3aeedf` |
| Device proof | `63d9e0095bfff430cefececacdf5ada871d3b1570091951c2d9fa49af850b54c` |
| Host confirmation | `a13995734713c50f9bb2f209d2cc0941bacfe33e410369e9a11389a904efd1db` |

## The challenge

Every connection of a paired device on `/v1` opens with it:

1. The host sends `{"challenge": "…", "host_id": "…"}`, with a fresh random challenge.
2. The device checks that `host_id` is the id of its stored key, then signs the bytes `wiffletree-challenge-v1`, the challenge, the host's id and its own id, both ids as raw bytes rather than hex. It answers `{"device_id": "…", "signature": "…"}`.
3. The host checks the signature against the stored device key and answers `{"accepted": {"level": "control"}}`, or `"view_only"`, so the device knows what it may do before it sends anything. A device the host does not know, or removed, gets `"unpaired"` and the connection closes with the reason `unpaired`: "Studio Mac no longer accepts this Mac. Pair again from Studio Mac." A stored key whose SHA-256 is not the device's id is one something else put there: the host gives no verdict and closes the connection, so the device tries again and does not forget the host.

The vector: the challenge is the SHA-256 of `wiffletree challenge`, signed with the device key above.

| | Hex |
| --- | --- |
| Challenge | `12c9ebccaa528df96d3704dac3b2c8935914e1d82f8cd44eade7662a3aa0d489` |
| Signed bytes | `776966666c65747265652d6368616c6c656e67652d763112c9ebccaa528df96d3704dac3b2c8935914e1d82f8cd44eade7662a3aa0d489bb5287baa8da8c4e9f995cdb6de312e4b9b7f2571af61f116cf0118d124843d36d23aaa2769b03ede587f79616627e40ba12f88ef0d9033a767195266ce007c2` |
| Signature | `be8f33c9928ad37795b00af817c90b95d1fe149bc26b80aadac3be63c64e05674f996ea74c63b2b9adb6b56bc4cb1a2333ec840a4708e01dd31a6f940a8d198d` |

ECDSA signatures are randomized, so a device's own signature differs; check that it verifies.

The device authenticates inside the WebSocket rather than with a TLS client certificate, which would need a Keychain identity that is awkward to build on an iPhone.

## After the challenge

An accepted connection carries the host protocol of `docs/host-protocol.md`, one message per text frame: `Hello` with no `credential`, then requests, responses and events. The desktop client subscribes to every event for the host the window shows, and only to `attention` for the others. It changes that on the live connection with a second `subscribe` where the host lists `resubscribe`.

An approval's `card` (see `docs/host-protocol.md`) reaches every device that reads the snapshot, as its prompt does, and no device can change it. A view-only device draws it without its buttons, as the host takes no answer from one. Answering with the card's `revision` gives a device no more than answering did; it only refuses an approval of a card that changed. Nothing of a card is in an event or a notification.

What a client lists in its `Hello` decides only what it is sent, never what it may do. An app that does not list `councils`, such as v0.27.0's on another Mac or an iPhone that does not read them yet, is sent no council, council member or method skill, and its saves keep the Council row ([What a client lists in `Hello`](host-protocol.md#what-a-client-lists-in-hello)).

Each reply carries `host_ms`, the time from the host reading the request to writing the reply. A client measures each request's round trip; the network's delay is the round trip less `host_ms`. For example, a 240 ms round trip with `host_ms` 12 is 12 ms on the host and 228 ms of network delay.

## What a device may do

The level is read from the store for every command, so a change at the host applies to the next one. Changing a device's level or removing it also closes its connections, so it reconnects under the new level, or is refused.

| Commands | The host itself | Control | View only |
| --- | --- | --- | --- |
| Reads, `Hello`, `subscribe`, `ping` | yes | yes | yes, except the rows below |
| `read_file`, `resolve_paths`, `list_folder` | yes | within the host's roots; `list_folder` also under its home folder | within the roots only |
| `discover_repositories` | yes | yes | refused |
| `inspect_attachments` | yes | refused; devices upload instead | refused |
| Every other workspace command, settings and `upload_attachment` included | yes | yes | refused |
| Remote access, pairing, devices and levels | yes | refused | refused |
| `stop_agents_and_quit`, `restart_host` | yes | refused | refused |
| Using a terminal, and cutting one off (see [Terminal](#terminal)) | refused | yes, once allowed | refused |
| Who may use a terminal, and stopping one at the host | yes | refused | refused |
| Being checked by Face ID, and setting that up (see [Face ID for Control](#face-id-for-control)) | refused | yes | refused |
| Who is checked, exempt or allowed a key, and the switch | yes | refused | refused |

While Require Face ID for Control is on, what Control may change needs a check, and `list_folder` without one is as for View only: see [Face ID for Control](#face-id-for-control).

`docs/host-protocol.md` lists the roots. Every path is resolved, symlinks and `..` included, before it is checked. A `resolve_paths` whose references times bases pass 250,000 is refused with "Ask for fewer paths at once". A refused command runs nothing and answers with one of these errors:

- "View only: Studio Mac refuses changes from this device"
- "Remote devices attach files by uploading them", for `inspect_attachments` and for a `send` or `send_to_assistant` with `attachments`
- "Only Studio Mac itself can change remote access"
- "Only Studio Mac itself can stop or restart Wiffletree's host"

A pull request's read time in the snapshot is by the host's clock, so a device compares it with the host's time or treats one in the future as unknown. A pass that renews it sends no event: a device takes a new snapshot while it shows one. `docs/host-protocol.md` has the fields, under "Pull request reads"; a view-only device reads them too, and an older host leaves them out.

`pull_request_answers` has the host's answer for each, under "Marks and answers" there. A device shows it and works out nothing but whether it is connected: without a connection it shows no `ready`. No command sets a mark, for a control device either, and a reason is never in a notification. A hold's hand check is an Inbox question with `hand_check`: show its `text` as plain text, never as Markdown or in a notification. A device answers or dismisses it as any question, which needs Control and approves nothing.

Control devices can still stop agents' turns, as the human at the host can.

## Uploads

A device attaches a file by uploading it, since the host cannot read the device's paths:

1. Choose an `upload_id` and send the file in pieces of at most 128 KiB with `upload_attachment`: `upload_id`, the file's `name`, the piece's `offset` and its `bytes` in base64. This keeps each request under the 256 KiB bound.
2. The host stores a piece only where the upload ends, so a piece sent again changes nothing. It answers `{"upload_id": "…", "stored": 131072}`: where the next piece starts. After a dropped connection, resume from the `stored` of the last answer.
3. Name the finished upload in `send`'s `uploads`, in place of `attachments`, or in `send_to_assistant`'s on a host that lists `assistant-uploads`. Sent again with the same message `id`, the message is stored once, with its uploads.

The 50 MB attachment limit applies. An upload no message names is deleted after an hour. Two upload ids may not differ only in what the host's file system ignores, such as case; use random ones. The host holds a bounded number of uploads and bytes at once and refuses more with a sentence for a person.

## Terminal

A Control device can use a shell on the host, as the user the host runs as, once the human has allowed it. Each use needs a signature from a key of its own, which the iPhone keeps in the Secure Enclave behind Face ID. The commands are in `docs/host-protocol.md`'s table and the types in `workspace-core`'s `terminal.rs` and `face_id.rs`.

### What it does not protect from

- **Programs running as the same user, agents included, can read a session.** Wiffletree gives them no command for it and never stores the stream, but any of them can open the session's pseudo-terminal and read what is typed, write to its screen, or change the shell's startup files. The shell keeps its own history as usual. A secret typed here is no safer from them than in Terminal.app.
- **The host cannot verify that an enrolled key is in a Secure Enclave or behind Face ID.** It sees a public key. Setup proves that the device that scanned the code offered the key, not how the device keeps it: a modified app can enrol an ordinary key.
- **An allowed network does not identify anyone.** It stops callers on other networks before a terminal command is looked at. Any device on an allowed network passes it, and still needs a paired Control device and its key.
- **A process under another user, such as `sudo`, or one that left the session can outlive it.** Nothing more can be typed to it or read from it through Wiffletree.

### General

- Releases, the beta included, have no terminals for now; a local build has them. A release is a build with `WIFFLETREE_VERSION` or `WIFFLETREE_CHANNEL` set, and `TERMINALS_IN_RELEASES` in `crates/workspace-core/src/terminal.rs` decides it; it does not compile on without `FACE_ID_IN_RELEASES` in `face_id.rs`, which decides whether releases set Face ID for Control up. A host without terminals does not offer `terminal`, counts no key and starts no session, and refuses every command that gives access or uses a terminal, a device's or its own, before it reads or writes anything: "Terminal is not available in this version of Wiffletree". What only reads (`terminal_status`, `terminal_devices`, `terminal_access`, `terminal_history`) and what only takes away (`terminal_forget`, `terminal_close`, `terminal_turn_off`, `terminal_enroll_close`, `terminal_decline`, `terminal_disable`, `terminal_stop`, removing a network, `terminal_dismiss_note`, `terminal_remove_not_allowed`) still work, so a store that already holds keys can be listed and cleared. This guards against a mistake, not against a program running as the user, who can run a local build. It changes nothing on the wire.
- The capability `terminal` is in `welcome` only for a device with Control. Level, key and network are checked for every command. A device's Terminal switch is on while it has an allowed key, unless taking access from it was not saved.
- Every command is refused on the host's own socket, with or without the app's credential: "A terminal can only be used from a paired device".
- Every command gets a reply. `cols` and `rows` are 1 to 1000. Offsets and sequence numbers are below 2^53.
- Unasked messages are top-level objects beside `event`, `{"terminal_output": {…}}` and `{"terminal_closed": {…}}`, and go only to the attached connection, subscribed or not.
- Deadlines are on a clock that counts time asleep and that setting the wall clock does not move: `CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_BOOTTIME` on Linux. They are checked when a command comes, and once a second besides.
- A device is the one that signed the challenge on its connection. Being shown as connected decides nothing: a device is shown as connected only once it has signed in on a connection, and a lost link is noticed by TCP keepalive within about a minute.

### Setting up

1. At the host, the human asks to set up Terminal for a Control device. `terminal_enroll_open` makes a 16-byte secret for that device, valid for 2 minutes and one use, shown only as a QR code holding `{"terminal_secret": "<base64>", "host_id": "<hex>", "device_id": "<hex>"}`. Opening another, or closing the code, voids the last and forgets any request made with it.
2. The device scans it, checks that both ids are this host's and its own, and sends `terminal_enroll {public_key, proof}`. `proof` is HMAC-SHA256 under the secret over `wiffletree-terminal-enroll-v1` and, each behind its length as 4 bytes big-endian, the public key (65 bytes), the host's id and the device's id (32 raw bytes each).
3. A missing, wrong, expired or voided one changes nothing and answers "That code no longer works. Show a new one on Studio Mac". The first right proof spends the secret and makes the request. The same key again answers `{"waiting": {}}`; another key with a right proof answers `{"already_used": {}}`, and the host warns of it. Wrong proofs are not limited: 128 bits cannot be guessed, and a limit would let anyone lock setup out.
4. The human allows only on what the device says for `waiting`. `terminal_allow` names the full key id and is refused if the request is no longer for it, until the request is 6 seconds old, since what the device says may be 5 seconds old, and for good once another key was offered for its code: decline, and show a new one. An older key stays in force until then, and allowing another ends the device's sessions (`revoked`) with it, since a new face may mean a new person. After `waiting`, the device vouches only while a fresh `terminal_status` gives its own full key id as `pending_key_id`: a second code, proven with another key, would otherwise have it vouch for that one. Declining, or 10 minutes, forgets the request and the secret. They are only in the host's memory, so a restart forgets them too. Turning remote access off voids every code and request, and while it is off no code is shown and nothing is allowed.

### Commands

| Command | Fields | Reply |
| --- | --- | --- |
| `terminal_status` | none | `{enabled, pending_key_id, key_id, network_allowed, sessions: [{terminal_id, opened_at, attached, ends_at}]}`, this device's only. `pending_key_id` is the full id of the key its request asks to use, `null` when no request waits. `key_id` is the key in force, `null` when there is none. Times are Unix milliseconds |
| `terminal_enroll` | `public_key`, `proof` | `{waiting: {}}` or `{already_used: {}}` |
| `terminal_forget` | none | `{}`; forgets this device's key and request and ends its sessions |
| `terminal_nonce` | none | `{nonce}` |
| `terminal_open` | `nonce`, `signature`, `cols`, `rows` | `{opened: {terminal_id, resume_token}}` or `{face_id_needed: {}}` |
| `terminal_attach` | `terminal_id`, `from`, `cols`, `rows`, and either `nonce` and `signature` or `resume_token` | `{attached: {from, to, next_input, resume_token}}`, `{ended: {reason, exit_status}}` or `{face_id_needed: {}}` |
| `terminal_input` | `terminal_id`, `seq`, `bytes` | `{next_input, full}` |
| `terminal_resize` | `terminal_id`, `cols`, `rows` | `{}` |
| `terminal_ack` | `terminal_id`, `offset` | `{}` |
| `terminal_close` | `terminal_id` | `{}` |
| `terminal_devices` | none | `{devices: [{device_id, name, enabled, sessions}]}`, every Control device |
| `terminal_turn_off` | `device_id`, `terminal_id` or `null` | `{}`; ends that session or, with `null`, forgets the device's key and request and ends its sessions |

`terminal_status`, `terminal_enroll`, `terminal_forget`, `terminal_devices` and `terminal_turn_off` need Control, from any network. The rest also need the device allowed ("Terminal is off for this device. Allow it on Studio Mac") and an allowed network ("Connect to your VPN to use Terminal on Studio Mac"). `terminal_input`, `terminal_resize` and `terminal_ack` work only on the attached connection, and `terminal_close` on any of the device's. A session of another device is answered as one that does not exist: "That terminal has ended".

No device can open, allow or turn on anything for another. A stop or turn-off from a device is recorded with the device that sent it, and raises the Inbox note "MacBook turned off Terminal for iPhone". A turn-off that ends only a live setup code counts. `terminal_forget` is recorded with its device and raises none. A key allowed and a network added raise one too, "Terminal was allowed on iPhone" and "Terminal was allowed from the network 192.168.2.0/24". These notes are in the snapshot only of a client whose `Hello` lists the `terminal` capability: one from before them could not read a snapshot that holds one. The `attention` count includes them all the same. Each open raises "Terminal opened from iPhone at 09:38", in place of that device's last.

A note says in `kind` what it is, and the host's `terminal` event lists the kinds of the notes just raised in `noted`, so no client reads the words:

| `kind` | The note |
| --- | --- |
| `opened` | A terminal was opened from the device |
| `turned_off` | Another device, `turned_off_by`, stopped or turned it off |
| `key_allowed` | A key was allowed for the device |
| `network_added` | The `network` was added |
| `not_allowed` | The store holds a key for the device, or the `network`, that this host did not allow |
| `not_saved` | What was taken from the device, or the removal of the `network`, could not be saved |

`short_id` is the device's, empty for a network. More kinds may come: a client that lists `terminal` and does not know one shows nothing for it. The history has the same kinds but `opened`, and `declined`, `expired`, `withdrawn`, `stopped`, `network_removed`, `not_allowed_removed` and `not_recorded`.

### The Face ID signature

- The key is P-256 and signs like the others on this page. Its id is all 64 characters; a screen may show the first 8 to name it, and nothing is decided by them.
- The message is the bytes `wiffletree-terminal-v1`, then five fields, each behind its length as 4 bytes big-endian: the action (`open` or `attach`), the nonce (32 raw bytes), the host's id and the device's id (32 raw bytes each), and the terminal's id in UTF-8, empty for `open`.
- A nonce belongs to the connection that asked, lives 60 seconds, is one at a time, and is spent by any attempt, a failed one included.
- A wrong, spent or expired signature, nonce or token is answered `face_id_needed`, the same for each, before the session is looked up.
- The resume token is 32 random bytes for one session and device, only in memory. It works until 5 minutes after the last signature, and using it adds none. A signed attach replaces it. It goes with the enrolment or the switch. After its session ends it still tells how that ended, until its own 5 minutes are up.

### Output

- `terminal_output` is `{terminal_id, offset, bytes}`: at most 64 KiB, at `offset` counted from the session's start.
- `terminal_ack` says how many bytes the device has drawn. An older offset is ignored, and one beyond what was ever sent is refused. While a connection is attached, the host stops reading the shell at 256 KiB not acked, so a program that floods is held back. While none is, it keeps reading, and keeps the last 1 MiB.
- The reply to an attach goes out before any output from it, and everything kept is sent from its `from`, which is later than asked when output was lost. A `from` beyond the end is refused. `to` is the end of the output when the attach was answered: output below it is a replay, which the client draws and answers nothing in, since a program that asked has moved on. Every attach sets the acked offset to its `from`.
- An attach from another connection takes the session over: the old one gets `terminal_closed` with `taken_over` and nothing more. One on the attached connection itself starts replay again from its `from`.

### Input

- `seq` starts at 1 and rises by 1. Below `next_input` it was applied already, changes nothing and answers `next_input`, so input sent again after a drop is typed once. Above it, it is refused.
- Input goes whole into a queue of 256 KiB that is written to the shell in order and outlives a drop or a takeover. Without room for all of it the reply is `full: true` and nothing is applied: try the same `seq` again after 100 ms, then at growing intervals up to a second. The reply never waits for the program.
- A command carries 1 byte to 64 KiB.

### Ending

- `terminal_closed` is `{terminal_id, reason, exit_status}`. The reasons are `exited`, `closed`, `stopped`, `revoked`, `away_too_long`, `host_quit` and `taken_over`. `exit_status` is `null` unless the reason is `exited`: the shell's code, or 128 and the signal that ended it.
- A session whose connection drops ends 10 minutes later unless one attaches. TCP is asked to notice a device that vanished within about a minute: by keepalive after 30 quiet seconds, three probes 10 seconds apart, and by giving up on what it does not acknowledge for 60 seconds.
- Ending cuts input and output at once, then sends SIGHUP to the session's process groups and, after 5 seconds, SIGKILL. For `exited` and `closed`, what was read before is sent, then `terminal_closed`. For every other reason no more output is sent to anyone, what waits in a connection's queue included, only `terminal_closed`; a revoke also stops what one that had exited or been closed was still sending. What was already handed to the network cannot be called back. The last output of a shell that exits may not arrive.
- A session that ended with no connection attached is remembered for 10 minutes, and an attach that passes its check is answered `ended`. One attached when it ended is told by `terminal_closed` and not remembered.
- Turning a device off, allowing it another key, View only, Remove, pairing it again, removing the network it is attached from, and turning remote access off end its sessions with `revoked`; a session being opened meanwhile is never opened. The host stopping ends all with `host_quit`.
- A device has at most 2 sessions and a host 4: "Close another terminal first". Those starting count, and those ended whose output is still going out to their device.
- A connection that still holds output a second after its device's access was taken away (turned off, its key replaced, its network removed) is closed, so it is gone within about two seconds even if the device reads nothing. One that passed it on by then stays open.

### Allowed networks

Terminals work only from the IPv4 networks listed at the host, in CIDR form; with none listed, from nowhere. The check is on the peer address of the TCP connection. A peer address that is any of the Mac's own, or within `127.0.0.0/8`, counts as loopback and is shown as `127.0.0.1`, as decided when the connection is accepted, before TLS. So does one equal to the connection's own local address, and any while the Mac's addresses cannot be read. A program on the Mac is therefore not on the Mac's network, whichever address it binds or connects to. A VM or container with an address of its own is another host. A NAT outside the Mac (a router's hairpin, a VPN exit, a proxy) sends a program's connection back from an address that is not the Mac's: the check sees that address, so it passes when that address is allowed. A paired Control device's key and the Face ID key are still needed. Only private networks (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), `100.64.0.0/10`, which Tailscale uses, link-local (`169.254.0.0/16`) and loopback ones (`127.0.0.0/8`) are accepted, since every other may hold public addresses. Loopback is for a VPN that ends in a program on the Mac, such as Tailscale's userspace networking, whose callers arrive from `127.0.0.1`. Listing it lets in whatever any program there forwards, so leave it out otherwise.

### What the host keeps

Each device's public key, the networks, and for each session its device, when it opened and closed, how it ended and how many bytes went each way. Also each change to who may use a terminal and from where, and each stop, with the id and name of its device or the network, and of the device that did it, and the Inbox notes until they are dismissed, with those devices' names. The history and the notes stay when a device is removed, the history for 30 days, a session's counted from when it closed, and at most the newest 1,000 sessions and 1,000 changes, besides the sessions still open. Names in them, in terminal replies and in refusals are without control and bidirectional characters, with the first 8 characters of the device's id as `short_id` beside them at the host; the name kept, and pairing's transcript, stay as given. Never what was typed or shown, and never a nonce, token, secret or signature: these are in no event, snapshot, log or error.

### What counts as allowed

A key and a network in the store count only with a tag, so that a program that writes to the store allows nothing. It is HMAC-SHA256 under a key that HKDF-SHA256 derives, with no salt and the info `wiffletree-terminal-store-v1`, from the secret of the host's key, which is in the Keychain. It is over `key`, the device's id, the device's pairing public key and the Face ID public key, or over `network` and the network, each behind its length as 4 bytes big-endian. It is checked on every read that decides anything and the result is never kept.

One without the right tag is as if absent. It is listed as not allowed, recorded and noted in the Inbox once while the host runs, and can be removed at the host. A host that cannot read its key treats every one as absent, notes none, and allows nothing new; turning off and removing still work. Only macOS has a Keychain: elsewhere the host has only the key it is started with, if any. A host given another key finds none of them allowed.

At most 50 are listed, and `not_allowed_more` says how many more there are. Those are recorded and noted as one count, in `more`, whenever it rises. A device's key is read by its id. At most 1,000 networks are looked at, and with 1,000 or more in the store none is allowed.

Taking access away acts on what is in memory first, so a damaged store cannot stop it: sessions end and connections close before the store is read or written, and what the store refused is reported last. If the store then refuses the change (forgetting the key, lowering the level, removing the device or the network), the device or the network stays denied in memory, at open, attach, nonce, enrol and Allow, until the same change is saved or the host restarts. A level that was not lowered counts as View only for every command, and a row that was not removed as unpaired, at sign-in too. The answer says so: "The change could not be saved, so access is refused only until Wiffletree restarts. It keeps trying to save it". The host tries again every 5 seconds for as long as it runs, and logs the first three tries. A `not_saved` entry in the history and one Inbox note say it once, if the store takes them, and the note goes once the change is saved. Adding the network again, setting the level again, or pairing the device again, drops that change's denial too; setting Control also drops a removal's. A phone told `unpaired` may already have forgotten the Mac and must then pair again all the same; and after a restart the stored row decides. A write that gives or takes access waits about 0.2 seconds for another program's lock on the store. The history and the notes wait for nothing: they are kept in memory in order, with when each was and who did it, and written once the store takes them, at most 1,000 of them. If more were ever lost, a `not_recorded` entry in the history says how many in `more`. What the host could not write before it stopped is lost. After a restart the stored row decides: the host does not know what was not saved before it. An open session is listed though its device's row is gone, under the device's short id. Removing a network ends every attached or starting session when the networks cannot be read. A note or a history entry that does not read is left out, and names and networks are cleaned as they are read too.

It stops a row written or copied into the store. It does not stop a program running as the user that:

- drives the app's window;
- reads the Keychain item, or plants it before the host first makes it;
- overwrites or deletes the Keychain item, which makes every key and network count as absent;
- runs the genuine host program at the same folder with a credential of its own;
- changes a device's level in the store (a pairing key swapped there for a sign-in signs no one in: see [The challenge](#the-challenge));
- undoes deletions with database triggers;
- writes the history and the notes, which carry no tag;
- puts back an old row that was once allowed.

### Terminal test vectors

`crates/workspace-core/tests/fixtures/terminal_vectors.json` has the setup message, its proof and the QR code's text, and the messages and signatures of an open and an attach, with the keys' secrets. The device and host keys are pairing's, and the terminal key's secret is the SHA-256 of `wiffletree terminal key`. A Rust test regenerates them and fails if they change. `swift scripts/check_terminal_vectors.swift crates/workspace-core/tests/fixtures/terminal_vectors.json` puts each message together and checks it with CryptoKit; all hold.

## Face ID for Control

While the human has **Require Face ID for Control** on, a Control device may read, and may give a command that changes something only while its connection is checked: for 5 minutes from a signature by that device's Control key, which the iPhone keeps in the Secure Enclave behind Face ID. A device the human exempted is never asked. The host's own app and socket never are. The contract, with its test vectors, is `openspec/changes/control-face-id/contract.md`; the types are in `workspace-core`'s `control.rs` and `face_id.rs`. Every host makes the check and lists `control-check` to a Control device, a release too. A release does not set it up for now, as `FACE_ID_IN_RELEASES` decides.

- **What is asked for a check** is every command that `control_class` in `crates/workspace-host/src/control/class.rs` names so, 151 of them. Reads are an allow-list. `list_folder` on an unchecked connection is answered as View only is, never with a code. Terminal has its own rules. View only keeps what it has.
- **A refusal** has `code`, `face_id_needed` when the device's key is in force and `face_id_not_set_up` when it has none. An app asks for a face only for the first, only for a request that a tap made, and at most once for each tap. It acts on `code` and never on the words.
- **The order** is: the device's row, its level and the table above, a closed connection ("The connection closed", for what is asked for a check while the switch is on), the check, the command. It is decided when the command is run, not when it arrives.
- **A check** is `control_nonce`, for 32 bytes that live 60 seconds on that connection and for one try, then `control_check` with the key's signature over the Control label, `check`, the nonce, the host's id, the device's id and an empty field. Either `s` is accepted. It is for that one connection: a device's other connections are no longer checked. `control_resume` moves it to a new connection with the token from the answer, and extends nothing. Every failure is `{"face_id_needed": {}}` and ends nothing.
- **Held back.** A command that waits for a checkout is decided before it waits. It runs when the checkout ends, however long that takes, also when its 5 minutes or its connection ended meanwhile, and is answered "The connection closed" if the device's access was taken away, whatever the switch says. That, and a level or a row whose change was not saved (below, and under [What counts as allowed](#what-counts-as-allowed)), are the only answers that differ from before while the switch is off.
- **Taking away** (Forget, an ended exemption, View only, Remove, pairing again, remote access off) ends the check, token, nonce and request in memory first. What the store then refused is denied until it is saved or the host restarts: a key or an exemption denies Control only, a level counts as View only and a row as unpaired. `control_forget` needs a check, with the switch off too.
- **A recovery code** puts a new key in the place of one whose face is gone, once, and checks nothing. A wrong one ends nothing, and every failure is answered alike but for a key that may not be one.
- **The switch** goes on only while some device has a key in force and a code for it, and off always. It is a row sealed with the host's key, read once, before the host listens. A row that is gone beside a key or an exemption, that the host did not seal, or that it cannot read is on, as `switch_problem` at the host says. Turning it off while the store refuses the write is off until the host restarts. A program on the Mac that edits the store can turn it off; section 10 of the contract lists the ways.

## Errors

- A command that fails or is refused answers with `error`, a sentence for a person, and changes nothing. A few refusals also have `code`, which an app acts on: see [Face ID for Control](#face-id-for-control).
- A pairing step that fails answers `{"refused": {"reason": "…"}}` and closes the connection.
- The host closes a connection with the reason `unpaired` when it no longer knows the device, and closes every remote connection when remote access is turned off. Paired devices stay paired.
- Nothing the host sends carries a provider, GitHub or Git credential, a token, or the host's environment.
