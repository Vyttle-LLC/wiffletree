## ADDED Requirements

### Requirement: A coordinator may name a provider
`assign_ticket` and `verify_ticket` SHALL take an optional `provider`, `claude` or `codex`, and a `reason` of one line, which SHALL be required when `provider` is given and refused without it. The coordinator SHALL choose a provider, never a model or effort. With a provider, resolution SHALL pick the row and its line as without one, then take only that line's choice on the provider: its first choice when that is on the provider, else its then choice when that is a model on the provider. The table SHALL be unchanged. When the line has no choice on the provider, the call SHALL be refused with nothing started, naming the rows whose line in use has one. When the provider is not signed in on this Mac, the call SHALL be refused, naming why. When the provider is spent, the agent SHALL NEVER start on the other provider: a verifier a review cycle starts whose line's then is skip SHALL be skipped as a skip row's verifier is, and any other agent, including a verifier with an open finding, SHALL be pinned to the requested choice and wait for that provider's reset as "Waiting for the earliest reset" says, its parent told once. For `verify_ticket`, the provider SHALL apply to every verifier of the level, and one verifier whose row has no choice on it SHALL refuse the whole call. The agent SHALL record the chooser Wiffletree and a reason naming the requested provider, the coordinator's reason and the row's choice, and its chat SHALL show it as "Chosen by Wiffletree: ‹reason›". Without `provider`, resolution SHALL be as before.

#### Scenario: Asking for Codex
- **WHEN** the coordinator calls `assign_ticket` with role implementer, `provider: "codex"` and `reason: "Second attempt for the bake-off"`, and the Implementer row is Opus · medium then GPT 6.1 Sol · high
- **THEN** the implementer starts on GPT 6.1 Sol · high, even though Claude is not spent
- **AND** its chat shows "Chosen by Wiffletree: the coordinator asked for Codex: “Second attempt for the bake-off”. Implementer row's Codex choice: GPT 6.1 Sol · high."

#### Scenario: A row with no choice on the provider
- **WHEN** the coordinator asks for `provider: "codex"` for the Claude verifier, whose row is Opus · high then wait, and the rows with a Codex choice are Implementer, Tester, Tests, Style and Council
- **THEN** the call is refused with "That row has no Codex choice. Rows with one: Implementer, Tester, Tests, Style, Council." and nothing starts

#### Scenario: The requested provider is spent
- **WHEN** Codex's weekly window is past 95%, the threshold is 95, it resets at 14:20, and the coordinator assigns an implementer with `provider: "codex"`
- **THEN** the implementer is pinned to the Implementer row's Codex choice and waits for Codex's reset at 14:20 instead of starting on Claude
- **AND** the coordinator is told once

#### Scenario: A requested provider on a skip row
- **WHEN** Codex is spent, the level "Style check" runs Tests, whose row is Sonnet · high then GPT 6.1 Sol · medium, and Style, whose row is GPT 6.1 Sol · high then skip, and `verify_ticket` names "Style check" with `provider: "codex"`
- **THEN** Style is recorded as skipped with its reason, Tests is pinned to GPT 6.1 Sol · medium and waits for Codex's reset, and nothing starts on Claude

#### Scenario: A provider without a reason
- **WHEN** `assign_ticket` is sent `provider: "claude"` and no `reason`, or a `reason` and no `provider`
- **THEN** the call is refused, saying a reason goes with a provider, and nothing starts

#### Scenario: Not signed in
- **WHEN** Codex is signed out on this Mac and the coordinator asks for `provider: "codex"`
- **THEN** the call is refused, saying Codex is not signed in on this Mac, and nothing starts on Claude

#### Scenario: Small work with a provider
- **WHEN** the coordinator asks for small work with `provider: "codex"` and the Implementer row's small line is Sonnet · high then GPT 6.1 Sol · medium
- **THEN** the implementer starts on GPT 6.1 Sol · medium

#### Scenario: No provider named
- **WHEN** the coordinator calls `assign_ticket` with no `provider`
- **THEN** the row resolves first then then as before, and the chat shows "Chosen by Wiffletree: First choice."

