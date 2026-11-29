Each ticket is done when its acceptance holds, its tests pass, and each of its mutations was tried by hand and made a named test fail. A test that needs time uses the injected clock. "Failing store" means, for each case: a trigger that aborts that one write, a `BEGIN IMMEDIATE` held by another connection, and a table that cannot be read, as `ways_of_taking_away` in `crates/workspace-host/src/service.rs:10340` does for Terminal. A trigger that undoes or ignores a delete is not a failing store: it reports success, and contract section 7 says what is left.

## 1. H1: key record, set-up, recovery code, switch (wiffletree)

- [ ] 1.1 **First, alone.** In a keychain made for the test, with user interaction off, show: the host changes its item's value in place; a program not on its list can neither read nor change it; what a write cut off by `SIGKILL`, a full disk or a locked keychain leaves; that the access list stays; that an update's newly signed host still reads it. Never touch the login keychain. If a write can leave neither value, or another program can change the item, **stop and report**.
- [ ] 1.2 The gate: `FACE_ID_IN_RELEASES`, and line 19 of `terminal.rs` made from it. `a_release_with_terminals_checks_control`, and its run in `release.yml`.
- [ ] 1.3 Make shared: the clock, what was taken away and not saved, the records still to be written. No behaviour of Terminal changes; its tests are not edited.
- [ ] 1.4 Vectors copied byte for byte, checked by Rust that computes each value and by `scripts/check_control_vectors.swift`.
- [ ] 1.5 The store: four tables, tags of three kinds, rows read as they are, of any type.
- [ ] 1.6 Set-up on `Setups` with Control's label; refusing the pairing and Terminal's key.
- [ ] 1.7 The recovery code: making, reading what was typed, spending in one transaction with its note.
- [ ] 1.8 The switch in the host key's item: both forms, anything else refused, read back after a write.
- [ ] 1.9 The admin commands, history, notes, and the notes left out for a client without `control-check`.

Acceptance: with the switch off no existing test changes. A Terminal signature, proof, token, nonce, tag and QR code are each refused by Control, and the reverse. No secret, code, nonce, token, proof or signature is in an event, snapshot, log, history, note or error, by a marker test like Terminal's.

Tests for each threat: a key, exemption and code planted untagged, with another device's, kind's, key's, host's and Terminal's tag; as a blob where text is meant; 1,001 of them. A code of one device used by another. A spent code. A code after Forget, View only, Remove, pairing again, Allow. A recovery whose history, note or key write fails, each alone: nothing changed and the code still works. A row from before the switch, and the whole store from before: the switch is on. The item with a wrong suffix, upper-case hex, trailing newline: no remote access. A write of the switch that fails, or reads back as something else: the switch and the key are as before. The note's JSON, byte for byte the contract's example, and a snapshot of a client without `control-check` without it. **An old row put back after its code was spent recovers again**, pinned as the limit it is. **With the gate closed through the options**, in any build: each giving command of contract section 11's table refused with its words and nothing changed, and each of the Mac's others working. The second-key mark; Allow at 5.999 s and 6 s; with a swapped key; with remote access off; for a View only device; after a restart.

Mutations: each label swapped for Terminal's; a field left out of each tag; the tag not checked on one read; the code's tag without the Control key; the note written after the commit; the code removed in a second statement; `SETTLE` compared with `>`; `another_key` not asked; the pairing key accepted; the suffix ignored; the read-back left out; the gate left off each of the six; the gate put on each of the Mac's others; a note field renamed.

## 2. H2: the check (wiffletree). Adversarial review before the switch can be used

- [ ] 2.1 `control_class`, naming every command, and its test over the enum's source.
- [ ] 2.2 Marks, tokens, nonces, `control_check`, `control_resume`, `control_forget`, `control_recover` on the wire.
- [ ] 2.3 The order of refusals, `Response.code`, and `list_folder` as View only.
- [ ] 2.4 Revocation for Control in every path of contract section 7, and denial by kind: a level as View only, a row as unpaired at sign-in too, a key or exemption for Control.
- [ ] 2.5 The sign-in that compares key and id.
- [ ] 2.6 A command held back for a checkout keeps its device and revocation number.
- [ ] 2.7 `docs/remote-protocol.md`, `docs/host-protocol.md`.

Acceptance: all 228 commands and Control's 19, given by each of the five kinds of device of contract section 12 and by the host, get exactly that table's answer, from a list in the test and not from `control_class`. With the switch off, all 228 get what they get today.

Tests for each threat: a check replayed, relayed from another host, on another connection, at 59.999 s and 60 s; a command at 4:59.999 and 5:00; after a sleep of 5 minutes with the timer stopped; a token at 5:00, of another device, after a new check, after each revocation, after a restart. Two connections of one device. Resume and command sent together. `Closed` of the old connection after the resume. A wrong check does not end a right one. Each revocation of section 7, with a command already in the queue, with one held back for a checkout, and on a failing store: the mark, token, request and nonce are gone, a new connection is refused check, resume, recovery and set-up, the answer says so, and a later retry clears it. **Remove of an exempt device with a code, with only `DELETE ON devices` failing, then Control set, and the same after a restart: no key, code or exemption**; and with each of the other deletes failing alone. Forget and an exemption ended on a failing store: the device still signs in, reads, and has Terminal. An Allow and a recovery whose write fails: the old key checks, the code recovers, nothing is retried. A trigger that puts the deleted row back, and one that ignores the delete: the check and token end, and the row counts again, pinned as the limit it is. **With the gate closed and the switch on, in any build: an unchecked `send` is refused, and nonce, check, resume, recover, forget, status and switching off work** (lockout 24). Remote access off with an exempt device's command queued. A Terminal key whose deletion failed leaves Control alone, and the reverse. A level raised in the store. A pairing key swapped, signed in with, and swapped back. An exempt device whose exemption could not be deleted, before and after a restart. The store unreadable: changes refused with no code. A refused command stores nothing, wakes no one and consumes no upload.

