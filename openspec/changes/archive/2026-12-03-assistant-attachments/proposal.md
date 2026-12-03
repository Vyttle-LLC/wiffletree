## Why

The human can drop or paste files and images into a project chat, but not into the Assistant's. The host already stores the Assistant's attachments and its launch already passes images to Claude and Codex; only the desktop composer never sends any, and a remote host has no way to take them.

## What Changes

- The Assistant's chat takes dropped files anywhere on it, and Cmd+V of Finder files or a clipboard image in its composer, as a project chat does: the same staging copies, host check, limits, chips, refusals, files-only send, send held for a check, and cleanup.
- The human's sent message shows its files under the bubble; clicking one opens it, also from a remote host.
- `send_to_assistant` gains `uploads`, as `send` has, so a Control device attaches files to the Assistant by uploading them. The host applies `send`'s checks: a message sent again names exactly the uploads it was stored with, and each upload is used once. A new capability, `assistant-uploads`, keeps a client from sending them to an older host that would drop them (design 3).
- The project chat's attach code moves to one module both composers use (design 1). Project chat behavior does not change.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `assistant`: the human attaches files to the Assistant's conversation.
- `remote-access`: uploads also attach files to a message to the Assistant.
- `host-process`: the host serves the Assistant's attachment store, for thumbnails and opening (design 4).

## Impact

- `crates/workspace-desktop/src/draft_files.rs` (new, from `conversation.rs`), `conversation.rs`, `assistant_view.rs`.
- `crates/workspace-core/src/lib.rs`, `ask.rs`, `host.rs`: `SendToAssistant.uploads`, `ask::send_to_assistant` takes files and uploads, the `assistant-uploads` capability.
- `crates/workspace-host/src/lib.rs`, `conversation.rs`, `remote/uploads.rs`, `remote/access.rs`, `socket.rs`.
- `docs/host-protocol.md`, `docs/remote-protocol.md`, `docs/DEVELOPMENT.md`, `docs/FEATURES.md`.
- The issue-thread composer still takes no files.
