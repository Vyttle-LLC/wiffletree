## ADDED Requirements

### Requirement: A verifier's blocked report says what it needs
A verifier's `report` of kind `blocked` SHALL carry `blocked_on`: one line of at most 200 characters, in the verifier's own words, saying what it needs before it can sign off. The host SHALL refuse a verifier's blocked report without it, recording nothing, and the error SHALL say to add `blocked_on`. The host SHALL store it on the verifier's run. Reports of other kinds, and blocked reports from agents that are not the ticket's verifiers, SHALL NOT need it. A run recorded before `blocked_on` existed SHALL load; when the host opens its store it SHALL give such a blocked run the first line of its report's body, and a run with neither SHALL read "no reason given".

#### Scenario: Blocked without blocked_on
- **WHEN** the Codex reviewer reports `blocked` without `blocked_on`
- **THEN** the report is refused, saying to add `blocked_on`, and the verifier's result is unchanged

#### Scenario: Blocked with blocked_on
- **WHEN** the Codex reviewer reports `blocked` with `blocked_on` "Wants the CI plan, which needs the PR open first"
- **THEN** its run records that line

#### Scenario: An older record
- **WHEN** the host opens a store whose blocked run has no `blocked_on` and whose report body starts "Found no defects."
- **THEN** the run's `blocked_on` is "Found no defects."

### Requirement: Held back and didn't run are told apart
A verifier of a cycle that did not sign off SHALL be shown as held back when its latest result is blocked, with its `blocked_on`, and as didn't run when it never reported, with the cause the host knows: its turn failed, with the error's first line; its turn waits on a usage limit; every model its row allows is spent; its input is held; it was stopped; or, while the cycle runs, it was archived. When the cycle has ended and no cause is known, it SHALL say the verifier never reported. While the cycle runs, a verifier that has not reported and has no known cause SHALL NOT be shown as didn't run. The host SHALL not poll for these causes; they come from the session and its runtime as recorded.

#### Scenario: A verifier that held back
- **WHEN** a cycle ended blocked with Codex's result blocked on "Wants the CI plan"
- **THEN** the review line says "Codex held back" and Codex is shown as held back with "Wants the CI plan"

#### Scenario: A verifier whose turn failed
- **WHEN** a cycle ended blocked with Codex never having reported and its last turn failed with "Codex is not signed in on this Mac"
- **THEN** Codex is shown as didn't run, because its turn failed: "Codex is not signed in on this Mac"

### Requirement: The blocked-cycle message leads with what held back
The coordinator's message for a blocked cycle SHALL lead each held-back verifier's report with its `blocked_on` line, and SHALL give the reason as "a verifier held back" when any verifier's result is blocked.

#### Scenario: One verifier held back
- **WHEN** a cycle ends blocked because Codex reported blocked on "Wants the CI plan"
- **THEN** the coordinator's message says a verifier held back and shows "Wants the CI plan" before Codex's report

### Requirement: The ticket pin warns of a verifier that did not sign off
In the coordinator's pinned ticket table, a ticket whose latest cycle has a verifier that held back SHALL show a second line "<focus> held back: <blocked_on>" with a yellow "Blocked" pill, and one with a verifier that didn't run SHALL show "<focus> didn't run: <cause>" with a red "Verifier down" pill. A verifier that didn't run SHALL take precedence for the pill. The line SHALL appear as soon as the snapshot shows the state, including while the cycle runs.

#### Scenario: A verifier down while the cycle runs
- **WHEN** round 1 of a cycle runs and the Codex reviewer's turn fails because Codex is not signed in
- **THEN** the ticket's row shows "Codex didn't run: its turn failed: …" with a red Verifier down pill, before the cycle ends
