## MODIFIED Requirements

### Requirement: Assignment tools ask for a job, not a model
`assign_ticket` SHALL take its ticket, role, instruction and optional focus as before, plus an optional `small` (default false), an optional `attempt` naming one of the ticket's open attempts (see ticket-workspaces), an optional `provider` with its `reason` (see model-routing) and, for a reviewer whose focus is not a configured verifier, an optional `like` naming a configured verifier's focus. `verify_ticket` SHALL take its ticket and level, plus an optional `small` that applies to every verifier of the level. Calls that send `profile`, `verifiers`, `size` or `complexity`, an `assign_ticket` call that sends a `reason` without a `provider`, and a `verify_ticket` call that sends `reason` SHALL fail, saying that Wiffletree picks the model from Models → Who runs what and that a coordinator may name only a provider, on `assign_ticket`. A `verify_ticket` call that sends `provider` SHALL fail, saying that a provider is named on `assign_ticket` or through a council. The job SHALL be:
- the role's row for a coordinator, implementer or tester;
- a configured verifier's row when the focus names one;
- for an ad-hoc reviewer, the `like` verifier's row, else the first reviewer's row.

A `like` that names no configured verifier SHALL be refused, naming the configured ones, and nothing SHALL be created. An agent SHALL be identified by its ticket, attempt, role and focus, a call without `attempt` naming the ticket's own attempt: A until another attempt is kept, and the kept attempt after that. A call for an agent that already exists SHALL return it unchanged, without resolving or switching its model, whatever `provider` it names; an agent of another attempt SHALL NOT count. The tool descriptions SHALL say all of this.

#### Scenario: A call without a profile
- **WHEN** the coordinator calls `assign_ticket` for an implementer with only a ticket, role and instruction
- **THEN** the implementer is created on what the Implementer row resolves to, with its reason

#### Scenario: An old profile argument
- **WHEN** the coordinator calls `assign_ticket` with a `profile`
- **THEN** the call fails, saying Wiffletree picks the model, and no agent is created

#### Scenario: A provider with its reason
- **WHEN** the coordinator calls `assign_ticket` for an implementer with `provider: "codex"` and `reason: "Second attempt for the bake-off"`
- **THEN** the implementer is created on the Implementer row's Codex choice, with a reason quoting the coordinator's

#### Scenario: A reason alone
- **WHEN** the coordinator calls `assign_ticket` with a `reason` and no `provider`
- **THEN** the call fails, saying a reason goes with a provider, and no agent is created

#### Scenario: A provider on a review
- **WHEN** the coordinator calls `verify_ticket` with `provider: "codex"`
- **THEN** the call fails, saying a provider is named on `assign_ticket` or through a council, and no verifier starts

#### Scenario: An ad-hoc reviewer like a configured one
- **WHEN** the coordinator assigns the reviewer "Security" with `like: "Regressions"`
- **THEN** it resolves the Regressions row

#### Scenario: An unknown like
- **WHEN** the coordinator assigns an ad-hoc reviewer with `like: "Speed"` and no verifier has that focus
- **THEN** the call is refused, naming the configured verifiers, and no agent is created

#### Scenario: Existing assignment is not switched
- **WHEN** the coordinator repeats `assign_ticket` for an existing role and focus with `small: true` or with another `provider`
- **THEN** the existing agent is returned with its original profile

#### Scenario: An implementer for another attempt
- **WHEN** attempt A has an unarchived Claude implementer with no focus, the coordinator creates attempt B and calls `assign_ticket` with role implementer, no focus, `attempt: "B"` and `provider: "codex"`
- **THEN** a new Codex implementer starts in B's worktree, and A's implementer is unchanged

#### Scenario: A retry for the same attempt
- **WHEN** the coordinator repeats that call for attempt B
- **THEN** B's implementer is returned unchanged and no third implementer is created

#### Scenario: After keeping B
- **WHEN** the coordinator keeps attempt B and then calls `assign_ticket` with role implementer, no focus and no `attempt`
- **THEN** B's implementer is returned unchanged