Mutations: the check before the access table; the check skipped for one class; a wildcard in `control_class`; `now <= until`; the mark by device and not connection; resume extending; resume by any device; a failed check clearing the mark; the nonce shared with Terminal; the nonce not spent on a check whose fields are not base64; the store written first in each of the paths; the denial asked after the key is read; the denial not asked at sign-in; one kind's denial denying the other; the revocation number not raised, or not compared; `code` on `list_folder`; exemption by the stored level; the gate asked by nonce, check, resume, recover, forget, status or switching off; the gate asked by the refusal of an unchecked command; Remove deleting only the row; a failed Allow or recovery denied; a key's denial at sign-in; the id not compared at sign-in.

## 3. H3: Remote access and the Inbox (wiffletree)

- [ ] 3.1 The switch with its devices, Set up, Allow, the code, Forget, Not required, what is not allowed, as the approved screens.
- [ ] 3.2 The recovery note, with Dismiss.
- [ ] 3.3 As a client of another Mac: what the app sends by itself fails quietly.

Acceptance: the card asks nothing before `allow_at`; Allow is not the default button; the QR code and the recovery code are in no log, pasteboard, accessibility dump kept on disk, or window title; names without control and bidirectional characters, with the short id; a failed change says what is so now. No caller of a Check command in the desktop loops on a refusal. Tests: each list item of contract section 12 refused, and no toast; a click refused, and one toast; the switch failing; 10 minutes passing with the card open; another key while the card shows. Mutations: Allow enabled early; Allow naming the key of a newer state than the one drawn; the toast kept for one unattended command.

## 4. K1: Kit (wiffletree-ios)

- [ ] 4.1 Commands, replies, `code`, and the vectors copied byte for byte.
- [ ] 4.2 Check, then the same command with the same id, once.
- [ ] 4.3 Prompting only for a request from a tap; resume first on a new connection; the token in memory only.
- [ ] 4.4 Set-up's vouching, by age counted from the request; recovery with a lost reply.

Acceptance: without `control-check` in `welcome` nothing is ever prompted or claimed. Every message Kit signs equals the vectors'. Tests: `face_id_needed` for an untapped request, for a tap that already prompted, for `list_folder`, in the demo, for a View only device: no prompt. `face_id_not_set_up` and an unknown code: no prompt. A cancelled prompt: the request fails once, the draft stays. The reply lost, then the same id: one message. The reply lost to an answer: shown as answered. The reply lost to any other change: nothing is sent again. The note of contract section 10 read; with a kind not known and with a field more, the snapshot still reads. An upload whose 5 minutes end between pieces: one prompt, going on where it was. A status answered 4.6 s after it was asked, or after a suspension: no vouching. Another pending id, null, an error, `already_used`: no vouching. A Terminal QR code; another host's; another device's. Resume refused: silent. The recovery's reply lost and status old, new or failing. Mutations: prompting by the words; a second prompt; a new id on the retry; a change resent after a lost reply; the token written to a file; the age counted from the answer; the old key deleted at `waiting`; the label; a field's order.

## 5. A2: app (wiffletree-ios). Needs a real iPhone

- [ ] 5.1 The key, the local trial, the prompt, and each failure in words.
- [ ] 5.2 Settings for each host, set-up by scan, forget with its warning, recovery by typing the code.
- [ ] 5.3 The recovery note in the Inbox, with no dismiss. `Hello` lists `control-check`.

Acceptance: one key for each host, in the Enclave, `.biometryCurrentSet`; no software key in a device build; dictation stopped before a prompt; words, photos and ids on disk before the send (A1); "Face ID protects this" is said only where `control_status` says `required` and `face_id`; nothing is claimed about an exempt Mac. Tests: key invalidated, locked out, not enrolled, no passcode, cancelled, interrupted by a call, the app killed at each step of set-up and recovery; two hosts with one key dead. Mutations: the key of one host used for another; the flag on the key; the key deleted before status agrees; the note given a dismiss.

## 6. A3: end to end, and the device checklist (wiffletree-ios)

- [ ] 6.1 The app against a real host on loopback: set-up, check, resume, revocation, recovery, the switch, old app and new host and the reverse.
- [ ] 6.2 The checklist, done by a person on a real iPhone, with nobody needed at the Mac but Screen Sharing, each step with what it should show and how to get back: set-up from another screen; a message, an answer, an approval; 5 minutes; airplane mode and back; the app killed; the host restarted; a wrong face five times; **a face added, then an appearance added**; the passcode removed and set; the recovery code; Forget at each end; View only and back; the second phone; Screen Sharing after a restart.

Acceptance: every row of the lockout table that can be made without damage was made and left by its way back, or is listed as not tried. Nothing merges or is released before 6.2 was done, and its results are written beside the steps.
