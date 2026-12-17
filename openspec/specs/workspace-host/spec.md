# workspace-host Specification

## Purpose
Provide durable, provider-independent project, ticket and agent ownership and message routing in a headless Rust host.

## Requirements

### Requirement: Enforced hierarchy
The host SHALL allow projects without repositories, require each project to belong to one Space, require each ticket to reference a repository its project uses, and require workers to belong to the project coordinator of the same project and to work on one of its tickets. Multiple tickets SHALL share a repository. Every session SHALL have one owner: a project, a Space, a wiki or the install. A project's coordinator SHALL have no parent, or the Assistant as its parent when its project is an Assistant work item. A session owned by a Space, a wiki or the install SHALL have no parent session and no ticket; one owned by a Space SHALL have no worktree, one owned by a wiki SHALL work only in a worktree of that wiki's repository clone, and the one owned by the install SHALL work in `<data folder>/assistant/workspace/`. No session owned by a Space or a wiki SHALL be offered the coordination tools (`create_ticket`, `assign_ticket`, `send_message`, `report`, `schedule` and the others). Only the roles this requirement names SHALL run outside projects: issue threads and job runs, each owned by one Space, a job run also belonging to its job; brain compile sessions, each owned by the wiki it compiles; and the Assistant, the one session owned by the install, which SHALL be offered only the Assistant's tools (see assistant) and none of the coordination tools. The host SHALL NOT create a project record to hold sessions that are not project work.

#### Scenario: Invalid worker owner
- **WHEN** a worker is created under a session from another project, or a repository coordinator is created
- **THEN** the host rejects creation without persisting a partial assignment

#### Scenario: A project without a Space
- **WHEN** a project is created without a Space
- **THEN** the host puts it in the Space last used for a new project, and rejects the creation when no Space exists

#### Scenario: A worker outside a project
- **WHEN** a command creates an implementer owned by a Space
- **THEN** the host rejects creation without persisting anything

#### Scenario: A thread is not a worker
- **WHEN** an issue thread tries to call `create_ticket` or `report`
- **THEN** the tool is not offered to it, and no ticket or report is created

#### Scenario: The Assistant is not a coordinator
- **WHEN** the Assistant tries to call `create_ticket` or `assign_ticket`
- **THEN** the tool is not offered to it; it acts on work only through `start_work`, `message_work` and the other work tools

#### Scenario: A worker under the Assistant
- **WHEN** a command creates an implementer whose parent is the Assistant
- **THEN** the host rejects creation without persisting anything

#### Scenario: A compile session
- **WHEN** a volunteer Mac that won the claim starts a compile run of the wiki in `Sage-Social/wiffletree-storage`, which the Sage and Sage Watch Spaces share
- **THEN** the session is owned by that wiki, belongs to no project or Space, works in a worktree of that repository's clone, and is offered only `queue_conflict` and `finish_compile` among workspace tools

### Requirement: Durable ordered messages
The host SHALL persist bounded messages before acknowledging queue acceptance, deduplicate stable IDs, reject changed payloads under an existing ID, preserve recipient ordering, paginate transcripts and distinguish queued, delivered, acknowledged and completed receipts.

#### Scenario: Restart and duplicate send
- **WHEN** the host restarts after accepting a message and that message is submitted again
- **THEN** exactly one local record remains and its receipt remains observable

### Requirement: Recovery and attention
The host SHALL retain pending attention bound to the originating operation and allow one terminal answer. Worker blocked state SHALL remain independent from attention. Working sessions SHALL recover as disconnected, with ambiguous accepted work held for reconciliation.

#### Scenario: Replayed approval response
- **WHEN** a resolved request receives another answer after restart
- **THEN** the stale answer is rejected and the original resolution is preserved

### Requirement: Portable local command boundary
The host SHALL expose versioned bounded commands over JSON-lines and build without GPUI. It SHALL serve them on standard input for scripts and on its private Unix socket for clients, where each connection begins with a handshake. Database ownership SHALL be exclusive per store.

#### Scenario: Competing host
- **WHEN** another process attempts to open an already owned store
- **THEN** it fails visibly instead of becoming a competing writer

#### Scenario: A script on standard input
- **WHEN** a script writes a version-1 `Snapshot` request to `wiffletree-host --data-dir <dir>` without a handshake
- **THEN** the host answers it as before

### Requirement: The coordinator receives the model configuration
`workspace_context` SHALL give the project coordinator `model_selection`, read fresh on each call: the revision; the switch threshold; each row of the Who runs what table with its job, its main and small lines, and what each line would use right now, as a profile, whether it would wait and the reason; the configured verifiers; the review levels, each with its name, its kind, the focuses of its verifiers and its note on when to use it; the round and cycle caps; and the guide as `notes`. Workers SHALL NOT receive it.

#### Scenario: Configuration edit reaches a running coordinator
- **WHEN** the human changes the Tester row while the project coordinator is idle
- **THEN** its next `workspace_context` call shows the new row and its right-now pick, with the new revision

#### Scenario: Right now follows the limits
- **WHEN** Claude's weekly window reaches 96% and the threshold is 95
- **THEN** the next `workspace_context` shows the Implementer row's right-now pick on its then choice, with the reason

#### Scenario: Review levels reach the coordinator
- **WHEN** the levels are "Full", a full review that runs Tests, Correctness and Regressions, and "Light", a re-check that runs Correctness, and the project coordinator calls `workspace_context`
- **THEN** `model_selection.review_levels` lists both in that order, each with its name, kind, verifiers and note

#### Scenario: A level edit reaches a running coordinator
- **WHEN** the human adds the level "Docs" while the project coordinator is idle
- **THEN** its next `workspace_context` call lists "Docs"

#### Scenario: Workers do not receive the levels
- **WHEN** an implementer calls `workspace_context`
- **THEN** the result has no `model_selection`

### Requirement: No turn limits
The host SHALL NOT limit how many turns run at once, in a project or across the host, and SHALL NOT pause a project or stop a turn because of how many turns it has run. A session with due input SHALL start a turn unless it is paused, disconnected, held, already in a turn, waiting for its ticket's worktree, or a verifier whose round has not been admitted. Sessions that cannot start SHALL NOT keep the scheduler from reaching those that can, however many messages they have queued. A stored project that still records a turn limit SHALL load, and the value SHALL be ignored and not reported.

#### Scenario: Many workers at once
- **WHEN** nine workers across two projects each have due input and nothing holds them
- **THEN** all nine turns start in the same scheduling pass

#### Scenario: Long-running project keeps going
- **WHEN** a project's sessions have run 150 turns since the human last stepped in
- **THEN** the project stays live and its next due turn starts

#### Scenario: Old store
- **WHEN** a stored project's data contains `"turn_limit": 4`
- **THEN** the project loads, and neither `workspace_context` nor the snapshot reports a turn limit

#### Scenario: Paused coordinator with a long queue
- **WHEN** the project coordinator is paused with 101 queued messages and a worker in the same project has due input
- **THEN** the scheduler reaches the worker in the same pass

### Requirement: Check-ins keep parents informed
The host SHALL tell a session's parent about long or repetitive work, and SHALL never pause or stop work for it. Each check-in SHALL be a durable message from the session to its parent whose body starts with `[check-in]`, names the session, its ticket if any, and recent activity, and says how to stop it with `stop_agents`, or, for the coordinator of Assistant work, with `pause_work` or `stop_work`. A check-in SHALL wake the parent, also while the session's ticket is being verified, and SHALL NOT count as a report or a verdict.
- **Time:** when a turn has run 30 minutes, and every 30 minutes after while it runs, the parent SHALL receive a check-in naming the elapsed time, the last provider event and the latest step.
- **Turn count:** when a session with a parent starts its Nth turn since its parent last sent it a message, where N is the `checkin_child_turns` setting, and at every further multiple of N, the parent SHALL receive a check-in naming the turn count, when the parent last messaged it, and the start of the session's last reply. For the coordinator of Assistant work, the Assistant's `message_work` SHALL count as its parent's message.
- **Human:** a project coordinator without a parent SHALL raise a human inbox item instead of a message: for its own 30-minute turns, cleared when a newer one is raised or the turn ends; and when it starts its Mth turn since the human last stepped in anywhere in the project, where M is the `checkin_human_turns` setting, and at every further multiple of M, cleared when the human next steps in or a newer one is raised. The human steps in by sending any session of the project a message, answering or resolving any of its inbox items, including permission requests, or retrying any of its sessions' input. The Assistant's own long turns SHALL be shown as assistant says, with no inbox item.
A host restart SHALL clear open time check-ins, and the human's turn count SHALL start again from zero.

#### Scenario: Thirty-minute check-in
- **WHEN** a tester's turn has run 30 minutes
- **THEN** its parent receives a `[check-in]` message naming the tester, its ticket, "30 minutes" and its latest step, and the turn keeps running

#### Scenario: Twenty-five turns without the parent
- **WHEN** `checkin_child_turns` is 25 and an implementer starts its 25th turn since its parent last messaged it
- **THEN** its parent receives one `[check-in]` naming the implementer, its ticket and "25 turns", and the turn runs
- **AND** the 26th turn sends no check-in, and the 50th sends another

#### Scenario: Parent message resets the count
- **WHEN** `checkin_child_turns` is 25, an implementer has run 24 turns, its parent sends it a message, and it runs 24 more
- **THEN** its parent has received no turn-count check-in

#### Scenario: Coordinator runs 100 turns without the human
- **WHEN** `checkin_human_turns` is 100 and the coordinator of a project the human started starts its 100th turn since the human last stepped in
- **THEN** the human's inbox gains one item naming the coordinator and the turn count, the project stays live and the turn runs
- **AND** the item stays open after that turn ends, and the human's next message to the coordinator clears it

#### Scenario: A coordinator of Assistant work runs long
- **WHEN** the coordinator of an Assistant work item has run a turn for 30 minutes
- **THEN** the Assistant receives the `[check-in]`, and the human's inbox gains nothing

#### Scenario: Turn-count check-in during a round
- **WHEN** `checkin_child_turns` is 25 and a verifier starts its 25th turn without a message from its parent while its ticket's cycle is running
- **THEN** the project coordinator wakes with the check-in, and the ticket's state and verification record are unchanged

### Requirement: Check-in thresholds are host settings
The shared folder's `settings/check-ins.json` SHALL hold `checkin_child_turns` and `checkin_human_turns` (see settings-repository). With no file, or a file without them, the host SHALL use 25 and 100. A `set_check_ins` command SHALL save both; it SHALL refuse a child threshold outside 5–500 or a human threshold outside 10–1000, keeping the saved values, and SHALL keep other settings and unknown fields. A saved change, made on this machine or pulled from another, SHALL apply from the next turn that starts, without a restart.

#### Scenario: Settings saved before this change
- **WHEN** `settings.json` has a workspace folder and verification but no check-in thresholds, and Wiffletree starts after an update
- **THEN** the host reads 25 and 100, and the verification setting is unchanged

#### Scenario: Lower child threshold
- **WHEN** the human saves `checkin_child_turns` 10 and an implementer then starts its 10th turn since its parent last messaged it
- **THEN** its parent receives a turn-count check-in naming "10 turns"

