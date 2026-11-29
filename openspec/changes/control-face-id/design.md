## Context

[contract.md](contract.md) is the wire contract. This is why it is so, what each choice costs, what it does not stop, and where the approved design was wrong about the code. Everything about code that exists is at `6dc0f91c` (#320, #321 and #322) and has an `[E…]` in the [evidence table](#evidence). Nothing of Control is built.

The design it carries out is in the project's folder (`design.md`, `appendix.md`, `pending.md`, 28 and 29 Nov 2026).

## Decisions

Each has its cost and what it does not stop. Michael decided the open ones on 29 Nov 2026: [Decided by Michael](#decided-by-michael).

**1. Terminal's code is shared, its values never are.** One framing, one HKDF, one setup flow, one clock and one list of what was not saved, each taking a label; two of every label, secret, slot, token, table and tag. *Cost:* `Setups` and `NonceSlot` are already so [E2, E3]; the list of what was not saved is Terminal's own today and must be made shared [E6], which touches merged code. *Does not stop:* a shared mistake breaks both.

**2. The switch is a row in the store, sealed with Control's tag, and the phone says when it changed (decided, 1).** Its bytes, when it is read and written, and what each state means are in contract section 10. It catches damage and a careless edit. A program that edits the store can turn it off.
  - *What was decided first:* the switch in the host key's own Keychain item, in one of two forms, so that no edit of the store could turn it off. That rested on only the programs of the item's list being able to change it, which was not verified, and H1 was to begin by testing it.
  - *What the test showed*, on GitHub's hosted macOS 15, with items made as the host key's is, and programs signed ad hoc or by a signer of the test's own: a program **not** on the item's list **overwrote it and deleted it**. No dialog's process was seen while it overwrote. After each of the three writes that succeeded, one of them by a newer build of the program on the list, the program on the list could not read the item. Reading by the program not on the list was refused, in one try.
  - *What it did not show:* what a write cut off by `SIGKILL` leaves; a program signed with a Developer ID, and another of the same team; a program changing the item's list; deleting the item and planting one; a locked keychain or a full disk; anything on macOS 27. Nothing ran on Michael's Mac.
  - *What follows for the host's key, as it is today and not because of this:* by what was seen, any program running as the user may overwrite or delete the item that holds it. The host then has an error and no remote access, or, when it is gone, makes a new key at its next start [E20], and every device refuses that: **every pairing is lost**. This feature never writes that item, and neither adds to that nor takes from it.
  - *Why a row:* it can be built and tested with what there is. What it cannot do follows from where it is: after every Control row is deleted, the store is the same as one that never used Control, and after an older one is put back, it is a state the host really had. No rule that reads only the store tells either from the truth. A number in the key rows' tags that refuses an older "off" beside newer keys only moves the problem to putting back, or deleting, both. A file that only an administrator can write would hold, and needs a privileged helper. Michael did not choose that.
  - *Cost:* Allow and an exemption fail if the row cannot be written, and so do the deletes when there is none. A false "on", new lockouts and a new note (contract section 10; lockouts 19, 20, 27). A phone that shows false warnings after a restored backup.
  - *Does not stop:* an older good row put back; the whole old store; the row deleted with every key and exemption, or with the tags of all of them damaged or made not to fit; the row alone deleted or lost where no key or exemption is left; a build from before H1 started on that data; the genuine host run at the same folder with a credential of its starter's choice [E21]. And the phone's warning stops nothing.
  - *Off works even if the store refuses it*, in memory and until the restart. Otherwise a damaged page or a program's trigger could lock every device to reading for good, with the human at the Mac clicking. The restart falls back to on, which is the safe side.
  - *H1 counts everyone as View only while the row gives on,* in place of having no remote access as first planned. A false on must not take reading, and such a build cannot check.

**3. Control comes from a tag, not from a level.** With the switch on, a device may change things only with a tagged key that was just signed with, or a tagged exemption. The level in `devices` takes away (View only) and never gives. So a level changed in the store from View only to Control gives what an unchecked Control device has, which is to read, and `terminal_turn_off`. And **existing levels at the update need nothing**: no level is tagged, so none is blessed. *Cost:* none. *Does not stop:* with the switch off, a changed level is full Control, as today. A key or exemption row from before the device was lowered, put back together with the level, counts again. Terminal reads the level for itself and has the same limit, which its documentation states.

**4. A device's sign-in is refused when its stored key is not its id.** A device's id is the hash of its pairing key when it is stored [E22], but signing in checks the signature against whatever key the row holds and never compares the two [E23]. So a program could put its own key in the row of an *exempt* Mac, sign in as it, and put the right key back, and the exemption's tag would then hold for a connection it never belonged to. H2 compares the two at sign-in and leaves a mismatch unanswered, as for a store that cannot be read: answering `unpaired` would have the device forget the host. It closes "a pairing key swapped for a sign-in", which the terminal's documentation lists as open, for both. *Cost:* three lines. *Does not stop:* a new row under the program's own id, which has no key and no exemption.

**5. The recovery code is stored as its own tag.** pending.md asked for a tag on the code's hash. An HMAC under the host's key over the device, both its keys and the code is the hash and the tag at once, and sits in the key's own row, so that one `DELETE` takes both. *Cost:* a code dies with a replaced key. *Does not stop:* a row from before the code was spent, put back with the old key: it restores the old key, which the old face alone can use, **and the spent code, which needs no face**: whoever has that code and the pairing key recovers again, with a key of their own. Nothing outside the store records that a code was spent (accepted: decided, 7). And the host cannot check the tag without the code, so a planted one makes `code_made` true and recovers nothing.

**6. Every revocation is memory first, and fails closed while the host runs.** Contract section 7. #320 built this for Terminal [E24, E25]; Control takes the same list with kinds of its own: a denied level counts as View only and a denied row as unpaired, sign-in included, where today either denies Terminal alone [E11]; a denied Control key or exemption denies Control alone. *Cost:* after a failed write what was to go is refused until the host restarts. *Does not stop:* after a restart the stored row decides. For an exemption that could not be deleted, that is Control without a face. And a trigger that puts the row back, or ignores the delete, fails nothing: no denial, no note, and the row counts at once.

**7. The mark is in the actor's memory, for one connection of each device.** The host already knows the connection of every command [E26]. The mark is `(device, connection, until)`; the token is kept by device. *Cost:* a phone and a second phone-like client under one pairing key would take the mark from each other. *Does not stop:* whatever code runs inside the app while it is checked.

**8. Checked when run, and once more when put back.** The host runs commands in order on one thread, and the check is made there, not where the message arrives. One path escapes it: a command held back for a checkout is run later as the host's own [E10]. Contract section 5. A command whose connection has closed is not run, as Terminal's is not [E29], also when remote access is on again by then. *Cost:* a number for each device; a command whose connection dropped before it was run is lost, and the person sends it again. *Does not stop:* what has started, and a command held back for a checkout however long that takes: it has no upper time limit, and is refused only if the device was revoked (decided, 5). Its connection closing, to make room too, does not refuse it.

**9. Reads are an allow-list in a second table, with no wildcard.** Not a column of `row()`: the two answer different questions, and `row` decides first. *Cost:* each new command is named in five places. *Does not stop:* a wrong choice by whoever adds a command; H2's review looks at each.

**10. No event kind, and a note only for those who can read it.** The `state` event is enough. A workspace note of a new kind makes the whole snapshot unreadable to an older client, as #320 found [E13], so Control's go only to a client that lists `control-check`. Michael added the notes of a key allowed, a device exempted and the switch turned off (decided, 4). *Cost:* an older phone shows none of them, and the Mac's own app must list `control-check` too: its `Hello` lists only Terminal's today [E41]. *Does not stop:* a note is not proof.

**11. The release gate closes giving and never the check, and there is no switch before the check.** Contract section 11. H1 stores and H2 switches: an H1 build with a working switch would say it protects and check nothing. *Cost:* code for a feature that is off ships. *Does not stop:* a local build has everything on, and so can any program as the user. It guards against a mistake.

**12. The store's tables are additive.** `control_keys` (`device_id`, `public_key`, `tag`, `code_tag`), `control_exempt` (`device_id`, `tag`), `control_switch` (`id`, `state`, `number`, `change`, `tag`), `control_changes`, `control_notes`. The first two reference `devices` with `ON DELETE CASCADE`; the others stand alone. No schema number is raised, as for Terminal [E27]. *Cost:* an older build opens the store. **With the switch on it checks nothing**, and every Control device has what it has today; it deletes keys and exemptions with their devices and leaves the switch's row. Raising the number would stop that whole host, its own app too, and a program can lower it.

**13. A denied key is no key.** "In force" has one meaning, contract section 4: a denied device gets `no_key` and `face_id_not_set_up`, so it is never asked for a face that then fails, and the app never says that Face ID protects it. *Cost:* the words say that the device isn't set up, and setting it up says what was not saved. *Does not stop:* anything; both ways fail closed.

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
| The switch's row edited, damaged or deleted by itself | Its tag; and none, beside a tagged key or exemption, is on | A false on. Deleted where none is left: off, as the next row says |
| The switch on, its last key and exemption gone by Forget, Remove, View only, pairing again or an ended exemption, and **the row alone then deleted or lost**, by a program or by damage | **Nothing** | Off at the next start: every Control device has full Control with no face. No note at the Mac. The phone, if it saw it on, says that it is off |
| An older good row of the switch put back, such as the `not_required` from the first Allow, and the host started again | **Nothing** | Off: **every Control device has full Control with no face.** No note at the Mac. The phone, if it saw a later one and asks while the old one is in force, says that the setting is older or that it is off |
| The whole store from before put back | **Nothing** | The same |
| The switch's row deleted with every key and exemption, or with all of their tags damaged or made not to fit, such as by editing `devices.public_key`, and the host started again | **Nothing** | The same, but that tags that don't fit raise `not_allowed`. The lost keys are seen when someone looks |
| A build from before H1 started on that data | **Nothing** | Everything open while it runs. The phone, if it saw the switch on, says that the host doesn't offer Face ID now |
| Off, something done, and today's row put back before the phone asks | **Nothing** | No trace on the phone |
| A row that is untagged, or another host's, planted to turn it on | It counts as on | Reading, until the Mac turns it off |
| The phone's warning taken for a lock, or its silence for proof | Its words (contract section 13) | It stops nothing |
| The level changed in the store | It gives nothing with the switch on (decision 3) | With it off, everything, as today |
| The pairing key swapped in the store | Refused at sign-in (decision 4) | Nothing; a new row has no key |
| A delete undone or ignored by a database trigger | **Nothing**, but that the check and token in memory end. The delete reports no error, so nothing is denied and no note is made | The stored row, at once: a key needs its face, an exemption and an unused code need none |
| A store whose reads or writes fail | Memory first, then refused | A key needs its face after a restart; an exemption needs none |
| As the user: edits messages and tickets, runs agents, drives the app, draws over the card, captures the code, edits the store, reads, overwrites or deletes the host key's Keychain item, reads the host's memory, runs the host at the same folder | **Nothing** | **Everything.** Face ID for Control does not limit programs on the Mac |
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
| 16 | A store from an older backup, with the switch on in it | reading | none, or a code of that time | SS: set up |
| 17 | The Keychain item cannot be read (locked, overwritten by any program, or a build it does not list) | nothing | none | SS. So today |
| 18 | The Keychain item is gone, or the folder moved, or the Mac migrated | nothing: a new host key | none | SS: pair everything again. So today. **New:** if the store has a row of the switch, the new key does not fit it and the switch is on, so turn it off there before setting up |
| 19 | **A false on:** the row is damaged, unsealed, unreadable, or gone beside a tagged key or exemption, by damage or by a program, and the human may never have turned it on | reading, for every device; changes by a device with a key in force, after its face | its face, or the recovery code | SS: the switch off, which makes the table again. `switch_lost` says it |
| 20 | H1 (which has the row and cannot check) where the row gives on | reading, as View only | none | SS: the switch off, or a later version |
| 27 | The same as 19, and **the store takes no write of the row**: locked, full, or damaged past making the table again | as 19, and turning it off works until the restart. After each restart it is on again | as 19 | SS: the switch off, after every restart, until the store is mended. Allow and an exemption work if a row is there or cannot be read, and fail if there is none |
| 28 | There is no row, and a Forget, Remove, View only or ended exemption whose row cannot be written | as 14, 14a and 14b: what was to go is denied | as there | as there |
| 21 | An old app on the phone | reading | update the app | SS |
| 22 | The host restarted, or the app ended | reading | one prompt | |
| 23 | The Mac restarted and waits for its password | nothing | none | someone at the Mac. So today |
| 24 | A release with the gate closed, the switch on | check, resume, recover, reading | the same as ever, but a spent code cannot be replaced there | SS: the switch off, or a version that sets up |
| 25 | Someone with the pairing key takes the connections | some | resume after each reconnect | SS: Remove it |
| 26 | An exemption ended, or no exempt device, and the only phone is dead | reading | recovery code | SS |

The order in which things fail keeps these true: access that is **given** (Allow, recovery, exemption) is written before it counts, so a failure leaves what was there; **the switch off** is written first too, and counts even if that fails, until the restart; access that is **taken** counts before it is written. Recovery is one transaction. The switch goes on only with a key in force. Nothing on the phone deletes a key before the host has said which one it has.

**What is not solved.** Every row whose way back on the phone is "none" needs Screen Sharing, or someone at the Mac. Most are the human's own act (7, 8, 9, 14, 14a, 14b), a new phone (5), or so today (15, 17, 18, 23). The ones Face ID for Control adds are 3, 6, 16, 20, what is new in 18, 28, and 19 and 27 for a device with no key or whose key is dead. In 19, 20 and 27 no one loses reading that any device has with the switch on. A code is required before the switch goes on (decided, 2), so row 3 is never the state the switch began in, unless the code was not kept or only another device has one. After it is spent or gone, the next change of faces needs Screen Sharing until a new code is made, and the Mac and the phone say that there is none.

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
| An older host is kept out by the schema | true only of one that cannot open the store at all | not kept out: it is open (decision 12) |
| The switch is safe from an edit of the store | not in a row, and not in the Keychain item either (decision 2) | a sealed row, with what still turns it off written down |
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

On 29 Nov 2026. Nothing waits for an answer.

1. **The switch is a row in the store, sealed with the tag, with a warning on the phone** (decision 2). First decided, the same day, was the host key's Keychain item, because anyone who can write the store could put a row back to off; it was to come back if H1's first test failed. It failed: on hosted macOS 15 a program not on the item's list overwrote and deleted an item made as the host key's is. What that run did and did not show is in decision 2. Michael chose the row, knowing and **accepting** what still turns it off (an older sealed row or the whole old store put back, the row deleted with every key and exemption, an older build started on that data), that a program that edits the store is not stopped, that a false on is possible, and that the phone's warning comes after and may never come.
2. **A recovery code is required** before the switch can go on, for at least one device whose key is in force. There is no Skip. A code spent or deleted later never turns the switch off or blocks a check; the Mac and the phone say that there is none and how to make one. Contract sections 8 and 10.
3. **A release may have terminals once the check is built in.** It is not tied to the switch being on.
4. **The Inbox notes** a key allowed, a device exempted, and the switch turned off, beside the recovery, with the same wire kinds, dismissal at the Mac only, and `Hello` rule.
5. **A command held back for a checkout runs after the 5 minutes,** with no upper time limit, unless the device was revoked meanwhile.
6. **Accepted:** an exemption whose deletion was not saved counts again after a restart, with no face. A trigger that undoes the deletion without an error makes it count at once, with no note.
7. **Accepted:** an old row put back counts again: a key with its face, an exemption with none, and a recovery code, **a spent one too**, with a new key and no face for whoever kept it and has the pairing key. The Mac and the phone tell the person to destroy a used code.

Six places of the approved screens no longer match this: Skip, a Mac with no code, the new notes, destroying a used code, the switch found wrong or not saved at the Mac, and the phone's warnings. They are in tasks 3.4 and 5.4 and need Michael's approval before they are built.

## Not verified

- **The Keychain item's test** was not run or repeated for this revision; what it showed is as H1's implementer recorded it, and what it did not show is in decision 2. Nothing here depends on it any more.
- **The row's rules**, which are not built. That a replaced device's row cascades, that a dropped table takes its triggers, that a rollback brings it back, and that a table cannot be dropped in a view's place were tried on an in-memory SQLite, not in the host. Such a view, or a page that cannot be read, is lockout 27.
- **An older build on a newer store**: from its code, which knows no such table, and not from a run. H2 runs it by hand.
- **Anything on an iPhone**: prompts, the key's death at a change of faces or an added appearance, the Enclave, `ContinuousClock` over a suspension. A3's checklist.
- **The host's code for Control**, which does not exist. The vectors were made and checked outside it.
- **The iPhone app's code** was not read for this; what it sends is from the appendix, at the app's commits named there.
- **The 137 `Change` commands** were counted and classified by the table, not each read for what it does. The reads were read in part: those that start a provider, `git` or `gh`.
- **The desktop's list** of what it sends by itself is from searching its calls, and is not proven complete. H3 checks it against every caller.
- Timing of `same_bytes`, and of a check against a busy host.

## Evidence

At `6dc0f91c`. `crates/workspace-host` is unchanged there since `d08ac1e8`, which the first revision quoted. Each quoted fragment is on one of the named lines; a script checked that.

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
| E19 | `crates/workspace-desktop/src/issue_view.rs:90-97` | `ask::mark_issue_read(view.id.clone()),` | sent on opening; also `:138`, `assistant_view/jobs.rs:221`, `main.rs:758` and `:884`, `issue_view.rs:119`, `models_view.rs:332`, `context_view.rs:285`, `spaces_view.rs:422`, `boards_view.rs:277` and `:594` |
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
| E41 | `crates/workspace-core/src/client.rs:174-181` | `capabilities: vec![capability::TERMINAL.into()],` | what the Mac's own app says it knows |
| E42 | `crates/workspace-host/src/main.rs:148-156` | `workspace_host::socket::leave_out_terminal_notes(value);` | a script's snapshot has Terminal's notes left out by tag |
| E43 | `crates/workspace-host/src/remote.rs:532-545` | `Some(self.key.as_ref()?.tag(label, fields))` | no tag can be made or checked until the host has read its key |
| E44 | `crates/workspace-host/src/service/terminals.rs:1105-1127` | `log(self.remote.read_key().map(drop));` | with remote access off, the key is read when the store has a row it is needed for |
| E45 | `crates/workspace-host/src/remote.rs:402-427` | `key: self.read_key()?.clone(),` | remote access listens only with the key, and is an error without; at the start from `service.rs:1308` |
| E46 | `crates/workspace-host/src/terminal/store.rs:98-120` | `rows.collect::<rusqlite::Result<Vec<_>>>()?;` | at most 1,000 rows are looked at, the rest only counted; `:420-426` the type, kept beside the bytes |
| E47 | `crates/workspace-host/src/terminal/store.rs:9-16` | `device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,` | what goes with a device's row; `lib.rs:401` turns that on |
| E48 | `crates/workspace-host/src/service/terminals.rs:330-340` | `rows.len() < MAX_ROWS,` | a store with as many as are looked at gives nothing |
| E49 | `crates/workspace-host/src/terminal/store.rs:157-195` | `let transaction = self.db.unchecked_transaction()?;` | all of a record or none of it |
| E50 | `crates/workspace-host/src/service/terminals.rs:33-36` | `const BRIEF_WAIT: Duration = Duration::from_millis(200);` | how long a write that gives or takes waits |
| E51 | `crates/workspace-host/src/remote/websocket.rs:91-98` | `send(&mut socket, &ChallengeVerdict::Accepted { level })?;` | a device is told its level when it signs in |
