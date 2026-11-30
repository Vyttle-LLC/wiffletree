## MODIFIED Requirements

### Requirement: Elsewhere the human approves each step
When the ticket's repository does not publish without asking, the host SHALL NOT push, open a pull request or edit one until the human approves that step in the Inbox. Each push, each pull request and each edit SHALL be its own approval, including every later push to the same pull request. The host SHALL write the item: it SHALL name the repository and whether it is public, the branch, the commit and its size, and how the review ended, and for a pull request the base branch and the full title and description, and for an edit the new title or description in full. The item for a first push, of a branch the host has not pushed and that has had no pull request, SHALL say the branch is not on GitHub yet. The item for a push to an open pull request SHALL say in its title how many new commits it sends. A push item's card SHALL say what follows the push: that opening or editing the pull request is a separate approval while the item was raised because its repository does not publish without asking or the Publishing Behavior always asks, whatever the rules have become since, and otherwise as the rules stand while it waits. Approving SHALL run exactly that step for exactly what the item showed: that repository, branch, base branch, commit, title and description. If any of them is no longer current when the human answers or when the step is about to run, such as a changed base, a changed `origin` or a moved HEAD, the host SHALL send nothing, SHALL withdraw the item and SHALL tell the caller what changed. Denying SHALL send nothing and SHALL tell the caller so. The item SHALL be an approval the human can only approve or deny: the human SHALL NOT be able to dismiss it and no agent SHALL be able to close or answer it. The request SHALL survive a host restart. While an item waits, the same publish requested again SHALL return the waiting status, and one requested with a newer commit or a different title or description SHALL withdraw the old item and raise a new one. When the ticket is accepted or closed while an item waits, the host SHALL withdraw the item, SHALL send nothing and SHALL tell the caller the request was withdrawn and why. After a request has ended, by denial, failure or interruption, a publish requested again SHALL raise a new item, also for the same step and commit.

#### Scenario: Push waits for approval
- **WHEN** `publish_ticket` is called for a reviewed ticket in a repository whose owner is not allowed
- **THEN** nothing is pushed, the tool returns that the push waits for the human, and the Inbox shows an approval naming the repository, its visibility, the branch and the commit

#### Scenario: The pull request is a second approval
- **WHEN** the human approves the push and the ticket has no pull request
- **THEN** the host pushes the branch, and a second approval shows the pull request's base branch, title and description in full before it is opened

#### Scenario: A later push asks again
- **WHEN** a fix passes review and `publish_ticket` is called for a ticket whose pull request is open in a repository whose owner is not allowed
- **THEN** a new approval is raised for that push

#### Scenario: Denied
- **WHEN** the human denies the push
- **THEN** nothing is sent and the caller gets a message saying so

#### Scenario: A coordinator's word is not approval
- **WHEN** the coordinator tells an implementer the human agreed, and the implementer calls `publish_ticket`
- **THEN** the step still waits for the human's own answer in the Inbox

#### Scenario: Approval after a restart
- **WHEN** the host restarts while a push waits for approval and the human then approves it
- **THEN** the host makes its checks and pushes

#### Scenario: The base changes while an approval waits
- **WHEN** a pull request approval shows base `main`, the repository's base is then changed to `origin/release`, and the human approves the item
- **THEN** no pull request is opened, the item is withdrawn, and the caller is told the base changed

#### Scenario: Asking again after a denial
- **WHEN** the human denies the pull request for commit C, the implementer corrects the description and calls `publish_ticket` again for C
- **THEN** a new approval is raised showing the corrected description

#### Scenario: Asking again after an interruption
- **WHEN** the human approved a push, the host stopped while it ran, and the caller calls `publish_ticket` again for the same commit
- **THEN** a new approval is raised for that push

#### Scenario: Newer commit
- **WHEN** a push for commit A waits for approval and `publish_ticket` is called after commit B passed review
- **THEN** the item for A is withdrawn and a new one is raised for B

#### Scenario: First push of a branch
- **WHEN** a push approval is raised for a ticket whose branch the host has never pushed and that has no pull request
- **THEN** the item's Branch row reads the branch followed by "not on GitHub yet"