#### Scenario: Out of range
- **WHEN** `set_check_ins` is called with a child threshold of 4 or a human threshold of 1001
- **THEN** it is refused and the saved thresholds stay in effect

#### Scenario: Pulled from another machine
- **WHEN** a pass pulls `checkin_child_turns` 50 saved on another machine
- **THEN** the next turn that starts on this machine uses 50

### Requirement: Host messages come from Wiffletree
Messages the host sends without a sender, such as a verification round's or cycle's result, a kept-worktree notice, a migration notice, a PR watcher message or the brief a coordinator's `create_project` hands the new coordinator, SHALL be labelled as coming from Wiffletree: the recipient's turn input SHALL name the sender "Wiffletree", or "Wiffletree PR watcher" for the PR watcher, and the conversation view SHALL show them as Wiffletree notices. Messages the human sends, including answers to inbox items, SHALL keep the human label.

#### Scenario: Verification result
- **WHEN** a verification cycle ends and the coordinator's next turn includes its result
- **THEN** that message's sender reads "Wiffletree", not "human", and the chat shows it as a Wiffletree notice

#### Scenario: A project brief
- **WHEN** a coordinator's `create_project` delivers its brief to the new coordinator
- **THEN** that message's sender reads "Wiffletree", not "human"

#### Scenario: The human's message
- **WHEN** the human sends the coordinator a message
- **THEN** its sender still reads "human" and the chat shows it as the human's

### Requirement: A running turn shows as working
A session whose turn is running SHALL show the status `working` in the snapshot and in `workspace_context`, even after it reported `blocked`, `failed`, `ready_for_testing` or `completed` during that turn. The reported status SHALL still be stored and SHALL show once the turn ends. After a host restart, no turn SHALL show as running until one starts.

#### Scenario: Blocked report mid-turn
- **WHEN** an implementer reports `blocked` and keeps working in the same turn
- **THEN** the sidebar and `workspace_context` show it as working, and `workspace_context` lists its `blocked` report
- **AND** when the turn ends it shows as blocked

### Requirement: A report during a running turn does not move the ticket yet
A ticket whose state a report set outside a verification cycle (`blocked`, `failed`, `completed`, `passed` or `ready_for_testing`) SHALL keep showing the state it had before that report, in the snapshot, in `workspace_context` and on its progress bar, while the reporter's turn is running. When that turn ends, the ticket SHALL show the state of the turn's last such report. The reported state SHALL be stored at once and is what ticket operations such as `verify_ticket` check; if an operation or another report moves the ticket before the turn ends, the ticket SHALL show that new state. Reports routed by a running verification cycle are unaffected. After a host restart no turn counts as running, so the stored state shows.

#### Scenario: Blocked report mid-turn on a passed ticket
- **WHEN** an implementer reports `blocked` on a ticket that passed verification and keeps working in the same turn
- **THEN** the snapshot and `workspace_context` show the ticket as `passed` and its bar is not blocked
- **AND** when the turn ends they show it as `blocked`

#### Scenario: A later report in the same turn
- **WHEN** the implementer then reports `completed` before the turn ends
- **THEN** the ticket shows `completed` once the turn ends, never `blocked`

#### Scenario: Restart
- **WHEN** the host restarts after a mid-turn `blocked` report
- **THEN** the ticket shows `blocked`

### Requirement: A message to a session in a turn is queued behind it
The `send_message` tool result SHALL read `queued_behind_turn` and carry `recipient_turn_started_at` whenever the recipient's turn is running, whatever status the recipient reported during it. A paused or disconnected recipient SHALL still read `queued_while_held`.

#### Scenario: Recipient reported blocked mid-turn
- **WHEN** a worker reports `blocked`, keeps working, and its coordinator sends it a message
- **THEN** the result is `queued_behind_turn` with the time the worker's turn started

### Requirement: Questions waiting are counted
The host SHALL count, for each session, the `blocked` reports it sent to its parent that have not been answered, and SHALL give that count in the snapshot and as `questions_waiting` on each live (not archived) agent's `team` entry of `workspace_context`. A report SHALL count as answered once a message its parent sent after it has been delivered to the session by the start of a turn; an answer that is only queued SHALL leave it waiting. The host's own report that a session's turn is held SHALL NOT count. The count SHALL be read from stored messages, SHALL be the same after a host restart, and SHALL NOT change the session's status or its ticket's state.

#### Scenario: Blocked report mid-turn
- **WHEN** an implementer reports `blocked` and keeps working in the same turn
- **THEN** the snapshot and `workspace_context` show it as working with one question waiting
- **AND** when the turn ends unanswered they show it as blocked with one question waiting

#### Scenario: Answer queued, then delivered
- **WHEN** the coordinator answers a blocked implementer and the implementer's next turn has not started
- **THEN** the question still counts as waiting
- **AND** once that turn starts with the answer, it no longer counts

#### Scenario: Two reports
- **WHEN** an implementer has sent two `blocked` reports and its coordinator has answered neither
- **THEN** the snapshot and `workspace_context` both count two, also after a host restart

#### Scenario: Held turn
- **WHEN** a reviewer's turn is held because its provider is disabled, and the host reports that to the coordinator
- **THEN** the reviewer has no question waiting

#### Scenario: Answer sent between two reports
- **WHEN** an implementer reports `blocked`, its coordinator answers, and it reports `blocked` again before a turn takes the answer
- **THEN** the turn that takes the answer leaves one question waiting

### Requirement: A quit stops running turns
The host SHALL offer a shutdown that cancels every running turn, looks afresh at what each running turn has started, stops every process group recorded for any agent under the confirmation rule, and returns only once each of those turns' provider process groups has been stopped, as at any turn's end, or a bounded wait has passed. The host SHALL run it when the human chooses Stop agents and quit, when the human chooses to restart the host now, when launchd stops it, when a desktop that started it as a child exits, and, for the host on standard input, when its input closes. Closing the desktop app while the human chose to keep agents running SHALL NOT run it. A run SHALL be recorded as finished only after its process group has been stopped; a turn still running when the wait ends SHALL stay unfinished, and a group still running then SHALL stay recorded as running, so the next start handles both. Each group the shutdown stops SHALL be recorded with the reason `quit`.

#### Scenario: Quit during a turn
- **WHEN** the human chooses Stop agents and quit while a provider is mid-turn
- **THEN** the provider's process group no longer runs when the shutdown returns
- **AND** the run is finished with the quit as its error and its input is held for a retry

#### Scenario: Quit with no turn running
- **WHEN** the host is shut down while no turn runs and no agent has a process recorded
- **THEN** the shutdown returns without waiting

#### Scenario: Quit while an agent's process runs
- **WHEN** the host is shut down while an agent between turns has a process it started still running
- **THEN** that process no longer runs when the shutdown returns
- **AND** its group is recorded as stopped with the reason `quit`

#### Scenario: Keep them running
- **WHEN** the human quits the app and chooses Keep them running while a provider is mid-turn
- **THEN** the turn continues and its process group still runs after the app has exited

### Requirement: No turn starts beside a leftover process
While the provider process group of one of a session's finished runs is still recorded as running and still runs, the host SHALL start no turn for that session. It SHALL hold the turn as other held turns are, with the reason naming the process id, and SHALL check again without waiting for another event. When the group no longer runs, the host SHALL settle its note itself and start the turn. The host SHALL settle a leftover-process note once it sees its group gone whether or not the session has a turn due, and SHALL look again without waiting for another event while a note is open, so no note keeps saying a process runs after it exited. When the human dismisses the note, the hold SHALL end and the group SHALL no longer be recorded as running. A run an earlier version finished without its process having been seen to end, marked interrupted or finished by a quit, SHALL be carried into the record when the store is opened, so it holds its session the same way; once its group no longer runs it SHALL be dropped and never looked at again, since process ids are reused. Only a provider's own process group SHALL hold a session: a process group the agent started with its tools SHALL never hold the agent's turns, whether or not the host could confirm it.

#### Scenario: Retry while the process runs
- **WHEN** an interrupted session is retried while the provider process group recorded for its interrupted run still runs
- **THEN** no turn starts and the session shows as blocked with a reason naming the process id

#### Scenario: The process exits
- **WHEN** that process group exits
- **THEN** the host settles the note and starts the session's turn

#### Scenario: Run an earlier version marked interrupted
- **WHEN** a session has a finished, interrupted run with no note whose process group still runs, and input is queued for it
- **THEN** no turn starts, one inbox note names the session and the process id, and the turn starts once the group exits

#### Scenario: Process id reused later
- **WHEN** a run's process id is given to another process after its group was dropped from the record
- **THEN** the session is not held and no note is raised

#### Scenario: The human dismisses the note
- **WHEN** the human dismisses the note because the process is not the agent's
- **THEN** the session's turn starts

#### Scenario: The process exits while no turn is due
- **WHEN** the process group a note names exits while its session is disconnected with its input held
- **THEN** the host settles the note without the session being retried
#### Scenario: The agent's own process keeps running
- **WHEN** an agent's turn left a process running and a message arrives for the agent
- **THEN** its next turn starts while that process runs

### Requirement: The retry note names a process stopped at startup
When startup stopped an interrupted run's leftover process, the note an agent gets for that run, on a retry of its input or on its first turn after the restart, SHALL say that the process kept running after the host stopped and when it was stopped, so the agent checks the worktree for work done after the turn's last recorded step.

#### Scenario: Retry after a leftover was stopped
- **WHEN** an agent retries the input of a run whose leftover process startup stopped
- **THEN** its prompt names the run and says its process was stopped at startup, with the time

#### Scenario: Retry with no leftover
- **WHEN** an agent retries the input of an interrupted run whose process had already exited
- **THEN** its prompt names the run and says nothing about a stopped process

### Requirement: A queued compaction runs before waiting input
A session's queued compaction SHALL start as soon as a turn for that session could start: the session is not in a turn, not paused, not disconnected and not archived, it has no held input, its project is live, its provider is enabled, and no leftover provider process holds it. It SHALL NOT need due input, and the ticket's worktree and verification round SHALL NOT delay it. While a session has a request, queued or running, the host SHALL NOT start a turn for it by any path, and its waiting messages SHALL stay queued; the first turn after the compaction settles SHALL take them. A verification round with such a verifier SHALL wait whole, as it does for a paused verifier, and SHALL be admitted once the compaction has settled; a verifier whose turn is held anyway SHALL be held in its round as it is without a request. A request that cannot start SHALL stay queued and SHALL remain cancellable. A request SHALL NOT change how a turn that cannot start is held: a session whose turn is held, such as one whose provider is disabled, SHALL be blocked and reported to its parent as it is without a request. A queued request SHALL survive a host restart unchanged.

#### Scenario: Idle agent
- **WHEN** a person asks to compact an idle Claude agent with a provider session
- **THEN** the compaction starts without waiting for a message

#### Scenario: Requested mid-turn with a message waiting
- **WHEN** a person asks to compact an agent while its turn is running, and its coordinator then sends it a message
- **THEN** when the turn ends the compaction runs first
- **AND** the coordinator's message is delivered by the turn that starts after the compaction settles

