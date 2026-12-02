## Decisions

1. **One launch type.** `SourceLaunch` (was `ConversationLaunch`) holds the servers, their reads and acts and what Claude reported. The Assistant's merges every enabled Space; a project agent's holds its own project's Space alone. What Claude starts reported of a server's tools is kept by server name for both and only ever adds denials.
2. **A hook as well as the stream check.** Denials name the tools a start reported. A server reached by URL can list new tools later in a turn, and stopping a turn from its stream races the call. `wiffletree-host source-check` runs before every MCP call of a Claude project agent with sources and exits 2 for one that is not a listed read tool. It is added with `--settings`, beside the human's own hooks, and only when there are sources.
3. **Codex's other servers are turned off one by one.** `-c` merges into the human's tables, so a whole `mcp_servers` table cannot be replaced, and `--ignore-user-config` would lose the rest. `codex mcp list --json` in the agent's directory names every server Codex would load: the human's, a trusted repository's and the plugins'. Each gets a disabled definition of its own transport, which also shadows a plugin's. If the list cannot be read the turn fails, rather than start with servers unknown. ChatGPT apps are one more MCP server, which the list leaves out, so `features.apps=false`.
4. **Codex sources keep the human's definition.** Only `enabled_tools`, `required=false` and the approval mode are set over it, so no header or key is put in the arguments. Codex has no setting that hides `read_mcp_resource` and its siblings; with a source loaded, a call to one stops the turn as it starts, as in the Assistant's turns, and the agent is told so.
5. **Restarts.** A coordinator's or implementer's start that stops for unseen tools starts again at once, tells the parent nothing, and gets no note about an interrupted turn, since the model never acted. A Claude compaction calls no tool, so it is not stopped.

## What was verified

On December 2, 2026, with Claude Code 2.1.334 and codex-cli 0.172.0, in throwaway configuration folders with local stub MCP servers and stub model endpoints. No real account, source or model was used.

- Claude, `--dangerously-skip-permissions --strict-mcp-config`: a tool named in `--disallowedTools` is absent from the start's report and a call to it is refused; a `PreToolUse` hook that exits 2 refuses a call; an unlisted tool with neither is called.
- Claude waits for a slow HTTP server before its start report (4 and 12 seconds tested), and after about 25 seconds reports it `failed` and goes on. One answering 401 is also reported `failed`, and the turn completes.
- Claude lists `ReadMcpResourceDirTool` unless it is denied by name. A session stopped at its start report can be resumed.
- Codex: `enabled=false` turns off a server from the human's or a repository's configuration, but is an "invalid transport" error for one only a plugin defines; `{command="true",enabled=false}` turns that off too, and the plugin's skill stays. A source limited by `enabled_tools` offers only those tools. An unreachable source does not stop the turn.
- Codex `app-server`, resuming and compacting: all four stub servers start without the overrides, and only the source with them.
- Codex `read_mcp_resource` reaches a source's resources, and `exec` announces it as `mcp_tool_call` before it runs.