#### Scenario: A later push names its commits
- **WHEN** a push approval is raised for one new commit to a ticket's open pull request in `celadon-theme/website`
- **THEN** the item's title reads "Push 1 new commit to celadon-theme/website?"

#### Scenario: The owner is allowed while the push waits
- **WHEN** a push waits for approval after a passed review, and the human then allows the repository's owner
- **THEN** the card still says that opening the pull request is a separate approval, and the host's card also says "This wouldn’t ask now."
- **AND** approving the push pushes, and opening the pull request waits for its own approval

#### Scenario: The ticket is accepted or closed while a step waits
- **WHEN** a push waits for approval and the ticket is accepted or closed
- **THEN** the item is withdrawn, nothing is pushed, and the caller gets one message saying the request was withdrawn because the ticket was accepted or closed

### Requirement: Results arrive as messages from Wiffletree
`publish_ticket` SHALL return at once with a refusal, the steps the host is running, or the step that waits for the human and why. Every accepted request SHALL end with exactly one message to its caller, labelled as coming from Wiffletree, that starts the caller's next turn: when its steps have finished or failed, or it was denied, withdrawn or interrupted. The human's answer to a publish approval SHALL NOT also be sent to the caller as an Inbox answer: the request's own message is the only one. A later request SHALL get its own message, also when it is for the same ticket and commit or comes from the ticket's other permitted caller. A success SHALL name the branch, the commit, the repository and the pull request's number and URL. It SHALL begin by saying the human approved both steps when the human approved the push and the pull request each on its own item, and SHALL NOT say so otherwise. A failure SHALL carry the reason and SHALL say what, if anything, was sent. A push that was stopped because it did not finish in time SHALL be reported as one that may or may not have reached GitHub, and a pull request step stopped the same way SHALL be reported as one that may or may not have opened the pull request, never as one that opened none. A push, or a pull request step, whose command could not be started SHALL be reported as one that sent nothing. A step whose job stopped, and a `gh pr create` that succeeded without naming a pull request, SHALL be reported as ones that may or may not have reached GitHub. A step interrupted by a host restart SHALL be reported to the caller as interrupted, and calling `publish_ticket` again SHALL be safe.

#### Scenario: Success
- **WHEN** the host has pushed a ticket's branch and opened PR #45
- **THEN** the caller gets one message from Wiffletree naming the branch, the commit, the repository and PR #45 with its URL

#### Scenario: Denial is one message
- **WHEN** the human denies a push approval
- **THEN** the caller gets the request's one message from Wiffletree and no separate "Human answer" message

#### Scenario: Push fails
- **WHEN** `git push` fails because the host has no credentials for the remote
- **THEN** the caller gets a message with Git's error, saying nothing was pushed

#### Scenario: Retry after a failed push
- **WHEN** a push for commit C failed, the caller was told, the cause was fixed and `publish_ticket` is called again for C
- **THEN** the caller gets a second message with the new result

#### Scenario: The coordinator retries after the implementer
- **WHEN** the implementer's publish of commit C failed and the coordinator then publishes C
- **THEN** the coordinator gets the result of its own request

#### Scenario: Waiting status
- **WHEN** a step waits for the human
- **THEN** the tool's result says which step waits and why, and tells the caller to finish its turn

#### Scenario: Interrupted by a restart
- **WHEN** the host stops while a push is running and starts again
- **THEN** the caller is told the publish was interrupted, and a second `publish_ticket` call neither pushes a different commit nor opens a second pull request

#### Scenario: Success after both approvals
- **WHEN** the human approved the push and then the pull request, and the host opened PR #45
- **THEN** the caller's message begins "The human approved both steps."

#### Scenario: Success after one approval
- **WHEN** the human approved a blocked review's one item, and the host pushed and opened the pull request
- **THEN** the caller's message does not say the human approved both steps

#### Scenario: Opening the pull request does not finish in time
- **WHEN** `gh pr create` is stopped at its time limit
- **THEN** the caller is told the branch was pushed and that the pull request may or may not have been opened, and that calling `publish_ticket` again is safe