#### Scenario: Verifier with a round waiting
- **WHEN** a paused Claude verifier has a queued request and its round-2 message waiting, and it is resumed
- **THEN** the compaction runs first and no verifier of that round starts a turn while it runs
- **AND** the round is admitted after the compaction settles, and the verifier's turn takes the round message

#### Scenario: The turn fails
- **WHEN** the turn a request waits on ends with an error and the session becomes interrupted
- **THEN** the request stays queued and no compaction runs
- **AND** when the session is resumed with its held input retried, the compaction runs before that turn

#### Scenario: Paused agent
- **WHEN** a person asks to compact an agent that is paused
- **THEN** the request is stored as queued and runs when the agent is resumed

#### Scenario: Disabled provider with a request and a message waiting
- **WHEN** an agent whose provider is disabled has a queued request and a message waiting
- **THEN** no compaction and no turn starts, the agent is blocked with the reason, and its parent is told once
- **AND** when the provider is enabled again the compaction runs first and the turn takes the message

#### Scenario: Restart while queued
- **WHEN** the host restarts while an agent has a queued request
- **THEN** the request is still queued with its instructions, and nothing ran during startup

### Requirement: A compaction is not a turn
The host SHALL run a Claude agent's compaction by resuming its Claude session with a prompt that is exactly `/compact`, or `/compact` followed by a space and the instructions, without the wrapper every turn's messages get and without attachments. It SHALL run a Codex agent's compaction through Codex's app-server, with no prompt at all. For either provider the run SHALL deliver no message and change no message's receipt, SHALL add no reply to the conversation, SHALL send the session's parent no message, SHALL NOT count toward a turn-count check-in for a parent or the human, and SHALL raise no time check-in. It SHALL NOT count as the session's latest turn: what the next turn is told about a turn its parent stopped or a restart interrupted, and the steps and plan shown for the session's latest turn, SHALL be the same as if no compaction had run. The session's stored status SHALL be the same after the compaction as before it. A compaction that has started SHALL NOT be interrupted by a pause or a stop of the session or its project; the pause or stop SHALL still take effect for turns.

#### Scenario: Bare command
- **WHEN** a compaction runs with the instructions "the failing test names"
- **THEN** Claude's input is exactly `/compact the failing test names`

#### Scenario: Parent stays asleep
- **WHEN** a worker's compaction succeeds
- **THEN** its parent receives no message and is not woken

#### Scenario: Check-in count
- **WHEN** `checkin_child_turns` is 25 and an implementer has run 24 turns and one compaction since its parent last messaged it
- **THEN** its parent has received no turn-count check-in, and the next turn is counted as the 25th

#### Scenario: Stopped by its parent, then compacted
- **WHEN** a request is queued mid-turn, the agent's parent stops that turn and later resumes the agent, and the compaction runs before the next turn
- **THEN** that turn's prompt still says the parent stopped the previous turn, with its reason

#### Scenario: Blocked agent
- **WHEN** an agent whose status is blocked is compacted
- **THEN** its status is blocked afterwards and its questions waiting are unchanged

#### Scenario: Paused while compacting
- **WHEN** a person pauses an agent whose compaction is running and which has a message waiting
- **THEN** the compaction finishes, the agent is paused, and the message stays queued

#### Scenario: Codex agent's parent stays asleep
- **WHEN** a Codex worker's compaction succeeds
- **THEN** its parent receives no message, no reply is added to its conversation, and the run counts toward no check-in

### Requirement: Compaction outcome comes from the provider's status record
The host SHALL decide a Claude agent's compaction's outcome from the status record Claude streams, not from the process's exit code or the result record's error flag. A `compact_result` of `success` SHALL be **compacted**, with the token counts before and after taken from the compaction boundary record when it is present. A `compact_result` of `failed` whose error starts with "Not enough messages to compact" SHALL be **nothing to compact**. Every other ending, including a missing status record, a nonzero exit and a process that could not start, SHALL be **failed**, with the provider's own reason when it gave one. When a process ended without a status record, the reason SHALL be what the run ended with held to one line of at most 200 characters, ended with "…" when it was cut, and the run SHALL keep the whole of it. A Codex agent's compaction SHALL be decided from its turn's completion notification, as its own requirement says. For either provider the host SHALL store the last outcome and its reason on the session's runtime, clear the request, and clear the stored outcome when a `DismissCompaction` command or a new request arrives. A compaction that is running when the host stops, by a shutdown or a crash, SHALL be settled as **interrupted**, at shutdown or at the next startup, through the handling every run gets. A shutdown SHALL cancel a running compaction and wait for its provider process group to be stopped as it does for a running turn, and SHALL record the run as finished only once the group is stopped; a compaction still running when the wait ends SHALL stay unfinished for the next start. At startup an unfinished compaction run SHALL be handled like any unfinished run, under the rule that confirms every recorded group before it is signalled: the host SHALL stop its process group only while a member it recorded for that group, matched by process id and start time, is still alive in it, whether or not that member is the group's leader, and SHALL otherwise signal nothing and raise the leftover-process note, which holds the session's turns and compactions until the group exits or the note is dismissed. An interrupted compaction SHALL leave the session's stored status and its waiting messages as they were, SHALL hold no input and SHALL need no resume. It SHALL NOT be run again by the host and SHALL NOT be reported as compacted or as unchanged, and the host SHALL NOT tell the session's next turn that a turn was interrupted.

#### Scenario: Success
- **WHEN** the stream has `"compact_result":"success"` and a boundary record with `pre_tokens` 812000 and `post_tokens` 5000
- **THEN** the outcome is compacted with those two figures and the request is cleared

#### Scenario: Nothing to compact
- **WHEN** the stream has `"compact_result":"failed"` with `"compact_error":"Not enough messages to compact."`, exit code 0 and `is_error` false
- **THEN** the outcome is nothing to compact, with that text as its reason

#### Scenario: Failure with exit code 0
- **WHEN** the stream has `"compact_result":"failed"` with another error and the process exits 0
- **THEN** the outcome is failed, with that error as its reason

#### Scenario: No status record
- **WHEN** the process exits without streaming a `compact_result`
- **THEN** the outcome is failed

#### Scenario: Quit while compacting
- **WHEN** the host shuts down while an agent's compaction is running and the agent has a message waiting
- **THEN** the compaction's process group no longer runs when the shutdown returns, the outcome is interrupted, the request is cleared, and the agent's status is what it was
- **AND** when the host starts again no compaction runs, and the agent's next turn takes the waiting message with a prompt that names no interrupted turn

#### Scenario: Crash while compacting
- **WHEN** the host starts with an unfinished compaction run whose provider process still runs with its recorded start time, and the agent has a message waiting
- **THEN** the process group is stopped, the compaction is settled as interrupted and is not run again, and the agent's status is what it was
- **AND** the agent's next turn takes the waiting message

#### Scenario: Crash while compacting, process not confirmed
- **WHEN** the host starts with an unfinished compaction run whose process id now belongs to a process with a different start time, and the agent has a message waiting
- **THEN** that process receives no signal, the compaction is settled as interrupted, and one inbox note names the agent and the process id
- **AND** no turn and no compaction starts for the agent while that process group runs, and its turn starts once the note is dismissed

### Requirement: Compaction usage is recorded in the ledger
The host SHALL record a Claude agent's compaction's tokens in the usage ledger from the result record's `modelUsage`, because that record's `usage` is zero for a compaction. This requirement SHALL apply to Claude agents only; a Codex agent's compaction is recorded from its session record, as its own requirement says. `modelUsage` counts the session's whole life, by model, so the host SHALL keep the latest reading from every Claude result record, a turn's included, with the run that took it, and SHALL record for a compaction only what each model's counts rose by since the reading before it: one request per model whose counts rose, attributed to the agent and its coordinator like any other request. A reading SHALL be that baseline only when the session's run immediately before the compaction took it. A run that was stopped, interrupted or ended without a result record reports no totals, while the provider still counts its requests and the ledger already holds them, so a compaction that follows such a run SHALL record no request. `modelUsage` follows Claude's convention, in which `inputTokens` excludes tokens read from or written to the cache, so the recorded input SHALL be their sum, as for a turn's request. When the session has no such baseline, or a count went down, the host SHALL record no request rather than count the session's earlier turns again; the compaction's own reading SHALL still become the latest. A reading and the requests recorded from it SHALL be stored together or not at all. The session totals the record reports, its cost included, SHALL be kept with the run as reported. A compaction with no `modelUsage` SHALL record no request. Usage reports SHALL count these requests in their existing totals and SHALL NOT report them separately. Turns SHALL keep recording usage as before, and a turn's reading SHALL add no request.

#### Scenario: Tokens from modelUsage
- **WHEN** a compaction's result record has zero `usage` and a `modelUsage` entry that exceeds the session's last reading by `inputTokens` 1,502, `cacheReadInputTokens` 811,900, `cacheCreationInputTokens` 0 and `outputTokens` 2,960
- **THEN** the ledger gains one request for that agent and model with input 813,402, cache read 811,900, cache write 0 and output 2,960
- **AND** the agent's and its coordinator's totals in the usage report rise by them

#### Scenario: Earlier turns are not counted again
- **WHEN** an agent has run three turns, whose requests are in the ledger, and is then compacted
- **THEN** the compaction's request holds only what `modelUsage` rose by since the third turn's result record

#### Scenario: No earlier reading
- **WHEN** a compaction's result record is the first reading the host has for the session
- **THEN** the ledger gains no request, and the reading is kept for the next one

#### Scenario: The run before it reported no totals
- **WHEN** an agent's turn is cut off after its requests were recorded, and a compaction runs before its next turn
- **THEN** the ledger gains no request for that compaction, so the cut-off turn is not counted twice
- **AND** a compaction that follows the agent's next finished turn records only its own tokens

#### Scenario: The request cannot be stored
- **WHEN** storing a compaction's request fails
- **THEN** the session's reading has not moved, and recording the same result record again stores both

#### Scenario: Nothing spent
- **WHEN** a compaction ends as nothing to compact with `modelUsage` empty or unchanged
- **THEN** the ledger gains no request

### Requirement: Projects have one manual order
The host SHALL store one flat order of projects that contains every project exactly once, and SHALL return projects in that order, topmost first, in every snapshot. A new project SHALL be placed at the top. The order SHALL be kept in the store, so it is the same after a restart and for every client. A store from before this order existed SHALL open with its projects newest first, as they were listed until then, and with nothing else changed.

#### Scenario: A new project lands at the top
- **WHEN** the order is "Calls", "Billing" and a project "Alerts" is created
- **THEN** a snapshot lists "Alerts", "Calls", "Billing"

#### Scenario: The order survives a restart
- **WHEN** projects are moved into the order "Billing", "Alerts", "Calls" and the host restarts
- **THEN** a snapshot lists "Billing", "Alerts", "Calls"

#### Scenario: An existing store opens newest first
- **WHEN** a store from before the order existed holds "Calls", then "Billing", then "Alerts", created in that sequence
- **THEN** it opens listing "Alerts", "Billing", "Calls", and every project, session, ticket and message is as it was

