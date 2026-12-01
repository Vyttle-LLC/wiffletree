# councils Specification

## Purpose
TBD - created by archiving change skills-councils-methods. Update Purpose after archive.

## Requirements

### Requirement: A coordinator convenes a council on a ticket
The workspace SHALL offer `convene_council` to the project coordinator only, taking `ticket_id`, `council`, `mode` (`compare` or `rank`), `subject` and `rubric`. In `compare`, `subject.commits` SHALL be two commits, the best so far and the candidate. In `rank`, it SHALL be any two or three commits of the ticket, such as the heads of its open attempts, lettered A, B and C in the order given. The rubric SHALL be one to eight criteria of one line each. The host SHALL start each member of the council as the council skill and the Council row say, give each its duty, the rubric and the subject with the commit where the ticket's branch left its base, and return at once that the council is convened, naming each member's provider and model or why it was left out. It SHALL refuse with nothing started when the caller is not the ticket's coordinator, the council or a commit is unknown, a commit is not the ticket's, because its branch does not reach it or it is not past the commit where the branch left its base, the commits do not fit the mode, the rubric is empty, longer than eight criteria or has an empty criterion, a council is already running on the ticket, the ticket is accepted or closed, a member's text names an installed skill its provider lacks, no member is left to start, or the Council row has no choice on a member's provider, naming the reason. A member on `other` SHALL use the provider the subject's author did not use, and SHALL be refused in `rank` when the subject commits' authors used both. There SHALL be no Convene button: the human asks the coordinator in chat.

#### Scenario: Ranking two attempts
- **WHEN** the coordinator convenes Code council with `mode: "rank"` on the heads of attempts A and B and a rubric of three criteria
- **THEN** a Claude and a Codex member start, each given the two commits, the rubric and its duty, and the tool returns that the council is convened

#### Scenario: A worker convenes
- **WHEN** an implementer calls `convene_council`
- **THEN** the call is refused and no member starts

#### Scenario: Two councils at once
- **WHEN** a council is still running on a ticket and the coordinator convenes another on it
- **THEN** the call is refused, saying one council runs on a ticket at a time

#### Scenario: Every member on a provider not signed in
- **WHEN** every member of a council names Codex and Codex is signed out on this Mac
- **THEN** the call is refused, saying Codex is not signed in on this Mac, and nothing starts

#### Scenario: Second opinion on a Claude implementer's work
- **WHEN** the coordinator convenes Second opinion in `compare` on a ticket whose implementer runs on Claude
- **THEN** its one member starts on the Council row's Codex choice

### Requirement: Council members are read-only
Each member SHALL be a fresh session with detached worktrees of its own, one the host makes at each subject commit, which no other member works in and which are removed when the council ends. A member's only coordination tool SHALL be `reply_to_council`; it SHALL NOT message, assign, report, commit or push. When a member replies, the host SHALL check each of its worktrees is at its commit with no uncommitted or untracked files, ignored build output aside, and SHALL discard the reply of a member that changed one, recording the member as discarded with the reason "worktree changed during the council". A member SHALL NEVER work in a ticket's or an attempt's worktree. A council folder no saved council holds, such as one a host left when it stopped mid-convening, SHALL NOT block a later council.

#### Scenario: A member commits
- **WHEN** a member commits in one of its own worktrees and then replies, and the other members reply afterwards
- **THEN** only its reply is discarded with "worktree changed during the council", the other members' worktrees are untouched, and the result is combined from their replies

#### Scenario: A member builds the app
- **WHEN** a member builds and runs the app at the candidate commit to take screenshots, leaving only ignored build output
- **THEN** its reply is kept

### Requirement: Members reply in a fixed format
`reply_to_council` SHALL take, for each rubric criterion in order, its id, a verdict of `better`, `same` or `worse` against the best so far in `compare`, or an order naming every subject commit once by its letter in `rank`, and one line of why; in `compare`, an overall verdict; and one line of what to improve next. The host SHALL refuse a reply that misses or repeats a criterion, names a commit twice or leaves one out, or has an empty why or next, saying what is wrong, and the member SHALL answer again. A member that ends its turn without a valid reply SHALL be told once; after a second turn without one it SHALL be recorded as giving no reply. Only a reply accepted in the turn that ends excuses it: a reply given in a turn a restart interrupted does not excuse the turn that resumes it. In `rounds` mode each member SHALL reply twice, the second time given every member's first reply, and its second reply SHALL be the one combined. The format SHALL NOT change with the council skill's text.

#### Scenario: A missing criterion
- **WHEN** a member replies with verdicts for R1 and R2 of a three-criterion rubric
- **THEN** the reply is refused, naming R3, and the member answers again

#### Scenario: Rounds
- **WHEN** a council in `rounds` mode has three members and all three give a first reply
- **THEN** each is sent the other two's first replies, and the result combines their second replies

### Requirement: Replies combine by majority with dissent kept
The host SHALL combine replies when every member has replied, been skipped, been discarded or given no reply. In `compare`, each criterion's verdict SHALL be the one most members gave, a tie being `same`, and the council's overall verdict SHALL be the majority of members' overall verdicts, a tie being `same`. In `rank`, each criterion SHALL order the commits by how many members ranked each first, ties broken by first places across all criteria and then by letter; the overall order SHALL be by criteria won, then by first places across all criteria, then by letter. Every member whose verdict or first place on a criterion, or whose overall verdict, differs from the combined one SHALL be kept as dissent with its why. Every member's next SHALL be kept, those most members share first. A council with no reply to combine SHALL end with no result, saying why.