### Requirement: Council members resolve the Council row
Each council member SHALL resolve the table's Council row when its council is convened, as an agent start, on the member's own provider only: it SHALL use the row's choice on that provider and SHALL NEVER move to the other provider. When that provider is spent, the council's `if spent` SHALL decide: `wait` SHALL pin the member and hold it until the reset as "Waiting for the earliest reset" says, and `skip` SHALL leave it out with its reason. A member whose provider is not signed in SHALL be left out with its reason. With no Council row, or a Council row with no choice on a member's provider, convening SHALL be refused, naming the member and saying to choose one on the Models page. A Space's Council row SHALL override this Mac's as any row does (see settings-cascade). Each member SHALL record its profile, the chooser Wiffletree and a reason naming the council and the Council row's choice.

#### Scenario: A member on Codex
- **WHEN** the UX council's third member names `codex` and the Council row is Opus · high and GPT 6.1 Sol · high
- **THEN** that member starts on GPT 6.1 Sol · high

#### Scenario: A member's provider is spent and the council waits
- **WHEN** Claude is spent, the Code council says `if spent: wait`, and its Claude member is convened
- **THEN** the Claude member is pinned to Opus · high and held until Claude's reset, and the Codex member runs

#### Scenario: A member's provider is spent and the council skips
- **WHEN** Claude is spent and a council that says `if spent: skip` is convened
- **THEN** its Claude members are left out, recorded with the reason, and the result names them

#### Scenario: No Council row
- **WHEN** the table has no Council row and the coordinator convenes a council
- **THEN** the call is refused, saying to choose a Council row in Models, and no member starts

## MODIFIED Requirements

### Requirement: Resolution when an agent starts
Wiffletree SHALL resolve a job's row only when an agent starts: an `assign_ticket` that creates an agent, each verifier a review cycle starts, each council member a council starts, a new project coordinator, and each PR keeper model run. A cycle an earlier host left queued for a verification slot SHALL resolve its verifiers when it starts, not when it queued; which verifiers it skips SHALL be decided when it is created. It SHALL use the small-work line when the coordinator asked for small work and the row has one, and the main line otherwise. It SHALL pick the first choice unless it is spent, then the then choice unless it is spent, leaving out choices whose provider cannot be chosen; with none left, the start SHALL be refused, naming why. When every remaining choice is spent, it SHALL pin the one whose reset comes earliest, an unknown reset counting as last, and the agent SHALL wait for it. When the coordinator named a provider, it SHALL instead take only the line's choice on that provider, as "A coordinator may name a provider" says, and a council member SHALL take only the Council row's choice on its own provider, as "Council members resolve the Council row" says; neither SHALL move to the other provider. Only a verifier a review cycle starts MAY skip: when its line's then is skip and its first choice is spent or its provider cannot be chosen, it SHALL start nothing and the cycle SHALL record it as skipped (see ticket-verification). A verifier that still has an open finding on the ticket SHALL NOT skip and SHALL wait instead, and so SHALL a reviewer started with `assign_ticket` on a skip row. A running agent SHALL NEVER switch provider, and a started provider conversation SHALL keep its provider. Wiffletree SHALL record on the agent its profile, the chooser Wiffletree, the configuration revision and a plain reason, and log `model_selected`.

#### Scenario: First choice spent
- **WHEN** Claude's weekly window is at 96%, the threshold is 95 and the Implementer row is Opus · medium then GPT 6.1 Sol · high
- **THEN** a new implementer starts on GPT 6.1 Sol · high with the reason "Started on Codex: Claude's weekly limit was at 96% (moves on at 95%). First choice was Opus · medium."

#### Scenario: A running agent is not switched
- **WHEN** a Claude implementer is working when Claude's weekly window reaches 96%
- **THEN** its next turns stay on its Claude model

#### Scenario: First choice available
- **WHEN** Claude reads below the threshold or has no reading
- **THEN** a new implementer starts on its first choice with the reason "First choice"

#### Scenario: Small work
- **WHEN** the coordinator asks for small work and the Implementer row's small line is Sonnet · high then GPT 6.1 Sol · medium
- **THEN** the implementer starts on Sonnet · high with the reason "First choice for small work"

#### Scenario: Small work without a small line
- **WHEN** the coordinator asks for small work and the Tester row has no small line
- **THEN** the tester resolves its main line

#### Scenario: Signed out
- **WHEN** detection found Claude signed out and the Coordinator row is Opus · high then GPT 6.1 Sol · high
- **THEN** a new project's coordinator starts on GPT 6.1 Sol · high, saying Claude is not signed in on this Mac

