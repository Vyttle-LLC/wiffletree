## ADDED Requirements

### Requirement: A sent message shows at once
When the human sends a message of words alone, the composer SHALL empty and the transcript SHALL show the message as sending in the same frame, before the host answers. The human SHALL be able to send further messages to the same agent while the host still holds earlier ones. A message the host refuses SHALL leave the transcript and return to the composer, unless something else has been typed there since. A message with files SHALL wait for the host's answer before the next is sent, keeping its files on the draft until the host has them.

#### Scenario: A slow host
- **WHEN** the human presses Enter on a message while the host holds every reply
- **THEN** the composer is empty and the message shows as sending in the same frame, and a second message can be sent at once

#### Scenario: The host answers
- **WHEN** the host stores the messages
- **THEN** the transcript shows them as the host stored them

#### Scenario: The host refuses
- **WHEN** the host refuses a message
- **THEN** the message leaves the transcript and its words are back in the empty composer
