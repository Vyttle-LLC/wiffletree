## MODIFIED Requirements

### Requirement: A blocked review without a waiver needs the human's approval
When the ticket's latest verification cycle ended blocked and the request carries no waiver of the coordinator's, the host SHALL NOT push or open a pull request without the human's approval in the Inbox, in every repository, including an allowed owner's. The item SHALL name what is missing, SHALL show each verifier that held back with its `blocked_on` as its own words and each verifier that didn't run with its cause (see ticket-verification), SHALL show the caller's `reason` as its own words, and SHALL list every open finding, which is every finding in the ticket's ledger that is neither fixed nor settled as follow-up or won't-fix, with its id, severity, verifier, location and summary. In an allowed owner's repository there SHALL be one such approval for the commit, naming everything that would be sent, and approving it SHALL run the commit's steps without a further item. Elsewhere the notice and the findings SHALL appear on each step's approval. The approval SHALL cover that commit only.

#### Scenario: Blocked review in an allowed owner's repository
- **WHEN** `publish_ticket` is called with a `reason` and without `waived` for a ticket in an allowed owner's repository whose latest cycle ended blocked with open blocking findings F4 and F6
- **THEN** nothing is sent, and the Inbox shows one approval titled "Publish with 2 blocking findings open?", showing the reason and listing F4 and F6 with their severity, location and summary

#### Scenario: Approved despite the blocked review
- **WHEN** the human approves that item for a ticket with no pull request
- **THEN** the host pushes the branch and opens the pull request without a second item

#### Scenario: Blocked review where the owner is not allowed
- **WHEN** `publish_ticket` is called for such a ticket in a repository whose owner is not allowed
- **THEN** the push approval and the pull request approval each show the held-back and didn't-run verifiers and list the open findings

#### Scenario: A verifier could not check
- **WHEN** the blocked cycle includes a verifier that reported it could not verify
- **THEN** the item names that verifier under "Held back", not as having passed or failed

#### Scenario: A verifier held back
- **WHEN** the blocked cycle's Codex verifier reported blocked on "Wants the CI plan" and no blocking finding is open
- **THEN** the item is titled "Publish without sign-off from Codex?", its "Held back" row shows "Wants the CI plan" as Codex's own words, and its note says Wiffletree asks because a verifier didn't sign off, so the coordinator can't waive it

#### Scenario: A verifier didn't run
- **WHEN** the blocked cycle's Codex verifier never reported
- **THEN** its "Didn't run" row, styled as an error, says Codex never reported, with the cause the host knows

#### Scenario: The next commit
- **WHEN** a later commit's cycle also ends blocked and `publish_ticket` is called without `waived`
- **THEN** the human is asked again for that commit

## ADDED Requirements

### Requirement: The caller says why the human is asked
`publish_ticket` SHALL take `reason`: one line of at most 300 characters saying why the human should decide. It SHALL be required when the ticket's latest cycle ended blocked and no waiver, given or recorded, covers it, so the request will wait for the human because of the review; without it the call SHALL be refused, saying why, and nothing is sent. In every other case a `reason` SHALL be refused, so it never shows where no one reads it. The request SHALL record it, and the approval SHALL show it in a "Why you" row as the caller's own words, the coordinator's or the implementer's.

#### Scenario: No reason after a blocked review
- **WHEN** `publish_ticket` is called without `waived` or `reason` after a blocked cycle
- **THEN** it is refused, saying a reason is required because the human decides, and nothing is sent

#### Scenario: A reason after a passed review
- **WHEN** `publish_ticket` is called with `reason` after a passed cycle
- **THEN** it is refused, saying a reason is only for a publish the human decides after a blocked review
