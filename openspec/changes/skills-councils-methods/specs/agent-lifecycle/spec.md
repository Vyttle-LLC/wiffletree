## MODIFIED Requirements

### Requirement: A new cycle uses fresh verifier sessions
A ticket's agent for an attempt, role and focus SHALL be looked up among its unarchived sessions only, a lookup without an attempt naming the ticket's own attempt: A until another attempt is kept, and the kept attempt after that (see ticket-workspaces). A `verify_ticket` cycle SHALL send its round input only to unarchived sessions, creating fresh verifier sessions where the previous cycle's were archived.

#### Scenario: Second cycle
- **WHEN** the coordinator calls `verify_ticket` after an earlier cycle on the ticket ended
- **THEN** each verifier of the new cycle is an unarchived session that did not verify the earlier cycle
- **AND** no `verify:` message is addressed to an archived session

#### Scenario: Implementers of two attempts
- **WHEN** attempt A has an unarchived implementer with no focus and the coordinator assigns an implementer with no focus to attempt B
- **THEN** the lookup for attempt B finds no agent, and B gets its own implementer

#### Scenario: A lookup after keeping B
- **WHEN** the coordinator keeps attempt B and then calls `assign_ticket` with role implementer, no focus and no `attempt`
- **THEN** the lookup finds B's implementer, which is returned unchanged

### Requirement: The implementer lives until the ticket is finished
A ticket's implementer SHALL be archived only by `accept_ticket` or `close_ticket` while its ticket is open, or, for the implementer of an attempt that is not kept, by `keep_attempt`; neither verification nor `archive_agent` SHALL archive it.

#### Scenario: Implementer across a full cycle
- **WHEN** a cycle runs through a failed round, a fix and a passed round
- **THEN** the implementer is still unarchived and can receive messages until the ticket is accepted or closed

#### Scenario: An attempt that is not kept
- **WHEN** the coordinator keeps attempt A while attempt B has an idle implementer
- **THEN** B's implementer is archived with its conversation kept, and A's is not