#### Scenario: Two of three better
- **WHEN** in `compare` two members judge the candidate better overall and the Codex member judges it worse on R2 with "chips now unreadable in dark theme"
- **THEN** the overall verdict is better, and the result keeps the Codex member's R2 dissent with its why

#### Scenario: A tie
- **WHEN** a two-member council splits better and worse on a criterion
- **THEN** that criterion's verdict is same

#### Scenario: A majority first place wins its criterion
- **WHEN** five members rank three attempts on a criterion, three as A, B, C and two as B, C, A
- **THEN** that criterion's order is A, B, C, and the two members who put B first are kept as dissent

#### Scenario: A tie with no majority
- **WHEN** a one-criterion rubric is ranked by three members as A, B, C, then B, C, A, then C, A, B
- **THEN** each commit has one first place on the criterion and across all criteria, so the order is A, B, C by letter

#### Scenario: Ranking
- **WHEN** in `rank` A is first on two of three criteria and B on one
- **THEN** the overall order is A then B, and the result says A ranks first on 2 of 3 criteria and keeps the member who preferred B with its why

### Requirement: Council results are kept on the ticket
Each council SHALL be stored with its ticket: the council and its version, the mode, the rubric, the subject, each member's provider, duty, profile, state and reply, and the combined result. It SHALL survive a restart; a council running at a restart SHALL keep its members' replies and resume the others. When the result is combined, the coordinator SHALL receive one message from Wiffletree with the overall verdict or order, the dissent and the next steps, which SHALL wake it. `workspace_context` with the ticket SHALL list the ticket's councils, and the Tickets panel SHALL show, for each, the members' progress while it runs and, when done, each criterion's combined verdict as ▲ better, ＝ same or ▼ worse, or each attempt's rank, with dissent under the result.

#### Scenario: A restart while members work
- **WHEN** the host restarts after one of three members has replied
- **THEN** that reply is kept, the other two finish, and the coordinator receives the combined result

#### Scenario: The result wakes the coordinator
- **WHEN** the last member of a council replies
- **THEN** the coordinator is woken with one message naming the overall verdict, the dissent and what to improve next

### Requirement: Council results never gate a ticket
No council result SHALL accept, verify, publish, merge or refuse a ticket. `accept_ticket`, `publish_ticket` and `merge_ticket` SHALL keep the one rule that the latest verification cycle passed, and SHALL NOT read council results. Every method SHALL end with the ordinary `verify_ticket` review of the commit it chose.

#### Scenario: A council that judges a commit better
- **WHEN** a council judged the candidate better on every criterion and the ticket has no passed cycle at that commit
- **THEN** `accept_ticket` is refused as for any ticket without a passed cycle

#### Scenario: A council that judges a commit worse
- **WHEN** the latest cycle passed at HEAD and a later council judged HEAD worse
- **THEN** `accept_ticket` accepts the ticket

### Requirement: A method run freezes its rubric and caps its rounds
`start_method(ticket_id, method, council, rounds, rubric)` SHALL record a method run on the ticket for Bake-off or Hill climb, and SHALL be refused for Standard, an unknown method or council, rounds outside 1 to 5, or a rubric `convene_council` would refuse. Runs SHALL be numbered per ticket, and a new run SHALL end the one before it. A run SHALL also end once its round cap's last `compare` council has ended, when its ticket keeps an attempt, when `verify_ticket` starts on its ticket, since the method has then chosen its commit, and when its ticket is accepted or closed, so no run holds its ticket's councils after its method is done. A ticket with no running method run SHALL convene any council with any rubric, except another `compare` round of a run that ended at its round cap: the same council with the same rubric, which SHALL be refused, saying the run's rounds are used. While a run is going, `convene_council` on its ticket SHALL use the run's council and rubric, which the call MAY leave out, and SHALL refuse a different council or rubric, saying that changing the rubric starts a new run. The run SHALL keep its best commit: the ticket's head when it starts, then the candidate of each `compare` council whose overall verdict is better. In a run, a `compare` council SHALL name the best commit first, and one past the run's round cap SHALL be refused. The rubric SHALL be shown on the ticket with each criterion's id and text, saying it was written by the coordinator and is frozen for the run, and SHALL need no approval. The Tickets panel SHALL show the run's method, council, round, best commit and each council's row.

#### Scenario: No method run
- **WHEN** a ticket has no running method run and the coordinator convenes Code council, then later Second opinion with another rubric
- **THEN** both councils start, each with its own rubric, and no round cap applies

#### Scenario: A hill climb round
- **WHEN** a Hill climb run with UX council and 4 rounds has best commit 3be17a0 and the round 1 council judges a41c9e2 better overall
- **THEN** a41c9e2 becomes the run's best commit and the Tickets panel shows round 1 as kept

#### Scenario: A round not better
- **WHEN** a round's council gives the overall verdict same or worse
- **THEN** the best commit stays, and the panel shows the round as not kept

#### Scenario: Changing the rubric
- **WHEN** a run is going and the coordinator convenes its council with a different rubric
- **THEN** the call is refused, saying that changing the rubric starts a new run with `start_method`

#### Scenario: Past the round cap
- **WHEN** a run with 4 rounds has had four `compare` councils and the coordinator convenes a fifth with the run's council and rubric
- **THEN** the call is refused, saying the run's rounds are used, and no member starts

#### Scenario: A run ends and later councils are free
- **WHEN** a Hill climb run is going on a ticket and the coordinator calls `verify_ticket` on its best commit, or a Bake-off run's ticket keeps attempt A
- **THEN** the run ends, saying why, and a later council on the ticket convenes with any council and rubric and belongs to no run
