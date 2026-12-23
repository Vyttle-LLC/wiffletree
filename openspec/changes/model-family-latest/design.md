## Context

The approved mockup is `projects/wiffletree/mockups/model-latest.html`. Wiffletree reads Claude's models from the `initialize` control request and Codex's from app-server `model/list`, through the host, when the Models page opens and at its Refresh; the host keeps the last list in `listed_models`.

## Decisions

- **Codex encoding: `gpt-latest-<family>`.** For example `gpt-latest-sol`. A Codex ID's family is its last segment (`gpt-6.2-sol` → `sol`), and its version is the segment after `gpt-`. `latest` is not a number, so the value can never be mistaken for an exact ID, and its last segment is still the family. Only IDs of the form `gpt-<numbers>-<family>` have a family; others, such as `codex-mini-latest`, stay exact.
- **Versions compare numerically.** The version splits on `.` into numbers and compares as a list: 6.10 > 6.3 > 6.2 > 6.1 > 6 > 5.6.
- **Resolved when a turn starts.** `Host::turn_profile`, which every turn and compaction start reads, resolves a latest Codex value. `launch` then pins the resolved profile on the session's runtime and records it in the run's `detail`, so the agent keeps that ID for the rest of its life and the run shows what it ran. An agent given a latest value shows "Sol · latest" until its first turn.
- **Never blocks, never fails.** Resolution reads the host's last `model/list`, never the CLI itself, so the host thread does not wait on Codex. Each resolution remembers its ID in `codex_latest(family, model)`. With no list in memory, the family's remembered ID is used, and without one the built-in ID (`built_in_newest`: the newest every supported CLI lists, Sol's for an unknown family, since a start saves the ID it resolved to). A start on a latest Codex value then reads the list again in the background, so the next start resolves against a fresh one. The table holds one ID per family, which is what each row of that family last resolved to.
- **Claude aliases stay.** The CLI already moves `opus` to the newest Opus. Its label becomes the displayName without version numbers plus "· latest", and `now` comes from `resolvedModel` (as "Opus 5.5"), else the displayName.
- **Menus group by `follows_newest`.** A Claude alias or a Codex latest value goes under "Follows the newest", anything else under "Pinned". The Codex catalog puts each family's latest choice first, newest family first.

## The one-time upgrade

Migration `codex-latest` runs once per store, after the table's earlier migrations. In this Mac's saved table (`model_selection`), every Codex choice on a versioned exact ID, in a first or then choice of any line, becomes its family's latest value at the same effort. Claude choices are untouched. Running agents keep the models they were given. Once the migration is recorded, a Codex choice the human pins to an exact ID stays pinned. A Space's overrides in its shared `space.yaml` are not rewritten; the human can change them on the Models page.

## Risks

- `built_in_newest` names versions. It is used only when the list has never been read on this Mac and no start has resolved the family, and it no longer seeds the table or the catalog.
- Cost estimates in `pricing.rs` do not know the new Codex IDs; that is a follow-up.