#### Scenario: A reviewer whose row says skip
- **WHEN** Claude's weekly window is at 96%, the threshold is 95, and a cycle starts the reviewer Correctness, whose row is Opus · high then skip
- **THEN** no Correctness session starts and the cycle records Correctness as skipped with the reason "Claude's weekly limit was at 96%; its row says skip"

#### Scenario: An open finding waits instead of skipping
- **WHEN** Correctness still has an open finding on the ticket, its row says skip and Claude is spent
- **THEN** the next cycle pins Correctness to Opus · high and holds it until the reset

#### Scenario: A requested provider does not move on
- **WHEN** Codex is spent, the Implementer row is Opus · medium then GPT 6.1 Sol · high, and the coordinator assigns an implementer with `provider: "codex"`
- **THEN** it is pinned to GPT 6.1 Sol · high and waits for Codex's reset, and no Claude session starts

#### Scenario: A council member starts
- **WHEN** a council's Claude member is convened and the Council row is Opus · high and GPT 6.1 Sol · high
- **THEN** the member resolves the Council row at that start, on Opus · high, and records the reason

### Requirement: Suggested table on first run
A store with no saved model selection SHALL save none on open. The Models page SHALL show a suggested setup as an unsaved draft, built only from providers that are installed and signed in, and SHALL enable Save without further edits when the suggestion is valid. Saving SHALL persist the table and the verifiers exactly as shown, together or not at all. The plan SHALL NOT change the suggestion. Until the first suggestion has arrived, the page SHALL NOT be editable and Save SHALL be disabled.

- **Both providers:** the table is the mockup's: Coordinator Opus · high then GPT 6.1 Sol · high; Implementer Opus · medium then GPT 6.1 Sol · high, small work Sonnet · high then GPT 6.1 Sol · medium; Tester Sonnet · high then GPT 6.1 Sol · medium; Correctness Opus · high then wait; Regressions GPT 6.1 Sol · high then wait; PR keeper Sonnet · medium then GPT 6.1 Sol · medium; Council Opus · high and GPT 6.1 Sol · high. The verifiers are a tester, a Claude reviewer and a Codex reviewer. Each model not in the CLI's catalog is replaced by that provider's closest listed model. The guide is the starter guide.
- **One provider:** every row uses it alone, with no then choice, the Council row included. The verifiers are a tester and one reviewer on it. The guide names only it.
- **Neither:** the table is empty, the page says no signed-in CLI was found, and Save is disabled.

Refresh SHALL run detection again. While the draft is still the suggestion as offered, it SHALL follow the new detection; once the human has edited it, their edits SHALL be kept.

#### Scenario: Both signed in
- **WHEN** a fresh store is opened with both CLIs signed in and the human presses Save without editing
- **THEN** nothing was saved before the press
- **AND** the saved table and verifiers are the "both providers" suggestion, with a Council row of Opus · high and GPT 6.1 Sol · high

#### Scenario: Only one signed in
- **WHEN** a fresh store is opened with only Codex signed in
- **THEN** every row uses Codex with no then choice, the Council row too, the verifiers are a tester and one Codex reviewer, and it can be saved

#### Scenario: Before the first suggestion
- **WHEN** a fresh store is opened and detection has not finished
- **THEN** the page shows "Checking CLI…" with its controls disabled and Save disabled

#### Scenario: Neither signed in
- **WHEN** a fresh store is opened with no signed-in CLI
- **THEN** Save is disabled and the page tells the human to install and sign in to a CLI, then press Refresh

#### Scenario: Refresh after signing in
- **WHEN** the human signs in to Codex and presses Refresh while the Claude-only suggestion is untouched
- **THEN** the draft becomes the "both providers" suggestion

#### Scenario: Refresh after editing
- **WHEN** the human removes a suggested verifier and presses Refresh
- **THEN** the draft keeps their edit