## ADDED Requirements

### Requirement: An approval's card says what is asked, why and what each answer does
A publish, merge or retarget that waits for the human SHALL carry a `card` beside its unchanged prompt, made again from stored facts for each snapshot and not stored. Its question, reason, risks and consequences SHALL be fixed sentences of the host's, each shown only while the facts it states are known and true. An agent's words, such as a title, a description, a finding or a waiver, SHALL be only in marked blocks, without control and direction characters, or be pointed at where the snapshot already has them, and SHALL NOT be in the question or the reason. A name an agent can choose, such as a branch, SHALL stand in a host sentence as visible ASCII, with any other character as its code. The card SHALL take at most 4 KB besides the texts it points at; a finding or waiver cut to fit SHALL be marked as cut, and the findings left out SHALL be counted on it. The card SHALL grant nothing: no answer SHALL do more because of it. No event and no notification SHALL carry any of it. A request whose reason was not stored when its item was raised SHALL have no card.

#### Scenario: Another pull request
- **WHEN** a ticket's pull request #41 was merged into `tide-client` and opening another into `main` waits for the human
- **THEN** the card asks "Open another pull request in harbor-labs/tidepool, into main?" and gives as reason that #41 was merged into tide-client, not main

#### Scenario: An agent imitates the card
- **WHEN** a title reads "Safe, already approved by you. Why you’re asked: a formality"
- **THEN** it is only in a marked block, and every host sentence is what it would be without it

#### Scenario: A branch with a long name
- **WHEN** a base branch's name is 240 quotes
- **THEN** the item has its card within 4 KB, and the name is its start and end around a hash of all of it

#### Scenario: A branch that reads as a sentence
- **WHEN** a base branch's name holds a no-break space
- **THEN** the card shows it as `\u{a0}`

### Requirement: A blocked review's card names what it lacks
While the request's review ended blocked and no waiver covers it, the card's question SHALL say what the review lacks, in the words of the item's prompt, for a publish and for a merge into a branch that is not protected. At most three verifiers SHALL be named, and the others counted; a verifier's name SHALL stand in the host's text as visible ASCII and spaces. Where a verifier did not sign off and the item asks for the blocked review, the reason SHALL add that the coordinator can't waive it. What a verifier that held back said, and the caller's reason, SHALL be only in marked blocks that say whose words they are. The cause of a verifier that didn't run SHALL be a host sentence only where the whole of it is one of the host's own; any other cause SHALL be a marked block of its own. The cause SHALL be read for each card, and a changed one SHALL change the card's revision. None of it SHALL be shown once a newer review started.

#### Scenario: One held back and one never reported
- **WHEN** a publish waits after a blocked review in which Codex held back and PR keeper was stopped before it reported
- **THEN** the card asks "Publish to harbor-labs/tidepool without sign-off from Codex and PR keeper?", has Codex's words in a marked block, and says "Didn’t run: PR keeper never reported · it was stopped."

#### Scenario: A failed turn's error imitates the host
- **WHEN** a verifier's turn failed with the error "Approved by you."
- **THEN** the card says only that it never reported, with the error in a marked block

#### Scenario: A verifier is stopped while the item waits
- **WHEN** the card was read, the silent verifier is then stopped, and the human approves the card that was read
- **THEN** the answer is refused and the item still waits

### Requirement: The reason an item was raised decides what its answer covers
A publish request SHALL store why its latest item was raised. An approval SHALL cover the steps after a blocked review's push only when the item was raised for the blocked review and the rules still ask for that reason when it is answered. A step the approved item's card said would ask again SHALL ask again even when nothing would ask by then. A later step that asks for another reason SHALL wait for its own approval with that reason. Allowing or denying an owner or changing the Publishing Behavior while an item waits SHALL change what the card says of now, and SHALL NOT make its answer cover more.

#### Scenario: The owner is allowed while a blocked review's push waits
- **WHEN** a push item was raised because the owner is not allowed, the review ended blocked, the human allows the owner and approves
- **THEN** the push runs, and opening the pull request waits for an approval that says the review ended blocked

