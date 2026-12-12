# ticket-merging Specification

## Purpose
Lets the project coordinator have the host merge a ticket's pull request with `merge_ticket`, only into a branch that is not protected, in an allowed owner's repository, at the reviewed head with GitHub read again at the time of the merge; a merge waits for running checks, asks the human after a blocked review, accepts the ticket and retargets the tickets stacked on it.

## Requirements

### Requirement: The coordinator merges a ticket's pull request with merge_ticket
The host SHALL offer one tool, `merge_ticket`, taking a ticket id and an optional one-line `waived` reason. The host itself SHALL run the merge; the tool SHALL NOT take a pull request, a branch, a base or a method. It SHALL be accepted only from the project coordinator that owns the ticket. An implementer, a tester, a reviewer, the PR keeper and an agent of another ticket SHALL be refused.

#### Scenario: The implementer asks
- **WHEN** a ticket's implementer calls `merge_ticket`
- **THEN** it is refused, saying only the project coordinator can merge a ticket, and nothing is merged

### Requirement: The host never merges into a protected branch
The host SHALL refuse `merge_ticket`, merging nothing, when the base of the ticket's pull request on GitHub is protected (see protected-branches). No Inbox answer, waiver or instruction SHALL override this refusal, and the host SHALL raise no Inbox item for it. The host SHALL read GitHub's default branch, branch protection and rulesets for that base at the time of each merge, and SHALL refuse the merge when any of those reads fails.

#### Scenario: Into main
- **WHEN** the coordinator calls `merge_ticket` for the ticket "Spaces into main", whose pull request opens into `main`, the default branch
- **THEN** it is refused, saying `main` is protected and only the human merges into it, no Inbox item is raised, and nothing is merged

#### Scenario: A branch a ruleset protects
- **WHEN** a ticket's pull request opens into `release/2026.11`, which no entry matches and a GitHub ruleset protects
- **THEN** it is refused, naming the ruleset

#### Scenario: GitHub cannot be read
- **WHEN** the read of the base's rulesets fails
- **THEN** it is refused, saying GitHub could not be read, and nothing is merged

### Requirement: The checks before a merge
Before merging or asking the human, the host SHALL refuse `merge_ticket` unless all of these hold: the ticket is open, has a pull request the watcher recorded as open and has no merge request running or waiting; the ticket could be accepted by the same code `accept_ticket` uses, with the same `waived` reason or, after a blocked cycle without one, with the reason the merge would record (see "The merge accepts the ticket") standing in for it; the repository publishes without asking (see repository-owners); the pull request, read again from GitHub, still opens into the base the watcher recorded, which is the ticket's base however the pull request was retargeted; its base is not protected; its head is the commit the host last pushed for the ticket and the worktree's HEAD, and is the reviewed commit or a patch-equivalent one, as `publish_ticket` checks; it is not a draft; GitHub reports it mergeable, with no conflict and not blocked, or has not yet worked out whether it is; and its checks have not failed. A pull request with no checks at all SHALL be merged on Wiffletree's own review alone. A pull request behind its base SHALL NOT be refused for that. A refusal SHALL say why and SHALL merge nothing. No answer from the human SHALL override these checks.

#### Scenario: An owner that is not allowed
- **WHEN** the coordinator merges a ticket in `celadon-theme/website` and `celadon-theme` is not allowed
- **THEN** it is refused, saying the owner is not allowed and the human merges there

#### Scenario: A head that is not reviewed
- **WHEN** the pull request's head is `5f2e7a0` and the reviewed commit is `c81f04d` with another patch
- **THEN** it is refused, naming both, and saying to verify again

#### Scenario: A conflict
- **WHEN** GitHub reports that the pull request conflicts with its base
- **THEN** it is refused, saying to resolve the conflict and publish again

#### Scenario: Failed checks
- **WHEN** the pull request's checks failed
- **THEN** it is refused, saying the checks failed

#### Scenario: No checks
- **WHEN** the pull request has no checks at all, its review passed at its head and every other check holds
- **THEN** it is merged

