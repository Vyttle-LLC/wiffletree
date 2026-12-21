## Why

On v0.28.0 every turn start on the Mac failed with "Could not start: malformed JSON: Error code 1: SQL logic error" for almost an hour. Retry and Skip on the error card seemed to do nothing. A note added to a turn's prompt, such as the one that names an interrupted turn, is a convenience: it must never stop the turn.

## What Changes

- The turn-start notes (the interrupted turn, the restart's resume note with its timers and missed fires, stopped by its parent, and a timer fire's status line) read a run's `detail` and `messages` only when they hold valid JSON, so one bad row cannot fail them.
- A note that still fails is left out of the prompt, and the turn starts. The host log and the session's activity name the note and its error.
- A turn that could not start holds the input it would have taken and records when it failed and how many starts in a row failed. The error card shows both, so a Retry that fails again always changes it, and Skip drops that input alone instead of starting it again.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `workspace-host`: turn-start notes fail open, and a failed start holds its input with the time it failed.

## Impact

- `crates/workspace-host/src/service.rs`: the note queries, `Actor::prompt`, `start_failed`.
- `crates/workspace-host/src/lib.rs`: `open_attention` skips an inbox item whose data is not JSON.
- `crates/workspace-host/src/service/scheduling.rs`: passes the failed start's input to `start_failed`.
- `crates/workspace-host/src/live.rs`: `reconcile_session` keeps the failure count on Retry and clears it on Skip.
- `crates/workspace-core/src/lib.rs`: `SessionRuntime::start_failed_at` and `failed_starts`.
- `crates/workspace-desktop/src/conversation.rs` and `wording.rs`: the error card's count and time.
