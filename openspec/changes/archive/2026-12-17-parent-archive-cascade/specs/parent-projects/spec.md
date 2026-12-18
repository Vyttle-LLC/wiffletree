## REMOVED Requirements

### Requirement: A parent stays open while a child is open
**Reason**: The human wants to archive a parent and its children in one step.
**Migration**: Replaced by "Archiving a parent archives its open children".

## ADDED Requirements

### Requirement: Archiving a parent archives its open children
The human SHALL close a project by archiving it, and no workspace tool SHALL archive a project. Archiving a parent SHALL archive each of its unarchived children in the same change, as if each child had been archived on its own: its sessions archived, its schedules and processes stopped, and its tickets' worktrees removed under the same rules. Children already archived SHALL be left as they are. The change SHALL be all or nothing: when archiving any child would be refused, such as for uncommitted work without discard, nothing SHALL be archived and the refusal SHALL name that child and the reason. The human's choice to discard uncommitted work SHALL apply to the parent and all its children. Each child SHALL record its own archived activity, and the parent's activity SHALL name the children archived with it. Before archiving a parent with open children, the desktop SHALL ask, naming those children and saying they are archived too, and SHALL change nothing when the human cancels. Restoring a parent SHALL restore only the parent; the human restores each child on its own. The host SHALL refuse to restore a child whose parent is archived, naming the parent. The desktop SHALL show a refusal's words.

#### Scenario: Archiving a parent with open children
- **WHEN** the human archives "Light themes" while its children "Daylight variant" and "Generated palette check" are unarchived
- **THEN** all three are archived in one change, each child records its archived activity, and the activity of "Light themes" names both children

#### Scenario: A child that cannot be archived
- **WHEN** the human archives "Light themes" without discarding, and a ticket of "Generated palette check" has uncommitted work in its worktree
- **THEN** nothing is archived, and the refusal names "Generated palette check" and the ticket

#### Scenario: A child already archived
- **WHEN** "Daylight variant" is archived and the human archives its parent "Light themes"
- **THEN** "Light themes" is archived, "Daylight variant" is left as it was, and the parent's activity names only the children archived with it

#### Scenario: The desktop asks first
- **WHEN** the human chooses Archive project on "Light themes" while "Generated palette check" is unarchived
- **THEN** the desktop asks first, naming "Generated palette check" and saying it is archived too

#### Scenario: Restoring the parent stays single
- **WHEN** the human restores "Light themes" after archiving it with its children
- **THEN** "Light themes" is restored and its children stay archived

#### Scenario: Restoring a child first
- **WHEN** the human restores "Redo sponsor page" while its parent "Sponsorships" is archived
- **THEN** the host refuses, saying to restore "Sponsorships" first
