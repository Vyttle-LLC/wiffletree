## MODIFIED Requirements

### Requirement: One call starts every verifier of a level
`verify_ticket` SHALL take a `ticket_id`, the name of a review level as `level`, an optional `small` that applies to the whole level, and an optional `provider` with its `reason` that applies to the whole level (see model-routing). The level's name SHALL be matched ignoring surrounding spaces and ASCII case. There SHALL be no default level. It SHALL refuse with nothing started when `level` is missing or names no configured level, naming the configured levels; when a level names a verifier that is not configured; when it is sent `verifiers` or `profile`, or a `reason` without a `provider`; when a `provider` is named and a verifier's row has no choice on it, naming the rows that have one; when a verifier's row has no choice that can run on this machine and does not say skip; when every verifier of the level would skip; or when the ticket has more than one open attempt, naming `keep_attempt`. Each verifier of the level SHALL resolve its row (see model-routing). An existing verifier session SHALL be reused only when its pinned profile equals the resolved one; otherwise the host SHALL archive it and start a fresh verifier, never changing a pinned model. On success it SHALL record the ticket worktree's HEAD commit as the round's pinned commit, assign or resume one agent per verifier of the level that does not skip and none for any other verifier, pin each new verifier with Wiffletree's reason, send each one message naming the pinned commit, and set the ticket's state to `verifying`. A verifier that must wait for a reset SHALL be pinned and held as model-routing says, and SHALL NOT stop the others. A verifier with the same role and focus SHALL be the same session in every round of a cycle and keep its model. A cycle's verifiers SHALL be fixed when it starts: a later round SHALL start only verifiers of that cycle whose result failed, and a change to the levels while the cycle runs SHALL NOT affect it. A later cycle MAY name a different level. `verify_ticket` SHALL also refuse when the ticket's state is not `ready_for_testing`, except a finished ticket that was never verified (no verification record, state `passed` or `failed`), when its worktree holds uncommitted or untracked files, or when a cycle is already running, naming the reason. It SHALL NOT refuse because of how many verifiers are configured. A cycle SHALL NOT read council results.

#### Scenario: Three verifiers from one call
- **WHEN** the level "Full" runs three verifiers and the project coordinator calls `verify_ticket` once, naming "Full", on a ticket that is `ready_for_testing`
- **THEN** three verifier sessions each receive a message naming the same commit, each pinned to what its row resolves to, with the reason
- **AND** the ticket's state is `verifying`

#### Scenario: Unready ticket
- **WHEN** `verify_ticket` is called on a ticket whose implementer has not reported `ready_for_testing`
- **THEN** the host refuses and starts no verifier

#### Scenario: The old verifiers argument
- **WHEN** `verify_ticket` is sent a `verifiers` list
- **THEN** the call is refused, saying Wiffletree picks each verifier's model, and no verifier is started

#### Scenario: Small work for a level
- **WHEN** `verify_ticket` names "Full" with `small: true` and only the Tester row has a small line
- **THEN** the tester resolves its small line and the reviewers their main lines

#### Scenario: A provider for a level
- **WHEN** `verify_ticket` names "Light", which runs only Tests, with `provider: "codex"` and a reason, and the Tests row is Sonnet · high then GPT 6.1 Sol · medium
- **THEN** Tests starts on GPT 6.1 Sol · medium

#### Scenario: A provider a lens row lacks
- **WHEN** `verify_ticket` names "Full" with `provider: "codex"` and the Correctness row is Opus · high then wait
- **THEN** the call is refused, saying Correctness has no Codex choice and naming the rows that have one, and no verifier starts

#### Scenario: Several open attempts
- **WHEN** a ticket has open attempts A and B and the coordinator calls `verify_ticket`
- **THEN** the call is refused, saying to keep one attempt with `keep_attempt` first, and no verifier starts

#### Scenario: A row changed between cycles
- **WHEN** a verifier ran cycle 1 on a Claude model, its row now resolves to a Codex model, and the next cycle starts
- **THEN** cycle 2 runs on a fresh Codex verifier session, and the Claude session is archived with its model unchanged

#### Scenario: No level named
- **WHEN** the levels are "Full", "Light" and "Docs" and `verify_ticket` is called without `level`
- **THEN** the call is refused with "Name a review level: Full, Light or Docs." and no verifier is started

#### Scenario: Unknown level
- **WHEN** `verify_ticket` names the level "Quick" and no level has that name
- **THEN** the call is refused, naming the configured levels, and no verifier is started

#### Scenario: Level named in another case
- **WHEN** `verify_ticket` names the level " light " and a level is named "Light"
- **THEN** the cycle starts at the level "Light"

#### Scenario: Only the level's verifiers start
- **WHEN** Tests, Correctness, Regressions and Style are configured, the level "Light" runs only Correctness, and the cycle before it passed
- **THEN** `verify_ticket` naming "Light" starts one verifier session, and Tests, Regressions and Style receive no message

#### Scenario: A level names a verifier that is not configured
- **WHEN** a hand-edited settings file has the level "Light" naming the focus "Style" and no verifier has that focus
- **THEN** `verify_ticket` naming "Light" is refused, saying why, and no verifier is started

#### Scenario: A later cycle at another level
- **WHEN** cycle 1 ran at "Full" and passed, the implementer commits a rebase and reports `ready_for_testing`, and `verify_ticket` names "Light"
- **THEN** cycle 2 starts with only Light's verifiers, and cycle 1's record still names "Full"

#### Scenario: Levels edited while a cycle runs
- **WHEN** round 1 of a cycle at "Full" failed for the Correctness reviewer, the human then unticks Correctness in "Full", and the implementer reports `ready_for_testing`
- **THEN** round 2 starts with the Correctness reviewer
