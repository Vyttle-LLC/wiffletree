## Why

A feature branch, tickets merged into it, then one pull request into `main`: that is the workflow Wiffletree exists for, and its last step was missing. `publish_ticket` publishes only a ticket's own branch, and the guard refuses `gh pr create`, so at the end of every multi-ticket plan the coordinator handed the human a list of `gh pr create` commands to paste. In the chat-login-flow project four repositories finished `feature/login-flow` and none could open its pull request into `main`. Opening the plan's pull request should be the standard end of a plan: the coordinator opens it without asking and tells the human it is ready to merge.

## What Changes

- A coordinator-only tool, `publish_branch`, opens a pull request from a branch on origin into another branch on origin (by default the branch the repository's base tracks), or updates the title and description of the open one between the same two branches. It never pushes and never merges.
- Both branches are already on origin, so it is low-risk: it sends without asking in any repository the project uses. It refuses only when the project does not use the repository, the branch is protected, the branch is the base, or a first open has no title. GitHub's own refusals, such as a branch not on origin or with no new commits, are returned as GitHub gives them.
- The reply carries the pull request's number and URL.
- Communication contract v17 says only the coordinator opens a pull request between branches, with `publish_branch`. Coordinator core v26 makes it the standard end of a plan: once the plan's tickets are merged into its feature branch, open its pull request into the default branch with `publish_branch` without asking, then tell the human it is ready to merge; only the human merges it. The guard's refusals name `publish_branch`.

## Capabilities

### New Capabilities

- `branch-publishing`: the coordinator opens or updates a pull request between two branches on origin with `publish_branch`.

### Modified Capabilities

None.

## Impact

- `crates/workspace-host/src/branch_publish.rs` (new), `service.rs`, `mcp.rs`, `guard.rs`, `publish.rs` (shared title check; the test GitHub answers `gh pr list`).
- `skills/core/communication.md` (v17), `skills/core/coordinator.md` (v26), `tests/contracts.rs`, the desktop's Skills page labels, `docs/DEVELOPMENT.md`.