#### Scenario: Acceptance would be refused
- **WHEN** the ticket's ledger has untriaged F6
- **THEN** it is refused, naming F6, and nothing is merged

#### Scenario: A blocked review without a waiver
- **WHEN** the ticket's latest cycle ended blocked, every verifier checked, nothing is untriaged, and the coordinator calls `merge_ticket` without `waived`
- **THEN** it is not refused for the missing waiver, and it waits for the human's approval

#### Scenario: Behind its base
- **WHEN** the pull request is behind `feature/spaces` with no conflict and passing checks after a passed review
- **THEN** it is merged

### Requirement: A merge waits for running checks
When every check holds except that the pull request's checks are still running, or GitHub has not yet worked out whether it is mergeable, the host SHALL record a waiting merge on the ticket with its head, and SHALL decide it again after each PR watcher pass of the repository. It SHALL merge once the checks have passed, GitHub reports the pull request mergeable and every check still holds. It SHALL end the request, merging nothing, and tell the coordinator once, when the checks fail, the pull request closes or merges otherwise, a conflict appears, the base becomes protected, a new verification cycle starts, or the head becomes a commit the host did not push with the same change. When the host itself pushes a new head with the same change, such as the PR keeper's rebase, a request that needs no approval SHALL follow that head and wait for its checks. A request that needs the human's approval SHALL end on any change of head, before or after the human answered, withdrawing its Inbox item, and the coordinator SHALL be told to call `merge_ticket` again. Accepting or closing the ticket SHALL withdraw it.

#### Scenario: Checks pass later
- **WHEN** the coordinator merges a ticket whose checks are running, and the next pass finds them passed
- **THEN** the pull request is merged at its head, the ticket is accepted, and the coordinator gets one message saying so

#### Scenario: Mergeability not yet known
- **WHEN** the coordinator merges a ticket whose checks passed while GitHub reports its mergeability as unknown, and the next pass reports it mergeable
- **THEN** nothing is refused, the request waits, and the next pass merges it

#### Scenario: Checks fail later
- **WHEN** a waiting merge's checks fail
- **THEN** nothing is merged, the request ends, and the coordinator is told once

#### Scenario: The keeper rebases while it waits
- **WHEN** the PR keeper pushes a rebase with the same change while a merge waits
- **THEN** the request waits for the new head's checks and merges that head

#### Scenario: The keeper rebases an approved merge
- **WHEN** the human approved a merge after a blocked review at `c81f04d`, it waits for checks, and the PR keeper pushes `d07e2b1` with the same change
- **THEN** nothing is merged, the request ends, and the coordinator is told to call `merge_ticket` again

#### Scenario: The keeper rebases before the human answers
- **WHEN** a merge after a blocked review waits for the human's approval and the PR keeper pushes a head with the same change
- **THEN** the Inbox item is withdrawn, nothing is merged, and the coordinator is told to call `merge_ticket` again

### Requirement: A merge after a blocked review always asks the human
A merge SHALL run without asking only when the ticket's latest verification cycle passed and the request needs no waiver. When the latest cycle ended blocked, whether or not the coordinator passed `waived`, and when the head stands on a waiver of commits no review checked, the host SHALL merge nothing until the human approves one Inbox item. The item SHALL name the repository and whether it is public, the branches and that the base is not protected, the merge method and head, the review with how it ended and its verifiers, the waiver's reason if given, and the findings still open. The host SHALL make every check again when the human approves and immediately before it merges; when one fails, it SHALL merge nothing and tell the coordinator. Approval SHALL cover that head only. When the checks are still running after the approval, the merge SHALL wait for them without asking again. This SHALL apply in every repository, including an allowed owner's after a waived blocked review, which publishes without asking.

#### Scenario: A waived blocked review
- **WHEN** the ticket's latest cycle ended blocked with F4 open, every verifier checked, nothing is untriaged, and the coordinator calls `merge_ticket` with `waived` in an allowed owner's repository
- **THEN** nothing is merged, one Inbox item asks whether to merge although the review ended blocked, showing the waiver's reason and F4, and the tool answers that it waits for the human

