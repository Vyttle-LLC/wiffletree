## 1. Core

- [x] 1.1 Add `VerifierRun.blocked_on`, `PublishRequest.reason` with who gave it, and `MergeRequest.reason`, each loading from records without them.
- [x] 1.2 Split `Verification::unchecked` into held back and didn't run, with `down_cause` from a session and its runtime; group the review line by result.
- [x] 1.3 Give approval card rows a value that marks an agent's own words and errors; add Held back, Didn't run and Why you rows, the titles that name what is missing, and the note.
- [x] 1.4 Unit tests for the review line, titles and rows: held back, didn't run, findings only, mixed.

## 2. Host

- [x] 2.1 `report` refuses a verifier's blocked report without `blocked_on`; store it on the run.
- [x] 2.2 Backfill `blocked_on` for older blocked runs from their report's first line when the store opens.
- [x] 2.3 `publish_ticket` and `merge_ticket` take `reason`: required after a blocked review without a waiver, refused otherwise.
- [x] 2.4 The blocked-cycle message leads each held-back verifier with its `blocked_on`; the keeper's withdrawn-review list says held back.
- [x] 2.5 Pass each verifier's down cause to the cards; update tool descriptions.
- [x] 2.6 Host tests for the two refusals and an old record; update the assertions that expect "could not check" or "Did not check".

## 3. Desktop

- [x] 3.1 Draw Said and Error row values on the approval card.
- [x] 3.2 The ticket pin's second line and its Blocked or Verifier down pill.

## 4. Docs and checks

- [x] 4.1 Copy the study to `design/mockups/current/blocked-review-approval.html` and list it in `design/README.md`.
- [x] 4.2 Update docs that describe the card's rows or these tools.
- [x] 4.3 fmt, clippy and tests for the touched crates. Host tests that push to a local bare repository are refused by the agent git guard here and run in CI only.
