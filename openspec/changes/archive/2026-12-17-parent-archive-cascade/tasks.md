## 1. Host

- [x] 1.1 `archive_change` adds each open child's session tree to the parent's archive, checking each child's worktrees with its name, and records the parent's `archived_children` activity.
- [x] 1.2 `archive_session` counts the children's discarded work; the close check refuses only a restore.

## 2. Desktop

- [x] 2.1 Archive project asks first for a parent with open children, naming them.

## 3. Tests

- [x] 3.1 A cascade with two children, one already archived, and restore staying single.
- [x] 3.2 A child's uncommitted work refuses the whole archive and names the child; discard archives all.