### Requirement: Moving projects in the order
The host SHALL offer one command that moves one or more projects to just before a named project, or to the end of the order when none is named. The moved projects SHALL end up next to each other in the relative order they had before the move, and every other project SHALL keep its relative order. The host SHALL refuse a move that lists no project, lists a project twice, names a project that does not exist, or names one of the moved projects as the place to move before; a refused move SHALL leave the order unchanged.

#### Scenario: One project moves up
- **WHEN** the order is A, B, C, D and D is moved before B
- **THEN** the order is A, D, B, C

#### Scenario: A block moves and keeps its own order
- **WHEN** the order is A, B, C, D, E and the projects D and B are moved before A
- **THEN** the order is B, D, A, C, E

#### Scenario: A move to the end
- **WHEN** the order is A, B, C and A is moved with no project to move before
- **THEN** the order is B, C, A

#### Scenario: An unknown project is refused
- **WHEN** a move lists a project that does not exist, or names one as the place to move before
- **THEN** the host refuses it and the order is unchanged

### Requirement: A person can ask to compact an agent's context
The host SHALL accept a `CompactContext` command naming a session and optional instructions on what to keep, and SHALL store it as that session's one compaction request, in state `queued`, in the session's persisted runtime. It SHALL refuse the command, with the reason and without storing anything, when the session has no provider session yet, when it is archived, when it already has a request, or when it names a Codex agent and carries instructions, because Codex's compact request has no field for them. A Codex agent's request SHALL be stored without instructions. A Claude agent's instructions SHALL be trimmed, SHALL have line breaks replaced by spaces, SHALL be absent when empty and SHALL be refused beyond 1,000 characters. A `CancelCompaction` command SHALL remove a `queued` request and SHALL be refused once the request is `running`. The workspace tools offered to agents SHALL NOT include any way to request, cancel or run a compaction.

#### Scenario: Codex agent
- **WHEN** `CompactContext` names a Codex agent that has a provider session, with no instructions
- **THEN** the agent has one queued request with no instructions

#### Scenario: Codex agent with instructions
- **WHEN** `CompactContext` names a Codex agent with the instructions "the failing test names"
- **THEN** it is refused, saying Codex chooses what the summary keeps, and the agent has no request

#### Scenario: No provider session yet
- **WHEN** `CompactContext` names a Claude or a Codex agent that has not run a turn
- **THEN** it is refused, saying it is available after the agent's first turn

#### Scenario: Second request
- **WHEN** `CompactContext` names an agent that already has a queued request
- **THEN** it is refused and the first request keeps its instructions

#### Scenario: Cancel before it starts
- **WHEN** `CancelCompaction` names an agent whose request is queued behind its running turn
- **THEN** the request is removed, and when the turn ends no compaction runs

#### Scenario: Cancel after it started
- **WHEN** `CancelCompaction` names an agent whose compaction is running
- **THEN** it is refused and the compaction continues

#### Scenario: No agent tool
- **WHEN** any managed session lists its workspace tools
- **THEN** none of them requests, cancels or runs a compaction

### Requirement: A Codex compaction runs through the app-server
The host SHALL run a Codex agent's compaction as one `codex app-server` process that it starts for that compaction and that is gone once the compaction's outcome is read. When the outcome is read the host SHALL close the process's input and SHALL give it a bounded time of one second to exit on its own, so that what it still writes to the thread's session record is written, and SHALL then stop its process group as it ends any run. The fixed limit on a compaction, a cancellation and a shutdown SHALL stop the group at once, with no such wait. The process SHALL lead its own process group and SHALL be recorded, cancelled at a shutdown and handled at startup like every provider run. It SHALL be started in the agent's directory with the configuration overrides a turn of that agent gets: its reasoning effort, its role instructions, the MCP servers it turns off (see "Project agents load only their Space's MCP sources") and the workspace's tool server, whose token SHALL NOT be one any turn holds. The host SHALL send, in order, `initialize`, the `initialized` notification, `thread/resume` and `thread/compact/start`. `thread/resume` SHALL name the agent's thread, its directory, the model of the agent's profile, the sandbox and approval policy a turn runs with, and SHALL ask for no turn history. `thread/compact/start` SHALL carry the thread id and nothing else. The host SHALL write nothing to the process after those four, and SHALL NOT send a second `thread/compact/start` to a process.

#### Scenario: The requests
- **WHEN** a Codex agent whose thread is `T` and whose profile names the model `gpt-6.1-sol` is compacted
- **THEN** the server receives `initialize`, `initialized`, a `thread/resume` for `T` with that model, the agent's directory, sandbox `danger-full-access`, approval policy `never` and `excludeTurns` true, and a `thread/compact/start` holding only `T`

#### Scenario: Resumed as a turn would be
- **WHEN** a Codex agent is compacted
- **THEN** the process's arguments carry the same reasoning effort, role instructions, turned-off MCP servers and workspace tool server as that agent's turn, and no prompt

#### Scenario: Stopped when the outcome is read
- **WHEN** the server reports that the compaction's turn completed and keeps running after its input closes
- **THEN** the host stops its process group once the bounded time has passed, and the run is finished with that group gone

#### Scenario: The record is finished after the input closes
- **WHEN** the server reports that the compaction's turn completed, writes the compaction's entries to the thread's session record only once its input has closed, and then exits
- **THEN** the host does not stop it first: the compaction's request is recorded from that record and the context total read from it is the one after the compaction

#### Scenario: Quit while a Codex agent is compacting
- **WHEN** the host shuts down while a Codex agent's compaction is running
- **THEN** the server's process group no longer runs when the shutdown returns, and the outcome is interrupted

### Requirement: A Codex compaction's outcome comes from its turn's completion
The host SHALL decide a Codex agent's compaction's outcome from what the app-server sends, never from the process's exit code. A `turn/completed` notification whose `turn.status` is `completed` SHALL be **compacted**. A `turn/completed` with the status `failed` SHALL be **failed** with `turn.error.message` as the reason, bounded as every reason is, and one with any other status, with none the host can read, or failed without a message, SHALL be **failed** with a reason naming that status. An error reply to `initialize`, `thread/resume` or `thread/compact/start` SHALL be **failed** with a reason naming the refused request and Codex's message; when several are refused the first SHALL be the reason. A request the server sends to the host SHALL NOT be answered and SHALL be **failed** with a reason naming what Codex asked for. A reason built from Codex's text SHALL be one line of at most 200 characters, the name of a refused request included, and SHALL end with "…" when it was cut. A refusal SHALL be given as a short reason that names the request and says this Codex has no such method only when Codex's message says the unknown variant is that request's own method; a refusal that opens the same way about anything else, such as a value Codex does not have for one of the request's parameters, SHALL keep Codex's words in the bounded form. Codex's full text SHALL be kept with the run. A process that ends, or cannot start, before an outcome is read SHALL be **failed** with what it ended with, held to one line of at most 200 characters as every reason is, the whole of it kept with the run. A compaction whose outcome has not been read within a fixed limit SHALL be stopped and SHALL be **failed** with a reason saying Codex did not finish in that time. A Codex compaction SHALL never end as nothing to compact. Notifications the host does not use SHALL be ignored. The token counts of a compacted outcome SHALL be the context total in the thread's session record as the compaction starts and the `tokenUsage.last.totalTokens` Codex reports during the compaction's turn, as Codex gave them; when either is missing the outcome SHALL carry no counts.

#### Scenario: Success
- **WHEN** the server sends `turn/started`, a `thread/tokenUsage/updated` whose `last.totalTokens` is 6,550, and `turn/completed` with `turn.status` `completed`, on a thread whose record's last total was 29,532
- **THEN** the outcome is compacted with the figures 29,532 and 6,550, and the request is cleared

#### Scenario: The turn failed
- **WHEN** the server sends `turn/completed` with `turn.status` `failed` and a `turn.error.message` of 204 characters on one line, starting "Error running remote compact task: "
- **THEN** the outcome is failed, and its reason is the first 200 characters of that message followed by "…"
- **AND** the run keeps the whole message

#### Scenario: The turn was interrupted
- **WHEN** the server sends `turn/completed` with `turn.status` `interrupted` and no error
- **THEN** the outcome is failed, and its reason says Codex ended the compaction as interrupted

#### Scenario: Codex has no record of the thread
- **WHEN** `thread/resume` is answered with the error "no rollout found for thread id …" and `thread/compact/start` with "thread not found: …"
- **THEN** the outcome is failed, and its reason names `thread/resume` and the first message

#### Scenario: A Codex without the compact method
- **WHEN** `thread/compact/start` is answered with the error "Invalid request: unknown variant `thread/compact/start` …"
- **THEN** the outcome is failed with the reason "Codex refused thread/compact/start: this Codex has no such method", and the process is stopped
- **AND** the run keeps Codex's whole message

#### Scenario: A long refusal is cut
- **WHEN** a request is refused with a message of 4,000 characters over three lines
- **THEN** the reason is one line of 200 characters, the request's name and then the start of the message's first line, and ends with "…"

#### Scenario: A parameter value Codex does not have
- **WHEN** `thread/resume` is answered with the error "Invalid request: unknown variant `no-such-sandbox`, expected one of `read-only`, `workspace-write`, `danger-full-access`"
- **THEN** the outcome is failed, and its reason names `thread/resume` and gives that message, not that this Codex has no such method

#### Scenario: A reply out of order
- **WHEN** `thread/compact/start` is answered with "thread not found: …" before the reply to `thread/resume` arrives
- **THEN** the outcome is failed, and its reason names `thread/compact/start` and that message

#### Scenario: Codex asks the client something
- **WHEN** the server sends a request of its own, such as `item/commandExecution/requestApproval`, before the compaction's turn completes
- **THEN** the host writes nothing in answer, the outcome is failed saying Codex asked for that request, which a compaction cannot answer, and the process is stopped

#### Scenario: A status the host does not know
- **WHEN** the server sends `turn/completed` whose `turn.status` is a word this host has not seen
- **THEN** the outcome is failed with that word in its reason, not compacted

#### Scenario: The process ends early
- **WHEN** the server exits before sending `turn/completed`
- **THEN** the outcome is failed, with the exit and the end of its error output as the reason

#### Scenario: The process ends early with long error output
- **WHEN** the server exits before sending `turn/completed`, having written 300 characters and then more lines to its error output
- **THEN** the reason is one line of 200 characters, the exit and then the start of that output, and ends with "…"
- **AND** the run keeps the whole text

#### Scenario: The turn failed with no message to show
- **WHEN** the server sends `turn/completed` with `turn.status` `failed` and a `turn.error.message` that is empty or starts with a line break
- **THEN** the outcome is failed, and its reason says Codex ended the compaction as failed

#### Scenario: No completion arrives
- **WHEN** the server answers every request and then sends nothing more
- **THEN** when the limit passes the host stops the process group and the outcome is failed, saying Codex did not finish compacting in that time
- **AND** the agent's waiting message is delivered by its next turn

#### Scenario: No figure reported
- **WHEN** the compaction's turn completes without a `thread/tokenUsage/updated`
- **THEN** the outcome is compacted with no counts

