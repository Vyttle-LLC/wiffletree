## Why

The human said the models are out of date for both Claude and Codex: "If I say Opus latest then switch to latest." Claude rows store aliases that already move, but the menu labels them "Opus 5.5 · latest", which reads as fixed. Codex rows store exact IDs such as `gpt-6.1-sol` and never move, so they stay behind when the CLI lists a newer version. The suggestions and the built-in catalog also name `gpt-6.1-sol` by version.

## What Changes

- Each provider offers one "latest" choice per family, labelled by family alone ("Opus · latest", "Sol · latest"), with the version it runs today in grey ("now Opus 5.5"). Model menus group "Follows the newest" above "Pinned", and exact versions stay selectable as pinned.
- Claude keeps storing its aliases; only the label and the "now …" text change.
- Codex gains a stored family-latest value, `gpt-latest-<family>`. A turn start resolves it to the newest ID of that family from the CLI's `model/list`, comparing versions numerically, and the run records the ID it resolved to. An unreadable list falls back to the ID the family last resolved to, then to a built-in ID, so a start never fails for it.
- A one-time upgrade moves this Mac's saved Codex choices on an exact ID to their family's latest value.
- The suggested table uses Sol's latest value, the built-in catalog lists only latest choices and adds Fable, and reasons name Codex choices "Sol · latest".

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `model-routing`: latest choices for each family, Codex family resolution at turn start, and the one-time upgrade of saved Codex choices.

## Impact

- `crates/workspace-core/src/models.rs`: `ModelOption::now`, the lineup, family helpers and `with_codex_latest`.
- `crates/workspace-core/src/suggestion.rs`: Sol's latest value in the seeded rows.
- `crates/workspace-host/src/runtime.rs`: Claude's alias labels and Codex's latest choices.
- `crates/workspace-host/src/policies.rs`, `selection.sql`, `lib.rs`: resolution in `turn_profile`, the `codex_latest` table and the `codex-latest` migration.
- `crates/workspace-host/src/service.rs`: a start on a latest Codex choice reads the list again in the background.
- `crates/workspace-desktop/src/models.rs`, `models_view.rs`: menu groups and the "now …" text.
- Follow-up, out of scope: `pricing.rs` has no cost estimate for the new Codex IDs.
