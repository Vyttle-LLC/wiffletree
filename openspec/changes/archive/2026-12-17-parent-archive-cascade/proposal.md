## Why

The human wants to close a parent project in one step. Today the host refuses to archive a parent while any child is unarchived, so the human archives every child by hand first.

## What Changes

- **BREAKING** Archiving a parent project archives each of its unarchived children in the same change, as if each had been archived on its own: sessions archived, schedules and processes stopped, open tickets' worktrees removed. Children already archived are left as they are.
- All or nothing: when any child would be refused, such as uncommitted work without discard, nothing is archived, and the refusal names the child. The human's discard choice applies to the parent and its children.
- The parent's activity names the children archived with it; each child records its own archived activity.
- Restoring is unchanged: restoring the parent restores only the parent, and restoring a child while its parent is archived is still refused.
- The desktop asks before archiving a parent with open children, naming them.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `parent-projects`: archiving a parent cascades to its open children instead of being refused.

## Impact

- `crates/workspace-host/src/lib.rs` (`archive_change`, `archive_session`), `parents.rs` (the restore check and the open children's trees).
- The desktop's archive action in `shared.rs`, from the sidebar and the inspector.
- Tests in `crates/workspace-host/tests/parent_projects.rs` and `archive.rs`.
