## Context

[contract.md](contract.md) is the wire contract. This is why it is so, what each choice costs, what it does not stop, and where the approved design was wrong about the code. Everything about code that exists is at `d08ac1e8` (#320 and #322) and has an `[E…]` in the [evidence table](#evidence). Nothing of Control is built.

The design it carries out is in the project's folder (`design.md`, `appendix.md`, `pending.md`, 28 and 29 Nov 2026).

## Decisions

Each has its cost and what it does not stop. Michael decided the open ones on 29 Nov 2026: [Decided by Michael](#decided-by-michael).

**1. Terminal's code is shared, its values never are.** One framing, one HKDF, one setup flow, one clock and one list of what was not saved, each taking a label; two of every label, secret, slot, token, table and tag. *Cost:* `Setups` and `NonceSlot` are already so [E2, E3]; the list of what was not saved is Terminal's own today and must be made shared [E6], which touches merged code. *Does not stop:* a shared mistake breaks both.

**2. The switch is in the host key's own Keychain item (decided, 1).** A row in the store cannot hold it. Off is what a host has that was updated, so a deleted row would have to mean off; and a tagged row does not help, because the tagged "off" of yesterday, or the whole store from before, can be put back. So the item that holds the host's key holds the switch: `<64 hex>` is not required, `<64 hex>:face-id-required` is required, and anything else is an error and no remote access. It is read once, with the key, and then held in memory; nothing in the store is ever asked.
  - *Why that item:* deleting it deletes the host's identity, so every device refuses the host instead of finding it open. A second item could be deleted to mean off. I believe any program of the user's may delete such an item, but only those on its access list may read or change it. **That is not verified here**, and H1 begins by testing it (task 1.1).
  - *Cost:* the one item whose loss breaks every pairing is now written to, where today it is only ever added [E20]. H1 must show that a write that fails or is cut off leaves the old value, and reads back what it wrote. A host from before this cannot read `…:face-id-required`: it has remote access off with an error, and its own app works. That is the right side to fail on, and it needs no schema number.
  - *Does not stop:* a program that deletes the item, waits for a new host key, and signs in with a copied pairing key from a client that ignores the changed host key; one that plants the item first; one that reads the item; the genuine host run at the same folder, which may read the item [E21]. Each runs as the user on the Mac, and needs none of this to do anything it likes.
  - *If H1's test fails:* H1 stops and the question goes back to Michael.

**3. Control comes from a tag, not from a level.** With the switch on, a device may change things only with a tagged key that was just signed with, or a tagged exemption. The level in `devices` takes away (View only) and never gives. So a level changed in the store from View only to Control gives what an unchecked Control device has, which is to read, and `terminal_turn_off`. And **existing levels at the update need nothing**: no level is tagged, so none is blessed. *Cost:* none. *Does not stop:* with the switch off, a changed level is full Control, as today. A key or exemption row from before the device was lowered, put back together with the level, counts again. Terminal reads the level for itself and has the same limit, which its documentation states.

**4. A device's sign-in is refused when its stored key is not its id.** A device's id is the hash of its pairing key when it is stored [E22], but signing in checks the signature against whatever key the row holds and never compares the two [E23]. So a program could put its own key in the row of an *exempt* Mac, sign in as it, and put the right key back, and the exemption's tag would then hold for a connection it never belonged to. H2 compares the two at sign-in and leaves a mismatch unanswered, as for a store that cannot be read: answering `unpaired` would have the device forget the host. It closes "a pairing key swapped for a sign-in", which the terminal's documentation lists as open, for both. *Cost:* three lines. *Does not stop:* a new row under the program's own id, which has no key and no exemption.

**5. The recovery code is stored as its own tag.** pending.md asked for a tag on the code's hash. An HMAC under the host's key over the device, both its keys and the code is the hash and the tag at once, and sits in the key's own row, so that one `DELETE` takes both. *Cost:* a code dies with a replaced key. *Does not stop:* a row from before the code was spent, put back with the old key: it restores the old key, which the old face alone can use, **and the spent code, which needs no face**: whoever has that code and the pairing key recovers again, with a key of their own. Nothing outside the store records that a code was spent (accepted: decided, 7). And the host cannot check the tag without the code, so a planted one makes `code_made` true and recovers nothing.

**6. Every revocation is memory first, and fails closed while the host runs.** Contract section 7. #320 built this for Terminal [E24, E25]; Control takes the same list with kinds of its own: a denied level counts as View only and a denied row as unpaired, sign-in included, where today either denies Terminal alone [E11]; a denied Control key or exemption denies Control alone. *Cost:* after a failed write what was to go is refused until the host restarts. *Does not stop:* after a restart the stored row decides. For an exemption that could not be deleted, that is Control without a face. And a trigger that puts the row back, or ignores the delete, fails nothing: no denial, no note, and the row counts at once.

**7. The mark is in the actor's memory, for one connection of each device.** The host already knows the connection of every command [E26]. The mark is `(device, connection, until)`; the token is kept by device. *Cost:* a phone and a second phone-like client under one pairing key would take the mark from each other. *Does not stop:* whatever code runs inside the app while it is checked.

**8. Checked when run, and once more when put back.** The host runs commands in order on one thread, and the check is made there, not where the message arrives. One path escapes it: a command held back for a checkout is run later as the host's own [E10]. Contract section 5. A command whose connection has closed is not run, as Terminal's is not [E29], also when remote access is on again by then. *Cost:* a number for each device; a command whose connection dropped before it was run is lost, and the person sends it again. *Does not stop:* what has started, and a command held back for a checkout however long that takes: it has no upper time limit, and is refused only if the device was revoked (decided, 5). Its connection closing, to make room too, does not refuse it.

**9. Reads are an allow-list in a second table, with no wildcard.** Not a column of `row()`: the two answer different questions, and `row` decides first. *Cost:* each new command is named in five places. *Does not stop:* a wrong choice by whoever adds a command; H2's review looks at each.

**10. No event kind, and a note only for those who can read it.** The `state` event is enough. A workspace note of a new kind makes the whole snapshot unreadable to an older client, as #320 found [E13], so Control's go only to a client that lists `control-check`. Michael added the notes of a key allowed, a device exempted and the switch turned off (decided, 4). *Cost:* an older phone shows none of them, and the Mac's own app must list `control-check` too: its `Hello` lists only Terminal's today [E41]. *Does not stop:* a note is not proof.

**11. The release gate closes giving and never the check, and there is no switch before the check.** Contract section 11. H1 stores and H2 switches: an H1 build with a working switch would say it protects and check nothing. *Cost:* code for a feature that is off ships. *Does not stop:* a local build has everything on, and so can any program as the user. It guards against a mistake.

**12. The store's tables are additive.** `control_keys` (`device_id`, `public_key`, `tag`, `code_tag`), `control_exempt` (`device_id`, `tag`), `control_changes`, `control_notes`. The first two reference `devices` with `ON DELETE CASCADE`; the others stand alone. No schema number is raised, as for Terminal [E27]. *Cost:* an older build opens the store. With the switch on it has no remote access (decision 2); with it off there is nothing to protect.

## Threats

What stops each, and what is left, in plain words. "As the user" means a program on the Mac running as the same user, agents included.

| Threat | What stops it | What is left |
| --- | --- | --- |
| Someone holds the unlocked phone | Their face is not yours | What they give within 5 minutes after your check, 6 after your face, and it may run later: a command held back for a checkout has **no upper time limit**. All reading |
| They know the phone's passcode | It opens nothing here; adding a face should kill the key | A recovery code kept where the passcode opens it. Whether iOS kills the key for an added *appearance* is not verified |
| A copy of the pairing key | No key, no token, and only its own connection | All reading; stopping or turning off any device's Terminal; taking the device's 8 connections [E28], so the real phone must resume again and again |
| The same copy, during setup | Contract section 6 | Full Control until the switch is on; your click on Allow against the phone's word |
| It resumes with a guessed or old token | 256 bits, in memory, dead with the check | Nothing |
| It sends wrong checks to end yours | A failure ends nothing | Nothing |
| It forgets your key | Forget needs a check | Nothing |
| It spends your recovery code | It does not have it; tries cost nothing and gain nothing | Whoever has the code and the pairing key has Control, a **spent** code too once an old row or store is put back |
| A rogue phone pairs by a photographed QR code | No key; the pairing note | Reading, and turning Terminal off |
| A recorded or relayed signature | Nonce, connection, host and device in the message | Nothing |
| A Terminal signature, proof, token, nonce or tag used here, or the reverse | Labels, slots, maps and derived keys differ (contract section 2) | Nothing. An allowed Terminal key is a shell, and so is as much as Control, under its own face |
| A page or message makes the phone prompt | Only a tapped request prompts; `list_folder` never answers the code | A tap on something misleading |
| A person in the network | Pinned TLS, as today | Nothing new |
| A row for a key, exemption or code written or copied into the store | Its tag | A row that was valid once, put back: a key needs its face; an exemption and a code, spent or not, need none |
| The switch's row edited or deleted | There is no row | The Keychain item (decision 2) |
| The level changed in the store | It gives nothing with the switch on (decision 3) | With it off, everything, as today |
| The pairing key swapped in the store | Refused at sign-in (decision 4) | Nothing; a new row has no key |
| A delete undone or ignored by a database trigger | **Nothing**, but that the check and token in memory end. The delete reports no error, so nothing is denied and no note is made | The stored row, at once: a key needs its face, an exemption and an unused code need none |
| A store whose reads or writes fail | Memory first, then refused | A key needs its face after a restart; an exemption needs none |
| As the user: edits messages and tickets, runs agents, drives the app, draws over the card, captures the code, reads the Keychain item or the host's memory, runs the host at the same folder | **Nothing** | **Everything.** Face ID for Control does not limit programs on the Mac |
| As the user: plants or damages a code's tag | It recovers nothing | `code_made` says there is a code, and the switch may go on with none that works: a lockout, not a way in |
| As the user: deletes the history or a note | Nothing | The note is likely seen, and is not proof |
| An exempt Mac, or anyone who can use Screen Sharing | Nothing | Everything |
| A modified app enrols an ordinary key | Nothing at setup | Control without a face |
| Code inside the running app | Must wait for a check | Anything during it |
| Sign-ins before the switch was on | Nothing | What was planted stays. Switching on evicts no one |
| A release with terminals and no check | The test of contract section 11 | A local build |

## Lockouts, and the way back

**The Mac's own app is never subject to any of this**, so whoever can use the Mac, by hand or by Screen Sharing, always has the way back. "SS" is Screen Sharing from a screen other than the phone. While the Mac waits for its FileVault password after a restart, there is no host and no Screen Sharing: **only someone at the Mac**, and that is so today.

| # | State | What still works | Way back on the phone | Otherwise |
| --- | --- | --- | --- | --- |
| 1 | Missed, or locked after too many tries | reading | unlock with the passcode, then try again | |
| 2 | Faces changed, passcode removed, or the app's key lost | reading | recovery code | SS: set up again |
| 3 | The same, its code spent or gone with its key, or not kept, or a device that has none while another has | reading | **none** | **SS only** |
| 4 | The reply to a recovery was lost | reading | ask `control_status`; it may have worked | SS |
| 5 | Phone lost or replaced | nothing on the new one | none: pairing needs the Mac | SS: pair, set up, Remove the old |
| 6 | Face ID broken | reading | none | SS: exempt, or the switch off; another enrolled device |
| 7 | Key forgotten, at either end | reading | none: its code died too | SS |
| 8 | View only, Remove, or pairing again by mistake | reading, or nothing | none | SS |
| 9 | Remote access turned off | nothing | none | SS |
| 10 | Setup cut off before Allow | all as before | begin again at the Mac | |
| 11 | Allow or recovery, the store's write failed (nothing is denied) | as before: old key, and the code unspent | check with the old key, or the same code again | SS |
| 12 | Between Allow and the phone hearing of it | as before | the phone kept both keys | |
| 13 | Switched on, and the phone cannot check after all | reading | the recovery code, if it is this phone's and was kept | SS: the switch off, which is why the session stays open until one message was sent |
| 14 | Forget, or an exemption ended, that was not saved, then regretted | reading | none | SS: do it again, then set up or exempt; or restart the host, where the stored row decides |
| 14a | View only that was not saved, then regretted | reading | none | SS: set Control, then set up. If the key or the exemption could not be deleted either, Forget it, or end the exemption, again first: setting Control drops neither denial |
| 14b | Remove that was not saved, then regretted | **nothing**: the device is answered `unpaired`, and the phone forgets the host | none | SS: pair again, then set up. Restarting the host does not help the phone, which has forgotten it |
| 15 | The store cannot be read | nothing | none | SS |
| 16 | A store from an older backup, the switch on | reading | none, or a code of that time | SS: set up |
| 17 | The Keychain item cannot be read (locked, or a build it does not list) | nothing | none | SS. So today |
| 18 | The Keychain item is gone, or the folder moved, or the Mac migrated | nothing: a new host key | none | SS: pair everything again. So today |
| 19 | The write of the switch damaged the item | nothing | none | As 18. **H1 must show that this cannot happen before anything else is built** |
| 20 | A host from before this, the switch on | nothing; its own app works | none | SS: update it. Switch off before going back |
| 21 | An old app on the phone | reading | update the app | SS |
| 22 | The host restarted, or the app ended | reading | one prompt | |
| 23 | The Mac restarted and waits for its password | nothing | none | someone at the Mac. So today |
| 24 | A release with the gate closed, the switch on | check, resume, recover, reading | the same as ever, but a spent code cannot be replaced there | SS: the switch off, or a version that sets up |
| 25 | Someone with the pairing key takes the connections | some | resume after each reconnect | SS: Remove it |
| 26 | An exemption ended, or no exempt device, and the only phone is dead | reading | recovery code | SS |

The order in which things fail keeps these true: access that is **given** (Allow, recovery, exemption, the switch off) is written before it counts, so a failure leaves what was there; access that is **taken** counts before it is written. Recovery is one transaction. The switch goes on only with a key in force. Nothing on the phone deletes a key before the host has said which one it has.

**What is not solved.** Every row whose way back on the phone is "none" needs Screen Sharing, or someone at the Mac. Most are the human's own act (7, 8, 9, 14, 14a, 14b), a new phone (5), or so today (15, 17, 18, 23). The ones Face ID for Control adds are 3, 6, 16, 19 and 20. A code is required before the switch goes on (decided, 2), so row 3 is never the state the switch began in, unless the code was not kept or only another device has one. After it is spent or gone, the next change of faces needs Screen Sharing until a new code is made, and the Mac and the phone say that there is none.

## Where the design did not match the code

| The design or appendix says | It is | Now |
| --- | --- | --- |
| 205 commands: 49, 145 and 11 | 228: 49, 145, 22, and 12 of Terminal's own | contract section 12 |
| "The actor is told the device but not the connection" (S2) | #320 passes the connection [E26] | no new ids are needed |
| `set_device_level` and `remove_device` write the store first; H2 reverses them (S20) | #320 reversed them [E24] | H2 adds Control's part |
| After a failed write "the stored key could be checked again on a new connection, until the write succeeds" | Terminal fails closed in memory until saved or restarted [E6, E25] | Control does the same: a level counts as View only, a row as unpaired, and a key or exemption denies Control |
| pending.md: "The contract doesn't say what happens then" | Revision 6.3 does | above |
| The row tag is "planned, not built" | built [E4] | shared |
| The new table raises the schema, and an older host refuses to open it (S12) | Terminal's tables raise nothing [E27]; raising it stops the whole host, its own app too | decision 2 and 12 |
| An older host is kept out by the schema | true only of one that cannot open the store at all | kept out by the Keychain item, and only of remote access |
| The level needs a tag | It gives nothing once authority is a tagged key | decision 3 |
| Keys and exemptions are safe from "a pairing key swapped for a sign-in" only as a listed limit | With an exemption, a swap and a swap back gives full Control | decision 4 closes it |
| The code is kept "only as a hash" | A plain hash can be planted | decision 5 |
| "Marks that connection checked for 5 minutes" after the face | The nonce lives 60 s before the check | up to 6 minutes after the face |
| "Before each command the host checks" | Not a command put back for a checkout [E10] | decision 8 |
| Remote access off leaves nothing running | An ordinary command already queued still runs today; only Terminal's are refused [E29] | a Check command of a closed connection is refused, checked or exempt, also once it is on again |
| A recovery note is shown by A2 | An older app cannot read a snapshot with a note it does not know [E13] | sent only to who lists `control-check` |
| "Only the Mac itself" can dismiss it | Any client with the app's credential on the local socket | the same thing, said exactly |
| `space_storage` "may reach GitHub" | It reads the store and files [E30] | it stays under Check: taking it out would loosen what was approved |
| The 8 reads are refused to unchecked Control devices | View only may give 7 of them | written down, unchanged |
| "Reads of what the Mac holds" | Three start `git`, and `issues` updates the host's index | written down, unchanged |
| An unknown command is refused (S5) | Yes, quoting the parse error; Terminal's are not quoted [E9] | the same for Control's |
| A code `face_id_needed` | A device with no key would get it too, and prompt for nothing | a second code, `face_id_not_set_up` |
| Nobody has to be at the Mac | Not while it waits for its FileVault password | lockout 23 |
| Setup keeps Control's secret apart from Terminal's | It does; but nothing refuses the pairing key or Terminal's key as a Control key | refused |
| Terminal's contract revision 6.2 | 6.4. `terminal_turn_off` by any Control device, from any network, still holds [E31] | contract section 12 |
| Loopback "gives and refuses nothing" | Right; it decides only what the card shows [E32] | unchanged |
| A re-paired device starts with no key, by `INSERT OR REPLACE` (S7) | #320 also forgets it first, and refuses the pairing if that fails [E33] | the same for Control |

## Decided by Michael

On 29 Nov 2026. Nothing waits for an answer but what H1's first task may send back.

1. **The switch is kept in the host key's Keychain item** (decision 2), and not in a tagged row, which anyone who can write the store could put back to off. The test on this Mac is allowed, on a throwaway item with a service name and account of its own, never the real one. If it fails, H1 stops and the question comes back to Michael.
2. **A recovery code is required** before the switch can go on, for at least one device whose key is in force. There is no Skip. A code spent or deleted later never turns the switch off or blocks a check; the Mac and the phone say that there is none and how to make one. Contract sections 8 and 10.
3. **A release may have terminals once the check is built in.** It is not tied to the switch being on.
4. **The Inbox notes** a key allowed, a device exempted, and the switch turned off, beside the recovery, with the same wire kinds, dismissal at the Mac only, and `Hello` rule.
5. **A command held back for a checkout runs after the 5 minutes,** with no upper time limit, unless the device was revoked meanwhile.
6. **Accepted:** an exemption whose deletion was not saved counts again after a restart, with no face. A trigger that undoes the deletion without an error makes it count at once, with no note.
7. **Accepted:** an old row put back counts again: a key with its face, an exemption with none, and a recovery code, **a spent one too**, with a new key and no face for whoever kept it and has the pairing key. The Mac and the phone tell the person to destroy a used code.

Four places of the approved screens no longer match this: Skip, a Mac with no code, the new notes, and destroying a used code. They are in tasks 3.4 and 5.4 and need Michael's approval before they are built.

## Not verified

- **Anything about the Keychain item** (decision 2): changing it in place, what a cut-off write leaves, who may delete or change it, and whether its access list stays. I did not try it. Michael allowed the test, on a throwaway item, as H1's first task.
- **Anything on an iPhone**: prompts, the key's death at a change of faces or an added appearance, the Enclave, `ContinuousClock` over a suspension. A3's checklist.
- **The host's code for Control**, which does not exist. The vectors were made and checked outside it.
- **The iPhone app's code** was not read for this; what it sends is from the appendix, at the app's commits named there.
- **The 137 `Change` commands** were counted and classified by the table, not each read for what it does. The reads were read in part: those that start a provider, `git` or `gh`.
- **The desktop's list** of what it sends by itself is from searching its calls, and is not proven complete. H3 checks it against every caller.
- Timing of `same_bytes`, and of a check against a busy host.

## Evidence

At `d08ac1e8`. Each quoted fragment is on one of the named lines; a script checked that.

| | Where | Holds | So |
| --- | --- | --- | --- |
| E1 | `crates/workspace-core/src/face_id.rs:12-34` | `pub fn signed_message(` | label, then each field behind its 4-byte length |
| E2 | `crates/workspace-host/src/remote/setup.rs:7-18` | `pub(crate) const SETTLE: Duration = Duration::from_secs(6);` | `Setups` takes a label; 16 bytes, 2 minutes, 10 minutes, 6 seconds; `:139-168` allow and take |
| E3 | `crates/workspace-host/src/remote/nonce.rs:6-26` | `let spent = self.slot().take();` | one slot, 60 s, spent by any attempt |
| E4 | `crates/workspace-core/src/pairing.rs:54-66` | `pub fn tag(&self, label: &str, fields: &[&[u8]]) -> Vec<u8> {` | HKDF without salt, the label as info, HMAC over the framed fields |
| E5 | `crates/workspace-host/src/remote/uptime.rs:7-22` | `libc::CLOCK_MONOTONIC_RAW` | counts time asleep |
| E6 | `crates/workspace-host/src/terminal.rs:105-116` | `pub(crate) enum Unsaved {` | denied in memory until saved or restarted; `service/terminals.rs:846-876` the retry, `:907-940` the note |
| E7 | `crates/workspace-core/src/terminal.rs:160-168` | `pub terminal_secret: String,` | the QR code's own field; `:218-239` the setup card's shape |
| E8 | `crates/workspace-host/src/terminal.rs:152-153` | `tokens: HashMap<String, Token>,` | Terminal's tokens are by terminal |
| E9 | `crates/workspace-host/src/socket.rs:349-359` | `"Invalid terminal command"` | a message that does not parse is refused; Terminal's is not quoted |
| E10 | `crates/workspace-host/src/service.rs:1986-2104` | `self.checkout_deferred.push(event);` | pushed after the device was dropped from the event (`:1989-1990`), and processed later (`:2099-2103`) as the host's |
| E11 | `crates/workspace-host/src/terminal.rs:179-182` | `pub(crate) fn denies(&self, device: &str) -> bool {` | asked only in `service/terminals.rs`; `service/remote_access.rs:239-243` reads the stored level alone |
| E12 | `crates/workspace-host/src/service/remote_access.rs:207-243` | `if let Err(refusal) = access::check(&command, level, self.remote.name()) {` | the order: terminals off, the row, the table, then the command |
| E13 | `crates/workspace-host/src/socket.rs:697-703` | `pub fn leave_out_terminal_notes(snapshot: &mut serde_json::Value) {` | a client from before the notes could read none of the snapshot |
| E14 | `crates/workspace-core/src/terminal.rs:18-28` | `pub const TERMINALS_IN_RELEASES: bool = false;` | the one line; `:340-345` the test that pins it |
| E15 | `.github/workflows/release.yml:49-62` | `this_builds_host_offers_terminals_as_its_kind_of_build_does` | the release's own run of two tests, and that a filter matching nothing fails |
| E16 | `crates/workspace-host/src/remote/access.rs:26-258` | `Command::StopAgentsAndQuit \| Command::RestartHost { .. } => Row::HostProcess,` | no wildcard; `:303-319` each command in exactly one row |
| E17 | `crates/workspace-host/src/socket.rs:407-413` | `Command::Ping => return self.reply(version, id, Ok(serde_json::Value::Null)),` | answered before the actor |
| E18 | `crates/workspace-host/src/host_files.rs:284-306` | `self != Self::Device(AccessLevel::ViewOnly)` | `Reader`, and the two words of refusal |
| E19 | `crates/workspace-desktop/src/issue_view.rs:90-97` | `ask::mark_issue_read(view.id.clone()),` | sent on opening; also `:138`, `assistant_view/jobs.rs:221`, `main.rs:752` and `:878`, `issue_view.rs:119`, `models_view.rs:332`, `context_view.rs:285`, `spaces_view.rs:422`, `boards_view.rs:277` and `:594` |
| E20 | `crates/workspace-host/src/keychain.rs:97-117` | `access::add(service, &account, value.as_bytes(), &list)?;` | read, or added when there is none; never changed |
| E21 | `crates/workspace-host/src/main.rs:262-289` | `workspace_host::keychain::host_key(&data, &trusted)` | a child host, whose credential its starter chose, reads the same item |
| E22 | `crates/workspace-host/src/remote/devices.rs:80-88` | `let id = workspace_core::pairing::key_id(public_key);` | a device's id is its key's hash; `INSERT OR REPLACE` |
| E23 | `crates/workspace-host/src/service/remote_access.rs:152-172` | `pairing::verify(&stored.public_key, &signed, &signature).then_some(stored.level)` | the stored key, never compared with the id |
| E24 | `crates/workspace-host/src/service/remote_access.rs:43-82` | `// What is in memory goes first, so that nothing the store does keeps it.` | View only and Remove end memory first and report last |
| E25 | `crates/workspace-host/src/service/terminals.rs:36-37` | `access is refused only until Wiffletree restarts` | what the answer says |
| E26 | `crates/workspace-host/src/remote.rs:201-209` | `connection: Arc<DeviceConnection>,` | each command names its connection; `:137-146` what that holds |
| E27 | `crates/workspace-host/src/terminal/store.rs:9-51` | `CREATE TABLE IF NOT EXISTS terminal_keys (` | no `user_version`; `lib.rs:404` refuses above 10 |
| E28 | `crates/workspace-host/src/remote/slots.rs:29-34` | `Self::Device(_) => (8, 48),` | a device's ninth connection closes its oldest |
| E29 | `crates/workspace-host/src/service/terminals.rs:56-69` | `if !takes_away && (self.remote.port().is_none() \|\| connection.is_closed()) {` | only Terminal's commands are asked this |
| E30 | `crates/workspace-host/src/storage.rs:2365-2415` | `pub fn storage_status(&self, space_id: &SpaceId) -> Result<StorageStatus> {` | store and files; no `gh` |
| E31 | `crates/workspace-host/src/service/terminals.rs:264-286` | `None => self.turn_terminal_off(&device_id, Some(&by)),` | from any Control device, before any network is asked about |
| E32 | `crates/workspace-host/src/remote.rs:179-190` | `fn caller(peer: Ipv4Addr, local: IpAddr, own: Option<Vec<Ipv4Addr>>) -> Ipv4Addr {` | what counts as loopback |
| E33 | `crates/workspace-host/src/service/remote_access.rs:173-196` | `let stored = forgotten.and_then(\|()\| self.host.add_device(&key, &name, now()));` | pairing again forgets first |
| E34 | `crates/workspace-host/src/lib.rs:1440-1470` | `"Message ID reused with a different payload"` | a message sent again is answered from the store; `:2119-2135` with uploads |
| E35 | `crates/workspace-host/src/remote/uploads.rs:82-92` | `/// Stores a piece where the upload ends; a piece elsewhere, such as one sent again after a` | a piece again changes nothing |
| E36 | `crates/workspace-host/src/lib.rs:1667-1677` | `"Request already resolved; stale answer rejected"` | refused the second time; `:1710-1730` dismissing goes the same way |
| E37 | `crates/workspace-host/src/jobs.rs:1105-1120` | `ensure!(!running, "The job is running now");` | only while one is running |
| E38 | `crates/workspace-core/src/lib.rs:1509-1533` | `#[serde(tag = "note", rename_all = "snake_case")]` | an unknown tag is an error; no fallback |
| E39 | `crates/workspace-host/src/conversation.rs:194-217` | `host.db.execute("DELETE FROM conversation_draft", [])?;` | stored once by its id, and the draft deleted each time |
| E40 | `crates/workspace-host/src/checkout.rs:267-285` | `return Ok(Prepared::Existing(Box::new(ticket)));` | the ticket of that title, if brief, stack and base are the same; `service.rs:1546-1549` answers with it |
| E41 | `crates/workspace-core/src/client.rs:170-176` | `capabilities: vec![capability::TERMINAL.into()],` | what the Mac's own app says it knows |
| E42 | `crates/workspace-host/src/main.rs:148-156` | `workspace_host::socket::leave_out_terminal_notes(value);` | a script's snapshot has Terminal's notes left out by tag |
