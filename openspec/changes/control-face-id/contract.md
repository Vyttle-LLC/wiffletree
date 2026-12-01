# Face ID for Control: wire contract, v1

What the host (H1, H2, H3) and the iPhone (K1, A2) both build against. It wins over the approved design where they differ. Revision 2, 29 Nov 2026: the switch is a sealed row in the store, and no longer in the Keychain. Change it only through the coordinator, so that both sides hear.

`[E12]` names a line of the evidence table in `openspec/changes/control-face-id/design.md` of the wiffletree repository, which quotes the host's code at `6dc0f91c`. "The host" is the Mac's `wiffletree-host`. "The device" is a paired device. **H1, H2 and H3 are built: the store, setup, the recovery code, the sealed row, the check, the switch and the Mac's screens. The iPhone's part is not.** A statement about code that exists has an `[E…]`; every other statement is what must be built.

## 1. What it is

With **Require Face ID for Control** on, a device with Control may read, and may give a command that changes something only while its connection is *checked*: within 5 minutes of a signature by that device's Control key, which the iPhone keeps in the Secure Enclave behind Face ID. The Mac's own app and socket are the host itself and are never checked, whatever the switch says.

The host sees a public key. It cannot tell whether the key is in an Enclave or needs a face.

**The switch is in the store, and a program on the Mac that can edit the store can turn it off** (section 10). It is for someone with the phone or a copy of its pairing key, not for a program on the Mac.

## 2. What is shared with Terminal, and what is not

Shared code, with a label or a clock as its argument:

| Shared | Where | Takes |
| --- | --- | --- |
| Message framing, `signed_message`, `setup_message`, `setup_proof`, `setup_proves`, `same_bytes` | `workspace-core/src/face_id.rs` [E1] | the label |
| Setup codes and requests, `Setups` | `remote/setup.rs` [E2] | the label; one value for each use |
| `NonceSlot` | `remote/nonce.rs` [E3] | nothing; one slot for each use |
| Row tags, `KeyPair::tag` (HKDF, then HMAC) | `workspace-core/src/pairing.rs` [E4] | the label |
| The clock, `uptime` | `remote/uptime.rs` [E5] | nothing |
| What was taken away and not saved, with its retry | `terminal.rs`, `service/terminals.rs` [E6] | to be made shared by H1 |

Never shared: labels, setup secrets, pending requests, nonces, resume tokens, checks, store tables, tags, records, notes, commands, capability.

### Domain separation, byte by byte

`framed(label, fields)` is the label's bytes, then each field behind its length as 4 bytes big-endian [E1]. It has no length before the label, so the labels themselves must differ early, and they do:

| Use | Label | Bytes 0 to 10 | Byte 11 | Byte 12 | Byte 19 |
| --- | --- | --- | --- | --- | --- |
| Control check, signed | `wiffletree-control-v1` | `wiffletree-` | `63` c | `6f` o | `76` v |
| Control setup, HMAC | `wiffletree-control-enroll-v1` | `wiffletree-` | `63` c | `6f` o | `65` e |
| Control row tags, HKDF info | `wiffletree-control-store-v1` | `wiffletree-` | `63` c | `6f` o | `73` s |
| Terminal, signed | `wiffletree-terminal-v1` | `wiffletree-` | `74` t | `65` e | `2d` - |
| Terminal setup, HMAC | `wiffletree-terminal-enroll-v1` | `wiffletree-` | `74` t | `65` e | `2d` - |
| Terminal row tags, HKDF info | `wiffletree-terminal-store-v1` | `wiffletree-` | `74` t | `65` e | `2d` - |
| Challenge, signed by the pairing key | `wiffletree-challenge-v1` | `wiffletree-` | `63` c | `68` h | `65` e |
| Pairing transcript, HMAC | `wiffletree-pair-v1`, after `device` or `host` | not this | | | |

Bytes count from 0. No label begins another. Every signed message of Control therefore differs from every one of Terminal at byte 11 and from every challenge at byte 12, whatever the fields hold; a Control check and a Control setup differ at byte 19.

- **Signature.** The message is `framed("wiffletree-control-v1", ["check", nonce, host id, device id, ""])`: 21 label bytes; `00000005` `636865636b`; `00000020` and 32 nonce bytes; `00000020` and 32 host id bytes; `00000020` and 32 device id bytes; `00000000`. 142 bytes. A key enrolled for both uses by a modified app still signs different bytes for each.
- **Host id and device id** are the SHA-256 of each side's pairing public key, as 32 raw bytes. The host id is the `host_id` of the challenge and the one stored at pairing, not `welcome.host_id`, which is another number.
- **Setup proof.** HMAC-SHA256 under that code's own 16-byte secret over `framed("wiffletree-control-enroll-v1", [public key, host id, device id])`, 65, 32 and 32 bytes. A Terminal code's secret was never given to Control, and the label differs besides.
- **QR code.** `{"control_secret":"…","host_id":"…","device_id":"…"}`. Terminal's has `terminal_secret` [E7]. Each side refuses a code without its own field.
- **Row tags.** HKDF-SHA256 with no salt, the secret of the host's key as input and `wiffletree-control-store-v1` as info gives 32 bytes no other use has. HMAC-SHA256 under them over `framed("", fields)`, so every byte is inside a field behind its length. The first field says what it is:

| Row | Fields |
| --- | --- |
| A device's Control key | `key`, device id (64 hex characters), pairing public key (65), Control public key (65) |
| An exempt device | `exempt`, device id (64), pairing public key (65) |
| A recovery code | `code`, device id (64), pairing public key (65), Control public key (65), the code (16) |
| The switch | `switch`, the state (`required`, 8, or `not_required`, 12), its number (8, big-endian), its change id (16) |

`framed("", fields)` has no label, so the message begins with the first field's length and then the field. Byte by byte:

| Row | Bytes 0 to 3 | Byte 4 | The message |
| --- | --- | --- | --- |
| Key | `00000003` | `6b` k | 213 bytes |
| Code | `00000004` | `63` c | 234 bytes |
| Exempt | `00000006` | `65` e | 147 bytes |
| Switch | `00000006` | `73` s | 54 or 58 bytes: `00000006` `737769746368`, `00000008` `7265717569726564` or `0000000c` `6e6f745f7265717569726564`, `00000008` and 8 number bytes, `00000010` and 16 change bytes |

No message of one kind begins as one of another: the lengths part key and code from the rest, and byte 4 parts an exemption from the switch. So no tag of one kind is one of another kind, device, key or host. The derived key is no other use's, so no tag of Terminal's, no setup proof and no pairing transcript is one of these.

- **Nonces.** `control_nonce` has a slot of its own on the connection. A Terminal nonce checks nothing here: it is in another slot.
- **Tokens.** Control's is kept by device, Terminal's by terminal [E8]. Neither map is read for the other.

**Cost:** two of everything, and two prompts. **What it does not stop:** a device with an allowed Terminal key has a shell, which can do all that Control does, under Terminal's own Face ID.

## 3. General