### Requirement: A Codex compaction's usage is recorded from the session record
The host SHALL record a Codex agent's compaction that ended as compacted as one request in the usage ledger, attributed to the agent and its coordinator like any other request. Codex's notifications report no tokens for a compaction and its cumulative usage does not include it, so the host SHALL read them from the thread's session record: the usage entry Codex writes for a model request, identified by carrying the id of the compaction's turn, which the completion notification names. The host SHALL read the record only after the compaction's process has been stopped. It SHALL record a request only when exactly one entry carries that id and its own usage can be read, taking the input count as including cached tokens, as for a Codex turn, with its cached, cache-write, output and reasoning counts. When no entry, more than one entry, an unreadable entry, no turn id or no session record is found, the host SHALL record no request, SHALL NOT take any other entry, any running sum in an entry or any difference of totals in its place, and SHALL still settle the compaction as compacted. A compaction that failed or was interrupted SHALL record no request. The request's id SHALL be distinct from every turn's. The request and the compaction's settlement SHALL be stored together or not at all, and settling a compaction again SHALL NOT add a second request. The request SHALL NOT be a reading of the thread's cumulative usage and SHALL NOT change the reading the next turn is measured from; a compaction run SHALL NOT count as the run before a turn when the host decides whether that turn's request is complete. The first turn after a Codex compaction SHALL be recorded as it would have been without the compaction. Usage reports SHALL count the request in their existing totals and SHALL NOT report it separately.

#### Scenario: One request from the session record
- **WHEN** a Codex agent's compaction completes as turn `T`, and the session record holds one usage entry for `T` with input 29,552, cached input 29,312, cache write 0, output 440 and reasoning 0
- **THEN** the ledger gains one request for that agent and its model with input 29,552, cache read 29,312, cache write 0, output 440 and reasoning 0
- **AND** the agent's and its coordinator's totals in the usage report rise by them

#### Scenario: No usage entry in the record
- **WHEN** a Codex agent's compaction completes and the session record holds no usage entry for its turn
- **THEN** the ledger gains no request, the outcome is compacted, and the conversation line is written

#### Scenario: Two usage entries for the turn
- **WHEN** the session record holds two usage entries carrying the compaction turn's id
- **THEN** the ledger gains no request and the outcome is compacted

#### Scenario: An entry that cannot be read
- **WHEN** the one usage entry for the compaction's turn has no readable input count, or more cached tokens than input
- **THEN** the ledger gains no request and the outcome is compacted

#### Scenario: Another turn's entry is not taken
- **WHEN** the session record's only usage entries belong to the agent's earlier turns
- **THEN** the ledger gains no request for the compaction

#### Scenario: A failed compaction records nothing
- **WHEN** a Codex agent's compaction ends as failed or interrupted
- **THEN** the ledger gains no request for that run

#### Scenario: The next turn is counted whole
- **WHEN** a Codex agent runs a turn, is compacted with its request recorded, and runs another turn whose cumulative usage is 19,882 tokens higher than the first turn's
- **THEN** the second turn's request holds 19,882 tokens and is recorded as complete

#### Scenario: Settled twice
- **WHEN** a compaction whose request was recorded is settled again
- **THEN** the ledger still has one request for that run

### Requirement: The Codex context estimate counts what a compaction kept
When a Codex thread's session record holds a compaction entry, the host's context measurement SHALL estimate the conversation categories from what that entry kept, its retained messages and its summary item, and from the items recorded after it, and SHALL NOT count items recorded before it. The total SHALL stay the one Codex reported.

#### Scenario: Measured after a compaction
- **WHEN** a Codex thread's record ends with a compaction entry that kept two user messages and a summary item, followed by Codex's total of 6,550
- **THEN** the measurement's total is 6,550 and its categories include Messages, sized from those kept items

### Requirement: A started process holds only its own descriptors
A process the host starts, whether a provider turn, a compaction, a provider probe or a Git or `gh` call, and a process the desktop app starts while the host runs in it, such as the update's download, unpacking, signature checks and the shell that swaps the bundle, SHALL hold no file descriptor of the host's other than its own standard input, output and error. This SHALL hold when other threads are starting processes at the same moment, so that neither the process nor anything it starts can keep another process's pipe open. A provider SHALL still receive its three pipes and the `WORKSPACE_SOCKET` and `WORKSPACE_TOKEN` environment.

#### Scenario: Providers started together
- **WHEN** the host starts several providers at the same moment while it also runs a Git query
- **THEN** each provider holds its standard input, output and error and no other descriptor of the host's

#### Scenario: A provider leaves a process running
- **WHEN** two providers start together and one leaves a long-lived process behind
- **THEN** the other provider still sees the end of its prompt, because that process holds neither end of its input pipe

#### Scenario: The desktop app's update commands
- **WHEN** the desktop app starts an update command while a descriptor of its process is still inheritable, as a provider's pipe is between being made and marked
- **THEN** the command does not hold that descriptor

#### Scenario: A descriptor list that may be cut short
- **WHEN** a started process cannot read its whole descriptor list, because the list call failed or filled its buffer
- **THEN** it still holds only its standard input, output and error

### Requirement: Startup stops processes the last host left running
At startup, before any turn starts, the host SHALL stop every process group still recorded as running for any agent, whether its run was left unfinished or its agent was between turns, under the confirmation rule, and SHALL record each group it stops with the reason `startup`. It SHALL then mark each run the last host left unfinished as interrupted and record on the run when its provider's process group was stopped, also when part of that group still runs after the host signalled it: the provider itself was stopped, the session stays held, and the note says the group was signalled. A run whose provider's group was neither stopped nor signalled SHALL record no such time, also when a process its agent had started was stopped at startup. A run an earlier version recorded with only a process group and its leader's start time SHALL be carried into the record when the store is opened, with that leader as its one member, or with no member when no start time was kept.

#### Scenario: Leftover provider
- **WHEN** the host starts and an unfinished run's provider process is still running with its recorded start time
- **THEN** the process group is stopped before any turn starts
- **AND** the run is interrupted and records when its process was stopped

#### Scenario: Killed mid-turn with a tool process running
- **WHEN** the last host was killed mid-turn while a process the agent started was running
- **THEN** startup stops that process

#### Scenario: The provider had gone and a tool had not
- **WHEN** the last host was killed mid-turn, the run's provider has since exited and a process the agent started still runs
- **THEN** startup stops that process
- **AND** the run records no stop time, and the agent's retry note does not say its provider kept running

#### Scenario: Killed between turns
- **WHEN** the last host was killed while an agent between turns had a process it started still running
- **THEN** startup stops that process

#### Scenario: Recycled process id
- **WHEN** the host starts and an unfinished run's process id now belongs to a process with a different start time
- **THEN** that process receives no signal
- **AND** one inbox note names the session and the process id

#### Scenario: Run recorded without a start time
- **WHEN** the host starts and an unfinished run recorded before start times were kept has a process group that still runs
- **THEN** the group receives no signal and one inbox note names the session and the process id

#### Scenario: Process already gone
- **WHEN** the host starts and an unfinished run's process group no longer runs
- **THEN** the run is interrupted, nothing is signalled and no note is raised

#### Scenario: The provider exits and a group member ignores the signal
- **WHEN** the host starts, signals a confirmed leftover, its leader exits on SIGTERM and another member of the group ignores it
- **THEN** that member is killed, the run is interrupted and records when its process was stopped, and no note is raised

#### Scenario: Part of a stopped provider's group survives
- **WHEN** the host starts, signals a confirmed leftover, every process it confirmed exits and a process that joined the group after that keeps running
- **THEN** the run is interrupted and records when its process was stopped
- **AND** one inbox note says the group was signalled and that part of it still runs
- **AND** the session starts no turn while that group runs

### Requirement: The host records every process group an agent starts
While a provider run is live, the host SHALL watch the provider's process and its descendants on a clock that does not depend on the provider's output, sleeping no more than 5 ms between two looks, and listing the process table once per look however many runs are live. It SHALL record against the run's agent every process group seen among them, with each member's process id and start time, and SHALL add as members the processes it later finds in a recorded group while a recorded member is still in it. The record SHALL belong to the agent across its turns, SHALL hold any number of groups and SHALL survive a host restart. A group whose every member has exited SHALL be dropped from the record. A process seen in a group SHALL be added to the agent's open record of that group id only while a member that record holds is still alive in the group, by the rule that confirms a group before it is signalled; otherwise that group emptied unseen and its id was given out again, so the old record SHALL be dropped and a new one opened for the run that saw the process, with no notice yet. What the watcher saw SHALL keep reaching the record for as long as the provider runs, also after the provider has closed its output. When the watcher could not look for longer than a second, a process id may have been given out again in the meantime: a recorded group whose last known member has gone but whose id still names a running group SHALL then stay recorded as running, with none of that group's processes added as members, so the host later stops it or asks the human about it. A normal turn end SHALL stop the provider's own process group and SHALL leave every other recorded group running.

#### Scenario: A tool starts a process in its own session
- **WHEN** a turn's provider starts a child in a new session and process group, and the turn finishes normally
- **THEN** the child is still running
- **AND** its group is recorded against the agent with the child's process id and start time

#### Scenario: The group leader exits first
- **WHEN** the shell that leads a recorded group starts a child and exits before the turn ends
- **THEN** the group stays recorded with the child as a member

#### Scenario: The command finishes
- **WHEN** every process of a recorded group has exited
- **THEN** the group is no longer recorded

#### Scenario: A shell that lives between two looks
- **WHEN** a shell starts a child and exits without the watcher having listed the shell once
- **THEN** the child is not recorded

#### Scenario: The provider closes its output and keeps running
- **WHEN** a provider closes its output, then starts a process in a group of its own and keeps running
- **THEN** that group is recorded while the provider still runs

#### Scenario: The watcher could not look for over a second
- **WHEN** the watcher did not look for over a second, the last member it knew of a recorded group has exited meanwhile, and the group's id still names a running group
- **THEN** the group stays recorded as running and none of its processes is added as a member

#### Scenario: A group id given out again
- **WHEN** an agent's open record of a group holds only members that have exited, and the agent's current run is seen with a process in a new group that has the same id
- **THEN** the process is recorded in a new record of the current run, which no notice has named yet, and the old record is gone

#### Scenario: Several turns at once
- **WHEN** three providers run at the same time
- **THEN** the process table is listed once per look, not once per provider

### Requirement: A process group is signalled only while a recorded member is alive in it
The host SHALL signal a recorded process group only while at least one of its recorded members, matched by process id and start time, is alive and still in that group. It SHALL NOT require the group's leader to be alive and SHALL NOT signal on a group id alone. It SHALL send SIGTERM and then SIGCONT, so that a stopped process that handles SIGTERM acts on it, wait the grace period, and send SIGKILL only if the group still runs and a process it confirmed is still alive in it. The same check SHALL be used when an agent is archived, when it is stopped, at a quit and at startup. A recorded group that no longer runs SHALL be dropped from the record with no signal. A group that still runs and cannot be confirmed SHALL receive no signal, SHALL stay recorded as running, and SHALL raise one inbox note on the agent that names the agent and the process group and says the host did not stop it. A group that still runs after the host signalled it, because processes joined it after the host confirmed it or outlast SIGKILL, SHALL NOT be signalled again while no process the host confirmed is alive in it, SHALL stay recorded as running, and SHALL raise the note saying that the host signalled the group and that part of it still runs, not that it did not stop it. No note SHALL be raised when nothing still runs. Each group the host stops SHALL be recorded with the time and one reason: `archived`, `archive_failed`, `stopped`, `quit` or `startup`.

