# ticket-workspaces Specification

## Purpose
Coordinate a project through one project coordinator whose tickets each own a repository worktree, branch and agents.

## Requirements

### Requirement: Two-level coordination
A project SHALL have exactly one coordinator session, its project coordinator (role `project_orchestrator`). The project coordinator SHALL create tickets, assign agents to them, triage their findings, and accept or close them directly. The host SHALL NOT create sessions with role `task_orchestrator`, and the agent tool list SHALL NOT offer `create_repo_coordinator` or `archive_team`.

#### Scenario: Repository coordinator tools are gone
- **WHEN** any managed session lists its workspace tools
- **THEN** the list contains `create_ticket`, `assign_ticket`, `verify_ticket`, `triage_findings`, `accept_ticket` and `close_ticket`
- **AND** it contains neither `create_repo_coordinator` nor `archive_team`

#### Scenario: Only the project coordinator manages tickets
- **WHEN** an implementer, tester or reviewer calls `create_ticket`, `assign_ticket`, `verify_ticket`, `triage_findings`, `accept_ticket` or `close_ticket`
- **THEN** the host rejects the call without changing any ticket or session

#### Scenario: Legacy role cannot be created
- **WHEN** a client sends `CreateSession` with role `task_orchestrator`
- **THEN** the host rejects it and no session is stored

### Requirement: A ticket is a workspace
A ticket SHALL belong to one project coordinator and one repository that the project uses, and SHALL own one worktree and one branch, its own, at a time, plus those of its other open attempts until one is kept (see "A ticket may have up to three attempts"). `create_ticket` SHALL take `title`, `brief`, `repository_id`, an optional `stack_on` and an optional `base`, create the worktree and branch from the repository's base, from the `stack_on` ticket's branch tip, or from `origin/<base>` when given, and store `repository_id` on the ticket. Every agent assigned to the ticket SHALL work in its worktree, or in the worktree of the attempt it was assigned to; a council member SHALL work only in its council's worktrees. No other operation SHALL create a worktree for it except `create_attempt`, `convene_council`'s detached, read-only worktrees at the subject commits, which the council removes when it ends (see councils), and re-creating the same path from the same branch on restore. Repeating `create_ticket` with the same coordinator, repository and title SHALL return the existing ticket.