- Capability `control-check`, in `welcome` for a `/v1` connection of a Control device, from every host that makes the check: none before H2, in no build (section 11). A device lists it in its own `Hello` to be sent Control's Inbox notes.
- Every command of section 4 is refused on the local socket, with or without the app's credential: `Face ID can only be checked on a paired device's own connection`.
- A View only device gets its existing error for every command of section 4: `View only: <host> refuses changes from this device`. For every command of section 10 it gets what a Control device gets: `Only <host> itself can change remote access`.
- `<host>` in every text is the host's name without control or bidirectional characters. Binary values are standard base64 with padding. Ids and key ids are lowercase hex, 64 characters.
- A `control_*` message that does not parse answers `Invalid Face ID command`, so that no error quotes a nonce, signature, token or recovery code. Terminal does the same for its own [E9].
- No nonce, token, secret, signature, proof or code is in any event, snapshot, log or error. A recovery code is shown once, in the answer to `control_make_code`.

### Clock

Every deadline is on `uptime()`: `CLOCK_MONOTONIC_RAW` on macOS, `CLOCK_BOOTTIME` on Linux, which count time asleep and which setting the wall clock does not move [E5]. A deadline is checked when a command is run, not when it arrives and not only by a timer. `now < until` is in time; `now == until` is late. The phone's clock is never trusted.

## 4. Commands of a device

All need Control, from any network. None needs a check unless it says so. While remote access is off, or once the connection is closed, all but `control_forget` answer `The connection closed`.

| Command | Fields | Reply |
| --- | --- | --- |
| `control_status` | none | `{required, switch_number, switch_change, available, standing, key_id, pending_key_id, ends_in_ms, code_made}`, this device's only |
| `control_enroll` | `public_key`, `proof` | `{"waiting": {}}` for this key, `{"already_used": {}}` for another; a wrong proof is an error |
| `control_nonce` | none | `{nonce}`, 32 bytes |
| `control_check` | `nonce`, `signature` | `{"checked": {"resume_token", "ends_in_ms"}}` or `{"face_id_needed": {}}` |
| `control_resume` | `resume_token` | the same |
| `control_recover` | `code`, `public_key` | `{"recovered": {"key_id"}}`; every failure is one same error |
| `control_forget` | none | `{}`; **needs a check on this connection**, even while the switch is off |

- `required`: the switch. `available`: whether this build sets Face ID up (section 11). `standing`: `face_id` (its key is in force), `no_key`, or `not_required` (exempted). `key_id`: the key in force, never the pending one. `pending_key_id`: the full id of the key its request waits with, null when none. `ends_in_ms`: the milliseconds left of the check of **this** connection, null when it is not checked. `code_made`: whether an unused recovery code is stored for this device's key in force, never the code.
- `switch_number`: the number of the switch's row, a JSON integer without a unit. The first row has 1. A change of the switch makes it one above the higher of what the host holds and of a good row in the store, so it can rise by more than one; it starts over at 1 when a host that holds none finds no good row. It is 0 while the host holds none, that is, until it has read or written a good one. `switch_change`: that row's change id, 32 lowercase hex characters, null while the number is 0. Both are of what the host holds in memory (section 10), and both come with H2: H1's status has neither. They are for the phone to compare (section 13) and help no one make a row: that takes the host's key.
- **In force.** A device's key is *in force* when it is stored with its tag, and neither the device's level or row, nor its key, nor its exemption is denied (section 7). An exemption counts by the same rule. A denied key or exemption is therefore no key: `standing` is `no_key`, `key_id` null, `code_made` false, `control_nonce` and a command that needs a check get `face_id_not_set_up`, and the phone never prompts for it. Everywhere else in this contract "in force" is this.
- A status whose store read fails is an error, and the phone then vouches for nothing.
- `control_nonce` with no key in force is refused with the code `face_id_not_set_up` (section 9).

## 5. The check

1. `control_nonce` gives this connection 32 random bytes. They live 60 s, one at a time, and any `control_check` that the host can read as a command spends them, whatever its fields hold [E3]. A message that does not parse never reaches the host's thread and spends nothing, as with Terminal [E9]; it proves nothing either.
2. The phone signs the message of section 2 with ECDSA P-256 and SHA-256, raw `r ‖ s`, 64 bytes. Either `s` is accepted, as everywhere here: the nonce is spent, so a second form of one signature gains nothing.
3. The host takes the key **from the store, with its tag checked**, and verifies. On success this connection is *checked* until 5 minutes after the host verified. `ends_in_ms` is the milliseconds left.
4. Every failure is `face_id_needed`, the same for a wrong signature, a spent or expired nonce, no key, and a denied device. A failure ends nothing that was checked before, or anyone with a copy of the pairing key could end it.

**One checked connection for each device.** A success, by signature or token, moves the mark to this connection: the device's other connections are no longer checked. Two connections of one device are never both checked.

**The resume token** is 32 random bytes, one for each device, in memory only on both sides, compared in constant time. `control_resume` moves the mark and returns the same token; it extends nothing. It needs the device's key in force, as a check does: without it the answer is `face_id_needed`, and the mark and token stay as they are. A new check replaces it. It is dead at its 5 minutes, at the host's stop, and at everything in section 7. A token of another device is as wrong as a made-up one.

**Fixed.** No command, resume or read extends it. The face may be up to 60 s older than the check, the nonce's life, so a change the host runs when it comes is at most 6 minutes after the face, not 5. **A command held back for a checkout has no upper time limit**: it runs when the checkout ends, however long that takes (below).

| Race | What happens |
| --- | --- |
| A recorded check sent again | Its nonce is spent: `face_id_needed` |
| A check relayed to another host, or by another host | The host id in the message differs: `face_id_needed` |
| A check sent on another connection | That connection's slot does not hold the nonce: `face_id_needed` |
| `control_resume`, then a command, without waiting | The host takes commands in order, so the command is checked |
| The old connection's `Closed` comes after the resume | The mark names its connection, so it stays with the new one |
| A command is waiting in the host when the 5 minutes end | Checked when it is run: refused, and the phone asks again |
| A command is waiting when the device is revoked | Refused: the mark is gone before anything else is |
| A command ran past its check and waits for a checkout | See below |
| The connection closed, by either side or to make room, while its command waited to be run the first time | Refused: `The connection closed`, at step 4 of section 9. With the switch on, a Check command is run only if its connection is not closed, the checked and the exempt alike. The phone does not learn whether it was: what may be sent again is below |
| Remote access goes off while a command waits, and may be on again by the time it is run | Refused, the checked and the exempt alike: off closed its connection. Remote access being on is not enough to ask. Terminal asks both [E29]; today an ordinary command is asked neither |
| `face_id_needed` comes for a command the phone thought was covered | One prompt, one resend. It was refused before it did anything, so the resend is the first that can |

**A command that waits for a checkout.** The host today puts a command back when it would touch a ticket whose checkout is being moved, and runs it later **as the host's own, with the device forgotten** [E10]. H2 keeps the device and a number the host raises with every revocation of it, and checks that number again before it runs. Revoked: refused. Only the 5 minutes ended meanwhile, or its connection closed, by the device, by a drop or by the host to make room [E28]: it runs, since the person tapped and was checked. **Nothing limits how long it may have waited.** Turning remote access off raises every device's number, so it is refused then, also once it is on again. The number is compared whatever the switch says. That, and section 7's denied level and denied row, are the only changes of today's answers to a command while the switch is off. (Item 5 of "Decided by Michael" in `openspec/changes/control-face-id/design.md` of the wiffletree repository.)

**After a lost reply.** Which is not a refusal: the command may have run. The phone sends again by itself only what the first two rows name. After any other it reads again, and the person decides.

| Command | After a lost reply |
| --- | --- |
| `send` | **Sent again** with the same message id, text, recipient and uploads: stored once, and answered from the store [E34] |
| `upload_attachment` | **Sent again**: a piece already there changes nothing and answers how much is stored [E35] |
| `resolve_attention`, `dismiss_attention` | **Not sent again.** The phone reads the item again, and shows it answered if it is. A second one, such as from another tap, is refused as already resolved [E36], and the phone shows the item answered and not that error |
| `send_to_assistant` | **Not sent again.** It has an id, and its message would be stored once, but the host deletes the conversation's draft each time, which may be a newer one by then [E39] |
| `create_ticket` | **Not sent again.** It has no id. The host answers with the ticket of that title if the brief and base are the same, and refuses if they are not [E40] |
| every other Check command | **Not sent again.** Whether the host would do it twice differs by command and was not traced for each. `run_job_now` would: it is refused only while a run is still going [E37] |

The frame's `id` only matches a reply to its request. The host keeps nothing by it.

**What has already started** stays started: a message stored, an agent woken, a publish begun. A revocation stops the next command, never the last. **So does what a command has begun and the host finishes by itself:** the second part of creating a ticket, of a publish the human approved, of adopting a settings repository, of moved storage (`StorageStaged`) and of reading the installed skills again is done, though the device was removed or set to View only meanwhile, or the switch went on. One that was held back for a checkout is the same once it has run.

## 6. Setting up

1. The human clicks **Set up Face ID** for a Control device. `control_enroll_open` makes 16 random bytes for that device, for 2 minutes and one use, in memory only, shown as a QR code and nothing else. Opening another, closing it, and turning remote access off void it and forget any request made with it. Refused while remote access is off: `Turn on remote access first`.
2. The phone scans it, refuses unless `host_id` is this host's and `device_id` its own, makes the key, tries it locally against the face, and sends `control_enroll {public_key, proof}`.
3. A missing, wrong, expired or voided proof, or a key that is not a P-256 point of 65 bytes, changes and shows nothing and answers `That code no longer works. Show a new one on <host>`. The first right proof makes the request. The same key again answers `waiting`; another key with a right proof answers `already_used` and marks the request for good. A key equal to the device's pairing key, or to its Terminal key in force, is refused with `Use a new key for Face ID for Control`, checked after the proof: the app must have used the wrong key, and it would otherwise look protected.
4. The phone says `<host> has this iPhone's key` only after `waiting`, and only while the latest `control_status` gives its own full key id as `pending_key_id` and is at most 4.5 s old by the phone's `ContinuousClock`, counted from when it **sent** the request. It asks every 2 s. Another id, or `already_used`: `Decline on <host>`. Null: the request ended.
5. The card asks nothing for 6 s after the request appeared, and then asks what the phone says. `control_allow {device_id, key_id}` is refused, in the host's one thread, unless the device is Control, not denied, remote access is on, the pending request is for exactly that full key id, 6 s passed, no other key was offered, and its 10 minutes have not passed.
6. Allowing ends the device's check, token and nonce **first**, then stores the new key with its tag and no recovery code, and the switch's row where section 10 says, in one transaction. If the store refuses either, nothing is allowed, the request is gone, and the key before it stays in force. The phone keeps both keys until `control_status.key_id` is the new one.
7. Decline, 10 minutes, and a host restart forget the request and the secret. Wrong proofs are not limited.

