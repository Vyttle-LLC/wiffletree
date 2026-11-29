## ADDED Requirements

### Requirement: Only an allowed Control device on an allowed network uses a terminal
The host SHALL list the `terminal` capability only to a paired device with Control, and SHALL check the device's level, its allowed key and the peer address of its TCP connection for every command that opens or uses a terminal. Every terminal command a device gives SHALL be refused on the host's own socket, with or without the app's credential, and no agent's tool SHALL reach one. A session SHALL be seen, attached to and closed only by the device that opened it, and another device's SHALL be answered as one that does not exist. The list of networks SHALL be empty at first, and a network holding public addresses SHALL be refused. A peer at any address of the host's own, within 127.0.0.0/8, or at the connection's own local address SHALL count as loopback from when it is accepted, and so SHALL any while the host's addresses cannot be read. A device SHALL have at most 2 sessions and a host 4, those whose output is still going out included.

#### Scenario: The app's own socket
- **WHEN** a client on the host's socket sends a terminal command, with the app's credential
- **THEN** it is refused with "A terminal can only be used from a paired device"

#### Scenario: Another network
- **WHEN** an allowed iPhone asks for a nonce from an address in no listed network
- **THEN** it is refused with "Connect to your VPN to use Terminal on Studio Mac"

### Requirement: Setup is proven by a scan and allowed at the host
Only the human at the host SHALL show a setup code: a random 16-byte secret for one device, valid for 2 minutes and one use, held only in memory. A device SHALL prove it with an HMAC over its key, the host's id and its own. A wrong, expired or voided proof SHALL change and show nothing. The first right proof SHALL make the request, another key with a right proof SHALL only be warned of, and allowing SHALL be refused unless the request is for the full key id the human saw, is 6 seconds old, and its code was offered no other key. A request SHALL be forgotten after 10 minutes, and each outcome recorded. `terminal_status` SHALL give the device the full id of the key its request is for. The host SHALL NOT claim to know that a key is in a Secure Enclave.

#### Scenario: A swapped request
- **WHEN** the human allows a key id and the request is by then for another key
- **THEN** it is refused and no key is allowed

#### Scenario: A code used first by someone else
- **WHEN** a stranger's key spends the code before the iPhone's
- **THEN** the iPhone is answered `already_used` and the host's card says another key was offered

### Requirement: Each open is signed, and a resume token covers five minutes
Opening SHALL need an ECDSA P-256 signature by the allowed key over the action, a nonce, the host's id, the device's id and the terminal's id. A nonce SHALL belong to the connection that asked, live 60 seconds, and be spent by any attempt. Attaching SHALL need such a signature or the session's resume token, which works until 5 minutes after the last signature and is not extended by use. A wrong, spent or expired one SHALL be answered `face_id_needed` before the session is looked up. Deadlines SHALL count time asleep and SHALL be checked when a command comes.

#### Scenario: A signature for another session
- **WHEN** a device attaches with a signature over another session's id
- **THEN** it is answered `face_id_needed`

#### Scenario: After the Mac slept
- **WHEN** a token's 5 minutes passed while the Mac slept
- **THEN** it no longer attaches

### Requirement: Output replays exactly and is held back, and input is typed once
The host SHALL keep the last 1 MiB of a session's output and replay it from where an attach asks, answering first, and SHALL report a later start when output was lost, and where the replay ends. While a connection is attached, it SHALL stop reading the shell at 256 KiB not acked. Input SHALL be numbered: one sent again SHALL be typed once, and a gap refused. Input SHALL go whole into a queue of 256 KiB, or not at all. None of this SHALL delay the host's other commands.

#### Scenario: A flood
- **WHEN** a program prints without end and the device draws nothing
- **THEN** exactly 256 KiB is sent, and the host answers other commands as usual

#### Scenario: A drop while typing
- **WHEN** a device sends an input again after a drop, not knowing whether it arrived
- **THEN** it is typed once

### Requirement: A revoke ends a device's sessions at once
Turning a device's Terminal off, allowing it another key, View only, Remove, pairing it again, removing the network it is attached from and turning remote access off SHALL end its sessions with `revoked`, and SHALL leave no window for a command already on its way to open or attach. Unless a session exited or its device closed it, no more of its output SHALL be sent once it ends, what waits for a slow device included. A connection that still holds output shortly after its device's access was taken away SHALL be closed. A session with no connection SHALL end after 10 minutes, and all SHALL end when the host stops. Any Control device SHALL be able to stop or turn off another's, and SHALL NOT be able to open, allow or turn on anything. Taking access away SHALL act on what is in memory first, so that a store that cannot be read or written does not stop it. What the store refused SHALL stay denied until the same change is saved or the host restarts. The host SHALL keep trying to save it while it runs, SHALL say in the answer that access is refused only until it restarts, and SHALL record and note once that it was not saved if the store takes that. After a restart the stored row SHALL decide. No history entry or note SHALL make the host wait for a locked store or be lost while it runs, up to 1,000 of them, and a count of any lost SHALL be recorded. Turning remote access off SHALL void every setup code and request, and nothing SHALL be allowed while it is off.

#### Scenario: A damaged store
- **WHEN** the keys cannot be read, or the device's row is gone, and the human stops or turns off its terminal
- **THEN** the session ends, and what the store refused is reported after

#### Scenario: An open on its way
- **WHEN** a device is turned off while its shell is starting
- **THEN** the shell is ended unseen and the open is refused

### Requirement: Only what the host allowed counts
A key and a network in the store SHALL count only with a tag that this host's key made for that device and key, or that network, checked on every read that decides anything. One without SHALL be treated as absent, listed at the host as not allowed and removable there whatever its content, recorded, and noted in the Inbox once while the host runs. A host that cannot read its key SHALL count none and allow none, and SHALL still take access away. Inbox notes and the `terminal` event SHALL name the kind of each note, and a client SHALL show nothing for a kind it does not know.

#### Scenario: A key put in the store
- **WHEN** a program writes a key for a paired device into the store
- **THEN** the device's open and attach are refused, and the host lists and notes the key as not allowed

#### Scenario: Another device's tag
- **WHEN** a key is in the store with a tag made for another device, key, kind or host
- **THEN** it is treated as absent

### Requirement: Releases have no terminals until they are turned on
One constant SHALL decide whether a release, the beta included, has terminals, and SHALL be off; a local build SHALL have them. A host without them SHALL NOT offer `terminal`, count a key or start a session, and SHALL refuse every command that gives access or uses a terminal before it reads or writes anything. What only reads and what only takes access away SHALL work. This guards against a mistake, not against a program running as the user, who can run a local build.

#### Scenario: A release asked for a setup code
- **WHEN** the human at a release asks to set up Terminal for a device
- **THEN** it is refused with "Terminal is not available in this version of Wiffletree" and nothing changes

#### Scenario: A store that already holds keys
- **WHEN** a release opens a store a local build allowed a key in
- **THEN** the key is listed and counts for nothing, and can be turned off

### Requirement: What is typed and shown is kept nowhere
What is typed or shown, nonces, tokens, secrets and signatures SHALL be in no event, snapshot, store, log or error. The host SHALL keep a history of sessions and changes, of keys and networks too, for 30 days, which stays when a device is removed, and SHALL note each open, each key allowed, each network added and each stop or turn-off by a device in the Inbox. Names in them and in refusals SHALL have no control or bidirectional characters. A client that does not list the `terminal` capability SHALL be sent no event or note it could not read. The documentation SHALL say that programs running as the same user, agents included, can read a session.

#### Scenario: A marker
- **WHEN** a word is typed and printed in a session
- **THEN** it is in no event, snapshot, store or log of the host
