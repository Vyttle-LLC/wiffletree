## 1. Host

- [x] 1.1 `branch_publish.rs`: the call's checks, then `gh pr list` and `gh pr create` or `gh pr edit` off the host thread.
- [x] 1.2 The `publish_branch` tool in `mcp.rs` and `service.rs`, coordinator only.
- [x] 1.3 The guard's refusals name `publish_branch`.

## 2. Tests

- [x] 2.1 One call opens the pull request; a second call edits it.
- [x] 2.2 Refusals: a repository the project does not use, a protected branch, branch = base, no title on first open, GitHub's own refusal; other roles.
- [x] 2.3 Contract and coordinator wording.

## 3. Instructions and docs

- [x] 3.1 Communication contract v17 and coordinator core v26; the Skills page labels.
- [x] 3.2 DEVELOPMENT.md.