**The attacker at each step.** Each has a copy of the pairing key unless it says otherwise.

| Step | What the attacker tries | What stops it | What is left |
| --- | --- | --- | --- |
| Before the click | Make keys ahead, to match an id | Nothing is compared; the secret does not exist yet | Nothing |
| While the code shows | Guess it | 2^128; 10,000 tries a second for 2 minutes is 1 in 2^107 | Nothing |
| | See it: the shared screen, an agent capturing the screen | Nothing | It can send a right proof |
| Its proof first | Its key becomes the request | The phone gets `already_used` and says to decline; the request is marked, and Allow is refused for good | The human must start again |
| The phone's proof first | Offers its key second | The same mark | A nuisance: setup can be stopped, not taken |
| Its proof only, the phone never scanned | A request appears | The phone does not say it has the key | **The human clicks Allow against the phone's silence: the attacker has Control** |
| A stale yes | The first request is replaced by the attacker's with a second code | The phone's words are at most 5 s old, Allow waits 6 s, and Allow names the full key id | The human read the phone before the card asked |
| A swapped request | Changes the pending key between seeing and clicking | Allow names the full id and the host compares it | Nothing |
| Reads `pending_key_id` | Learns that a setup waits, and which key | It proves nothing | That knowledge |
| A modified app on the phone | Enrols an ordinary key | Nothing | Control without a face |
| A program as the user on the Mac | Draws over the card, clicks Allow, reads the secret | Nothing | Everything |

## 7. Taking it away

Every one of these takes access away, and acts **on memory first, then on the store**, waits for no store before it, and is complete in memory when the store fails. "The device's" is its mark, resume token, nonce slots, pending setup code and request. Each raises the device's revocation number (section 5).

| What | Memory, first | Then the store |
| --- | --- | --- |
| Remove | the device's; its connections close | delete key with code, delete exemption, delete its row: three writes, each tried whatever the one before did, and each denied by itself if it fails. The row's success drops all three denials |
| View only | the device's; its connections close | delete key with code, delete exemption, set the level; each tried and denied as for Remove |
| Forget, at the Mac or by the checked phone | the device's; connections stay | delete key with code, in one row |
| An exemption ended | the device's; connections stay | delete the exemption |
| Paired again | the device's | delete key, code and exemption; then the new row |
| Remote access off | every device's; every connection closes | the setting |
| The host stops or restarts | all of it is memory, so all of it | nothing |

**Each write is a transaction of its own**, and one that deletes a key or an exemption, by a cascade too [E47], also writes the switch's row if there is none, from H2 on (section 10; H1 needs none). If that part fails the whole write fails, and what it would have removed is denied and tried again as below. A write that deletes neither, such as View only's level or setting Control, never touches the switch's row.

**A key allowed or recovered in place of one** takes nothing away that a failure must keep away. The device's check, token and nonces end in memory first, and its revocation number rises. Then one write replaces the key and removes the code. **If it fails, nothing is denied and nothing is tried again by itself:** the old key stays in force and its code unspent, the answer says it failed, and the phone checks with the old key or the human begins again.

**When a write of the table fails.** What that write would have removed stays denied **in memory** until the same change is saved or the host restarts. A denied key: no check, resume, recovery, setup or Allow. A denied exemption denies Control as a denied key does, so the device is not exempt and, with a key or without, has no check, resume, recovery, setup or Allow, until the same end of the exemption is saved or the host restarts. A denied level counts as View only for **every** command, and a denied row as unpaired, at sign-in too. So a device whose level is denied cannot give up its own Terminal key either: that is done at the Mac. The host tries again every 5 s, says in the answer that access is refused only until it restarts, and records and notes it once. This is Terminal's rule [E6] made to cover Control: today Terminal alone is denied, and such a device could reconnect and give every other Control command [E11].

**A write that reports success is believed.** A trigger that puts a deleted row back, or ignores the delete, raises no error: nothing is denied, no note is made, and the row counts again **at once, in the same run**, a key with its face and an exemption with none. The check and token in memory have still ended. Terminal has the same limit, and says so. Only the host's memory would know better, and it is not asked to.

**What each denial denies.** A level: what View only is refused, Terminal and Control alike; it still signs in and reads. A row: everything, the sign-in too. A Control key or exemption: Control only. A Terminal key or network: Terminal only, or any Control device could take Control away from another with `terminal_turn_off` while the store fails. Today's `denies` asks only whether the device has any [E11], so it must not be reused as it is.

**What drops a denial.** The same change saved, or the host restarting. A device's row that is gone counts as the row's change saved, and as that of its key and exemption only where they are no longer stored: a program can take the row alone and put it back. What could not be taken while the row was gone is denied just the same. **A key or exemption that is also gone from the store counts as saved,** whatever deleted it: a program that deletes it and puts it back, not only a trigger, makes it count again at once. Where the store could not say whether there was one, the denial and its note are made and no `forgotten` or `exemption_ended` is recorded. The delete that the host's later try makes, once the table can be read, is not recorded in the history either. Setting the level to Control, once stored, drops a denied level and row and **not** a denied key or exemption, as Terminal's code does with its key [E24]. That is why Remove deletes or denies the key and the exemption by themselves first: were only the row denied, setting Control after a failed Remove would bring the exemption and the code back. Pairing again drops all of them, and only by having deleted them.

**After a restart the stored row decides.** What was not saved is not known to the next host. A key still stored could then be checked again, with its face. **An exemption still stored needs no face.** The note says so; the person removes the device or repeats the change.

**When the store read fails.** A device's command is refused, as today [E12]. Its own `control_forget` still ends what is in memory, if this connection is checked. `control_access` lists what it can.

**What is denied is told to the Mac's own app alone**, for each device and as it is in memory, by `control_access` in `not_saved`, a device whose row is no longer in the store among them, with its short id; what the Mac draws of it is that list and nothing else.

**A new connection that could use a key still stored** is refused while the host runs: the denial is asked about in memory before the key is read. The sign-in of a denied row is answered `unpaired`. **Pairing again** is refused if the old key, code or exemption cannot be deleted, as Terminal's is [E33].

**Switching on is not a revocation from memory first.** It takes nothing from a device that has been checked, and the person is there to see it fail. It writes the switch's row, and only then changes memory, where every device's revocation number rises. If that fails it says so and stays off. **Switching off writes first too, and goes off even if that fails**, until the host restarts (section 10): the Mac is always the way back. It is the one thing given that a failed write does not keep back, and it is asked for at the Mac only. It ends no check.

## 8. Recovery code

