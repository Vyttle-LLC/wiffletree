## Context

`create_branch` (branches.rs) is the model: the coordinator's call is checked against the store on the host thread, then one thread runs Git and answers the call. `publish_ticket` guards pushes with owner checks, reviews and Inbox approvals; a pull request between two branches already on origin pushes nothing.

## Goals / Non-Goals

**Goals:** one call opens `feature/x → main` and returns its URL; a second call edits the same pull request; nothing is pushed or merged.

**Non-Goals:** approvals, owner re-confirmation, tracking the pull request afterwards, refusals GitHub already makes.

## Decisions

- **No approval gate.** Opening a pull request from a branch already on origin sends no code and merges nothing; the human still merges. The tool runs in any repository the project uses.
- **Host checks only what GitHub would not.** The project uses the repository, the branch is not protected (a protected branch is never a plan's head), branch ≠ base, and a title on a first open. A branch missing from origin, or one with no new commits, is GitHub's refusal, passed on as `gh` prints it.
- **One per (branch, base).** `gh pr list --head --base --state open` finds the open pull request; if there is one, `gh pr edit` changes only the fields given, otherwise `gh pr create` opens one. Every call names `github.com/<owner>/<name>`, from the repository's stored GitHub identity, so `GH_HOST` cannot redirect it.
- **Answered in the call.** As with `create_branch`, a thread runs `gh` and answers the tool call with the number and URL; nothing is stored, so nothing is left to end at a restart.

## Risks / Trade-offs

- [A coordinator opens a pull request the human did not expect] → It can only open into a branch, never merge; the coordinator core makes it the plan's standard last step and tells the human.
