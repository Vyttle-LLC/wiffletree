## ADDED Requirements

### Requirement: A change needs a check while the switch is on
While Require Face ID for Control is on, the host SHALL run a command of the Check class for a device only when that device's connection is checked or the device is exempt, as decided when the command is run. A command whose connection has closed by then SHALL be refused, also when remote access was turned off and on again. A command held back for a checkout after it was so decided SHALL be decided again only as to whether the device was revoked meanwhile, and not as to its connection, however that closed, and SHALL have no upper time limit. Reads are an allow-list that names every command, with no wildcard. The host's own socket and app SHALL never be checked. A device with no key and no exemption SHALL have the reads and Terminal's own rules. `list_folder` on an unchecked connection SHALL run as for View only and SHALL never answer a code. While the switch is off, no command but `control_forget` SHALL be refused for want of a check. No build SHALL let the switch be turned on, or offer `control-check` in `welcome`, before it makes the check; the Mac's own app MAY list `control-check` in its `Hello` before that. A denied key or exemption SHALL count as no key in `standing`, at `control_nonce` and in the refusal's code, so that its device never prompts.

#### Scenario: An unchecked send
- **WHEN** a device with a key in force sends a message on a connection that is not checked
- **THEN** it is refused with the code `face_id_needed`, stores nothing and wakes no one

#### Scenario: Off and on again
- **WHEN** an exempt device's command waits, and remote access is turned off and on before it is run
- **THEN** it is refused

#### Scenario: A build without the check
- **WHEN** the human turns the switch on in a build that does not make the check
- **THEN** it is refused, and nothing changes

#### Scenario: A device with no key
- **WHEN** a Control device with no key and no exemption answers an Inbox item
- **THEN** it is refused with the code `face_id_not_set_up`

#### Scenario: A denied exemption and a key
- **WHEN** the end of an exempt device's exemption was not saved, the device also has a tagged key, the switch is on, and it sends a message
- **THEN** its `standing` is `no_key`, and the send and `control_nonce` are refused with the code `face_id_not_set_up`

#### Scenario: Refused anyway
- **WHEN** an unchecked Control device asks to pair another device
- **THEN** it is refused with the existing words and no code

#### Scenario: The level changed in the store
- **WHEN** a program changes a View only device's level to Control in the store
- **THEN** the device can read and its changes are refused

### Requirement: A check is for one connection and five minutes
A check SHALL need an ECDSA P-256 signature by the device's tagged key over the Control label, the action, this connection's own live nonce, the host's id and the device's id. It SHALL last 5 minutes from when the host verified it, on a clock that counts time asleep, and nothing SHALL extend it. At most one connection of a device SHALL be checked. A resume token SHALL be in memory only, one for each device, and move the check to another connection of that device without extending it. Every failure SHALL be answered `face_id_needed`, alike, and SHALL end nothing.

#### Scenario: After the Mac slept
- **WHEN** 5 minutes pass while the Mac sleeps
- **THEN** the next change is refused and the token resumes nothing

#### Scenario: Terminal's signature
- **WHEN** a device signs a Terminal message with its Control key and sends it as a check
- **THEN** it is answered `face_id_needed`

#### Scenario: A wrong check beside a right one
- **WHEN** another connection with the same pairing key sends a wrong check
- **THEN** the checked connection stays checked

#### Scenario: Held back for a checkout
- **WHEN** a checked device's command waits for a checkout and the device is removed meanwhile
- **THEN** the command is not run

### Requirement: A key is enrolled by a scan and allowed at the Mac
Setup SHALL use Terminal's method with a secret, label, request and commands of its own. The first right proof SHALL make the request; another key with a right proof SHALL refuse Allow for good. Allow SHALL name the full key id and SHALL be refused unless the request is for it, is 6 seconds old, remote access is on, and the device has Control and is not denied. A device's pairing key and its Terminal key SHALL be refused as its Control key. The key before it SHALL stay in force until the new one is stored.

#### Scenario: Terminal's code
- **WHEN** a proof made under Terminal's label, or with a Terminal code's secret, is sent to `control_enroll`
- **THEN** nothing changes and the answer is that of a wrong code

#### Scenario: Allow whose write fails
- **WHEN** the store refuses the new key
- **THEN** the old key is still in force, its check has ended, and the answer says it failed

### Requirement: Only what the host allowed counts
A key, an exemption and a recovery code in the store SHALL count only with a tag under Control's own derived key, checked on every read that decides anything. A recovery code SHALL recover only when what is typed fits its tag, which the host cannot tell before. A key or exemption without its tag SHALL be as if absent, listed at the Mac as not allowed and removable, recorded, and noted once while the host runs.
#### Scenario: A planted recovery code
- **WHEN** a program writes a hash of a code of its own into a device's row
- **THEN** that code recovers nothing

