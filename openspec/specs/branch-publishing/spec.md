# branch-publishing Specification

## Purpose
Names how the project coordinator opens or updates a pull request from one branch on origin into another with `publish_branch`, such as a plan's feature branch into the default branch, without pushing or merging.

## Requirements

### Requirement: A coordinator opens a branch's pull request into its base
The workspace SHALL offer the project coordinator, and no other role, a `publish_branch` tool taking `repository_id`, `branch`, an optional `base` defaulting to the branch the repository's base tracks on origin, and `title` and `body`. The host SHALL open a pull request from `branch` into `base` with that title and description, or, when an open pull request from `branch` into `base` already exists, change its title, description or both, as given, instead of opening another. It SHALL do so without asking, in any repository the project uses. The host SHALL never push a ref and never merge, and SHALL reply with the pull request's number and URL.

#### Scenario: A plan's feature branch into main
- **WHEN** the coordinator calls `publish_branch` with `branch` `feature/login-flow`, a title and a body
- **THEN** one pull request from `feature/login-flow` into `main` is opened and the reply has its number and URL

#### Scenario: Calling again updates it
- **WHEN** the coordinator calls `publish_branch` again for the same branch and base with a new title
- **THEN** the open pull request's title is changed and no other pull request is opened

#### Scenario: Other roles
- **WHEN** an implementer calls `publish_branch`
- **THEN** the call is refused and nothing is sent

### Requirement: Branch publishing refuses what it must not send
The host SHALL refuse `publish_branch`, sending nothing and saying why, when the project does not use the repository, `branch` is not a bare branch name, such as `owner:branch` or a name starting with `refs/`, `branch` is protected (see protected-branches), `branch` is `base`, or no pull request is open and `title` is missing. A refusal from GitHub, such as a branch not on origin or with no commits the base lacks, SHALL be returned as GitHub gives it.

#### Scenario: Refusals
- **WHEN** the coordinator names a repository its project does not use, a protected branch, the base itself, or leaves out the title on a first open
- **THEN** nothing is sent and the result says which

#### Scenario: GitHub refuses
- **WHEN** GitHub refuses to open the pull request
- **THEN** the result carries GitHub's reason

### Requirement: Opening the plan's pull request is how a plan ends
The communication contract SHALL say that only the coordinator opens a pull request between branches, with `publish_branch`. The coordinator core SHALL say that once a plan's tickets are merged into its feature branch, the coordinator opens the feature branch's pull request into the default branch with `publish_branch` without asking, then tells the human it is ready to merge, and that only the human merges it. The guard's refusals of a push and of `gh pr create` SHALL name `publish_branch`.

#### Scenario: A coordinator's instructions
- **WHEN** a coordinator's turn is composed
- **THEN** its core says to open the feature branch's pull request with publish_branch without asking and tell the human, and that only the human merges into a protected branch, including a feature branch into the default branch