#### Scenario: One worktree per ticket
- **WHEN** a single-repository, single-ticket task (SH-1171-sized) with no added attempt runs from `create_ticket` through implementation, verification by three verifiers and `accept_ticket`
- **THEN** exactly one worktree was registered for the ticket in its repository (`git worktree list` shows the ticket's `worktree` path and no other path on its `branch`)
- **AND** the implementer's and every verifier's runtime `workdir` equals the ticket's `worktree`

#### Scenario: A council's worktrees
- **WHEN** the coordinator convenes a council on two commits of a ticket
- **THEN** the host adds, for each member, its own detached worktree at each commit, on no branch and apart from the ticket's worktree, and each member works only in its own
- **AND** once the council ends, both worktrees are removed and the ticket's worktree and branch are unchanged

#### Scenario: Repository outside the project
- **WHEN** the coordinator of project Billing, in the Vyttle Space, calls `create_ticket` with `wiffletree`, which the project does not use
- **THEN** the host rejects it with "Project Billing does not use repository wiffletree: Vyttle does not list it and it was not added to this project. A coordinator asks for it with request_repository, and the human answers in the Inbox.", and creates no worktree or branch

#### Scenario: Repeated creation is idempotent
- **WHEN** `create_ticket` is called twice with the same title, brief and repository
- **THEN** the same ticket is returned and one worktree exists

#### Scenario: Several tickets share a repository
- **WHEN** the project coordinator creates two tickets in the same repository
- **THEN** each ticket has its own worktree and branch

#### Scenario: A reviewer on a ticket whose repository left the project's Space
- **WHEN** a repository leaves the Space, or the project moves, while an open ticket works there, and a verifier starts on that ticket
- **THEN** it starts in the ticket's worktree

### Requirement: Agents report directly to the project coordinator
Every agent assigned to a ticket SHALL have the ticket's project coordinator as its parent. Reports and messages SHALL travel between an agent and the project coordinator without any intermediate coordinator session, and a blocked report SHALL wake the project coordinator, not the human; only the project coordinator SHALL place questions in the human's inbox.

#### Scenario: No relay turns
- **WHEN** an SH-1171-sized task runs end to end, from the project coordinator's `create_ticket` through implementation, verification and `accept_ticket`
- **THEN** every stored message delivered to the implementer or to a verifier, including host-generated verification messages, has the project coordinator as its sender
- **AND** every report from the implementer or a verifier is addressed to the project coordinator
- **AND** every session with a stored provider run in the project has role `project_orchestrator`, `implementer`, `tester` or `reviewer`

#### Scenario: Blocked is not escalation
- **WHEN** an implementer reports `blocked`
- **THEN** the ticket becomes blocked and the project coordinator wakes with the report
- **AND** no attention item is created for the human until the project coordinator calls `ask_user`

### Requirement: Finishing a ticket
`accept_ticket` SHALL take a ticket id and an optional one-line waiver reason. It SHALL depend on the ticket's latest verification cycle, not on the ticket's state or the kind of the last report. Every acceptance SHALL require that no cycle is running, that the latest cycle's verified commit equals the worktree's HEAD or is patch-equivalent to it, or that the waiver covers the commits past it as below, and that the ticket's ledger has no `untriaged` entries. A HEAD is patch-equivalent when the diff from its merge-base with the repository's base has the same stable patch id as the verified commit's diff from its own merge-base. When the patch id cannot be computed, only an equal commit SHALL qualify, and the refusal SHALL say why. No acceptance, with or without a waiver, SHALL be given while the ticket records a head that is not reviewed, as after the PR keeper adopted commits Wiffletree did not make (see pr-keeper), whatever the HEAD's patch id; the refusal SHALL say that the branch has commits no review has checked. Without a waiver, the latest cycle SHALL have passed. With a waiver, the latest cycle SHALL have ended `blocked` with no verifier whose latest result is `blocked` or still pending; a waiver after a passed cycle SHALL be refused, unless it covers commits no review checked. Once the ticket has started as many full reviews as the cycle cap allows, a waiver MAY cover the commits from the verified commit to HEAD when it names every one of them by a short SHA of at least 7 characters; the refusal SHALL list the short SHAs of any it does not name. Below the cap, a waiver SHALL NOT cover such commits, and they need a review. A waived acceptance SHALL record the commits it covered with the reason. A waived acceptance SHALL record the reason on the ticket and record the `ticket_accepted` event with the reason and the ids of the entries still `open`; the cycle's outcome SHALL stay `blocked` and those entries SHALL stay `open`. Accepting or closing a ticket SHALL archive the ticket's agents, keep their conversations and the branch, and remove the worktree, refusing while the worktree is locked or holds uncommitted or untracked files. `close_ticket` SHALL also refuse while any of the ticket's agents has status Working, naming that agent; once an agent has reported, a turn it is still finishing only defers removal of the worktree, for accept and close alike. Neither SHALL merge, push or publish.

#### Scenario: Commits after verification
- **WHEN** the project coordinator accepts a passed ticket whose worktree HEAD adds a commit that changes the diff after the verified commit
- **THEN** the host refuses, naming the verified and current commits

#### Scenario: Unreviewed commits at the cap
- **WHEN** a ticket has used every full review the cycle cap allows, its latest cycle passed, two commits follow the verified one, and the coordinator accepts with a waiver naming both by short SHA
- **THEN** the ticket is `accepted` and records the waiver with both commits

#### Scenario: A commit the waiver does not name
- **WHEN** at the cap the waiver names only the first of those commits
- **THEN** `accept_ticket` refuses, naming the second commit's short SHA, and the ticket stays open

#### Scenario: Below the cap
- **WHEN** the ticket may still start a full review and the coordinator accepts with a waiver naming every commit after the verified one
- **THEN** `accept_ticket` refuses, and the commits need a review

#### Scenario: Squashed after verification
- **WHEN** the implementer squashes the verified commits into one commit with the same diff and the coordinator accepts the ticket
- **THEN** the ticket is `accepted` without a new cycle

#### Scenario: Report after a passed cycle
- **WHEN** a cycle passed at HEAD, the implementer then reports `completed` after opening a PR, and the coordinator accepts the ticket after the PR merges
- **THEN** the ticket is `accepted`

#### Scenario: Untriaged findings block acceptance
- **WHEN** the latest cycle passed and the ledger still has an `untriaged` entry
- **THEN** `accept_ticket` refuses, naming the entry

#### Scenario: Accept with a waiver
- **WHEN** cycle 2 ended `blocked` at the round cap with F3 `open`, no verifier reported `blocked`, the ledger has no `untriaged` entry, and the coordinator accepts with the waiver "F3 needs a base ref the host always fetches"
- **THEN** the ticket is `accepted` with that waiver, cycle 2's outcome is still `blocked`, F3 is still `open`, and the `ticket_accepted` event names the waiver and F3

#### Scenario: Waiver refused
- **WHEN** the latest cycle ended `blocked` because a verifier reported `blocked`, or the latest cycle passed, and the coordinator accepts with a waiver
- **THEN** the host refuses and the ticket is unchanged

#### Scenario: Accepting archives the workspace
- **WHEN** the project coordinator accepts a passed ticket with a clean worktree and no agent in its turn
- **THEN** the ticket is `accepted`, its agents are archived with their conversations readable, its branch exists and its worktree path is gone

#### Scenario: Adopted commits with the same patch id
- **WHEN** the PR keeper adopted a commit that only re-indents a line, so the worktree's HEAD has the verified commit's stable patch id, and the coordinator accepts the ticket before any later review
- **THEN** the host refuses, saying the branch has commits no review has checked

### Requirement: Role instructions match the flat hierarchy
The bundled role instructions SHALL contain no repository coordinator contract. The project coordinator contract SHALL cover planning, creating tickets per repository, assigning agents with an exact model and reason (see model-routing), starting verification with `verify_ticket`, triaging every untriaged finding once with `triage_findings`, leaving `noted` findings undecided unless one should be fixed, pulling such a finding into a fix with `triage_findings` `fix_now` and sending it to the implementer, accepting with or without a waiver, and closing tickets. It SHALL state that non-blocking and pre-existing findings are `noted` and need no decision before accepting or publishing. It SHALL state the stop rule: a round with only non-blocking findings ends the loop, and so do non-blocking findings left after two or three rounds; they stay `noted`, or become follow-up or won't-fix entries when the coordinator decides so, and the coordinator never marks them `fix_now` to chase them and never starts a fresh cycle to chase them. It SHALL tell the coordinator that a ticket shipping as a PR lists its follow-up entries in the PR description. It SHALL also tell the coordinator to ask the human when a waiver would cover a product, security or data-loss decision. The implementer contract SHALL tell the implementer to fix each routed finding with the smallest change, to make only changes that are requested or clearly necessary, and to tell the coordinator in one sentence with evidence, instead of implementing it, when a finding is wrong or out of scope. The tester and reviewer contract SHALL require every finding to be reported with its severity, `path:line` location, trigger and evidence, without patches. It SHALL define blocking as breaking an acceptance criterion, breaking existing behavior or tests, or having a concrete trigger reachable in this change. A race SHALL block only with a failing test or a step-by-step trace citing `file:line`, and bugs that predate the change SHALL be `pre_existing`. The communication, implementer and tester/reviewer contracts SHALL name the project coordinator as the agent's parent and acceptor.

#### Scenario: Bundled instructions
- **WHEN** the host builds the instructions for any role
- **THEN** none of them mentions a repository coordinator, `create_repo_coordinator` or `archive_team`
- **AND** the project coordinator's instructions name `create_ticket`, `assign_ticket`, `verify_ticket`, `triage_findings`, `accept_ticket` and `close_ticket`, and state the stop rule

#### Scenario: Noted findings in the coordinator's instructions
- **WHEN** the host builds the project coordinator's instructions
- **THEN** they say that non-blocking and pre-existing findings are `noted` and need no decision before accepting or publishing, that a noted finding is pulled into a fix with `triage_findings` `fix_now` and sent to the implementer, and that a PR's description lists the ticket's follow-up entries
- **AND** they no longer tell the coordinator to triage non-blocking findings as follow-up or won't-fix before accepting

#### Scenario: Implementer may object
- **WHEN** the host builds the implementer's instructions
- **THEN** they tell it to raise a wrong or out-of-scope finding with the coordinator in one sentence with evidence, and no longer say "Do not argue"

#### Scenario: Verifier findings format
- **WHEN** the host builds the tester and reviewer instructions
- **THEN** they require severity, `path:line`, trigger and evidence for every finding, forbid patches, and define blocking

### Requirement: Removing a ticket's worktree is whole whatever its size
Removing a ticket's worktree, on accept, close, archive, a pending removal or an approved leftover removal, SHALL either remove it completely or leave it whole at its path with all its files, whatever the size of its folder, including ignored build output. The host SHALL rename the folder aside on the same filesystem, have Git forget the worktree within the usual Git time limit, and then delete the renamed folder without a time limit and without holding up other host work. If Git fails, the host SHALL rename the folder back and run the same cleanliness check removal began with; if the worktree is as clean as it was checked to be, or the check succeeds for a worktree whose uncommitted work the human chose to discard, the removal SHALL fail as before with the worktree whole, and otherwise the host SHALL complete the removal, which loses nothing the check did not allow: the worktree had no uncommitted or untracked files, or the human chose to discard them. A worktree SHALL never be left broken at its path. Once the worktree is aside, the host SHALL delete the ticket's Xcode DerivedData folders and its agents' scratch folder the same way. Every such delete SHALL be durable: the host SHALL record the folder before renaming it, retry a failed delete with backoff while it runs and at every start, never delete a folder a process still uses, and after three failed attempts tell the human's inbox once which folder failed, why and how big it is. A container VM, the Virtualization.framework process that Docker Desktop, OrbStack, Colima and Podman run, keeps open every file a container touched through a bind mount until the VM restarts. The host SHALL name such a holder "the container VM (Podman or Docker)", never by its process id and command, and SHALL never signal or restart it. When a container VM is the only holder, the reason SHALL read "the container VM (Podman or Docker) keeps files in it open until it restarts", and the host SHALL keep retrying without telling the inbox, since the delete finishes once the VM restarts. A record SHALL be cleared only once its folder is proven gone. At startup the host SHALL record any `.removing-*` folder found beside a ticket's worktree, resume every recorded delete and have Git forget registrations a cut-off removal left. The ticket's branch SHALL never be deleted.

#### Scenario: A large worktree is removed whole
- **WHEN** a ticket whose worktree holds thousands of ignored build files is closed
- **THEN** the ticket is closed, its worktree path is gone, Git no longer lists the worktree, the renamed folder is deleted and the branch remains

#### Scenario: Git fails to forget the worktree
- **WHEN** Git fails while forgetting the worktree of a ticket being closed
- **THEN** the close fails, the ticket stays open, and the worktree is registered at its path with all its files and no unsaved changes

#### Scenario: Git fails after forgetting the worktree
- **WHEN** Git forgets the worktree of a ticket being closed and then fails, for example by reaching its time limit
- **THEN** the removal completes: the ticket is closed, its worktree path is gone and the renamed folder is deleted

#### Scenario: Git is cut off partway through forgetting the worktree
- **WHEN** Git, removing the worktree of a ticket being closed, leaves its registration incomplete and then fails
- **THEN** the removal completes: the ticket is closed, its worktree path is gone, its branch remains, and the next start has Git forget the registration

#### Scenario: A stop during deletion
- **WHEN** the host starts and a ticket's renamed-aside folder is still present
- **THEN** that folder is deleted and the ticket's worktree is untouched

#### Scenario: An Xcode project's ticket is removed
- **WHEN** a ticket whose worktree Xcode built is closed
- **THEN** its DerivedData folder for the worktree's path and its scratch folder are deleted with the worktree, and DerivedData folders for other paths are kept

#### Scenario: A delete keeps failing
- **WHEN** a renamed-aside folder cannot be deleted three times
- **THEN** the human's inbox names the folder, the reason and its size once, and the host keeps retrying

#### Scenario: Only a container VM holds the folder
- **WHEN** a renamed-aside folder cannot be deleted three times because only the container VM keeps files in it open
- **THEN** Settings › Disk lists the waiting delete with the reason "the container VM (Podman or Docker) keeps files in it open until it restarts", the inbox is not told, and the host keeps retrying until the VM restarts

#### Scenario: A container VM and another process hold the folder
- **WHEN** a renamed-aside folder cannot be deleted three times because a build and the container VM keep files in it open
- **THEN** the human's inbox is told once, with the reason naming the build by its process id and command and the VM as "the container VM (Podman or Docker)"

### Requirement: Archiving can discard uncommitted work once the human confirms
When archiving a session is kept from removing its tickets' worktrees only by uncommitted or untracked files, the host SHALL answer with each such ticket's id, title, repository name and count of changed files, counting every file in an untracked folder and no ignored file, and SHALL archive, stop and remove nothing. The desktop SHALL then show a dialog titled "Discard uncommitted work?" that says "Archiving deletes these tickets' worktrees. Their uncommitted and untracked changes will be lost. Committed work stays on each branch and comes back if you restore the project.", lists each ticket as its title with "repository · N files", and offers Cancel and a destructive "Discard and archive". Cancel SHALL change nothing. "Discard and archive" SHALL send the archive again with `discard_uncommitted`, which skips only the uncommitted-work check: the host SHALL remove those worktrees with their changes, keep their branches and archive as usual, and the toast SHALL read "Archived <name>. Discarded uncommitted work in N tickets. Their branches are kept." A removal deferred to the end of an agent's turn SHALL keep the discard, across a host restart. A locked worktree SHALL refuse the archive with or without the discard, and a locked and an unclean worktree together SHALL refuse with that error and no dialog. An archive with no uncommitted work SHALL show no dialog. Closing, accepting and merging a ticket SHALL keep refusing uncommitted or untracked files; nothing but the human's archive discards.

#### Scenario: Archiving a project with uncommitted work asks first
- **WHEN** the human archives a project whose "Log checkout failures" ticket has one changed file
- **THEN** nothing is archived or stopped, and the dialog lists "Log checkout failures" with its repository and "1 file"

#### Scenario: Discard and archive
- **WHEN** the human chooses "Discard and archive" in that dialog
- **THEN** the project is archived, the ticket's worktree and its changes are gone, its branch remains, and restoring the project brings back its committed work

#### Scenario: A turn ends after a discarding archive
- **WHEN** an agent is in its turn on the ticket as the human discards and archives, writes another file, and the host restarts before the turn ends
- **THEN** the worktree is removed when the turn ends, and no one is told it was kept

#### Scenario: A locked worktree beside uncommitted work
- **WHEN** the human archives a project with one locked worktree and one with uncommitted work
- **THEN** the archive is refused naming the locked worktree, no dialog is shown and nothing is removed

### Requirement: Build output is reclaimed and builds wait for disk space
The host SHALL reclaim a ticket's build output, which is the folders `build_output::scan` finds (ecosystem defaults, `CACHEDIR.TAG` folders, the paths the repository's committed `.wiffletree/build-output` file declares, and Xcode's DerivedData folders for the worktree) and the ticket's scratch folder, and SHALL keep the worktree, its source, its uncommitted changes and every file that is not build output. It SHALL never touch a folder `scan` reports as ambiguous, a ticket with an agent in a turn, or build output a process still uses. A folder in the worktree SHALL be renamed aside beside the worktree, never inside it, and other folders beside themselves, each through the durable deletes, so the worktree stays as clean as it was. The host SHALL reclaim automatically the build output of accepted and closed tickets and of tickets with no agent turn for "Reclaim when idle for" (default 24 hours); when the build output across tickets is over the budget (default 100 GB), the least recently used idle tickets' until it is under; and when free space on the workspaces disk is under the soft floor (default 25 GB), looked at every few minutes and before every agent turn. The human SHALL be able to reclaim one ticket's build output, or all but those with an agent in a turn. Under the hard floor (default 5 GB), the build gate SHALL hold each new build, saying why, until space returns, and the human's inbox SHALL say builds wait once, until space returns. Each reclaim SHALL leave a quiet notice in the ticket's project chat. Sizes SHALL be measured off the host thread and kept for a few minutes.

#### Scenario: Reclaiming beside user work
- **WHEN** a worktree holds ignored `target/`, a changed tracked file, an untracked file and a `build/` folder Git does not ignore, and its build output is reclaimed
- **THEN** `target/` and the scratch folder are deleted, everything else is kept, and `git status` reads the same as before

#### Scenario: A build in progress
- **WHEN** a ticket's agent is in a turn, or a process has its working directory or an open file in its build output
- **THEN** its build output is kept

#### Scenario: Over the budget
- **WHEN** the build output across tickets is over the budget and no ticket is idle past the idle time
- **THEN** the least recently used tickets not in a turn are reclaimed, oldest first, until the total is under the budget

#### Scenario: Under the hard floor
- **WHEN** free space on the workspaces disk is under the hard floor and an agent starts a build
- **THEN** the build waits, printing why, the inbox says builds wait, and both clear once free space is back over the floor

### Requirement: A ticket may stack on another ticket in its repository
`create_ticket` with `stack_on` SHALL accept only a ticket of the same project and repository that is not closed, and SHALL otherwise refuse, naming the parent and why, and create nothing. The ticket SHALL record the parent as `stacked_on`, and `workspace_context` SHALL show it on the ticket's full and short entries. A stacked ticket SHALL be measured against its parent's branch: the reviewers' base and diff, the size a publish reports, and whether a later commit has the verified commit's patch. A later commit SHALL NOT count as having that patch because it has it against the repository's base. A stacked ticket SHALL record its parent's `base`, so its base once the parent has merged is the parent's. Without `stack_on`, creation and measurement SHALL be unchanged.

#### Scenario: Stacked on a reviewed ticket
- **WHEN** the coordinator creates "Child" with `stack_on` naming a ticket whose branch has two commits
- **THEN** the child's worktree starts at the parent's branch tip and its `stacked_on` is the parent's id

#### Scenario: A parent elsewhere
- **WHEN** `stack_on` names a ticket in another repository, in another project, a closed ticket or no ticket
- **THEN** creation is refused with the reason and no worktree or branch is created

#### Scenario: Reviewers see only the child's changes
- **WHEN** a verifier starts on a stacked ticket with one commit of its own
- **THEN** its base is the parent's branch tip and its diff is that one commit

#### Scenario: The parent gains a fix
- **WHEN** the parent gains a commit and the child is rebased onto it
- **THEN** the child's HEAD still has the verified commit's patch, and accepting or publishing it needs no new review

#### Scenario: Stacked on a ticket with a base
- **WHEN** the coordinator creates "Child" with `stack_on` naming a ticket created with `base` `release`
- **THEN** the child's `base` is `release`

### Requirement: A ticket may start on another branch of origin
`create_ticket` SHALL take an optional `base`: the name of a branch on the repository's `origin`, such as `Parental-controls`. The host SHALL fetch that branch into `origin/<base>` before creating anything, and SHALL refuse a name Git does not accept as a branch name and a branch the fetch does not find on `origin`, including one only the local clone has, creating nothing. `base` and `stack_on` SHALL NOT be given together. A ticket created with `base` SHALL record it, `workspace_context` SHALL show it on the ticket's full and short entries, its worktree and branch SHALL start at `origin/<base>`, and it SHALL be measured against `origin/<base>`: the reviewers' base and diff, the size a publish reports, and whether a later commit has the verified commit's patch. Repeating `create_ticket` with the same coordinator, repository and title SHALL return the existing ticket only when the `base` is the same, and SHALL otherwise be refused with "Ticket title already exists on another base". A ticket without `base` SHALL be created and measured as before.

#### Scenario: Started on a branch of origin
- **WHEN** the coordinator creates a ticket with `base` `release`, a branch on `origin` one commit past `main`
- **THEN** its worktree starts at that commit, its `base` is `release`, and `workspace_context` shows it

#### Scenario: Reviewers see only the ticket's changes
- **WHEN** a ticket created on `release` has one commit of its own
- **THEN** its diff's base is `origin/release` and the diff is that one commit

#### Scenario: A branch not on origin
- **WHEN** `base` names a branch only the local clone has, or a name such as `bad..name`
- **THEN** creation is refused, saying the branch is not on origin or is not a branch name, and no ticket is created

#### Scenario: Both a parent and a base
- **WHEN** `create_ticket` is given both `stack_on` and `base`
- **THEN** it is refused and nothing is created

#### Scenario: The same title on another base
- **WHEN** a ticket "On release" exists on `release`, and `create_ticket` is repeated with that title and `base` `main`, or with no `base`
- **THEN** it is refused with "Ticket title already exists on another base"
- **AND** repeating it with `base` `release` returns the existing ticket

### Requirement: Open-branch warnings compare only tickets on the same base
The open-branch check SHALL group a repository's open tickets by their base, `origin/<base>` for a ticket with a `base` and otherwise the repository's base, and SHALL fetch each base and compare each ticket only with that base and with the other tickets on it. Tickets on the repository's base SHALL be checked as before.

#### Scenario: A ticket on another base
- **WHEN** a repository has an open ticket on its base and one created on `release`
- **THEN** the ticket on `release` is checked against `origin/release` in a check of its own

### Requirement: Ticket workspaces in the Agents panel
The Agents panel SHALL show each open ticket of a project, and each finished ticket with an unarchived agent, as a card labelled "repository · ticket" with the repository name and ticket title, and under it the ticket's agents, and every other finished ticket on a line in its "Finished tickets" section (see work-progress). A ticket accepted with a waiver SHALL say so in the warning color, under its card's bar or directly under its line, as "Accepted with waiver · N open findings", and SHALL never be shown only as passed or accepted. There SHALL be no repository-team row or "Add repository team" action.

#### Scenario: Card shape
- **WHEN** a project has a ticket "Fix inbound calls" in repository "sagechat-sms" with an implementer and two reviewers
- **THEN** the Agents panel shows a card "sagechat-sms · Fix inbound calls" with its stage, and beneath its bar the three agents

#### Scenario: Waived ticket
- **WHEN** a project has one passed ticket, one blocked ticket and one ticket accepted with a waiver and one open entry
- **THEN** the waived ticket's line in "Finished tickets" is followed by "Accepted with waiver · 1 open finding" in the warning color, and the other tickets show no such note

#### Scenario: New ticket picks a repository
- **WHEN** the human opens New ticket for a project
- **THEN** the dialog asks for a repository the project uses, a title and a brief, and creates the ticket under that project's coordinator

### Requirement: A ticket may have up to three attempts
A ticket SHALL have one attempt, A, which is its own branch and worktree. The project coordinator MAY add attempt B, then C, with `create_attempt(ticket_id)`, each a new branch named after the ticket's branch with `-b` or `-c` and its own worktree, both from the commit the ticket started from. A ticket SHALL have at most three attempts. `create_attempt` SHALL be refused, creating nothing, at three attempts, once the ticket has a verification cycle or a pull request, for a ticket that is accepted or closed, and from any caller but the ticket's coordinator. `assign_ticket` with `attempt` SHALL start the agent in that attempt's worktree; without it, in the ticket's. Each attempt SHALL have at most one implementer. While a ticket has more than one open attempt, `verify_ticket`, `accept_ticket`, `publish_ticket` and `merge_ticket` SHALL refuse, naming `keep_attempt`.

`keep_attempt(ticket_id, attempt)` SHALL make that attempt's branch and worktree the ticket's and close every other open attempt as `close_ticket` closes a ticket: archive its agents with their conversations kept, remove its worktree and keep its branch. It SHALL refuse, changing nothing, while another open attempt's agent is Working or its worktree holds uncommitted or untracked files, naming them. It SHALL set the ticket's state to the kept attempt's last reported state. The kept attempt SHALL then be an ordinary ticket: review, acceptance and publishing SHALL work as for a ticket that never had attempts. Each attempt SHALL record its letter, branch, worktree, start commit, implementer, provider, the state of its implementer's last report, and its state, `open`, `kept` or `closed`; the record SHALL survive a restart. A ticket stored before attempts existed SHALL read as one open attempt, A.

#### Scenario: A second attempt on Codex
- **WHEN** a ticket's implementer on Claude works in attempt A and the coordinator calls `create_attempt`, then `assign_ticket` with `attempt: "B"`, `provider: "codex"` and a reason
- **THEN** attempt B has its own branch and worktree from the ticket's start commit, and a Codex implementer starts there

#### Scenario: A fourth attempt
- **WHEN** a ticket has attempts A, B and C and the coordinator calls `create_attempt`
- **THEN** the call is refused, saying a ticket has at most three attempts, and nothing is created

#### Scenario: An attempt after review started
- **WHEN** a ticket has had a verification cycle and the coordinator calls `create_attempt`
- **THEN** the call is refused and nothing is created

#### Scenario: Keeping attempt A
- **WHEN** the Code council ranked A first and the coordinator calls `keep_attempt` with A while B's implementer has reported and B's worktree is clean
- **THEN** A stays the ticket's branch and worktree, B's agents are archived, B's worktree is gone and its branch is kept, and the Tickets panel shows B as "closed · branch kept"

#### Scenario: Keeping attempt B
- **WHEN** the coordinator keeps attempt B
- **THEN** the ticket's branch and worktree become B's, and a later `publish_ticket` publishes B's branch

#### Scenario: The closed attempt reported last
- **WHEN** A's implementer reports `ready_for_testing`, then B's reports `blocked`, and the coordinator keeps A and calls `verify_ticket`
- **THEN** the ticket's state is `ready_for_testing` from A's report, and the cycle starts on A's HEAD

#### Scenario: Accepting before keeping
- **WHEN** a ticket has open attempts A and B and the coordinator calls `accept_ticket`
- **THEN** the call is refused, naming `keep_attempt`, and nothing changes

#### Scenario: An attempt still working
- **WHEN** the coordinator keeps A while B's implementer is Working
- **THEN** the call is refused, naming B's implementer, and nothing changes