### Requirement: Who runs what
The host SHALL persist, per machine, one row per job: Coordinator, Implementer, Tester, one per configured verifier keyed by its focus, optionally PR keeper, optionally Council, Assistant, optionally Job and optionally Brain compiler. Each row SHALL have a first choice (provider, model, effort), a then choice that is a model, wait (the default, saved as no then) or skip, and an optional small-work line with its own first and then. The Brain compiler row SHALL have no small-work line. The Council row SHALL have no small-work line, its order SHALL carry no meaning, and it SHALL be read as at most one choice per provider. Skip SHALL be offered only on verifier rows, on either line. A save SHALL be refused, whole, with the previous table kept, when a row of Coordinator, Implementer, Tester or Assistant is missing or doubled, two rows name one verifier or two PR keeper, Council, Job or Brain compiler rows exist, a model or effort is empty or too long, a then choice uses the same provider as its first choice, a Coordinator, Implementer, Tester, PR keeper, Council, Assistant, Job or Brain compiler line's then is skip, or the Brain compiler or Council row has a small-work line. A table saved before skip existed, before the Brain compiler row existed, or before the Council row existed, SHALL load unchanged. A table saved before the Assistant row existed SHALL load with an Assistant row copied from the Implementer row's small-work line, or its main line without one, named in the table's `copied` list until a save stores it. A table saved with a Router row SHALL load without it, and the next save SHALL drop it. Without a Job row, jobs SHALL resolve the Assistant row. The table SHALL NOT be shared through the settings repository. A save that also changes the guide or the switch threshold SHALL change all of them or none, and a save together with the review settings SHALL be checked whole before anything is written.

The table SHALL match the configured verifiers whenever it is read: a row for a verifier that is no longer configured SHALL be left out, and a configured verifier without a row SHALL use a copy of the first reviewer's row, or of the Tester row with no reviewer row, and SHALL be named in the table's `copied` list until a save stores its row.

The Assistant's conversation, issue threads and job runs SHALL resolve the Assistant row, or for job runs the Job row, when the conversation's provider session, each issue thread or each job run starts, by the same rules as an agent start. A model the user chose in the composer or a job's recipe SHALL win over the row. A row of an issue thread's or a job run's Space SHALL override this Mac's (see settings-cascade); the conversation, which belongs to no Space, SHALL resolve this Mac's row. The coordinators of Assistant work, and their workers, SHALL resolve their own rows as every project's agents do. Brain compile runs SHALL resolve the Brain compiler row, never the Job row (see "The Brain compiler's row"). Council members SHALL resolve the Council row (see "Council members resolve the Council row"). The suggested setup with both providers SHALL include a Council row of Opus · high and GPT 6.1 Sol · high, and with one provider a Council row with that provider's choice alone.

#### Scenario: A then on the same subscription
- **WHEN** the human saves Implementer with Opus · medium then Sonnet · high
- **THEN** the save is refused, saying both choices use the Claude subscription, and the previous table stays

#### Scenario: A verifier from another machine
- **WHEN** a pulled review setting adds the reviewer Security, which has no row on this machine
- **THEN** Security resolves with a copy of the first reviewer's row, the Models page notes it, and saving the page stores the row

#### Scenario: Skip on a row that is not a verifier
- **WHEN** the human saves the Implementer row as Opus · medium then skip
- **THEN** the save is refused, saying only reviews can be skipped, and the previous table stays

#### Scenario: Rows added by the upgrade
- **WHEN** a machine whose Implementer small-work line is Sonnet · high then GPT 6.1 Sol · medium starts a release with an Assistant row for the first time
- **THEN** the Assistant row is Sonnet · high then GPT 6.1 Sol · medium, the Models page notes it as copied, and there is no Job row

#### Scenario: The router never waits
- **WHEN** Claude is spent and the host loads a table saved with a Router row on Haiku · low then wait
- **THEN** the table loads without a Router row, no router run starts or waits, the human's message goes straight to the conversation, and the next save writes no Router row

#### Scenario: Jobs follow the Assistant row
- **WHEN** the table has no Job row and the Assistant row is Sonnet · medium
- **THEN** a job run whose recipe and Space name no model starts on Sonnet · medium

#### Scenario: A table from before the Brain compiler row
- **WHEN** the host loads a table saved before the Brain compiler row existed
- **THEN** it loads unchanged, with no Brain compiler row

#### Scenario: A table from before the Council row
- **WHEN** the host loads a table saved before the Council row existed
- **THEN** it loads unchanged, with no Council row, and the Models page offers one with a No model choice

#### Scenario: A Council row that skips
- **WHEN** the human saves the Council row as Opus · high then skip, or with a small-work line
- **THEN** the save is refused and the previous table stays

#### Scenario: The last rows
- **WHEN** the human opens the Models page with every optional row set
- **THEN** the table has a Council row after PR keeper, ends with Assistant, Job and Brain compiler, and has no Router or Issue assistant row
