## MODIFIED Requirements

### Requirement: Attachments are uploaded to the host
A Control device SHALL send an attached file to the host in bounded pieces before the message that carries it, and the message SHALL name the upload in place of a path; this SHALL hold for a message to a session and for a message to the Assistant. The host SHALL keep an unused upload for at most one hour, and SHALL apply the existing 50 MB attachment limit. A device's message SHALL NOT name a path on the host as an attachment.

#### Scenario: A screenshot from a MacBook
- **WHEN** a MacBook attaches a 3 MB screenshot to a message for a remote coordinator
- **THEN** the host stores it with the message as it would a local file, and the coordinator's turn receives it

#### Scenario: A file for the Assistant from a MacBook
- **WHEN** a MacBook attaches a file to a message for a remote host's Assistant
- **THEN** the host stores it with the Assistant's message as it would a local file

#### Scenario: A host path from a device
- **WHEN** a Control device sends a message to a session or to the Assistant naming a host path as an attachment
- **THEN** the host refuses it with "Remote devices attach files by uploading them"

#### Scenario: An upload never sent
- **WHEN** an upload finishes and no message names it for an hour
- **THEN** the host deletes it
