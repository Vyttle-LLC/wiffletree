## Why

An approval's prompt lists facts and never says why the human is asked or what each answer does, and it mixes the host's words with agents'. Michael approved the approval cards on November 29, 2026 (Vyttle-LLC/wiffletree-ios, `design/approval-cards.md`). Its first step, the phone drawing the prompt, is merged. This is its second: the host's own field, for publish, merge and retarget.

## What Changes

- **`Attention.card`.** Beside an unchanged `prompt`: the question, the reason, the risks and what each choice does, as fixed sentences chosen by stored facts. An agent's words are only in its marked blocks. An approval's card is made again for each snapshot and is not stored.
- **The reason is frozen.** A publish request stores why its item was raised, and a retarget the kind of its reason. An answer covers every step only when the frozen reason and the rules of now both say so, and a step the card promised to ask for asks again even when nothing would ask by then. These are the two places where an approval covers less than before, and a change of owner can only make an answer cover less.
- **A revision.** `ResolveAttention` gains an optional `revision`. An approval that names another card than the item has is refused and resolves nothing. A denial never is, and an answer without a revision is taken as before.
- **What changes while it waits** changes the card: a newer review and a branch with other changes take the approving button away. The branch is looked at off the host thread, with the check the answer makes.
- **A note** tells the human that something they approved did not happen, or may or may not have.
- **The size** of a stacked ticket rebased off its merged parent leaves the parent's change out, and its numbers are stored beside its text.

## Capabilities

### Modified Capabilities

- `ticket-publishing`: the card, the frozen reason, the revision, the branch check and the note.
- `ticket-merging`: the card, its revision and the note.
- `ticket-workspaces`: what a stacked ticket rebased off its merged parent is measured from.

## Impact

- `workspace-core`: `card.rs`, `Attention.card`, `PublishRequest` (`ask`, `approved`, `counts`, `same_as_ended`, `unreviewed`), `RetargetRequest.ask`, `ResolveAttention.revision`.
- `workspace-host`: `cards.rs`, `publish.rs`, `merge.rs`, `retarget.rs`, one event of the actor.
- Neither app draws a card yet. An older app ignores the field and sends no revision; a newer one against an older host finds no card. An older store loads unchanged, and a request from before has no card and is answered as before. v0.27.0 reads everything this stores and sends; a save there drops what it does not know, and the request is then one from before. The note is a question to v0.27.0: it can be dismissed there, and also answered, or closed by its coordinator.
- Permission, repository, evaluators, questions and Wiffletree's other notes get their cards in their own change.