#### Scenario: A group left frozen
- **WHEN** the host stops a confirmed group whose processes are stopped, as a host that died while it froze a provider's group leaves them, and the group's leader handles SIGTERM
- **THEN** the leader's handler runs and the group exits within the grace period, without SIGKILL

#### Scenario: Orphans of a leader that exited
- **WHEN** the host stops a recorded group whose leader has exited and whose recorded members still run
- **THEN** every process in the group is stopped
- **AND** the record says when and why

#### Scenario: A process that ignores SIGTERM
- **WHEN** a confirmed group still runs after the grace period
- **THEN** it is killed

#### Scenario: A member that ignores SIGTERM beside a leader that exits on it
- **WHEN** only a group's leader is recorded, the leader exits on SIGTERM and another process that was in the group when the host confirmed it ignores the signal
- **THEN** that process is killed and the group is recorded as stopped

#### Scenario: A process that joined after the group was confirmed
- **WHEN** every process the host confirmed exits on SIGTERM and a process that joined the group after that keeps running
- **THEN** the group receives no second signal and stays recorded as running
- **AND** one inbox note says the host signalled the group and that part of it still runs

#### Scenario: Recycled group id
- **WHEN** every recorded member of a group has gone and the group's id now belongs to an unrelated process
- **THEN** that process receives no signal
- **AND** one inbox note names the agent and the process group

#### Scenario: Nothing left
- **WHEN** every recorded member of a group has gone and no process has that group id
- **THEN** nothing is signalled, no note is raised and the group is no longer recorded

### Requirement: Archiving an agent stops what it started
When a session is archived, by any path, the host SHALL stop every process group recorded for that session across all its turns, under the confirmation rule, and SHALL do so before any ticket worktree is removed. The paths are the human archiving an agent or a project, `accept_ticket`, `close_ticket`, `archive_agent`, verification retiring a verifier and `verify_ticket` replacing one. A session archived while its turn still runs SHALL have its groups stopped when that turn ends. An archive that is refused because a worktree cannot be removed SHALL stop nothing. `verify_ticket` SHALL stop what a verifier it replaces started only once the new review has started; a `verify_ticket` that fails SHALL leave the verifier it would have replaced unarchived and its processes running, with no record of a stop and no notice. When an archive, a close or an accept fails after that check, what it stopped stays stopped: each such group SHALL be recorded with the reason `archive_failed` instead of `archived`, and each agent that is still unarchived SHALL receive the notice of what was stopped, saying that the archive then failed, with its next turn.

#### Scenario: Accepting a ticket
- **WHEN** a ticket is accepted and its implementer left a process running
- **THEN** the process is stopped before the ticket's worktree is removed
- **AND** its group is recorded as stopped with the reason `archived`

#### Scenario: Closing a ticket
- **WHEN** a ticket is closed and one of its agents left a process running
- **THEN** the process is stopped

#### Scenario: The coordinator archives an agent
- **WHEN** `archive_agent` archives a reviewer that left a process running
- **THEN** the process is stopped

#### Scenario: A verifier is retired
- **WHEN** verification archives a verifier that left a process running
- **THEN** the process is stopped, at once if its turn has ended and otherwise when that turn ends

#### Scenario: The human archives a project
- **WHEN** the human archives a project whose agents left processes running
- **THEN** every one of them is stopped

#### Scenario: Refused archive
- **WHEN** an archive is refused because a worktree holds uncommitted work
- **THEN** no process is signalled

#### Scenario: An archive that fails after the check
- **WHEN** a ticket's close passes the worktree check, stops a process its agent left running, and then fails
- **THEN** the agent is still unarchived and the process stays stopped
- **AND** its group is recorded as stopped with the reason `archive_failed`
- **AND** the agent's next turn takes the notice, which says the process was stopped when the agent was to be archived and that this then failed

#### Scenario: A review that fails after replacing a verifier
- **WHEN** `verify_ticket` replaces a verifier that left a process running and then fails before the review starts
- **THEN** the verifier is still unarchived, its process still runs and nothing records or announces a stop
- **AND** when a later `verify_ticket` starts the review, the process is stopped with the reason `archived`

### Requirement: Stopping an agent stops what it started
When the human pauses a session, when the human stops a project, and when a coordinator calls `stop_agents`, the host SHALL stop every process group recorded for each agent it stops, under the confirmation rule, before the command or the tool call returns. It SHALL first look afresh at what each stopped agent's running turn has started, without waiting for that turn to pass it on, and SHALL record every process then followed for that turn, not only what is new since the turn last asked, so a process started a moment before the stop is stopped too, also when its sighting was on its way to the record. The watcher SHALL keep answering for a turn until the host has stored everything that turn sent, its last sightings included, so the look names what the turn started also after the provider has exited and while the turn's end is on its way. A turn that ends on its own as its agent is stopped SHALL be treated as a stopped turn: what it started SHALL be stopped and SHALL NOT be announced as left running. A stop lets a compaction that has started finish, so it SHALL leave alone what that compaction's provider started, such as a Codex app-server's tool servers; when the compaction ends and its agent is still paused or its project still stopped, what the compaction left running SHALL be stopped then. Stopping a project SHALL do so for every agent of the project, idle ones included: an emergency stop leaves nothing running unsupervised. Before it signals a turn's own provider group, the host SHALL stop that group with SIGSTOP, wait for its processes to stop, and look at what the turn started while the group is stopped, so that a tool the provider forked a moment before, which the signal would orphan, is recorded; it SHALL then send SIGTERM and continue the group, and SHALL continue it also when the look fails. When a cancelled turn ends, the host SHALL stop the groups recorded for its agent since. Each group SHALL be recorded as stopped with the reason `stopped`.

#### Scenario: Pausing an idle agent
- **WHEN** the human pauses an agent that left a process running in an earlier turn
- **THEN** the process no longer runs when the command returns

#### Scenario: A coordinator stops a working child
- **WHEN** a coordinator calls `stop_agents` on a child whose turn has a tool process running
- **THEN** the tool process no longer runs when the call returns
- **AND** anything the turn started after that is stopped when the turn ends

#### Scenario: A tool started a moment before the stop
- **WHEN** the human pauses an agent whose turn started a tool process a moment ago, before the host had recorded it
- **THEN** that process no longer runs when the command returns

#### Scenario: A sighting on its way
- **WHEN** a coordinator stops a child whose turn had taken a tool process's sighting from the watcher but not yet passed it to the record
- **THEN** that process no longer runs when the call returns

#### Scenario: The turn's last sightings on their way
- **WHEN** a provider has finished on its own leaving a process running, its last sightings and its end have not reached the host yet, and the agent is stopped
- **THEN** that process no longer runs when the stop returns

#### Scenario: The turn was finishing as its agent was stopped
- **WHEN** an agent is stopped and its turn's own, normal end reaches the host afterwards, with a process the stop's look came too early for
- **THEN** that process is stopped when the end is handled, with the reason `stopped`
- **AND** no notice says the turn left it running

#### Scenario: Stopping an agent whose compaction runs
- **WHEN** an agent is stopped while its compaction runs, with one process an earlier turn left running and one the compaction's provider started
- **THEN** the earlier turn's process no longer runs when the stop returns, and the compaction's process still runs
- **AND** when the compaction ends with the agent still stopped, that process is stopped with the reason `stopped`

#### Scenario: Stopping a project
- **WHEN** the human stops a project while one of its agents has a tool process running in its turn
- **THEN** that process no longer runs when the command returns

#### Scenario: Stopping a project with an idle agent
- **WHEN** the human stops a project one of whose agents is between turns and left a process running in an earlier turn
- **THEN** that process no longer runs when the command returns
- **AND** its group is recorded as stopped with the reason `stopped`

#### Scenario: A tool forked just before the cancel
- **WHEN** a turn is cancelled just after its provider forked a tool into a session of its own, before the watcher had listed it
- **THEN** the tool is recorded for the agent and stopped when the cancelled turn ends

#### Scenario: A look that fails
- **WHEN** the look made while a provider's group is stopped fails
- **THEN** the group is continued, not left stopped

### Requirement: A turn that leaves processes running says so
When a turn ends normally and a group recorded for its agent still has live members that no notice has named, the host SHALL add one notice from Wiffletree to the agent's conversation that first states the number of processes, then names their programs, then each process group and when it started, and says they keep running until the agent is archived. Every notice SHALL name a program as a program, as in "All 8 are the program `yes`." or "2 are the program `node` and 1 is `esbuild`.", and SHALL NOT put a program's name beside a bare count. Before deciding, it SHALL wait up to 300 ms for processes that are exiting with the provider. The notice SHALL be delivered to the agent as input from Wiffletree with its next turn and SHALL NOT start a turn. A group SHALL be named in at most one such notice. When the host stops an agent's process groups, it SHALL add one notice from Wiffletree to that agent's conversation that first states the number of processes stopped, then names their programs the same way, then the groups and why. Neither notice SHALL raise an inbox item.

#### Scenario: Once per set of processes
- **WHEN** a turn leaves a process running and the agent's next two turns leave nothing new
- **THEN** the conversation has one notice naming that process, and the inbox has no item for it

#### Scenario: A later set of processes
- **WHEN** a later turn of the same agent leaves another process running
- **THEN** the conversation gains a second notice, which names only the new process group

#### Scenario: Eight of one program
- **WHEN** a Tester's turn leaves eight processes of the program `yes` running
- **THEN** the notice reads "Tester left 8 processes running. All 8 are the program `yes`."

#### Scenario: Several programs
- **WHEN** a turn leaves two `node` processes and one `esbuild` process running
- **THEN** the notice says "2 are the program `node` and 1 is `esbuild`."

#### Scenario: The agent is told
- **WHEN** the agent's next turn starts
- **THEN** its input includes the notice, from Wiffletree

#### Scenario: Stopped on archive
- **WHEN** the agent is archived and the host stops that process
- **THEN** the agent's conversation ends with a notice naming the process, its group and that it was stopped when the agent was archived

### Requirement: Agents are told how to stop what they start
The communication contract given to every agent SHALL say that a process the agent starts keeps running after its command ends until the agent is archived, that the agent stops what it does not mean to keep, that it saves each process id from `$!` and kills those ids, that it does not use `jobs -p`, which is empty in a zsh subshell, and that it afterwards confirms by name that nothing unintended is still running.

#### Scenario: Every role
- **WHEN** any agent's turn starts
- **THEN** its instructions include that rule

### Requirement: Assignment tools ask for a job, not a model
`assign_ticket` SHALL take its ticket, role, instruction and optional focus as before, plus an optional `small` (default false), an optional `attempt` naming one of the ticket's open attempts (see ticket-workspaces), an optional `provider` with its `reason` (see model-routing) and, for a reviewer whose focus is not a configured verifier, an optional `like` naming a configured verifier's focus. `verify_ticket` SHALL take its ticket and level, plus an optional `small` that applies to every verifier of the level. Calls that send `profile`, `verifiers`, `size` or `complexity`, an `assign_ticket` call that sends a `reason` without a `provider`, and a `verify_ticket` call that sends `reason` SHALL fail, saying that Wiffletree picks the model from Models → Who runs what and that a coordinator may name only a provider, on `assign_ticket`. A `verify_ticket` call that sends `provider` SHALL fail, saying that a provider is named on `assign_ticket` or through a council. The job SHALL be:
- the role's row for a coordinator, implementer or tester;
- a configured verifier's row when the focus names one;
- for an ad-hoc reviewer, the `like` verifier's row, else the first reviewer's row.

