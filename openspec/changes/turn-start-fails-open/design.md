## Context

On 2026-12-19, after v0.28.0 started at 13:15:33, three turn starts failed with "malformed JSON: Error code 1: SQL logic error" until 14:08, when turns started again with no host restart. rusqlite's message names no query, and no `provider_runs` row for those starts exists, so each start failed before its run was recorded: in `Actor::prompt` or earlier in `launch`.

## The query

The strongest candidate is `interrupted_turn_note`. v0.28.0 added `instr(COALESCE(json_extract(detail,'$.result.error'),''),?2)!=1` to it, so the query now runs `json_extract` over the `detail` of every `failed` or `interrupted` run in every session, not only the matching one. One such row whose `detail` is not JSON makes SQLite fail the whole statement with "malformed JSON". `json_each(messages)` fails the same way for a row whose `messages` is not JSON. The v0.27.0 query had no `json_extract` in its filter, and returns the right row over the same data.

Row shape that reproduces the message: `provider_runs(outcome='failed', detail='not json')` in any session. `messages='not json'` fails the same way.

## Not reproduced from the live store

The live store does not hold such a row today, and its history says one could not have been there and gone:

- Every `detail`, `messages`, `data` and `attachments` column is valid JSON (only `activity.detail`, which is plain text and read by no JSON function, is not).
- `provider_runs` has never lost a row: its row count equals its largest rowid.
- Every writer of `detail` uses `json_set(detail,…)`, which fails rather than repairs a bad value.
- Between the last failure (14:02:32) and the first start that worked (14:08:38), no row in any table was written apart from quota readings, which no turn-start query reads as JSON.

The bundled SQLite, a temporary trigger or connection state that a later pass cleared remain possible causes and were not proven. So the fix does not depend on finding the row: no turn-start note can stop a turn.

## Decisions

- **Guard like `IS_TURN_RUN`.** `run_detail(path)` reads `CASE WHEN json_valid(detail) THEN json_extract(detail,path) END`, and `json_each` reads `messages` only when it is valid. A `CASE` is used because SQLite does not promise the order in which it evaluates `AND` terms.
- **Fail open, by name.** Each note query has a `.context(...)` naming the note. `Actor::prompt` leaves out a note that fails, logs `Workspace turn note: <session>: <error>` and records a `turn_note_failed` activity with the error. The open-questions reminder fails open the same way, and `open_attention` leaves out an inbox item whose data is not JSON, since its `json_extract` reads every item in the project. The instructions still fail the start.
- **A failed start holds its own input.** `start_failed` marks the messages that start took (at most `MAX_TURN_MESSAGES`) `held`, as an interrupted turn's are: Retry queues them again, and Skip cancels them alone, leaving anything queued beyond or since. Marking the session `held` instead would make Skip cancel every queued message, so `start_failed` also clears a `held` left from an earlier model hold.
- **Each failure changes the card.** `start_failed` records `start_failed_at` and counts `failed_starts`; the card reads "Could not start 2 times, last at 13:25:30.", so a Retry that fails within the same second still shows. Retry keeps the count; Skip, a hold and the next turn clear both.
