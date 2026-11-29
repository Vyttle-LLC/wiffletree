## ADDED Requirements

### Requirement: A change needs a check while the switch is on
While Require Face ID for Control is on, the host SHALL run a command of the Check class for a device only when that device's connection is checked or the device is exempt, as decided when the command is run. A command whose connection has closed by then SHALL be refused, also when remote access was turned off and on again. A command held back for a checkout after it was so decided SHALL be decided again only as to whether the device was revoked meanwhile, and not as to its connection, however that closed, and SHALL have no upper time limit. Reads are an allow-list that names every command, with no wildcard. The host's own socket and app SHALL never be checked. A device with no key and no exemption SHALL have the reads and Terminal's own rules. `list_folder` on an unchecked connection SHALL run as for View only and SHALL never answer a code. While the switch is off, no command but `control_forget` SHALL be refused for want of a check. No build SHALL have the switch or the capability `control-check` before it makes the check.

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
A key, an exemption and a recovery code in the store SHALL count only with a tag under Control's own derived key, checked on every read that decides anything. A recovery code SHALL recover only when what is typed fits its tag, which the host cannot tell before. A key or exemption without its tag SHALL be as if absent, listed at the Mac as not allowed and removable, recorded, and noted once while the host runs. The switch SHALL NOT be in the store: no edit, deletion or restoring of the store SHALL turn it off. A host that cannot read where it is kept SHALL have no remote access.

#### Scenario: A planted recovery code
- **WHEN** a program writes a hash of a code of its own into a device's row
- **THEN** that code recovers nothing

#### Scenario: The store from before
- **WHEN** the host starts on a copy of the store from before the switch was turned on
- **THEN** the switch is on

### Requirement: Taking access away acts on memory first
Remove, View only, forgetting, ending an exemption, pairing again and turning remote access off SHALL end the device's check, token, nonces, code and request in memory before the store is read or written, and SHALL be complete there when the store fails. A level the store refused to lower SHALL count as View only and a row it refused to delete as unpaired, at sign-in too; a Control key or exemption it refused to delete SHALL deny Control only; and each SHALL stay denied until it is saved or the host restarts, and the answer SHALL say so. Remove and View only SHALL delete, or deny, the key and the exemption by themselves beside the row or level. Access that is given SHALL be stored before it counts. A key that replaces another SHALL end the device's check, token and nonces in memory first, and a write of it that fails SHALL deny nothing, be tried again by no one, and leave the old key and its code as they were.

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
No command on the host's own socket SHALL need a check; only the commands that are a device's own are refused there. The switch SHALL go on only while some Control device has both a key in force and a recovery code, with nothing to skip that, and SHALL go off without either. A failed change to the switch SHALL leave it, and the host's key, as they were.

#### Scenario: No code
- **WHEN** the human turns the switch on and no device whose key is in force has a code
- **THEN** it is refused with "Make a recovery code for a device first", and nothing changes

#### Scenario: Every key is dead
- **WHEN** no device can make a check
- **THEN** the human at the Mac turns the switch off or sets a device up

### Requirement: Older and newer versions read each other
A refusal SHALL be an ordinary error with an optional `code`. A client from before `control-check` SHALL be sent no note it could not read. The Mac's own app SHALL list it. A recovery, a key allowed, a device exempted and the switch turned off SHALL each raise a note, dismissed only at the Mac. A device SHALL be told to prompt only by the code `face_id_needed`. A command whose reply was lost SHALL be sent again by itself only when it is `send`, with its message id, or a piece of an upload.

#### Scenario: An old phone
- **WHEN** an app that does not know `code` sends a message while the switch is on
- **THEN** it gets an error it can show, and its snapshot still reads