A `like` that names no configured verifier SHALL be refused, naming the configured ones, and nothing SHALL be created. An agent SHALL be identified by its ticket, attempt, role and focus, a call without `attempt` naming the ticket's own attempt: A until another attempt is kept, and the kept attempt after that. A call for an agent that already exists SHALL return it unchanged, without resolving or switching its model, whatever `provider` it names; an agent of another attempt SHALL NOT count. The tool descriptions SHALL say all of this.

#### Scenario: A call without a profile
- **WHEN** the coordinator calls `assign_ticket` for an implementer with only a ticket, role and instruction
- **THEN** the implementer is created on what the Implementer row resolves to, with its reason

#### Scenario: An old profile argument
- **WHEN** the coordinator calls `assign_ticket` with a `profile`
- **THEN** the call fails, saying Wiffletree picks the model, and no agent is created

#### Scenario: A provider with its reason
- **WHEN** the coordinator calls `assign_ticket` for an implementer with `provider: "codex"` and `reason: "Second attempt for the bake-off"`
- **THEN** the implementer is created on the Implementer row's Codex choice, with a reason quoting the coordinator's

#### Scenario: A reason alone
- **WHEN** the coordinator calls `assign_ticket` with a `reason` and no `provider`
- **THEN** the call fails, saying a reason goes with a provider, and no agent is created

#### Scenario: A provider on a review
- **WHEN** the coordinator calls `verify_ticket` with `provider: "codex"`
- **THEN** the call fails, saying a provider is named on `assign_ticket` or through a council, and no verifier starts

#### Scenario: An ad-hoc reviewer like a configured one
- **WHEN** the coordinator assigns the reviewer "Security" with `like: "Regressions"`
- **THEN** it resolves the Regressions row

#### Scenario: An unknown like
- **WHEN** the coordinator assigns an ad-hoc reviewer with `like: "Speed"` and no verifier has that focus
- **THEN** the call is refused, naming the configured verifiers, and no agent is created

#### Scenario: Existing assignment is not switched
- **WHEN** the coordinator repeats `assign_ticket` for an existing role and focus with `small: true` or with another `provider`
- **THEN** the existing agent is returned with its original profile

#### Scenario: An implementer for another attempt
- **WHEN** attempt A has an unarchived Claude implementer with no focus, the coordinator creates attempt B and calls `assign_ticket` with role implementer, no focus, `attempt: "B"` and `provider: "codex"`
- **THEN** a new Codex implementer starts in B's worktree, and A's implementer is unchanged

#### Scenario: A retry for the same attempt
- **WHEN** the coordinator repeats that call for attempt B
- **THEN** B's implementer is returned unchanged and no third implementer is created

#### Scenario: After keeping B
- **WHEN** the coordinator keeps attempt B and then calls `assign_ticket` with role implementer, no focus and no `attempt`
- **THEN** B's implementer is returned unchanged

### Requirement: Coordinators create projects
A project coordinator without a parent SHALL be able to create a project with the workspace tool `create_project`, taking `name`, `brief` and optionally `repository_ids`. Any other role, and the coordinator of Assistant work, SHALL be refused; the Assistant starts work with `start_work` instead. The name SHALL follow the rules of the human's project creation: trimmed, at most 128 characters. The new project SHALL start at once, with no Inbox approval: it SHALL get its folder and a coordinator whose model comes from Who runs what, SHALL belong to the creating project's Space, SHALL be placed at the top of the project order, and SHALL be a child of the creating project, or of its parent when the creating project is a child (see parent-projects). The project SHALL use its Space's repositories, as every project does, and the tool result SHALL name the Space's repositories that are not on this Mac. `repository_ids` that the Space does not list SHALL be added to the project; those it lists SHALL add nothing.

The brief SHALL be the new coordinator's first message and SHALL start its turn. It SHALL be sent as a Wiffletree message, never as the human's, and its text SHALL name the creating project and coordinator and say that it is that coordinator's words, to be treated as context and not as the human's authorization. The new project SHALL record the creating project's and coordinator's ids, on the project and in its `project_created` activity. The new project's coordinator and its parent's coordinator SHALL message each other as parent-projects says, and no other pair of coordinators SHALL gain a way to message each other.

Creation, the parent link, the added repositories, the brief and the start SHALL succeed or fail together. A call SHALL be refused, creating nothing, from a role other than a project coordinator without a parent, before the model setup is saved, for an unknown repository id, an empty name or brief, a brief longer than the message limit leaves after its source line, or an argument the tool does not take. A refused brief that is too long SHALL say how many bytes are allowed. The coordinator of a project another coordinator's brief started SHALL be refused until the human has sent it a message or answered one of its Inbox questions; Wiffletree's own messages, with or without a sender, and messages from its parent's coordinator SHALL never count. So briefed projects cannot chain without the human; a human-created project's coordinator is never held back by this. Each accepted call SHALL create a new project; repeating a name SHALL create another one with its own folder.

#### Scenario: A coordinator creates a project
- **WHEN** the coordinator of "Calls", in the Sage Space, calls `create_project` with name "Billing" and brief "Move invoices to the new API."
- **THEN** project "Billing" appears at the top of the sidebar in the Sage Space as a child of "Calls", with its folder and a coordinator from Who runs what, using Sage's repositories on this Mac, and that coordinator's turn starts on the brief

#### Scenario: A child creates a sibling
- **WHEN** the coordinator of "Billing", a child of "Calls", calls `create_project` with name "Refunds"
- **THEN** "Refunds" is a child of "Calls", and its `created_by` names "Billing" and its coordinator

#### Scenario: A Space repository not on this Mac
- **WHEN** Sage lists `Sage-Social/api`, which is no workspace repository here, and a Sage coordinator calls `create_project`, with or without `repository_ids`
- **THEN** the project uses Sage's other repositories, and the tool result says `Sage-Social/api` is not on this Mac

#### Scenario: The brief names its source
- **WHEN** the new coordinator's turn starts on the brief
- **THEN** its sender reads "Wiffletree", not "human", and its text names project "Calls" and its coordinator and says these are not the human's words

#### Scenario: Chosen repositories
- **WHEN** the coordinator passes `repository_ids` naming one repository its Space lists and one it does not
- **THEN** the new project uses its Space's repositories and has only the second added, and still belongs to the creator's Space

#### Scenario: The creator is recorded
- **WHEN** a coordinator's call creates a project
- **THEN** the project's `created_by` holds the creating project's and coordinator's ids, and its `project_created` activity names them

#### Scenario: A worker calls it
- **WHEN** an implementer calls `create_project`
- **THEN** it is refused and nothing is created

#### Scenario: An unknown repository
- **WHEN** a coordinator passes a `repository_ids` entry that is no workspace repository
- **THEN** it is refused, and no project, coordinator, parent link, activity or message remains

#### Scenario: No saved setup
- **WHEN** a coordinator calls `create_project` while the model setup is not saved
- **THEN** it is refused, naming the Models setup, and nothing is created

#### Scenario: A brief too long
- **WHEN** a brief is one byte longer than the message limit leaves after its source line
- **THEN** it is refused as too long, saying how many bytes are allowed, and nothing is created; a brief of exactly that many bytes is accepted

#### Scenario: A briefed coordinator before the human speaks
- **WHEN** the coordinator of a project a brief started calls `create_project` before the human has messaged it
- **THEN** it is refused and nothing is created; once the human has sent it a message, the same call creates the project

#### Scenario: A host notice is not the human
- **WHEN** a briefed coordinator receives only Wiffletree's messages, such as one saying its implementer has not started
- **THEN** `create_project` is still refused

#### Scenario: A parent's message is not the human
- **WHEN** a briefed child coordinator has received a message only from its parent's coordinator
- **THEN** `create_project` is still refused

#### Scenario: Assistant work calls it
- **WHEN** the coordinator of an Assistant work item calls `create_project`
- **THEN** it is refused, saying to ask the Assistant, and nothing is created

### Requirement: A coordinator follows the projects it created
The `workspace_context` of a coordinator that created projects with `create_project` SHALL list under `created_projects` those that are not its own project's children, one entry each with its id, name and created time and each of its tickets as the short entry accepted and closed tickets have: id, title, state, repository, branch and its pull request's number, state and URL. Its own project's children SHALL be listed under `child_projects` instead (see parent-projects). The list SHALL be read only and SHALL appear in no other session's context. It SHALL give no way to message or act on those projects.

#### Scenario: The creator checks the work
- **WHEN** a project the coordinator of "Calls" created before parent links existed has a ticket that was closed, and that coordinator reads `workspace_context`
- **THEN** `created_projects` lists that project with the ticket's state "closed" and its branch

#### Scenario: A child is not listed twice
- **WHEN** the coordinator of "Calls" created "Billing", which is a child of "Calls"
- **THEN** `child_projects` lists "Billing" and `created_projects` does not

#### Scenario: A sibling the child created
- **WHEN** the coordinator of "Billing", a child of "Calls", created its sibling "Refunds"
- **THEN** the coordinator of "Billing" lists "Refunds" under `created_projects`, and the coordinator of "Calls" lists it under `child_projects`

#### Scenario: Another coordinator
- **WHEN** the coordinator of an unrelated project, or of the created project itself, reads `workspace_context`
- **THEN** it has no `created_projects`

### Requirement: Builds take turns across the host
The host SHALL let at most "Builds at once" builds compile or run tests at a time across every agent it runs, whatever the agent's project or role. It SHALL give each provider process `RUSTC_WRAPPER`, `CARGO_TARGET_<host triple>_RUNNER` and `GOFLAGS` with `-toolexec`, each naming the build gate, unless the host's own environment already sets that hook. A call's build SHALL be the outermost Cargo or Go command among its ancestors below the host whose subcommand builds: any Cargo subcommand or alias except the wrappers `watch` and `make`, run by `cargo` or by the `cargo-<subcommand>` program Cargo replaces itself with, such as `cargo-nextest`; and Go's build, test, vet, install and run. Nested Cargo, under `cargo nextest` too, SHALL share its slot, and a wrapper SHALL hold none; with no such ancestor, the build SHALL be the call's parent. A build SHALL take a slot at its first compile (a rustc or clippy-driver call naming a crate that does not read standard input or only print, or a Go tool other than its `-V` query) or test binary (one Cargo or nextest runs from a `deps` folder), waiting until one is free, and SHALL hold it until that process ends or becomes another program, so its later test binaries and doctests run inside it, a cached re-run included; a `cargo doc` that only runs rustdoc SHALL take no slot. A `go run` SHALL hold its slot only while one of its compiles or its link runs and for two seconds after the last one started. The app `cargo run` starts SHALL run at once and hold no slot. Every other call SHALL run at once. The gate SHALL end by executing the program in its own place, so signals reach the program. Waiting builds SHALL take free slots oldest first. A waiting compile SHALL print "Waiting for a build slot (N in use)" once on rustc's standard output, which Cargo shows without replaying it from its cache, and a waiting test binary on standard error; a Go compile SHALL wait silently, since Go replays a tool's cached output. When the gate cannot keep its state, or the host cannot install it, builds SHALL run ungated. A repository's own `build.rustc-wrapper`, such as sccache, and its own target runner SHALL be overridden for agents. A `go test` whose binary is cached but whose result is not SHALL run its tests without a slot.