- 16 random bytes. Shown as 26 characters of `0123456789ABCDEFGHJKMNPQRSTVWXYZ`, 5 bits each from the first bit on, the last two bits zero, in groups of four: `TMTP-N2N9-FJVY-0BMF-XDKP-ME9Y-YR`. The phone takes any case, drops spaces and hyphens, reads `O` as `0` and `I` or `L` as `1`, and refuses anything that is not 26 such characters or whose last two bits are not zero. On the wire it is base64 of the 16 bytes.
- `control_make_code {device_id}`, the Mac only, for a device whose key is in force. It is shown once, in that answer, and only after it was stored. A new one replaces the old. Each device may have one of its own. **The human can turn the switch on only once at least one device has both a key in force and a code** (section 10); nothing offers to skip it.
- **Stored only as its tag** (section 2), in the key's own row. There is no separate hash: the tag is a keyed hash, and it covers the device, its pairing key and the Control key in force. A hash planted in the store has no tag; a tag copied from another device or key does not fit. It needs no slow hash, since 128 random bits cannot be searched.
- `control_recover` works only for a Control device, not denied, whose stored key has its tag, whose row has a code, and whose `public_key` is new. Wrong code, no code, no key, denied, or a code already spent: one same error, `That recovery code doesn't work`. A public key that is not one, or is the pairing or Terminal key: `Use a new key for Face ID for Control`, before the code is looked at, so it spends nothing.
- **Spent atomically.** Memory first (section 7). Then one transaction: the key replaced, the code removed, the switch's row written if there is none (from H2 on), the history entry and the note written. All or none. If it fails, the code is not spent, the old key stays, and the answer is an error. There is no state with a new key and no note, or a spent code and the old key.
- It does not check the connection. The phone then checks with the new key.
- **A lost reply.** The phone keeps the new key, asks `control_status`, and has recovered if `key_id` is the new key's. It must not delete the new key, or call the code used up, before it has asked.
- **No limit on tries.** 2^128, and a limit would let anyone with the pairing key lock the code.
- Gone with Forget, Remove, View only, pairing again, a replacement key and its own use. **"Spent" is only that the row no longer has it.** A row or a store from before it was spent, put back, makes it work again, with a new key and no face, for whoever has the code and the pairing key. The same goes for a code gone in any other way. So **the Mac and the phone tell the person to destroy a used code**: the phone when it has recovered, the Mac with the note.
- **No code while the switch is on.** The only code was spent, or it went with its key by Forget, Remove, View only, pairing again or a replacement. **The switch stays on, and every check, resume and exemption goes on as before**: a spent or deleted code never turns the switch off and never blocks a check. `code_made` is false for that device in status and access. The Mac says that there is no recovery code, for a device or for any, and offers to make one for each device whose key is in force; the phone says that this iPhone has none and that one is made at the Mac, in Remote access. Turned off, the human turns it on again only with a code. An off that was not saved is on again after the restart, and a row that is not good is on, with or without one (section 10).
- **What `code_made` knows:** that the row has a code's tag. The tag covers the code, so the host cannot tell a planted or damaged one from its own until someone types a code. Such a one recovers nothing; it can only make `code_made` true and let the switch go on with no usable code. Nor does the host know whether the person kept what it showed.
- **The note** is a workspace note only the Mac itself can dismiss: `control_dismiss_note`, refused to every device, checked or exempt. It has the device's name and short id of its own, and no reference to `devices`, so Remove leaves it. It is in the snapshot only of a client whose `Hello` lists `control-check`: a client from before it could read none of the snapshot [E13]. The `attention` count includes it for everyone. Its JSON is in section 10. **What it does not stop:** whoever recovered has Control, and can have an agent delete it from the store.

## 9. Refusals, exactly

A refused command answers the ordinary response with `"result": null`, `error`, and a new optional field `code`, left out when there is none. The app acts on `code` and never on words.

```json
{"version": 2, "id": "…", "result": null, "error": "Face ID is needed for this on Studio Mac", "code": "face_id_needed", "host_ms": 1}
```

| When | `error` | `code` |
| --- | --- | --- |
| Needs a check; the device's key is in force; not checked | `Face ID is needed for this on <host>` | `face_id_needed` |
| Needs a check; the device has no key in force, a denied one among them (section 4) | `<host> needs Face ID for this, and this device isn't set up for it. Set it up on <host>` | `face_id_not_set_up` |
| The store could not be read to tell which | the read's own error; `list_folder`, which may then be no exempt device's, is answered as View only is | none |
| `control_forget`, not checked, with and without a key | as the first two | as the first two |
| `control_nonce`, no key | as the second | `face_id_not_set_up` |
| Wrong recovery code | `That recovery code doesn't work` | none |
| Setup code | `That code no longer works. Show a new one on <host>` | none |
| Setup or recovery key not new | `Use a new key for Face ID for Control` | none |
| Setup or Allow after a change that was not saved | `Taking access from this device was not saved. Do that again on <host> first` | none |
| Not in this release | `Face ID for Control is not available in this version of Wiffletree` | none |
| The connection is closed (step 4), or a command held back was revoked | `The connection closed` | none |
| Switching on, no Control device's key in force | `Set up Face ID for a device first` | none |
| Switching on, a key in force but no recovery code for any such device | `Make a recovery code for a device first` | none |
| Switching on, and the row could not be written | `Require Face ID could not be saved, so it is still off` | none |
| Switching off, and the row could not be written. **It is off** | `Require Face ID could not be saved, so it is off only until Wiffletree restarts` | none |
| An unknown command | `Invalid command: …`, as today [E9] | none |
| `list_folder` of the home folder, not checked | View only's own: `View only lists folders within what the host serves, not its home folder`, or `… is outside what the host serves` | **none, ever** |

**Order.** (1) Terminal off in this release. (2) The device's row: unreadable, missing, or denied. (3) The access table and its existing words, so that nothing that is refused anyway ever prompts: View only, host paths as attachments, remote access, the host process. (4) A closed connection: a Check command while the switch is on, and a command of section 4 but `control_forget` always, is answered `The connection closed`. (5) This check. (6) The command. Steps 1 to 3 are as today [E12] but for the denial. So a device set to View only meanwhile gets View only's words, and a checked one whose connection closed gets `The connection closed` and never a code. A command held back for a checkout has passed all six once and is asked none of them again, only for its revocation number: `The connection closed` if it was raised.

**The phone prompts only** when all of these hold: the reply has `code` equal to `face_id_needed`; the request was marked as coming from a tap; that tap has not prompted before; the app is active. Otherwise it is an error shown as it is. `face_id_not_set_up` never prompts; it may offer Set up. An unknown `code` is a plain error.

| | Old host | New host, off | New host, on |
| --- | --- | --- | --- |
| Old phone | as today | as today | reads; sending fails with the words above, which it shows, and it keeps the draft. It ignores `code` |
| New phone | no `control-check` in `welcome`: never prompts, claims no protection, offers no setup | can set up; never prompts for a command | all of this |

**View only and the demo are unchanged.** A View only device is refused at step 3 with its existing words and no code. The demo host is in the app, has no `control-check`, and never asks.

## 10. Commands of the Mac

On the local socket, with the app's credential, and refused to every device with `Only <host> itself can change remote access`. All but `control_make_code`, `control_enroll_open` and `control_history` answer `ControlAccess`. Changes announce themselves with the existing `state` event: an event kind of its own would break a subscriber from before it.

| Command | Fields | What it does |
| --- | --- | --- |
| `control_access` | none | `{required, switch_problem, available, devices: [{device_id, short_id, name, level, standing, key_id, code_made, ends_in_ms, setup, not_saved?}], not_allowed, not_allowed_more}`. `not_saved` is a list of `key`, `exemption`, `level` and `row`, what the host denies the device (section 7), left out when it denies nothing and by a host from before it; a word that is not known is nothing. `switch_problem` is null, `missing`, `not_sealed` or `unreadable` (why it is on, as below), or `not_saved` (off only until the host restarts); it comes with H2. `ends_in_ms` is of the device's checked connection, null when it has none. `setup` is Terminal's shape [E7], whose `shown_at`, `expires_at`, `asked_at` and `allow_at` are Unix milliseconds |
| `control_history` | none | The last 30 days; each entry's `at` is Unix milliseconds |
| `control_enroll_open` | `device_id` | `{payload, expires_at}`; `expires_at` is Unix milliseconds |
| `control_enroll_close` | `device_id` | Voids the code and request |
| `control_allow` | `device_id`, `key_id` | Section 6 |
| `control_decline` | `device_id`, `key_id` | Forgets the request |
| `control_disable` | `device_id` | Forget key |
| `control_exempt` | `device_id`, `exempt` | Not required, or no longer. `true` only for a Control device that is not denied |
| `control_make_code` | `device_id` | `{code}`, as it is shown, once |
| `control_set_required` | `required` | The switch. Before H2 both are refused, in every build (section 11). On, in this order: refused by the gate; answered as it is when it is on already, code or not; refused unless some Control device, not denied, has a key in force: `Set up Face ID for a device first`; refused unless one such device has a code: `Make a recovery code for a device first`. An exempt device counts only for a key and code of its own. Off is never refused from H2 on, gate or not; it writes nothing when it is off already with no `switch_problem` |
| `control_dismiss_note` | `note_id` | |
| `control_remove_not_allowed` | `id` | Deletes a row without its tag |