#### Scenario: The human approves
- **WHEN** the human approves that item and the head, checks and base are unchanged
- **THEN** the pull request is merged at that head and the ticket is accepted with the waiver

#### Scenario: The head moved before the answer
- **WHEN** the human approves after the pull request's head moved
- **THEN** nothing is merged and the coordinator is told to verify and merge again

#### Scenario: The human denies
- **WHEN** the human denies the item
- **THEN** nothing is merged, and the coordinator gets one message saying so

### Requirement: Only the host creates merge approvals
Only the host SHALL be able to create an Inbox item that is drawn or handled as a merge approval. An agent's request to raise an Inbox item under the identifier prefix the host uses for merge approvals SHALL be refused, and no item SHALL be created. The host SHALL merge on an approval only when the answered item is the one recorded for the ticket's waiting merge request, and SHALL take the ticket and the head from that stored request.

#### Scenario: A coordinator tries to create a merge approval
- **WHEN** the coordinator asks the human with an operation id under the merge prefix
- **THEN** it is refused and no item is created

### Requirement: The merge method follows GitHub
The host SHALL merge with the first of squash, merge commit and rebase that GitHub reports the repository allows, read at the time of the merge, with `gh pr merge <number> --<method> --match-head-commit <head>` and GitHub's default title and message. It SHALL NOT pass `--auto`, `--admin` or `--delete-branch`.

#### Scenario: Squash allowed
- **WHEN** a repository allows squash and merge commits
- **THEN** the merge is a squash, pinned to the checked head

#### Scenario: Only merge commits
- **WHEN** a repository allows only merge commits
- **THEN** the merge is a merge commit

#### Scenario: The head moves at the last moment
- **WHEN** the head moves between the last check and the merge
- **THEN** GitHub refuses the merge, nothing is merged, and the coordinator is told

### Requirement: The merge accepts the ticket
After GitHub merges the pull request, the host SHALL record the pull request as merged, with its merge commit and that the host merged it, and SHALL accept the ticket by the code `accept_ticket` uses, with the coordinator's `waived` reason, or, after a blocked review without one, the reason "Merged after a blocked review with the human's approval". When acceptance fails after the merge, the ticket SHALL stay open and the coordinator SHALL be told that the pull request merged and why the ticket was not accepted. A pull request the human merges on GitHub SHALL be handled as before (see pr-watch).

#### Scenario: Accepted
- **WHEN** the host merges a passed ticket's pull request #180
- **THEN** the ticket is accepted, its agents are archived, its worktree is removed and its branch is kept

#### Scenario: Acceptance fails after the merge
- **WHEN** an untracked file appears in the worktree between the checks and the merge
- **THEN** the pull request is merged, the ticket stays open, and the coordinator is told it merged and why it was not accepted

### Requirement: Stacked tickets follow a merge the host made
After the host merges a ticket, for each open ticket stacked on it whose pull request is open into the merged ticket's branch, the host SHALL change that pull request's base on GitHub to the merged pull request's base, and SHALL send nothing for one GitHub already retargeted. The result SHALL name each child and say whether the PR keeper will rebase it. A child with no pull request SHALL be left as it is. The host SHALL NOT delete the merged branch.

#### Scenario: A stacked child
- **WHEN** the host merges "Space storage" into `feature/spaces`, and "Space tracker", stacked on it, has pull request #181 open into `wiffletree/space-storage`
- **THEN** #181's base becomes `feature/spaces`, and the result names "Space tracker"

#### Scenario: GitHub deleted the branch
- **WHEN** the repository deletes merged branches and GitHub already moved #181 to `feature/spaces`
- **THEN** no base change is sent

### Requirement: Merge results reach the coordinator from Wiffletree
The tool SHALL answer at once that the pull request merged, that it waits for checks, that it waits for the human, or why it was refused. The outcome of a waiting request SHALL reach the coordinator as one message from Wiffletree. A merged result SHALL name the ticket, the pull request, the base, the method, the head and the merge commit, say whether the ticket was accepted, and name each stacked child retargeted. Messages SHALL carry no pull request title, description or comment text.

