## 1. Size

- [x] 1.1 Publish size, changed files and log entry commits measure from where the commit was built. Test a child rebased off a squash-merged parent and off a merge commit.
- [x] 1.2 `CommitCounts` beside the size's text, with whether they are since the last push.

## 2. Frozen reason

- [x] 2.1 `PublishRequest.ask` and `approved`, `RetargetRequest.ask`, each with a serde default and left out when none.
- [x] 2.2 `answer_publish` covers every step only for a reason that is frozen and still stands; `start_step` asks again what a card promised.
- [x] 2.3 `same_as_ended` when the item that opens another pull request is raised.

## 3. Card

- [x] 3.1 `workspace-core/src/card.rs`: the types, the bound, the cleaning and the sentences, with those outside the approved table in one block.
- [x] 3.2 `workspace-host/src/cards.rs`: the facts, and the card of each waiting approval in the snapshot.
- [x] 3.3 Names an agent can choose stand in host text as visible ASCII.

## 4. Answer

- [x] 4.1 `ResolveAttention.revision`, checked in the turn that resolves, before anything does.
- [x] 4.2 The branch check off the host thread, at most every 5 seconds while a publish waits.

## 5. Note

- [x] 5.1 How each publish, merge and retarget ends, as a type.
- [x] 5.2 The note, under a prefix only the host creates, closed by no agent.

## 6. Docs

- [x] 6.1 `docs/host-protocol.md`, `docs/remote-protocol.md`, `docs/DEVELOPMENT.md`, `docs/PRD.md`.
