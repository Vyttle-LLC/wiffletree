## Why

A publish or merge approval after a blocked review says only "Codex could not check" and has a "Did not check" row. In a real case the Codex verifier reviewed the change, found no defects, and reported `blocked` because it needed CI evidence that exists only once the pull request is open. The human read the card as "Codex is broken" and could not tell otherwise. The card also never says why the coordinator is asking. A coordinator cannot waive a review in which a verifier did not check, so these cases always reach the human. A verifier that is really down, because its turn failed, it is not signed in, it waits on a usage limit or it never reported, is first noticed on an approval card, if at all.

On November 30, 2026 the human approved the study `design/mockups/current/blocked-review-approval.html`.

## What Changes

- A verifier's `blocked` report needs `blocked_on`: one line of at most 200 characters, in its own words, saying what it needs before it can sign off. The host refuses a verifier's blocked report without it and stores it on the verifier's run.
- A verifier that did not sign off is either held back, because it reported blocked, or didn't run, because it never reported. For a verifier that didn't run, the card and the pin show the cause the host knows: its failed turn, a usage-limit hold, every model its row allows being spent, held input, being stopped, or being archived while the cycle ran. Otherwise they say it never reported.
- Approval cards replace the "Did not check" row with "Held back" rows, each showing the verifier's `blocked_on` as its own words, and "Didn't run" rows, styled as errors.
- `publish_ticket` and `merge_ticket` take `reason`: one line of at most 300 characters saying why the human should decide. It is required when the review ended blocked and no waiver is in effect, and refused otherwise. The card shows it in a "Why you" row as the caller's own words.
- After a blocked review the title names what is missing, such as "Publish without sign-off from Codex?" or "Publish with 1 blocking finding open?", or both. When a verifier did not sign off, the note says the coordinator cannot waive it.
- The coordinator's message for a blocked cycle leads each held-back verifier with its `blocked_on` line.
- The coordinator's pinned ticket table shows a second line for a ticket whose current cycle has a verifier that held back, with a yellow Blocked pill, or one that didn't run, with a red Verifier down pill, as soon as the host knows, while the cycle still runs.
- Records from before this change load: a blocked run without `blocked_on` is given the first line of its report body when the host opens the store, or shows "no reason given".

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `ticket-verification`: blocked reports carry `blocked_on`; held back and didn't run are told apart; the blocked-cycle message and the ticket pin show them.
- `ticket-publishing`: the blocked-review approval names what is missing, shows held-back and didn't-run verifiers and the caller's `reason`.
- `ticket-merging`: `merge_ticket` takes `reason`, and the merge approval shows it and names what is missing.

## Impact

- `crates/workspace-core`: `VerifierRun.blocked_on`, `PublishRequest.reason`, `MergeRequest.reason`, `Verification::not_signed_off`, `down_cause`, approval card rows, titles and notes.
- `crates/workspace-host`: `report` refuses a verifier's blocked report without `blocked_on`; `publish_ticket` and `merge_ticket` take `reason`; the blocked-cycle message; the PR keeper's withdrawn-review wording; a backfill of `blocked_on` for older records; tool descriptions.
- `crates/workspace-desktop`: the approval card's Held back, Didn't run and Why you rows; the ticket pin's alert line and pill.
- `docs/PRD.md`, `docs/host-protocol.md` where they describe these rows or tools.