### Requirement: The switch is a sealed row
The switch SHALL be one row of the store with its state, a number raised at each change, a random change id, and a tag under Control's derived key over all three. A build that makes the check SHALL read it once, when the host reads its own key and before it listens, and hold it in memory until the host restarts. A row without its tag, damaged or unreadable SHALL count as on. A missing row SHALL count as on when a tagged Control key or exemption exists, or when that cannot be known, and as off otherwise. In a build that makes the check, a transaction that stores, replaces or deletes a Control key or exemption SHALL also write the row, in memory's state, when there is none, or do neither; while the switch is off only until the restart, it SHALL write it as required. The host key's Keychain item SHALL NOT be written or changed for this.

A build that stores keys and does not make the check SHALL NOT read the row or act on it, and SHALL refuse to change the switch either way. Its only write SHALL be a sealed `not_required` in the transaction of an Allow or exemption when there is no row and no tagged key or exemption. It SHALL leave a row that is there as it is, whatever it holds, and no deletion in it SHALL need one.

This does not stop a program that edits the store. The contract's section 10 lists each way that the switch is still off or unasked, some by damage alone, and the Mac says nothing of the switch in the first seven.

#### Scenario: The update
- **WHEN** a key was allowed or a device exempted before the host had a check, its row is as it was then written, the host has the same key, and it is updated to one that makes the check
- **THEN** the switch is off

#### Scenario: The update after a new host key
- **WHEN** a build without the check wrote the row, the host's key was then made anew, a device was allowed under it, and the host is updated to one that makes the check
- **THEN** the switch is on, everyone can read, and the human can turn it off at the Mac

#### Scenario: The row deleted beside a key
- **WHEN** the row alone is deleted and the host starts where a tagged key or exemption exists
- **THEN** the switch is on, a note says that it was lost, and everyone can read

#### Scenario: A row without its tag
- **WHEN** the host starts where the row is damaged, has no tag, or has another host's or another kind's
- **THEN** the switch is on, whether or not there is a key

#### Scenario: A first Allow whose row fails
- **WHEN** the store refuses the switch's row in the transaction of an Allow
- **THEN** the key is not allowed, and the one before it is in force

#### Scenario: The last key forgotten without a row
- **WHEN** the switch is on, its row was deleted, and the last key is forgotten
- **THEN** the row is written as required with it, and the next start is on

#### Scenario: A limit, an older row put back
- **WHEN** the sealed `not_required` from before is put back and the host is started again
- **THEN** the switch is off, with no note at the Mac

#### Scenario: A limit, the store from before
- **WHEN** the host starts on a copy of the store from before the switch was turned on
- **THEN** the switch is off, with no note at the Mac

#### Scenario: A limit, everything of Control's deleted
- **WHEN** the row, every key and every exemption are deleted and the host is started again
- **THEN** the switch is off, with no note at the Mac

#### Scenario: A limit, the row lost after the last key
- **WHEN** the switch is on, the last key is forgotten with no exemption left, the row alone is then deleted or lost, and the host is started again
- **THEN** the switch is off, with no note at the Mac

#### Scenario: Off until the restart, and a key forgotten
- **WHEN** the row is missing, the switch was turned off and not saved, and one of two keys is then forgotten
- **THEN** the row is written as required, the switch stays off until the restart, and the next start is on

#### Scenario: A limit, an older build
- **WHEN** a build from before the check is started where a sealed row says that the switch is on
- **THEN** it checks nothing, refuses no device and leaves the row, and the next build that makes the check finds the switch on

#### Scenario: A row lost under a build without the check
- **WHEN** there is no row beside a tagged key, and such a build allows another
- **THEN** no row is written, and the next build that makes the check finds the switch on

### Requirement: The phone says that the switch changed
For each host the phone SHALL keep the last `required`, number and change id that this host itself answered on its pinned connection, and when. It SHALL say when the switch was on and is off, when the number is lower or the same with another change id, and when a host that had it on no longer offers the check to this Control device, in the contract's words, until the person dismisses that on the phone. It SHALL NOT say who changed it or when, that there was or was not an attack, or that nothing happened in between. A failed status SHALL change nothing. The warning is for a person to notice and stops nothing; an off that was put back before the phone asks leaves no trace.

#### Scenario: Turned off
- **WHEN** the switch was on when the phone last asked, and the host now answers that it is off
- **THEN** the phone says so, with the time it last asked, and not that someone turned it off

#### Scenario: A restored backup
- **WHEN** the Mac's store is restored from a backup and its switch's number is lower than the one the phone saw
- **THEN** the phone says that the setting is older or different, and that restoring a backup does this too