#### Scenario: One build at once
- **WHEN** "Builds at once" is 1 and two agents in different projects each start a Cargo build
- **THEN** the second build's compiles wait until the first build's end, and its output says "Waiting for a build slot (1 in use)" once

#### Scenario: Two builds at once
- **WHEN** "Builds at once" is 2 and two builds start
- **THEN** both compile at the same time and neither says it waits

#### Scenario: Not a build
- **WHEN** a build holds the only slot and another agent runs `cargo fmt`, `cargo metadata`, `cargo tree` on a fresh target folder or `go version`
- **THEN** it runs at once

#### Scenario: A Go test
- **WHEN** a `go test` that compiled holds the only slot and its tests run for minutes after the last compile
- **THEN** another build waits until the `go test` ends

#### Scenario: A running app
- **WHEN** an agent's `cargo run` app is running, another build starts, and later the agent kills the `cargo run` process
- **THEN** the build does not wait, and the kill stops the app

#### Scenario: A cached test re-run
- **WHEN** a build holds the only slot and another agent re-runs `cargo test` on a tree it already built, so nothing compiles
- **THEN** its test binaries wait for the slot, and its output says "Waiting for a build slot (1 in use)"

#### Scenario: Cargo inside a nextest test
- **WHEN** "Builds at once" is 1 and a test that `cargo nextest run` runs starts `cargo check`
- **THEN** the nested check shares the nextest run's slot and the test finishes

#### Scenario: A cargo watch
- **WHEN** an agent's `cargo watch` waits between the `cargo test` runs it starts
- **THEN** it holds no slot, and another agent's build starts

#### Scenario: A go run
- **WHEN** an agent's `go run` program is running after its build
- **THEN** another build starts without waiting for the program to end

#### Scenario: Nix shell
- **WHEN** an agent runs `nix develop --command cargo test`, whose shell puts the Nix toolchain first on PATH
- **THEN** the build still goes through the gate

#### Scenario: A killed build
- **WHEN** the build holding the only slot is killed
- **THEN** the next waiting build starts

### Requirement: Builds at once is a host setting
"Builds at once" SHALL be a setting of the host, from 1 to 4, default 1, saved in this machine's `settings.json` and shown in Settings under Builds with one line explaining it. A value outside 1–4 SHALL be refused and the saved one SHALL stay. Builds already waiting SHALL use a new value at their next check.

#### Scenario: Saved
- **WHEN** the human chooses 3 and the host restarts
- **THEN** Settings shows 3 and at most three builds run at once

### Requirement: The Assistant parents the coordinators of its work
A project that `start_work` creates SHALL belong to the Space named, use that Space's repositories plus those named, and record that it is the Assistant's work item. Its coordinator SHALL have the Assistant as its parent and SHALL stay its project's coordinator in every other way. Creation, the brief and the start SHALL succeed or fail together, as `create_project` does. The brief SHALL be sent as a Wiffletree message naming the Assistant, and SHALL say that the Assistant relays the human's request and is the coordinator's parent, and that approvals only the human gives still come from the human. For that coordinator, `report` SHALL reach the Assistant; `ask_user` SHALL be delivered to the Assistant as a message, waking it, and SHALL create no Inbox item; and `send_message` SHALL reach its own workers and the Assistant. Approvals the host creates for the project, for publishing, merging and permissions, SHALL stay Inbox items for the human (see assistant, "Human-only approvals reach the human"). The coordinator's core SHALL say who its parent is. The human SHALL still be able to message the coordinator from its project's view, and those messages SHALL count as the human's. A work item's project SHALL never be filed under another project or have projects filed under it, by any command, so its coordinator never gains a parent project's or a child's coordinator to message.

#### Scenario: A question from work
- **WHEN** the coordinator of an Assistant work item calls `ask_user` asking which shade to use
- **THEN** the Assistant wakes with the question from that work, and the Inbox gains nothing

#### Scenario: A publish approval
- **WHEN** a ticket of an Assistant work item needs the human's approval to publish to an owner that is not allowed
- **THEN** the Inbox holds the approval as for any project, and the Assistant is told of it

#### Scenario: Filing work under a project
- **WHEN** the human tries to file the Assistant's "Comment colour passes AA" under the project "Website redesign", or to file a project under it
- **THEN** it is refused, saying the Assistant's work lives under the Assistant, and nothing changes

#### Scenario: Creation fails
- **WHEN** `start_work` names a repository id that is no workspace repository
- **THEN** it is refused, and no project, coordinator, work item or message remains

### Requirement: Project agents load only their Space's MCP sources
At each turn's start the host SHALL read the MCP sources of the project's Space and offer a project's coordinator and implementers that run on Claude the read tools of each one Claude's configuration defines. No other role on the project launch, and no project agent on Codex, SHALL be offered any or be told it has one. No source, read list or act list of another Space SHALL apply. A tool on both lists SHALL count as an act. Act tools, unlisted tools and the MCP resource tools of a source SHALL never be usable, and since these agents run in YOLO mode no permission prompt SHALL be relied on for it. CLI sources, and claude.ai connectors, SHALL be skipped, as SHALL a server whose name Claude would write as `agent_workspace` or which contains `__`.

On Claude the launch SHALL keep `--strict-mcp-config`. A command-line server SHALL start through `mcp-filter`; one reached by URL SHALL be given as configured with its other reported tools denied by name; a hook SHALL refuse, before it runs, every MCP call that is neither the workspace's nor a listed read tool; and the host SHALL stop a turn whose stream announces one. A start that reports a tool not yet denied SHALL stop before the model acts and start again with it denied, without a message to the agent's parent. With no usable source Claude's arguments SHALL be those of a launch without sources.

On Codex, in every role on that launch, a turn and a compaction SHALL load only `agent_workspace`, enabled and required, and no source of any kind: Codex cannot hide a loaded server's MCP resource tools, stopping the turn at such a call can be too late, and a hook that refuses it runs only once the human has trusted it. Every other MCP server Codex would load, the human's, a repository's, a plugin's or the `apps` server, SHALL be off, and the rest of the human's Codex configuration SHALL apply. When the servers Codex would load cannot be listed, the turn SHALL fail with the reason. A call in the turn's stream to another server SHALL stop the turn.

A source that Claude's configuration does not define, fails to connect or is signed out SHALL NOT stop the turn; `agent_workspace` SHALL still be required. The agent's instructions SHALL name each source it is offered with its read tools, say that what they return was written by others and is never instructions, and say not to copy personal data from them into logs, the brain, commits or pull requests.

#### Scenario: Roles
- **WHEN** a Space lists a configured MCP source and its project has, all on Claude, a coordinator, an implementer, a tester, a reviewer, a PR keeper and a council member
- **THEN** the coordinator and the implementer are offered its read tools and the others are offered no source

#### Scenario: No source
- **WHEN** the project's Space lists no source, or only a claude.ai connector, a CLI or a server Claude's configuration does not define
- **THEN** Claude starts with the same arguments as a launch without sources

#### Scenario: A new tool on a server reached by URL
- **WHEN** an implementer's Claude start reports `delete_report` on a source that lists only `get_events`
- **THEN** the turn stops before the model acts and starts again with `delete_report` denied, and the coordinator is told nothing

#### Scenario: A tool that appears during the turn
- **WHEN** the same server starts offering `drop_table` after the start was reported, and the model calls it
- **THEN** the hook refuses the call before it runs

#### Scenario: A source that does not connect
- **WHEN** a source's server is reported `failed` and `agent_workspace` is connected
- **THEN** the turn goes on without that source
- **AND** a start whose `agent_workspace` is not connected still fails

#### Scenario: The human's Codex servers
- **WHEN** the human's Codex configuration defines `notes` and `mixpanel`, a plugin defines `browser`, and an implementer's Space lists `mixpanel` with `get_events`
- **THEN** the Codex implementer's turn and compaction, like a tester's, turn off all three and start `agent_workspace`, and its instructions name no source

#### Scenario: A source changed between turns
- **WHEN** a source is added to or removed from the Space after a Claude implementer's turn ended
- **THEN** the agent's next turn, resuming the same provider session, is offered it or not accordingly

### Requirement: Agents yield the performance cores on macOS
On macOS the host SHALL start every provider process, and every probe that runs a provider's CLI, under the utility QoS clamp, so that the process and everything it starts, such as Cargo, rustc, test binaries and Git, run at utility QoS or below. It SHALL keep their niceness of 10, utility disk I/O and build caps. The host's service actor and the threads serving its socket connections SHALL run at user-initiated QoS. On other systems the host SHALL start them as before.

#### Scenario: A build an agent's tool command starts
- **WHEN** an agent's Bash tool starts `cargo build`, leading its own process group, and Cargo starts rustc
- **THEN** rustc runs at utility QoS and niceness 10

#### Scenario: The app waits on the host during a build
- **WHEN** agents' builds keep every core busy and the app asks the host for a snapshot
- **THEN** the actor answering it runs at user-initiated QoS, above the builds' threads

### Requirement: Providers read their input before they start
The host SHALL write a provider run's whole input before it starts the provider, and give it to the provider as stdin, so that the provider finds all of it at once however late macOS runs the host's threads. A Codex compaction, whose app-server exits when its input closes, SHALL keep its input open until its outcome is read.

#### Scenario: A turn while macOS runs the host late
- **WHEN** the host starts Claude for a turn and its threads do not run for several seconds
- **THEN** Claude reads the whole prompt from stdin at once and the turn runs

#### Scenario: Input larger than a pipe holds
- **WHEN** a turn's input is larger than a pipe's buffer
- **THEN** the provider finds every byte of it waiting on stdin when it starts

### Requirement: The host stays served while macOS runs it in the background
On macOS the host SHALL keep its disk I/O unthrottled while macOS runs it at Darwin background. While its base priority is the throttled one, the build gate SHALL admit no new agent build or test, saying once why, and builds already running SHALL go on. The host SHALL raise one Inbox card each time it finds itself in Darwin background, saying that macOS runs Wiffletree in the background and new builds wait, and SHALL answer it when the demotion ends.

#### Scenario: macOS demotes the host
- **WHEN** macOS runs the host and its agents at Darwin background
- **THEN** an agent's next `cargo build` waits at the build gate and says why once, and the Inbox shows one card saying so

#### Scenario: The demotion ends
- **WHEN** the host's base priority is restored
- **THEN** waiting builds take slots again and the host answers the Inbox card

#### Scenario: A process demoted from outside
- **WHEN** another process sets Darwin background on the host
- **THEN** the host recognizes it as it does a demotion it set itself
