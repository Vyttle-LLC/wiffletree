## MODIFIED Requirements

### Requirement: Access levels are enforced per command
A paired device SHALL have the access level Control or View only. The host SHALL check the level of the connection's device for every command. View only SHALL allow only reads, the handshake and the event subscription, and SHALL refuse every other command, running nothing, and every terminal command, reads included. Control SHALL allow every workspace command, including saving the host's settings and uploading attachments, except as the path rules below say, and the terminal commands as the `remote-terminal` capability says. Commands that change remote access, pairing, devices, access levels or who may use a terminal, and commands that stop or restart the host process, SHALL be refused from every remote device. A connection on the host's own socket SHALL be the host itself and SHALL be allowed everything but the terminal commands a device gives.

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
