## MODIFIED Requirements

### Requirement: Access levels are enforced per command
A paired device SHALL have the access level Control or View only. The host SHALL check the level of the connection's device for every command. A lowering that was not saved SHALL count as View only while the host runs. In a build that reads the switch of Face ID for Control and does not make the check, every device SHALL count as View only while the switch is on. View only SHALL allow only reads, the handshake and the event subscription, and SHALL refuse every other command, running nothing, and every terminal command, reads included. Control SHALL allow every workspace command, including saving the host's settings and uploading attachments, except as the path rules below say, and the terminal commands as the `remote-terminal` capability says, and Face ID's as the `control-face-id` capability says; while Require Face ID for Control is on, it SHALL allow a command that needs a check only as that capability says. Commands that change remote access, pairing, devices, access levels or who may use a terminal, setup, exemptions, recovery codes and the switch of Face ID for Control, and commands that stop or restart the host process, SHALL be refused from every remote device. A connection on the host's own socket SHALL be the host itself and SHALL be allowed everything, with no check, but the terminal and Face ID commands a device gives.

#### Scenario: View only sends a message
- **WHEN** a View only device sends a message to a coordinator
- **THEN** the host refuses it, stores nothing and wakes no one

#### Scenario: View only reads
- **WHEN** a View only device asks for the snapshot, a conversation page and the Models settings
- **THEN** the host answers all three

#### Scenario: Control saves the host's models
- **WHEN** a Control device saves a change to the host's Who runs what table
- **THEN** the host saves it and its agents use it from their next assignment

#### Scenario: A remote device tries to grant access
- **WHEN** a Control device asks the host to open pairing mode or change a device's level
- **THEN** the host refuses with "Only Studio Mac itself can change remote access" and changes nothing

#### Scenario: A remote device tries to allow a terminal
- **WHEN** a Control device asks the host to allow a device's terminal key
- **THEN** the host refuses with "Only Studio Mac itself can change remote access" and changes nothing

#### Scenario: A switch no one turned on
- **WHEN** the switch's row is damaged and a Control device asks for the snapshot and a conversation page
- **THEN** the host answers both

#### Scenario: Control without a check
- **WHEN** Require Face ID for Control is on and a Control device that is neither checked nor exempt saves a change to the host's Who runs what table
- **THEN** the host refuses it and changes nothing

### Requirement: Path reads from remote devices are bounded
For a remote device, the host SHALL resolve every host path a command names, symlinks and `..` included, and SHALL serve `ReadFile`, `ResolvePaths` and `ListFolder` only within the roots `standalone-host` allows, with `ListFolder` also under the host's home folder for a Control device; while Require Face ID for Control is on, only for one that is checked or exempt, and for another as for View only, with View only's words. It SHALL refuse `InspectAttachments` from every remote device and `DiscoverRepositories` from a View only device, and SHALL answer `ComparePausedFile` only for a file it recorded as paused. The `standalone-host` deny list of credential locations, Git's credential stores `~/.git-credentials`, `~/.config/git/credentials` and `$XDG_CONFIG_HOME/git/credentials` among them, SHALL apply to every remote read and listing.

#### Scenario: View only lists the home folder
- **WHEN** a View only device asks to list the host's home folder
- **THEN** the host refuses

#### Scenario: Control chooses a repository
- **WHEN** a Control device lists `~/dev` on the host to add a repository
- **THEN** the host lists its folders and which are Git repositories

#### Scenario: A credential under the workspace folder
- **WHEN** the host's workspace folder is `~` and a View only device asks to read `~/.config/gh/hosts.yml`
- **THEN** the host refuses and reads nothing

#### Scenario: Reading host paths through attachments
- **WHEN** a Control device sends `InspectAttachments` naming `~/.ssh/id_ed25519`
- **THEN** the host refuses and reads nothing

#### Scenario: An unchecked Control device lists the home folder
- **WHEN** Require Face ID for Control is on and an unchecked Control device lists `~`
- **THEN** the host refuses in View only's words, with no code

## ADDED Requirements

### Requirement: A device signs in only under the key that is its id
A device's sign-in SHALL be checked against a stored key whose SHA-256 is the device's id. When the stored key has another, the host SHALL give no verdict and close the connection, so that the device tries again and does not forget the host. A device whose removal was not saved SHALL be answered `unpaired` while the host runs.

#### Scenario: A pairing key swapped in the store
- **WHEN** a program puts its own public key in an exempt Mac's row and signs in as that Mac
- **THEN** the host gives no verdict, and nothing it sent is run, also once the right key is put back

#### Scenario: A removal the store refused
- **WHEN** the store refuses to delete a removed device's row and the device connects again
- **THEN** it is answered `unpaired`