### The switch's row

The table `control_switch` has one row: `id` 1, `state` (text, `required` or `not_required`), `number` (blob, 8 bytes big-endian, 1 or more), `change` (blob, 16 random bytes) and `tag` (blob, 32 bytes, section 2). A row is *good* when it is the only one, each value has exactly that type and length, and its tag fits; the same bytes as text where a blob is meant are not. The host key's Keychain item is never written for this, or changed at all. Why the switch is here is decision 2 in `openspec/changes/control-face-id/design.md` of the wiffletree repository.

**Read once,** from H2 on, when the host first reads its own key, without which no tag can be checked [E43], and before it listens: at its start if remote access is on, else when that is turned on [E45], or at a `control_*` command, Remove or View only of the Mac while any of `control_keys`, `control_exempt` and `control_switch` has a row or cannot be read, as Terminal does [E44]. Until then no device is connected, and `required` is false. The host listens with the key that was read with the row, and never reads one for that alone. If the key cannot be read there is no remote access until a read succeeds and remote access is turned on again or the host restarts, as today [E45]; if one of those tables has a row or cannot be read, `required` is then true and `switch_problem` `unreadable`, until the key is read. What was read is held in memory and nothing that happens to the store changes it, until the host restarts.

| The row, when it is read | No tagged key or exemption | A tagged key or exemption | `switch_problem` |
| --- | --- | --- | --- |
| Good, `required` | on | on | null |
| Good, `not_required` | off | off | null |
| There, and not good: no tag or another's, damaged, two rows | **on** | **on** | `not_sealed` |
| The table cannot be read, is not an ordinary table, or has other columns, hidden and generated ones included | **on** | **on** | `unreadable` |
| None | off | **on** | null, or `missing` |

- *A tagged key or exemption* is one whose tag fits with its device's row, whatever that device's level. It **counts as there** when either table, or `devices`, cannot be read, and when either table has more than the 1,000 rows that are looked at: rows planted first must not hide one [E46, E48].
- None, with no tagged key or exemption, is every host from before this, and one that never used it. That is why it is off. Some of the ways off below look the same, and cannot be told apart from it.

**Written,** from H2 on (H1 is below):

