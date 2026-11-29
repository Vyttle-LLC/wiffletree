## Why

One row of Who runs what fixes three things together: the role, its way of working and its model. So a coordinator cannot ask for Claude or Codex when the work calls for it, cannot run two attempts at the same work, and cannot ask several reviewers which version is better. Verifier "skills" are free text, such as "Run reviso:style with Codex", that nothing checks, and Codex has no installed skills on this Mac, so that instruction cannot work.

Michael approved the study in `ui/mockups.html` and this split: a Wiffletree ability is anything a skill, instructions to a model, cannot do safely; everything that is judgement or wording is a skill.

## What Changes

Three host abilities:

- **Provider choice.** `assign_ticket` takes an optional `provider`, `claude` or `codex`, with a required `reason`; `verify_ticket` does not, and refuses one. The row's choice on that provider supplies the model and effort, and the table is unchanged. The choice is strict: a spent provider means waiting for its reset, never the other provider. A row with no choice on that provider refuses, naming the rows that have one. Without `provider`, nothing changes. Coordinators still never choose a model.
- **Attempts.** A ticket may have up to three attempts, each with its own branch, worktree and implementer. The coordinator keeps one; the others close with their branches kept. The kept attempt continues as an ordinary ticket.
- **Councils.** `convene_council` starts a council's members read-only on their providers, gives each the subject and a rubric, collects replies in a fixed format, combines them by majority per criterion with dissent kept, and stores the result on the ticket. Members resolve on a new **Council** row of Who runs what. A council result never accepts or gates a ticket.

Everything else is skills:

- **Council skills**: a short Markdown header (name, "Use it", members by provider with one-line duties, how they work, if spent) and instructions for members. Code council and Second opinion ship with Wiffletree; the human can add their own and edit any, with history.
- **Method skills**: Standard, Bake-off and Hill climb, Wiffletree's own, each with the human's rules. The coordinator picks one per ticket, or the human asks for one in chat. `start_method` records a run: its method, council, round cap and frozen rubric.
- **Installed skills**: the Claude and Codex skills found on this Mac, listed read-only. Wiffletree checks that the chosen provider has a skill an instruction names before starting an agent or a council member, and warns when such an instruction is saved.
- **A Skills page** beside Behaviors holds Wiffletree's skills (Methods, Councils, Ways of working, Brain procedures) and This Mac's installed skills. Behaviors goes back to being only Behaviors.

## Capabilities

### New Capabilities

- `councils`: convening a council of read-only members, its fixed reply format, how replies combine, where results are kept, method runs and their rubrics.

### Modified Capabilities

- `model-routing`: a coordinator may name a provider; the Council row.
- `skills`: council and method skills, installed skills and their check, and the Skills page split from Behaviors.
- `ticket-workspaces`: a ticket may have up to three attempts.
- `workspace-host`: `assign_ticket` accepts `provider` with `reason` and takes `attempt`; `verify_ticket` refuses `provider`, pointing to `assign_ticket` or a council.
- `ticket-verification`: `verify_ticket` refuses `provider`, and refuses while a ticket has several open attempts.
- `agent-lifecycle`: a ticket's agents are looked up by attempt, role and focus, and `keep_attempt` archives the implementers of attempts not kept.

## Impact

- `workspace-core`: `selection.rs` resolves a row's choice on a named provider and the Council row; new `Attempt`, `CouncilSkill`, `CouncilResult` and `MethodRun` records.
- `workspace-host`: `assign_ticket`, `verify_ticket`, new `convene_council`, `reply_to_council`, `start_method`, `create_attempt` and `keep_attempt` tools; a council member core; stock council and method skills under `skills/`; installed-skill discovery; `coordinator.md` and `communication.md` get new versions.
- `workspace-desktop`: the Skills page, the council editor, the Council row on Models, the chat's "Chosen by Wiffletree" line for a requested provider, and the Tickets panel's run, council and attempt views.
- `docs/PRD.md`, `docs/host-protocol.md`, `docs/FEATURES.md`.
- Older stores load unchanged: a table with no Council row has none, and a ticket with no attempt record has one attempt, its own.

## Out of scope

- Councils a Space ships in its repository; this change keeps councils in the shared settings.
- The human approving a rubric before a run.
- Methods the human writes.
- A Convene button; the human asks the coordinator in chat.
- `verify_ticket` as a "gate council". `convene_council` is shaped so it could take over review later, but this change does not specify it.
