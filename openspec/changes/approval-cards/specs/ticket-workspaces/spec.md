## MODIFIED Requirements

### Requirement: A ticket may stack on another ticket in its repository
`create_ticket` with `stack_on` SHALL accept only a ticket of the same project and repository that is not closed, and SHALL otherwise refuse, naming the parent and why, and create nothing. The ticket SHALL record the parent as `stacked_on`, and `workspace_context` SHALL show it on the ticket's full and short entries. A stacked ticket SHALL be measured against its parent's branch: the reviewers' base and diff, the size a publish reports, its changed files, its log entries' commits, and whether a later commit has the verified commit's patch. Once the parent's pull request has merged and the ticket is rebased onto where it landed, all of these SHALL measure from where the rebased commit left that branch. A later commit SHALL NOT count as having that patch because it has it against the repository's base. A stacked ticket SHALL record its parent's `base`, so its base once the parent has merged is the parent's. Without `stack_on`, creation and measurement SHALL be unchanged.

#### Scenario: Stacked on a reviewed ticket
- **WHEN** the coordinator creates "Child" with `stack_on` naming a ticket whose branch has two commits
- **THEN** the child's worktree starts at the parent's branch tip and its `stacked_on` is the parent's id

#### Scenario: A parent elsewhere
- **WHEN** `stack_on` names a ticket in another repository, in another project, a closed ticket or no ticket
- **THEN** creation is refused with the reason and no worktree or branch is created

#### Scenario: Reviewers see only the child's changes
- **WHEN** a verifier starts on a stacked ticket with one commit of its own
- **THEN** its base is the parent's branch tip and its diff is that one commit

#### Scenario: The parent gains a fix
- **WHEN** the parent gains a commit and the child is rebased onto it
- **THEN** the child's HEAD still has the verified commit's patch, and accepting or publishing it needs no new review

#### Scenario: Stacked on a ticket with a base
- **WHEN** the coordinator creates "Child" with `stack_on` naming a ticket created with `base` `release`
- **THEN** the child's `base` is `release`