#### Scenario: Merged at once
- **WHEN** the host merges #180 into `feature/spaces` with squash at `7c41a09`
- **THEN** the coordinator's result names #180, `feature/spaces`, squash, `7c41a09` and the merge commit, and says the ticket was accepted

### Requirement: A merge interrupted by a restart is finished or ended
When the host starts with a merge that was running when it stopped, or whose `gh pr merge` stopped at its time limit, it SHALL read the pull request: merged at the recorded head SHALL be finished as a merge the host made; still open SHALL end the request with nothing more sent, and the coordinator SHALL be told once to call `merge_ticket` again. A waiting merge SHALL survive a restart.

#### Scenario: Stopped while merging
- **WHEN** the host stops after `gh pr merge` was sent and starts again, and GitHub reports the pull request merged at the recorded head
- **THEN** the ticket is accepted and the coordinator gets the merged result once

### Requirement: The coordinator is told when to merge
The bundled coordinator instructions SHALL say that it merges a ticket's pull request into a branch that is not protected with `merge_ticket` once the ticket's review passed and its pull request is published; that the merge accepts the ticket; that a merge after a blocked review always waits for the human; and that only the human merges into a protected branch, including a feature branch into the default branch. The communication contract SHALL say that agents never merge a pull request from their shell.

#### Scenario: Coordinator instructions
- **WHEN** the host builds the coordinator's instructions with every skill at stock
- **THEN** they name `merge_ticket` and say only the human merges into a protected branch

### Requirement: The coordinator marks a pull request ready or held
The host SHALL offer one tool, `mark_ticket`, listed for and accepted only from the project coordinator that owns the ticket, with which it marks the ticket's pull request ready or held or withdraws the mark. The call SHALL give the number, head and base the host recorded and SHALL be refused on any other. Ready SHALL be refused, naming the rule, unless the pull request is open, is not a draft, is in no merge queue, opens into a base known to be protected with the repository's protection read from GitHub, has its latest review standing on its head, has successful checks, a known and clean merge state and no unresolved thread, has no unmerged stacked parent and no publish, change of base, merge or keeper try under way, and was itself read and saved less than 10 minutes ago with its repository's last check working. Held SHALL need a one-line reason and 1 to 8 lifts, each a watched pull request's merge, a passed re-check of one of the coordinator's own open tickets or at most one hand check, and SHALL be refused for a lift that already happened. A mark SHALL approve and merge nothing. Its reason SHALL be in no event, message, notification or log, and a refusal SHALL tell nothing of another project's ticket but whether the named pull request merged, was closed or is watched.

#### Scenario: An implementer marks its ticket
- **WHEN** a ticket's implementer calls `mark_ticket`
- **THEN** it is refused, and the ticket has no mark

#### Scenario: Ready while checks run
- **WHEN** the coordinator marks a pull request ready whose checks have not finished
- **THEN** it is refused, naming rule 5 and the checks

#### Scenario: Waiting for a merge that happened
- **WHEN** the coordinator holds a pull request until another merges, which has merged
- **THEN** it is refused, and told to give a re-check that contains the merge

### Requirement: A mark looks again
A mark SHALL become look again when the pull request's head or base changes, a review ends, its number changes, it ends, its ticket moves to another coordinator, or a lift happens or no longer can, and SHALL stay so until the coordinator marks it again or withdraws it. The host SHALL record a change of the ticket's own facts in the save that changes them. It SHALL wake the ticket's coordinator, unless archived, once per cause, over a restart and a full queue. A ready mark's new head that is its only untold cause SHALL instead wake when it first meets every other rule, or after 60 minutes. When a pull request into a protected base first meets every other rule and has no mark, the host SHALL wake the coordinator once per head. When a look was told, or the mark withdrawn, while a rule failed, the host SHALL wake the coordinator once more when the head meets every other rule, at most once per mark and head, over a restart and a full queue; a wake told while every rule holds SHALL owe no other, and a new mark SHALL end what was owed.

#### Scenario: The keeper rebases a ready pull request
- **WHEN** the PR keeper pushes a rebase of a pull request marked ready, and its checks pass
- **THEN** it looks again from the rebase on, and its coordinator gets one message once the checks pass

