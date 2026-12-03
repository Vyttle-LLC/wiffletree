## Why

Only the Assistant and loops can read the apps a Space lists as sources. A project's coordinator and implementers often need the same facts, such as product analytics in Mixpanel, and today the human copies them in by hand. Loading every MCP server the human configured would give YOLO agents write tools, so these agents get their own Space's read tools and nothing else. Codex project agents already load all of the human's MCP servers, which this change stops.

## What Changes

- A project's coordinator and implementers on Claude are offered the read tools of the MCP sources their own project's Space lists, read at each turn's start. Every other project role gets none, and so does every project agent on Codex (design decision 4).
- Enforcement is the Assistant's: `mcp-filter` for command-line servers, denial by name for servers reached by URL, the restart when a start reports an unseen tool, and the check of every call in the stream. A `PreToolUse` hook, which Claude honours in YOLO mode, also refuses any MCP call that is not listed.
- Claude keeps `--strict-mcp-config`; claude.ai connectors are skipped. A Space with no usable source launches Claude exactly as before.
- Codex project agents, in every role and in compactions, load only `agent_workspace`: the host asks `codex mcp list` for the servers Codex would load and turns the others off, and turns off Codex's `apps` server. The rest of the human's Codex configuration stays.
- The instructions of the agents that get sources name them and say how to treat what they read.
- Claude's `ReadMcpResourceDirTool`, new in 2.1.334, joins the resource tools that are denied, for the Assistant too.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `spaces`: who may use a Space's sources.
- `workspace-host`: the MCP servers a project agent loads, and what a Codex compaction's overrides carry.

## Impact

- `crates/workspace-host/src/provider.rs`, `provider/sources.rs` (extracted from `provider/conversation.rs`), `provider/codex_servers.rs`, `conversation.rs`, `behaviors.rs`, `service.rs`, `main.rs`.
- Each Codex project turn and compaction first runs `codex mcp list --json`, about 0.3 seconds, or a few seconds when a server reached by URL does not answer.
