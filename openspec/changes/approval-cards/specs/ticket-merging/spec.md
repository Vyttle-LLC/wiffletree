## ADDED Requirements

### Requirement: A waiting merge's card says what the merge does
A merge that waits for the human SHALL carry a card under the rules of `ticket-publishing`: the question, why it asks, the open findings, the waiver, GitHub's checks as last read for this request, and what merging does, with each stacked pull request it moves. Once its base is protected the card SHALL have no button that merges and SHALL offer the pull request on GitHub instead, which answers nothing. An approval that names another revision SHALL be refused. An approved merge that then does not merge SHALL leave the human a note.

#### Scenario: The base becomes protected while it waits
- **WHEN** a merge into `release` waits and `release` becomes protected
- **THEN** the card asks nothing but says "Only you can merge #214 now", and approving the card that was read before is refused

#### Scenario: GitHub refuses an approved merge
- **WHEN** the human approves a merge and `gh pr merge` fails
- **THEN** a note says that nothing was merged and that Git or GitHub refused it
