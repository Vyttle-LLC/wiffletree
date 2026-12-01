Each stage ships on its own, in this order.

## 1. Provider choice

- [x] 1.1 `selection.rs`: resolve a line's choice on a named provider, with refusals that name the rows that have one, strict waiting, and a reviewer on a skip row waiting.
- [x] 1.2 `assign_ticket`: `provider` and `reason`, a `reason` alone refused; `verify_ticket` refuses `provider`, pointing to `assign_ticket` or a council; the tool descriptions updated.
- [x] 1.3 The agent's model reason and the chat's "Chosen by Wiffletree" line for a requested provider; the waiting reason names it.
- [x] 1.4 `coordinator.md` and `communication.md`: a coordinator may name a provider, never a model; new versions.
- [x] 1.5 Tests: a provider chosen while the first choice is free; every refusal (no choice on the provider, signed out, reason alone, provider alone, `provider` on `verify_ticket`); spent and waiting with one parent message; a reviewer on a skip row waiting rather than skipping; small work; a Space row; an existing agent returned unchanged; no provider resolves as before.
- [x] 1.6 Docs: make the PRD's proposed provider-choice passage current; `docs/host-protocol.md` and `docs/FEATURES.md`.

## 2. Skills page and installed skills check

- [x] 2.1 Installed-skill discovery for Claude and Codex, without inference, at open and on Refresh; confirm the folders each CLI reads.
- [x] 2.2 The check of backticked and namespaced skill names before an agent starts, and the warning when a verifier instruction is saved.
- [x] 2.3 The Skills page: Ways of working moved from Behaviors' Advanced, Brain procedures read-only, Installed with its marks; Behaviors loses Advanced.
- [x] 2.4 Tests: discovery of each CLI's folders and an unreadable one; a Codex verifier naming a Claude-only skill refused; a skill both providers have; a skill's name used as a plain word, such as "nix develop", or a backticked span such as `nix develop --command cargo test`, not refused; a name no CLI has not recognised; Behaviors without Advanced; the out-of-date mark on the Skills row.
- [x] 2.5 Docs: the PRD's Skills page and installed-skills passages, the README's skills section, `docs/FEATURES.md`.

## 3. Councils

- [ ] 3.1 The Council row: table rules, loading an older table, the suggested setup, the Models page row with No model, Space overrides.
- [ ] 3.2 Council skills: the header parser, stock Code council and Second opinion, the human's own councils, the store, history and the council editor.
- [ ] 3.3 The council member core and `reply_to_council` with its checks.
- [ ] 3.4 `convene_council`: refusals, detached read-only worktrees, members on `claude`, `codex` and `other`, wait and skip, rounds mode, the five-member and one-at-a-time caps.
- [ ] 3.5 Combining, the `CouncilResult` record, restart, the coordinator's message and the Tickets panel's council view.
- [ ] 3.6 Tests: each refusal; a member that commits is discarded; ignored build output kept; a reply missing a criterion; a member with no reply; majority, ties and dissent in compare; rank order and its tie-breaks, including three members ranking A, B, C and two ranking B, C, A giving A first, and A, B, C / B, C, A / C, A, B giving A, B, C by letter; rounds; wait and skip; a restart mid-council; `accept_ticket` and `publish_ticket` unaffected by any result.
- [ ] 3.7 Docs: the PRD's councils passage, `docs/host-protocol.md`, `docs/FEATURES.md`.

## 4. Attempts, Bake-off and Hill climb

- [ ] 4.1 The `Attempt` record, `create_attempt`, `assign_ticket` with `attempt`, the agent lookup keyed by attempt, role and focus, and older tickets read as one attempt.
- [ ] 4.2 `keep_attempt`, and the refusals of `verify_ticket`, `accept_ticket`, `publish_ticket` and `merge_ticket` while several attempts are open.
- [ ] 4.3 `start_method` and the `MethodRun` record: frozen rubric, round cap, best commit.
- [ ] 4.4 Stock method skills Standard, Bake-off and Hill climb, carried in the coordinator's instructions, with rules, rewrite and history; listed on the Skills page.
- [ ] 4.5 The Tickets panel's hill climb and bake-off views, as drawn, light and dark.
- [ ] 4.6 Tests: a second and third attempt and a fourth refused; an implementer assigned to B while A's exists gets its own session, and a repeat for B returns B's; after keeping B, a call without `attempt` returns B's; an attempt after a cycle refused; keeping A and keeping B, with branches kept and worktrees removed; keeping while another attempt works refused; keeping A after B reported last takes A's reported state, in both orders (A ready then B blocked, A blocked then B ready); a run's rubric change refused; best commit moves only on better; the round cap; a bake-off and a hill climb end to end, each ending with a passed `verify_ticket` before acceptance.
- [ ] 4.7 Docs: the PRD's attempts and methods passages, `docs/host-protocol.md`, `docs/FEATURES.md`.
