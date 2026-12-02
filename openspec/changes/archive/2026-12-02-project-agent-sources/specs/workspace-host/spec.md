## MODIFIED Requirements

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

## ADDED Requirements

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
