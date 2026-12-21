## 1. Host

- [x] 1.1 Guard the JSON reads of the interrupted-turn, resume and stopped-by-parent notes with `json_valid`, and name each note query with `.context`.
- [x] 1.2 `Actor::prompt` leaves out a note or the open-questions reminder when it fails, and logs it with the session id; `open_attention` skips an item whose data is not JSON.
- [x] 1.3 `start_failed` holds the input it would have taken, clears an earlier `held`, and records `start_failed_at` and `failed_starts`; Retry keeps them, Skip, a hold and the next turn clear them.

## 2. Desktop

- [x] 2.1 The error card shows when the start last failed, to the second.

## 3. Tests

- [x] 3.1 Runs whose `detail` and `messages` are not JSON: the turn starts, and the stopped-by-parent note that cannot be read is logged by name.
- [x] 3.2 A Retry whose start fails again counts a second failure; Skip cancels the failed input and keeps a message sent since; the card's wording differs within one second.
- [x] 3.3 Skip after a failed start keeps a later message queued when an earlier hold had marked the session held.
- [x] 3.4 An inbox item whose data is not JSON does not stop a turn's prompt.