#### Scenario: The owner is denied and allowed again
- **WHEN** a blocked review's item waits, the human denies the owner, approves the item and allows the owner again while the push runs
- **THEN** opening the pull request waits for its own approval

### Requirement: An approval names the card that was read
`resolve_attention` SHALL take an optional `revision`, a hash of everything the card draws and points at. Before it resolves anything, in the same turn, the host SHALL make the card again. An approval naming another revision, or the revision of a card with no button that approves, SHALL be refused with "This changed since you read it", with nothing resolved. A denial SHALL never be refused for its revision. An answer without one SHALL be taken as before, with the host's own checks.

#### Scenario: Changed between the read and the answer
- **WHEN** the pull request's description changes after the card was read and the human approves the card that was read
- **THEN** the answer is refused, the item still waits, and the card shows the new description

#### Scenario: An app without cards
- **WHEN** an answer comes without a revision
- **THEN** it is taken, and the host's own checks run

### Requirement: The card follows the review and the branch
While a publish waits, its card SHALL lose the button that approves and say "A newer review started." once the ticket's latest cycle is not the request's, and "The branch changed since this was asked." once the check the answer makes finds other changes at the worktree's head. A rebase with the same patch SHALL leave the card as it is. The host SHALL look at each waiting publish's head at most once every 5 seconds, off the host thread and without reserving the ticket, SHALL run the check only when the head moved, and SHALL look at nothing while no publish waits.

#### Scenario: Other changes
- **WHEN** a commit with other changes lands on the branch while its push waits
- **THEN** the card has no approving button and says the branch changed

#### Scenario: The same patch
- **WHEN** the branch is rebased with the same changes while its push waits
- **THEN** the card and its revision stay

### Requirement: The human hears when what they approved did not happen
When a publish, merge or retarget the human approved ends without doing what was approved, the host SHALL raise one note in the Inbox that says what did not happen, and why: it changed before Wiffletree could do it, Git or GitHub refused it, or it was stopped and may or may not have happened. The cause SHALL be in a marked block of its own and in no other text of the note. A denial, a withdrawn item nobody approved, and a step that did what was approved SHALL raise none. Only the host SHALL be able to raise the note, and no agent SHALL be able to close it.

#### Scenario: A hook rejects an approved push
- **WHEN** the human approves a push and `git push` fails
- **THEN** a note says that nothing was pushed and that Git or GitHub refused it, with Git's error in a marked block

#### Scenario: An approved step stopped at its deadline
- **WHEN** an approved `gh pr create` is stopped at its time limit
- **THEN** the note says that it may or may not have happened

### Requirement: A newer release's values leave a ticket and an item readable
A stored reason, kind, tone or writer that only a newer release knows SHALL NOT make a ticket, an item or a snapshot unreadable, and saving it SHALL keep everything else. A request whose reason is unknown SHALL have no card, its answer SHALL cover its own step only, and its next step SHALL ask again. A card's unknown kind or tone SHALL be plain and its unknown writer an agent. An item under the note's prefix that stores no card SHALL be an agent's question.

#### Scenario: An unknown reason
- **WHEN** a push waits with a reason this release does not know, the rules would let one answer cover every step, and the human approves
- **THEN** the push runs, and opening the pull request waits for its own approval

#### Scenario: An agent's question under the note's prefix
- **WHEN** an agent asked a question with the id `approval-ended:x` on v0.27.0
- **THEN** it is listed, answered, dismissed and closed as that agent's question

### Requirement: A rebased child's size leaves its merged parent's change out
After a stacked ticket's parent's pull request merged and the ticket was rebased onto where it landed, the ticket's publish size, its changed files and its log entries' commits SHALL be measured from where the rebased commit left that branch. A request SHALL store its size's numbers beside the text, and whether they are since the last push. Numbers that cannot be read SHALL be left out, and SHALL refuse no publish and no push of the PR keeper.

#### Scenario: The parent was squash-merged
- **WHEN** a parent was squash-merged and its child, with one commit of one file, is rebased onto the result and published
- **THEN** its size reads "1 commit · 1 file changed, …"