#### Scenario: A limit, off and back
- **WHEN** an older row is put back, the host restarted, something done, and the newer row put back before the phone asks
- **THEN** the phone says nothing

### Requirement: Taking access away acts on memory first
Remove, View only, forgetting, ending an exemption, pairing again and turning remote access off SHALL end the device's check, token, nonces, code and request in memory before the store is read or written, and SHALL be complete there when the store fails. A level the store refused to lower SHALL count as View only and a row it refused to delete as unpaired, at sign-in too; a Control key or exemption it refused to delete SHALL deny Control only; and each SHALL stay denied until it is saved or the host restarts, and the answer SHALL say so. Remove and View only SHALL delete, or deny, the key and the exemption by themselves beside the row or level. Access that is given SHALL be stored before it counts, but for the switch turned off at the Mac. A key that replaces another SHALL end the device's check, token and nonces in memory first, and a write of it that fails SHALL deny nothing, be tried again by no one, and leave the old key and its code as they were.

#### Scenario: A store that refuses
- **WHEN** the human forgets a checked device's key and the store refuses the write
- **THEN** the device's next change is refused, so are a new check, a resume and a recovery on a new connection, where it still signs in, reads and has Terminal, and the answer says what was not saved

#### Scenario: Control set after a removal that failed
- **WHEN** the store refuses to delete an exempt device's row alone, and the human then sets it to Control
- **THEN** it has no key, code or exemption, and its changes are refused

#### Scenario: A replacement the store refuses
- **WHEN** the store refuses the write of an Allow or a recovery
- **THEN** the device signs in and checks with the old key, and the code still recovers

### Requirement: A recovery code replaces the key once
Only the Mac SHALL make a code, show it once, and store it only as a tag that covers the device, its keys and the code. Recovering SHALL replace the key, remove the code, and write the history and the note in one transaction, or none of them. Forgetting, View only, Remove, pairing again and a replacement key SHALL remove it. Wrong codes SHALL all be answered alike and not limited. The note SHALL be dismissed only at the Mac and SHALL outlive the device. The Mac and the phone SHALL tell the person to destroy a used code. A code spent or removed SHALL NOT turn the switch off or block a check, resume or exemption, and the Mac and the phone SHALL say that there is none and how to make one. Each device MAY have one.

#### Scenario: A lost reply
- **WHEN** a recovery is stored and its reply is lost
- **THEN** `control_status` gives the new key's id, and the code recovers nothing more while that row stays

#### Scenario: The only code is spent
- **WHEN** the switch is on and the only code is spent, or goes with its key
- **THEN** the switch is still on, every other device checks as before, the recovered one checks with its new key, and the Mac and the phone say that there is no code

#### Scenario: The note cannot be written
- **WHEN** the store refuses the note
- **THEN** the key is not replaced and the code is not spent

#### Scenario: Another device dismisses it
- **WHEN** a checked device asks to dismiss the recovery note
- **THEN** it is refused as a change of remote access

### Requirement: The Mac can always undo it
No command on the host's own socket SHALL need a check; only the commands that are a device's own are refused there. In a build that makes the check, the human SHALL be able to turn the switch on only while some Control device has both a key in force and a recovery code, with nothing to skip that, and to turn it off without either. Turning it on SHALL be stored before it counts, and a failure SHALL leave it off. Turning it off at the Mac SHALL always take effect: what the store refused SHALL be off until the host restarts, and the answer SHALL say so. A switch that is on because of damage, or of a program, SHALL leave every device the reads it has with the switch on.

#### Scenario: No code
- **WHEN** the human turns the switch on and no device whose key is in force has a code
- **THEN** it is refused with "Make a recovery code for a device first", and nothing changes

#### Scenario: Off on a store that refuses
- **WHEN** the human turns the switch off and the store takes no write
- **THEN** changes are no longer checked, the answer says that this lasts only until the restart, and the next start reads what is stored

#### Scenario: Every key is dead
- **WHEN** no device can make a check
- **THEN** the human at the Mac turns the switch off or sets a device up

### Requirement: Older and newer versions read each other
A refusal SHALL be an ordinary error with an optional `code`. A client from before `control-check` SHALL be sent no note it could not read. The Mac's own app SHALL list it. A recovery, a key allowed, a device exempted, the switch turned off, and the switch's row found missing beside a tagged key or exemption, unsealed or unreadable SHALL each raise a note, dismissed only at the Mac. A device SHALL be told to prompt only by the code `face_id_needed`. A command whose reply was lost SHALL be sent again by itself only when it is `send`, with its message id, or a piece of an upload.

#### Scenario: An old phone
- **WHEN** an app that does not know `code` sends a message while the switch is on
- **THEN** it gets an error it can show, and its snapshot still reads