| When | What is written |
| --- | --- |
| A transaction that stores, replaces or deletes a key or an exemption (Allow, recovery, `control_exempt` both ways, Forget, and each of the deletes of Remove, View only and pairing again, a cascade of the device's row included) | **Only if there is no row:** one, in that transaction, in the state that memory holds, but **`required` while `switch_problem` is `not_saved`**, with memory's number and change id, or 1 and a new one if memory has none. After the commit memory has that number and change id, its state is as it was, and `missing` becomes null; every other `switch_problem` stays, `not_saved` too. A table that is gone, dropped or renamed, is no row, and is made with it. A row that is there, good or not, or that cannot be read, is left |
| `control_set_required`, when that changes it | In one transaction the table is dropped and made again, and one row written: the new state, a new change id, and a number one above the higher of memory's and that of a good row in the store. Made again, so that neither other columns nor a trigger on it can keep the old one |
| Anything else: the level, removing what is not allowed, a code made | Nothing |

- **Allow's and the exemption's row is not for H2 alone.** H1 writes it, `not_required`, with the first key or exemption, so that the update to H2 finds a good row and is off, unless the row was lost or damaged meanwhile or the host's key was made anew. H1 looks only whether there is a row, so after a new host key the next Allow leaves the one sealed with the old key: H2 finds it `not_sealed` and is on, and the human turns it off at the Mac. If it cannot be written, nothing is allowed or exempted.
- **Deleting needs it too.** With no row there, the last tagged key's deletion would turn a switch that is on off at the next start. A delete whose row cannot be written, or cannot be sealed for want of the host's key, has not happened: what it would have removed is denied in memory and tried again (section 7).
- A delete that finds no key or exemption to delete writes no row, so a host that never used Control is not touched.
- Each is one transaction, begun with `BEGIN IMMEDIATE`, that looks for the row inside it, as Terminal's records are one [E49]. It waits about 0.2 s for another's lock, as today [E50]. Memory changes only after the commit.
- **Switching off goes off even if the write fails**, for any reason, the host's key included: memory says off, `switch_problem` is `not_saved`, the number and change id stay, and the answer says so (section 9). It is not read or tried again. That holds also where the row was not read yet because the host's key could not be: the human's off wins until the restart, and the row is not read in that run, though the key is later. No other transaction saves it. The restart reads what is stored. Clicking again tries again.
- **Switching on that fails** changes nothing.
- **A program can keep the row from being written,** for as long as it leaves what does that in the store: a lock, a view in the table's place, or another table's immediate foreign key on it, which keeps it from being dropped. The human then sees each try refused, with the words of section 9: on stays off, and off is off until the host restarts. It turns nothing off.
- **Read back.** A transaction that stores, replaces or deletes a key or an exemption looks at the table again at its end, before the commit, whether it wrote the row or not. The row it wrote must be there as written; and where it wrote none, what was found must not be no row. Otherwise the change is undone: what gives is refused and nothing is stored, and what takes away is not saved, denied in memory and tried again (section 7). **The cost:** for as long as something in the store does that, taking away is refused, denied in memory only, and counts again after a restart. A table that cannot be read or has other columns is left, as above, and the change is saved: the next start is on. Only the switch's row is read back: that the key or exemption was stored or deleted is believed, as in section 7.

**A false on.** Damage, or a program, can turn it on where no one did. Every device keeps all 50 reads (`list_folder` as section 12 says for the switch on), its Terminal and its own rules; its changes need a check, or are refused with `face_id_not_set_up`. A device with a key in force can check. The Mac's own app works, says why (`switch_problem`), and can always turn it off.

**What still turns it off.** A tag shows that this host once wrote a row, and not that it is the latest:

1. **An older good row put back,** and the host started again. One `not_required` row exists from the first Allow on, and whoever copied it then can put it back later.
2. **The whole store from before** put back.
3. **The row deleted together with every key and exemption**, and the host started again. They can be put back once it has started, and then nothing looks different but `required`.
4. **The row deleted, and the tag of every key and exemption damaged or made not to fit**, such as by editing `devices.public_key`, and the host started again. These can be mended afterwards too.
5. **The row alone deleted or lost, by a program or by damage, once no tagged key or exemption is left:** the last one gone by Forget, Remove, View only, pairing again or an ended exemption. That leaves the switch on, and only the row then says so. A trigger that takes the row in the transaction that deletes the last of them does not: that is not saved ("Read back"). One that takes it later, or with a write that has no key or exemption to take, is this way.
6. *(Closed.)* A trigger that ignores the write of a row where there was none. That write is read back. The number stays, so that the others keep theirs.
7. **A build from before H2 started on that data,** H1 among them. It checks nothing, and everything is open while it runs. It leaves the row, so H2 finds it as it was; but where there is no row and it removes the last tagged key and exemption, H2 finds the switch off.
8. **Whatever can give the Mac's own commands,** such as the genuine host run at the same folder with a credential of its starter's choice [E21].

This is the one list of them, and every other place points to it by number. "Started again" and "the next start" are where the row is read. With remote access off at the start, that may be later in the same run ("Read once"), and an edit made before then needs no restart. In 1 to 5 the switch is off from the next start on, with full Control and no face for every Control device, and **the Mac raises no note of the switch**: nothing in the store tells them from the truth. A key or exemption whose tag no longer fits raises its own `not_allowed`, if it is still so when the host looks. Tests pin 1 to 5 as the limits they are and that 6 is closed, and H2 shows 7 by hand, so that no one later says one is closed. The phone may say that something changed (section 13), and that stops nothing.

**H1 writes it and never acts on it.** H1 has the table and no switch. It reads nothing from the row, at its start or later, and all this section says of reading, of `control_set_required`, of memory and of the notes `required_off` and `switch_lost` begins with H2. Its only write is this: the transaction of an Allow or an exemption adds a sealed `not_required` row with number 1 and a new change id, when there is **no row and no tagged key or exemption**, or does neither. What *counts as there* is as above, so keys it cannot read are keys. It looks only whether there is a row, never at what it holds.

| Under H1 | No row | A row, whatever it holds, or a table that cannot be read |
| --- | --- | --- |
| Allow or an exemption, with no tagged key or exemption | the sealed `not_required` is written with it | left as it is |
| Allow, a replacement or an exemption, beside a tagged one | none is written: H2 would give on, and H1 must not lower that | left |
| Forget, Remove, View only, pairing again, an exemption ended, a recovery, and everything else | none is written, and none is needed for it to be saved | left |

So what H2 left is what H2 finds, but for a missing row whose last tagged key and exemption H1 removed (7).

### History and notes

History kinds: `key_allowed`, `declined`, `expired`, `withdrawn`, `forgotten`, `recovered`, `code_made`, `exempted`, `exemption_ended`, `required_on`, `required_off`, `switch_lost`, `not_allowed`, `not_allowed_removed`, `not_saved`, `not_recorded`. `withdrawn` is recorded when a request that waits ends by its code being closed or replaced, remote access turned off, Forget, View only, Remove, pairing again or an ended exemption, beside that change's own entry. A code with no request leaves nothing. A note is an entry of the snapshot's `workspace_notes`, beside the others, told apart by `note` as they are [E38]:

```json
{"note": "control", "id": "recovered:6d23aaa2769b03ede587f79616627e40ba12f88ef0d9033a767195266ce007c2", "kind": "recovered", "device_name": "iPhone", "short_id": "6d23aaa2", "at": 1795980000000, "more": null}
```

| Field | Is |
| --- | --- |
| `note` | `control`, always; what the filters match on, for a client whose `Hello` does not list `control-check` and for a script, which has no `Hello` [E42] |
| `id` | a string to dismiss it by; nothing is read out of it. A later note with the same id takes the earlier one's place |
| `kind` | `recovered`, `key_allowed`, `exempted`, `required_off`, `switch_lost`, `not_allowed` or `not_saved`, or one of a later version, for which the Mac shows a plain line with Dismiss and the phone nothing |
| `device_name`, `short_id` | strings, both empty when it is about no one device, as for `required_off` and `switch_lost` |
| `at` | Unix milliseconds, an integer |
| `more` | null, or for `not_allowed` about more rows than are listed, how many |

**When each is raised.** `recovered` by a recovery; `key_allowed` by Allow, a replacement too, and not by a recovery; `exempted` when a device that was not exempt becomes so; `required_off`, from H2 on, when the switch goes from on to off, saved or not; `switch_lost`, from H2 on, when the row is read, the host's key was read, and the switch is on because the row is missing, not sealed or unreadable, **once while the host runs**, and again at each later start that finds it so; `not_allowed` and `not_saved` as Terminal's. Each also has its entry in the history. `recovered` is written in the recovery's own transaction. **The others wait for the store as Terminal's do: a note that cannot be written undoes nothing, is tried again while the host runs, and is lost if it stops before.** Ids are `key_allowed:<device id>`, `exempted:<device id>`, `required_off` and `switch_lost`. All are dismissed only at the Mac, outlive the device, and go only to a client whose `Hello` lists `control-check`. Nothing takes one back but a dismissal, or a later one with its id; a saved change takes back its `not_saved`.

All seven are always there. A client reads a note that has more fields, and one whose `kind` it does not know, without failing. `attention` counts each kind of this version once. Names in both have no control or bidirectional characters, with the device's first 8 id characters beside them, for information only.

## 11. The release gate

Today one line decides whether a release has terminals: `pub const TERMINALS_IN_RELEASES: bool = false;`, `crates/workspace-core/src/terminal.rs:19` [E14]. Control's is another. They are two decisions, with an assertion between them:

- H1 adds `pub const FACE_ID_IN_RELEASES: bool = false;` to `crates/workspace-core/src/face_id.rs`. `TERMINALS_IN_RELEASES` stays a constant of its own, with `const _: () = assert!(!TERMINALS_IN_RELEASES || FACE_ID_IN_RELEASES);` beside it, so a build that would have terminals in releases without Face ID for Control does not compile. Nothing else may set either. (H1 made the one an alias of the other; H2 undid that: Michael decides about Terminal in releases by itself.)
- The gate covers **giving**: `control_enroll_open`, `control_enroll`, `control_allow`, `control_make_code`, `control_exempt` with `true`, `control_set_required` with `true`.
- **It never covers the check.** A release with the gate closed, started where the switch is on, still checks. Status, nonce, check, resume, recover, forget, disable, switching off, ending an exemption and reading all work in it, or the gate would itself lock someone out.
- `available` in status and access says what the gate says.
- The gate is a field of the host's options, `control: Options { available }`, beside Terminal's `on`, whose default is `FACE_ID_IN_RELEASES` or a local build. A test closes it there, in any build.

| With the gate closed | The 19 commands |
| --- | --- |
| Refused, changing nothing: `Face ID for Control is not available in this version of Wiffletree` | `control_enroll_open` `control_enroll` `control_allow` `control_make_code` `control_exempt` (`true`) `control_set_required` (`true`) |
| Work exactly as with it open | `control_status` `control_nonce` `control_check` `control_resume` `control_recover` `control_forget` `control_access` `control_history` `control_enroll_close` `control_decline` `control_disable` `control_exempt` (`false`) `control_set_required` (`false`) `control_dismiss_note` `control_remove_not_allowed` |

The switch's row is read and written as section 10 says with the gate open or closed. `control_exempt` and `control_set_required` are in both rows, by their field. A key, a code and an exemption already allowed count as with it open.

**Before H2, in every build, a local one too,** there is no switch and no capability, whatever the gate says. `control_set_required` is refused with the gate's words, with `true` and with `false`, `control-check` is in no `welcome`, `control_nonce`, `control_check`, `control_resume`, `control_recover` and `control_forget` answer those words too, and status and enroll work. `required` is false, whatever the row holds, and nothing is refused, lowered, closed or noted for it: on a store whose row says required, H1 is an older build (section 10, way 7). The Mac's own app may list `control-check` in its `Hello` already. H2 brings the switch, the capability and the check in one merge.

**The test** `the_switch_goes_on_only_with_the_check`, in H1, in raw JSON, with the gate open, a key in force and a code made. It sends `control_set_required` with `true`. Refused: the switch's row is as it was, byte for byte, `required` is false, and no `welcome` has `control-check`. Accepted: an unchecked `send` from that device is refused with the code `face_id_needed`, and after a restart too. There is no third way to pass, so the switch cannot come before the check, and the check cannot be taken out from under it.

**Before `FACE_ID_IN_RELEASES` may become `true`:** H1, H2 and H3 merged; H2's adversarial review passed at the merged commit; K1 and A2 in a build of the iPhone app; A3's checklist done on a real iPhone, including a change of faces, the recovery code and a setup over Screen Sharing; and Michael's yes to that change by itself.

**Before `TERMINALS_IN_RELEASES` may:** all of that; Terminal's own iPhone and desktop parts done; a release that carries Face ID for Control exists; and Michael was then asked again, about that change by itself, and said yes.

Each is one commit that changes that line, the test that pins it, and nothing else.

**The test** `a_release_with_terminals_checks_control`, in `crates/workspace-host/tests/`, in H1, is written in raw JSON so that it compiles without the check. It starts a host with terminals as `terminals_on(true)` says, which is what a release gets in whatever build the test runs [E14]. If that host offers `terminal`, it requires three things: that `welcome` has `control-check`; that the host, started again with the vectors' host key and their sealed `required` row in its store, accepts the device's connection; and that it refuses an unchecked `send` with the code `face_id_needed` or `face_id_not_set_up`. Every host of these tests has a `key` option, and none reads the Keychain. A host whose check was not compiled in, or is not called, fails one of them, in ordinary CI, at the commit that turns terminals on. `release.yml` also runs it built as a release and as the beta, with the defaults of that build, beside the existing two [E15], where a filter that matches nothing fails. A constant that merely says the check exists would not do: it could be true while nothing calls the check. H2 makes the test run with terminals forced on besides, so that it stops passing for want of anything to look at.

## 12. Every command

Counted by script at `d08ac1e8`, whose `lib.rs` and `access.rs` `6dc0f91c` has unchanged: 228 commands, 205 before #320 and 23 of Terminal's. By the table in `access.rs`: 137 `Change`, 53 `Read`, 3 `HostPath`, 1 `Scan`, 19 `RemoteAccess`, 12 `Terminal`, 2 `HostProcess`, 1 `HostAttachments` [E16]. The skills page and the councils (#334 and #337) added 7, 6 `Change` and 1 `Read`, which makes 235; they are in the lists below.

| Class | Count | An unchecked Control device |
| --- | --- | --- |
| Read | 50 | answered; `list_folder` as View only |
| Check | 151 | refused (section 9) |
| Own rules: Terminal's | 12 | Terminal's rules, no Control check |
| Refused to every device | 22 | refused, as today, with existing words and no code |
| | **235** | |

Control's own 19 (7 of section 4, with their own rules; 12 of section 10, refused to every device) make 254.

**Reads are an allow-list and the match has no wildcard.** `control_class(command)` names every command, as `row` does [E16], so a new command does not compile until someone chooses. A test reads the enum's source and requires each name exactly once, as today's does. An unknown command is refused before any of this [E9]. `subscribe` and `ping` are answered by the connection and never reach the actor [E17]; they are listed, and nothing checks them.

**What each device gets, with the switch on:**

| | Read (49) | `list_folder` | Check (151) | Terminal's | Refused (22) |
| --- | --- | --- | --- | --- | --- |
| Checked | yes | roots and home | yes | own rules | no |
| `face_id`, not checked | yes | roots only, as View only | `face_id_needed` | own rules | no |
| `no_key` | yes | roots only, as View only | `face_id_not_set_up` | own rules | no |
| `not_required` | yes | roots and home | yes | own rules | no |
| View only | yes | roots only | its existing words; but see below | its existing words | no |
| The host itself, app's credential | yes | anywhere it may today | yes | refused: `A terminal can only be used from a paired device` | yes |

**Control's own 19**, with the switch on or off alike:

| | Status, enroll, nonce, check, resume, recover | `control_forget` | Section 10's 12 |
| --- | --- | --- | --- |
| Checked | their own rules | yes | `Only <host> itself can change remote access` |
| `face_id`, not checked | their own rules | `face_id_needed` | the same |
| `no_key` | their own rules; nonce `face_id_not_set_up`; check, resume `face_id_needed` | `face_id_not_set_up` | the same |
| `not_required` | as its key is, in force or not | the same: exempt is not checked | the same |
| View only | its existing words | its existing words | the same |
| The host itself, app's credential | `Face ID can only be checked on a paired device's own connection` | the same | yes |
| The host's socket, without it | the same | the same | refused as human only, as today |

View only keeps exactly what it has today, which includes 7 of the 8 reads under Check below. So with the switch on an unchecked Control device may do a little less than a View only one. That is the design's choice, and it is written here so that no one reads it as a fault.

**`list_folder`** on an unchecked connection runs as `Reader::Device(ViewOnly)` [E18], whatever the device's level: names of subfolders within the roots, where each really is, and which are Git repositories. It answers plain errors, never a code.

**What the desktop app sends by itself** to a host that is another Mac, seen from here as a device with no key. Each must fail quietly there: `mark_issue_read`, `see_job_runs` on opening a job, `refresh_codex_quota`, `refresh_repositories` [E19], and the reads `issue_people`, `inspect_provider`, `measure_context`, `space_storage`, with `boards` and `board_versions` on their pages. H3 makes these quiet: no toast, no prompt, no endless retry. Everything else it sends is a click, and shows the refusal.

**Read (50).** Reads of what the Mac holds. Some start `git` (`files`, `git_history`, `origin_branches`) or bring the host's own index up to date (`issues`), as View only may today. None starts a provider or asks GitHub:
`snapshot` `archive` `quotas` `usage` `messages` `steps` `files` `progress` `run_summaries` `logs` `activity` `git_history` `settings` `disk_use` `compare_paused_file` `skill_history` `council_history` `skill_merge_review` `behavior_catalog` `layer_values` `space_models` `effective_settings` `skill_stock_changes` `leftover_worktrees` `processes` `subscribe` `ping` `core_instructions` `new_project_defaults` `suggest_repository_space` `repository_suggestions` `brains` `brain_logs` `brain_notes` `brain_note` `brain_conflicts` `brain_status` `brain_compile_runs` `search_brain` `origin_branches` `issues` `issue` `issue_project_defaults` `search_threads` `conversation_cards` `proposals` `evaluations` `resolve_paths` `read_file` `list_folder`

**Check: reads that reach further (8):**
`inspect_provider` `measure_context` `check_settings_repository` `check_storage_repository` `check_storage_move` `space_storage` `issue_people` `discover_repositories`

**Check: messages, answers and approvals (19):**
`send` `send_to_assistant` `resolve_attention` `dismiss_attention` `answer_decision` `apply_proposal` `discard_proposal` `apply_loop_card` `decline_loop_card` `undo_loop_change` `run_action` `decline_action` `approve_job_output` `move_routed_message` `dismiss_thread_card` `upload_attachment` `rule_conflict` `answer_skill_question` `share_board`

**Check: stopping and running (19):**
`set_status` `stop_work` `stop_processes` `stop_job_run` `stop_evaluation` `run_job_now` `set_job_enabled` `save_job` `delete_job` `take_over_job` `preview_job` `see_job_runs` `set_live` `compact_context` `cancel_compaction` `dismiss_compaction` `reconcile_session` `set_evaluator_permission` `run_brain_compile`

**Check: projects, tickets, agents and threads (25):**
`create_project` `rename_project` `move_projects` `set_project_parent` `set_project_standing` `move_project_to_space` `create_ticket` `assign_ticket` `create_session` `configure_session` `set_archived` `rename_thread` `set_thread_open` `order_threads` `delete_thread` `open_issue_thread` `append_log` `set_assistant_name` `boards` `board_versions` `board_version_folder` `source_candidates` `probe_source` `remove_leftover_worktrees` `start_project_from_issue`

**Check: repositories, merge and publish authority, and settings (38):**
`import_repositories` `refresh_repositories` `remove_repository_root` `set_added_repositories` `remove_repository` `attach_repository` `set_repository_checks` `set_repository_base` `set_protected_branches` `set_owner_allowed` `set_keeper` `set_verification` `set_model_selection` `dismiss_model_notes` `refresh_codex_quota` `set_workspaces_dir` `set_builds_at_once` `set_disk_settings` `reclaim_build_output` `retry_delete` `set_check_ins` `set_layer_values` `set_space_models` `save_skill_rules` `reset_skill` `restore_skill` `start_skill_rewrite` `save_skill_rewrite` `mark_skill_up_to_date` `undo_skill_merge` `merge_skill_update` `dismiss_skill_merge` `save_council` `save_council_rules` `reset_council` `restore_council` `delete_council` `refresh_installed_skills`

**Check: Spaces, storage, sync, the brain and issues (42):**
`set_up_settings_repository` `join_settings_repository` `sync_now` `stop_settings_sync` `settle_paused_file` `create_space` `update_space` `remove_space` `set_repository_spaces` `set_followed_roots` `confirm_repository_suggestions` `join_spaces` `move_storage` `set_tracker_prefix` `set_up_issues` `move_into_folder` `space_form_defaults` `protect_history` `preview_bring_in` `bring_in` `set_compile_here` `set_compile_time` `fix_held_log` `release_held_log` `held_entry_text` `edit_held_entry` `mark_entry_not_sensitive` `mark_alert_not_sensitive` `discard_held_entry` `sync_issues` `create_issue` `edit_issue` `comment` `move_issue` `mark_issue_read` `link_issue` `unlink_issue` `follow_issue` `linear_teams` `preview_linear_import` `import_from_linear` `cancel_linear_import`

**Own rules: Terminal's (12).** `terminal_open` and the rest have their own key, prompt and network; `terminal_turn_off`, `terminal_forget` and `terminal_close` only take away:
`terminal_status` `terminal_devices` `terminal_enroll` `terminal_forget` `terminal_nonce` `terminal_open` `terminal_attach` `terminal_input` `terminal_resize` `terminal_ack` `terminal_close` `terminal_turn_off`

**Refused to every device (22)**, checked or exempt:
`remote_access` `set_remote_access` `open_pairing` `cancel_pairing` `pairing_qr` `dismiss_paired_notice` `set_device_level` `remove_device` `terminal_access` `terminal_history` `terminal_enroll_open` `terminal_enroll_close` `terminal_allow` `terminal_decline` `terminal_disable` `terminal_stop` `terminal_set_network` `terminal_dismiss_note` `terminal_remove_not_allowed` `inspect_attachments` `stop_agents_and_quit` `restart_host`

## 13. The phone

- **One Control key for each host**, P-256 in the Secure Enclave, `.biometryCurrentSet`. Never the pairing key, never Terminal's.
- **A prompt only after a tap** (section 9), and at most one for each tap. A cancelled or failed prompt fails that request; nothing retries by itself.
- **A command refused with `face_id_needed`** is sent again unchanged after a successful check, exactly once, a message with its own id. It had done nothing. A second `face_id_needed` is an error. A **lost reply** is another matter: section 5.
- **The resume token** is in memory only, never in the Keychain, a file, a log or a crash report. On a new connection `control_resume` goes before any other command. `face_id_needed` there drops the token and shows nothing.
- **Uploads.** If the 5 minutes end between two pieces, the app prompts once, for the tap that began the send, and goes on from what the host stored.
- **Two keys during a replacement.** The old key is deleted only once `control_status.key_id` is the new key's.
- **Forget on the phone** asks first, and says that the recovery code goes with the key and that Screen Sharing is then the only way back.
- **Notes** of Control, each of its seven kinds, are shown in the Inbox without a dismiss, and nothing is shown for a kind the app does not know.
- **A used code.** Once `control_status` confirms a recovery the app tells the person to destroy that code, and that this iPhone has none until one is made at the Mac. While `code_made` is false and its key is in force it says so in that host's Settings.

### The warning that the switch changed

It is for a person to notice, and stops nothing.

**Kept,** for each host by its pinned key's id, in the app's own storage, on this device only and out of its backups: `required`, `switch_number`, `switch_change`, whether warning 3 was said since the host last offered the check, and `asked_at`, when the answer came, Unix milliseconds by the phone's clock. `asked_at` is only for the words. Nothing else is decided by it. All but the mark of warning 3 is written from a `control_status` that this host itself answered on its pinned connection whose `welcome` has `control-check`, and by nothing else: not by an error, a cache, the demo or another host. Never cleared but by unpairing that host on the phone. Pairing it again keeps it, if the host's key is the same.

**Asked** on every new connection, after `control_resume`, and when that host's Settings are opened. On a connection whose `welcome` has `control-check`, each answer is compared with what is kept for warnings 1 and 2, each by itself, and then takes its place. On one without it only warning 3 is asked about: no status is compared or kept. The host's level for this device is in its sign-in answer [E51].

| What it sees, against what it kept | It says |
| --- | --- |
| `required` was true and is false | **1.** `Face ID for Control is off on <host>. It was on when this iPhone last asked, <date and time>. If you didn't expect this, look in Remote access on <host>.` |
| a lower `switch_number`; or the same with another `switch_change`, null too | **2.** `<host>'s Face ID for Control setting is older than, or different from, the one this iPhone saw, <date and time>. Restoring a backup does this too. If you didn't expect it, look in Remote access on <host>.` |
| `required` was true, the device is Control by its sign-in, and `welcome` has no `control-check` | **3.** `<host> doesn't offer Face ID for Control now. It was on when this iPhone last asked, <date and time>. An older version of Wiffletree does this too.` What is kept stays, and it is said once until the host has offered the check again |
| neither 1 nor 2: `required` as before or now true, and the number higher, or the same with the same change id | nothing |
| the first answer, as after installing the app again | nothing |
| an error, or no answer | nothing, and what is kept stays |

Each stays on that host's Settings and above its conversations until the person dismisses it **on the phone**; the host cannot. It is not sent to the Inbox or as a notification. Dismissing takes nothing back and changes nothing that is kept. A later one of the same number takes its place.

**It must not say:** that someone turned it off, or who or when; that there was an attack, or that there was none; that nothing happened in between; that the switch was on all along or since a time; or, with nothing shown, that the switch is as the person left it. A restored backup of the Mac looks the same as a program that put an old row back, and the person's own change at the Mac looks the same as a program's.

**What it does not see:**

- **Off, something done, and the row put back before the phone asks.** The same number and change id: it says nothing, and there is no trace on the phone.
- Anything before its next connection. The warning comes after.
- Anything after a reinstall, or on a phone that never connected while the switch was on.
- A change by someone who can give the Mac's commands, beyond what it says of any change.
- A host that was itself changed, and answers what it likes.

A false warning is likely when a backup is restored, when the row was damaged and then written anew (its number begins at 1 again), and when the person turns the switch off.

## 14. Test vectors

[vectors.json](vectors.json), SHA-256 `0339dd362d684c2948cd3fb7ddc97c4338423d0dc42da06e60e9520214a20efe`. H1 copies it byte for byte to `crates/workspace-core/tests/fixtures/control_vectors.json`, K1 to its own fixtures. Neither regenerates it.

Inputs, exactly; `sha("x")` is the SHA-256 of those ASCII bytes:

| Value | Is |
| --- | --- |
| Each key's secret | `sha("wiffletree <name> key")`, for `host`, `device`, `control`, `second control`, `terminal`; `host`, `device` and `terminal` are those of the existing fixtures |
| Each id | the SHA-256 of the key's 65-byte public key |
| Setup secret | the first 16 bytes of `sha("wiffletree control secret")` |
| Check nonce | `sha("wiffletree check nonce")` |
| `another_host`, `another_device`: the other id | `sha("another host")`, `sha("another device")`, 32 bytes each, with no `wiffletree` before them |
| `another_nonce`: the other nonce | `sha("wiffletree another nonce")` |
| Both Terminal ones | the fields of the check, but for the label `wiffletree-terminal-v1`, and `open` for the action in the first |
| `switch`: `number`, `earlier_number` | 7 and 6, as 8 bytes big-endian |
| `switch`: `change`, `earlier_change` | the first 16 bytes of `sha("wiffletree switch change")` and of `sha("wiffletree earlier switch change")` |
| `switch`: `required`, `not_required` | the row's message and tag: `required` with `number` and `change`, `not_required` with the earlier ones |
| `switch`: `tags_that_must_not_count` | each for the row `required` with `number` and `change`: the same message under Terminal's derived key; under the key derived from the second Control key's secret, as if that were the host's (`of_another_host`); the other state; the earlier number; the earlier change; the first field `exempt`; the number or the change left out; the number as the text `7`; the fields one after another without their lengths |
| Recovery code | the first 16 bytes of `sha("wiffletree control code")` |
| `ones_…` | the bytes `08 42 10 84 21` over and over, cut to 16, shown with 25 ones; typed with `I`, with `L`, and in small letters with neither hyphen nor space, 13 `l` and then `i` |
| `refused_…` | the shown code with its first character made `U`, `!` or `é`; without its last; with a `0` more; with its last made `U`, which an app that drops what it does not know would take for one too short |
| `signature` | RFC 6979 with SHA-256, so that it is one value; a device's own differs and must verify |
| `signature_with_the_other_s` | the same `r`, and the curve's order less `s`; it must verify too |

`signatures_that_must_not_check` are real signatures over the message beside each. None may verify as a check under the Control key: another label, host, device or nonce, or another signer. `store` has both derived keys, each tag with its message, and a tag made under Terminal's label that must not count. `recovery_code` has what must be read the same (`typed_…`, `ones_typed_…`) and what must be refused (`refused_…`, `wrong_last_bits`). `switch` has the row's two messages and tags (section 10) and ten tags that must not count for it. Every other value is as it was in revision 1, but the Keychain item's two forms, which are gone.

Made by Python with no library beyond the standard one (its own P-256, RFC 6979 and HKDF), and made again and checked by Swift with CryptoKit, from this text. Neither uses the host's code; the Python one compares its arithmetic with the existing Terminal fixture first. The Swift one writes the row's lengths out by hand. 120 checks hold; each of the 85 values was changed in turn and the Swift checker failed every time.
