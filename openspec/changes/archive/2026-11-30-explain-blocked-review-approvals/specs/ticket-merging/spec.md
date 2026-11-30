## ADDED Requirements

### Requirement: The coordinator says why the human is asked to merge
`merge_ticket` SHALL take `reason`: one line of at most 300 characters saying why the human should decide. It SHALL be required when the ticket's latest cycle ended blocked and the coordinator gave no `waived`; without it the call SHALL be refused, saying why, and nothing is merged. In every other case a `reason` SHALL be refused. The request SHALL record it, and the merge approval SHALL show it in a "Why you" row as the coordinator's own words. After a blocked review the approval's title SHALL name what is missing, as the publish approval's does, such as "Merge PR #180 into feature/spaces with 1 blocking finding open?", and SHALL show held-back and didn't-run verifiers as the publish approval does.

#### Scenario: No reason after a blocked review
- **WHEN** the coordinator calls `merge_ticket` without `waived` or `reason` after a blocked cycle
- **THEN** it is refused, saying a reason is required because the human decides, and nothing is merged

#### Scenario: A reason with a waiver
- **WHEN** the coordinator calls `merge_ticket` with `waived` and `reason` after a blocked cycle
- **THEN** it is refused, saying the waiver already says why

#### Scenario: The card
- **WHEN** the coordinator calls `merge_ticket` with `reason` "CI is green and F4 is docs only" after a blocked cycle with one blocking finding open
- **THEN** the approval is titled "Merge PR #180 into feature/spaces with 1 blocking finding open?" and its "Why you" row shows the reason as the coordinator's own words