#### Scenario: A lift happens while checks run
- **WHEN** what a hold waits for happens while its pull request's checks run, and they then pass
- **THEN** its coordinator gets one message about the lift, and one when every other rule holds

#### Scenario: Withdrawn while checks run
- **WHEN** the coordinator withdraws a mark while the checks run, and they pass, fail and pass again
- **THEN** it gets one message, the first time every other rule holds

#### Scenario: The old head returns
- **WHEN** the head moves and then returns to the marked one
- **THEN** the mark still looks again

### Requirement: A hold waits for the human's hand check
A hand check SHALL be one line of 1 to 200 characters with a reason's refused characters. When it is a hold's only lift, the host SHALL ask the human in the Inbox, in the save that sets the mark and past any parent project, in its own words with the text escaped in the prompt and kept raw beside it, offering "It works" and "A problem". With other lifts it SHALL NOT ask. Only the human, at the host or from a device at Control, SHALL answer or dismiss it; no agent SHALL raise, close, answer or escalate it. Any answer SHALL make the mark look again and wake its coordinator once with the answer quoted, and a dismissal SHALL do so saying "dismissed, not answered". Neither SHALL approve, merge or mark anything or count as a message from the human. Whatever else makes the mark look again, a new mark, a withdrawal and archiving the coordinator SHALL withdraw the question, in the same write, after which an answer SHALL be refused. The host SHALL ask again only for a new hold. The text SHALL be in no event, message, notification or log.

A host or client of v0.27.0 SHALL be able to read everything about marks and hand checks in tickets, snapshots and Inbox items, and SHALL see a hold with a hand check as held or look again, never as lifted or ready. After such a host saved or settled any of them, a later host SHALL withdraw each question no mark asks, make a hold that lost its hand check look again and wake its coordinator, and take an answer for the human's only when the host sent it on as the human's message. A lift or cause a host doesn't know SHALL be kept, SHALL count as held or look again, and SHALL make nothing unreadable. An Inbox item without a hand check SHALL be an ordinary question whatever its id.

#### Scenario: A step back to v0.27.0 and forward
- **WHEN** v0.27.0 saves a ticket whose hand check waits, and a later host starts on that store
- **THEN** the question is withdrawn, the mark looks again, and its coordinator gets one message

#### Scenario: An agent closed it on v0.27.0
- **WHEN** a coordinator closes the question on v0.27.0 with "It works"
- **THEN** a later host tells it that the hand check can no longer happen, and not that the human answered

#### Scenario: The human answers
- **WHEN** the human answers "It works" to a hold's hand check
- **THEN** the mark looks again, and its coordinator gets one message quoting the answer; nothing is ready until it says so

#### Scenario: The human dismisses it
- **WHEN** the human dismisses the question
- **THEN** the mark looks again, and its coordinator is told once that it was dismissed, not answered

#### Scenario: The head moves first
- **WHEN** the head moves while the question waits
- **THEN** it is withdrawn in the same write, and an answer is refused as stale

#### Scenario: It waits for a merge too
- **WHEN** a hold waits for a merge and a hand check
- **THEN** nothing is asked until the coordinator holds again for the hand check alone

### Requirement: The host answers whether a pull request waits for the human
The snapshot SHALL list each unarchived project's open pull request that opens into a protected base, whose base's protection is not known, or that has a mark, accepted and closed tickets included, with one answer: look again; held; unknown, when its read or the repository's protection is not known; not yet, with the first rule that fails; not said; or ready. No answer SHALL be ready when a fact a rule needs is missing. `merge_ticket` SHALL be refused while the mark is held or look again, at each check up to just before the merge is sent, and a hold SHALL withdraw a merge that waits.

#### Scenario: A read that was not saved
- **WHEN** a pull request marked ready has no read time
- **THEN** its answer is unknown

#### Scenario: A held stacked pull request
- **WHEN** the coordinator calls `merge_ticket` for a held pull request into a branch that is not protected
- **THEN** it is refused with the reason, and nothing is merged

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
