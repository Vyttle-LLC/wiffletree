## 1. Latest choices

- [x] 1.1 `ModelOption::now`, the lineup of latest choices with Fable, and the Codex family helpers
- [x] 1.2 Claude alias labels name the family, with "now …" from `resolvedModel` or the displayName
- [x] 1.3 The Codex catalog puts each family's latest choice above its pinned IDs
- [x] 1.4 Model menus group "Follows the newest" above "Pinned" with the "now …" text

## 2. Resolution and upgrade

- [x] 2.1 `turn_profile` resolves a latest Codex value from the listed models, the last resolved ID, then the built-in one
- [x] 2.2 A start on a latest Codex value reads the list again in the background
- [x] 2.3 Migration `codex-latest` moves saved exact Codex choices to their family's latest value once
- [x] 2.4 Suggestions use Sol's latest value

## 3. Checks

- [x] 3.1 Tests for numeric family resolution, the fallbacks, the upgrade and the menu labels
