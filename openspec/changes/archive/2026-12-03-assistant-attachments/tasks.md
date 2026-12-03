## 1. Host and protocol

- [x] 1.1 Add `uploads` to `SendToAssistant`; `ask::send_to_assistant` takes files and uploads.
- [x] 1.2 Resolve `SendToAssistant`'s uploads with `Send`'s checks through one helper, recorded with the message.
- [x] 1.3 Remote access: accept `uploads`, still refuse local paths, for both commands.
- [x] 1.4 The `assistant-uploads` capability, so no client sends uploads an older host would drop.
- [x] 1.5 Serve the Assistant's attachment store for thumbnails and opening.

## 2. Desktop

- [x] 2.1 Move the project chat's attach code to `draft_files.rs` without changing its behavior.
- [x] 2.2 The Assistant's chat takes drops and pastes, shows pending chips and refusals, sends files-only drafts and waits for checks.
- [x] 2.3 Sent messages show their files under the bubble.
- [x] 2.4 A remote host gets the files as uploads.

## 3. Tests and docs

- [x] 3.1 Tests for each scenario.
- [x] 3.2 Update docs/host-protocol.md, docs/remote-protocol.md, docs/DEVELOPMENT.md and docs/FEATURES.md.
