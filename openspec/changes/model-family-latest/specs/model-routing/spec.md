## ADDED Requirements

### Requirement: Choices that follow the newest model of a family
Each provider SHALL offer one latest choice per model family, labelled by the family alone, such as "Opus · latest" or "Sol · latest", with the version it runs today shown apart in grey, such as "now Opus 5.5", when the CLI has said. Model menus SHALL group latest choices under "Follows the newest" above exact versions under "Pinned", and an exact version SHALL never move. Claude's latest choices SHALL be its CLI's aliases. A Codex latest choice SHALL be stored as `gpt-latest-<family>`, where a Codex ID's family is its last segment. The suggested table and the built-in catalog SHALL name Codex models only by latest choices, and the built-in catalog SHALL list Opus, Fable, Sonnet and Haiku for Claude.

#### Scenario: The Claude menu
- **WHEN** Claude's CLI lists `opus` resolving to `claude-opus-5-5`
- **THEN** the menu offers "Opus · latest" with "now Opus 5.5" under "Follows the newest", and "Opus 5.5 · pinned" under "Pinned"

#### Scenario: The Codex menu
- **WHEN** Codex's CLI lists `gpt-6.2-sol` and `gpt-6.1-sol`
- **THEN** the menu offers "Sol · latest" with "now" and the label of `gpt-6.2-sol` above both exact IDs

### Requirement: A Codex latest choice resolves when a turn starts
When a turn starts on a Codex latest choice, Wiffletree SHALL run the newest ID of that family in the CLI's `model/list`, comparing versions numerically, and the run SHALL record that ID. When the list has not been read, it SHALL use the ID the family last resolved to, and without one a built-in ID. A start SHALL never fail only because the list was unreadable, and the host thread SHALL never wait on the CLI for it.

#### Scenario: Newest by number
- **WHEN** the list holds `gpt-5.6-luna` and `gpt-6-luna`, and a turn starts on `gpt-latest-luna`
- **THEN** it runs `gpt-6-luna`

#### Scenario: The list is unreadable
- **WHEN** a turn starts on `gpt-latest-sol` with no list read
- **THEN** it starts on the ID Sol last resolved to, or on the built-in ID when Sol never resolved

### Requirement: Saved Codex choices move to their family's latest choice once
On its first start after this change, Wiffletree SHALL move every Codex choice of this Mac's saved table on a versioned exact ID to its family's latest choice at the same effort, and SHALL leave Claude choices unchanged. Agents already running SHALL keep their models. A Codex choice the human pins to an exact ID afterwards SHALL stay pinned.

#### Scenario: The upgrade
- **WHEN** the saved table has rows on `gpt-6.1-sol` and `gpt-6-luna` and Claude rows on `opus`
- **THEN** they become `gpt-latest-sol` and `gpt-latest-luna`, and the Claude rows stay on `opus`

#### Scenario: Pinned after the upgrade
- **WHEN** the human then saves a row on `gpt-6.2-sol` and Wiffletree restarts
- **THEN** the row stays on `gpt-6.2-sol`

## MODIFIED Requirements

### Requirement: Who runs what
The host SHALL persist, per machine, one row per job: Coordinator, Implementer, Tester, one per configured verifier keyed by its focus, optionally PR keeper, optionally Council, Assistant, optionally Job and optionally Brain compiler. Each row SHALL have a first choice (provider, model, effort), a then choice that is a model, wait (the default, saved as no then) or skip, and an optional small-work line with its own first and then. The Brain compiler row SHALL have no small-work line. The Council row SHALL have no small-work line, its order SHALL carry no meaning, and it SHALL be read as at most one choice per provider. Skip SHALL be offered only on verifier rows, on either line. A save SHALL be refused, whole, with the previous table kept, when a row of Coordinator, Implementer, Tester or Assistant is missing or doubled, two rows name one verifier or two PR keeper, Council, Job or Brain compiler rows exist, a model or effort is empty or too long, a then choice uses the same provider as its first choice, a Coordinator, Implementer, Tester, PR keeper, Council, Assistant, Job or Brain compiler line's then is skip, or the Brain compiler or Council row has a small-work line. A table saved before skip existed, before the Brain compiler row existed, or before the Council row existed, SHALL load unchanged. A table saved before the Assistant row existed SHALL load with an Assistant row copied from the Implementer row's small-work line, or its main line without one, named in the table's `copied` list until a save stores it. A table saved with a Router row SHALL load without it, and the next save SHALL drop it. Without a Job row, jobs SHALL resolve the Assistant row. The table SHALL NOT be shared through the settings repository. A save that also changes the guide or the switch threshold SHALL change all of them or none, and a save together with the review settings SHALL be checked whole before anything is written.

The table SHALL match the configured verifiers whenever it is read: a row for a verifier that is no longer configured SHALL be left out, and a configured verifier without a row SHALL use a copy of the first reviewer's row, or of the Tester row with no reviewer row, and SHALL be named in the table's `copied` list until a save stores its row.

The Assistant's conversation, issue threads and job runs SHALL resolve the Assistant row, or for job runs the Job row, when the conversation's provider session, each issue thread or each job run starts, by the same rules as an agent start. A model the user chose in the composer or a job's recipe SHALL win over the row. A row of an issue thread's or a job run's Space SHALL override this Mac's (see settings-cascade); the conversation, which belongs to no Space, SHALL resolve this Mac's row. The coordinators of Assistant work, and their workers, SHALL resolve their own rows as every project's agents do. Brain compile runs SHALL resolve the Brain compiler row, never the Job row (see "The Brain compiler's row"). Council members SHALL resolve the Council row (see "Council members resolve the Council row"). The suggested setup with both providers SHALL include a Council row of Opus · high and Sol · latest · high, and with one provider a Council row with that provider's choice alone.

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

### Requirement: Suggested table on first run
A store with no saved model selection SHALL save none on open. The Models page SHALL show a suggested setup as an unsaved draft, built only from providers that are installed and signed in, and SHALL enable Save without further edits when the suggestion is valid. Saving SHALL persist the table and the verifiers exactly as shown, together or not at all. The plan SHALL NOT change the suggestion. Until the first suggestion has arrived, the page SHALL NOT be editable and Save SHALL be disabled.

- **Both providers:** the table is the mockup's: Coordinator Opus · high then Sol · latest · high; Implementer Opus · medium then Sol · latest · high, small work Sonnet · high then Sol · latest · medium; Tester Sonnet · high then Sol · latest · medium; Correctness Opus · high then wait; Regressions Sol · latest · high then wait; PR keeper Sonnet · medium then Sol · latest · medium; Council Opus · high and Sol · latest · high. The verifiers are a tester, a Claude reviewer and a Codex reviewer. Each model not in the CLI's catalog is replaced by that provider's closest listed model. The guide is the starter guide.
- **One provider:** every row uses it alone, with no then choice, the Council row included. The verifiers are a tester and one reviewer on it. The guide names only it.
- **Neither:** the table is empty, the page says no signed-in CLI was found, and Save is disabled.

Refresh SHALL run detection again. While the draft is still the suggestion as offered, it SHALL follow the new detection; once the human has edited it, their edits SHALL be kept.

#### Scenario: Both signed in
- **WHEN** a fresh store is opened with both CLIs signed in and the human presses Save without editing
- **THEN** nothing was saved before the press
- **AND** the saved table and verifiers are the "both providers" suggestion, with a Council row of Opus · high and Sol · latest · high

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
