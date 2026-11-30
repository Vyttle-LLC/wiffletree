## ADDED Requirements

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

## MODIFIED Requirements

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
