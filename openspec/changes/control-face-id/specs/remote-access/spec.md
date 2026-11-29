## ADDED Requirements

### Requirement: A device signs in only under the key that is its id
A device's sign-in SHALL be checked against a stored key whose SHA-256 is the device's id. When the stored key has another, the host SHALL give no verdict and close the connection, so that the device tries again and does not forget the host. A device whose removal was not saved SHALL be answered `unpaired` while the host runs, and one whose lowering was not saved SHALL be treated as View only for every command.

#### Scenario: A pairing key swapped in the store
- **WHEN** a program puts its own public key in an exempt Mac's row and signs in as that Mac
- **THEN** the host gives no verdict, and nothing it sent is run, also once the right key is put back

#### Scenario: A removal the store refused
- **WHEN** the store refuses to delete a removed device's row and the device connects again
- **THEN** it is answered `unpaired`
