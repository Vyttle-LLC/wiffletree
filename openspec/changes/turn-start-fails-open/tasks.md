## 1. Host

- [x] 1.1 Guard the JSON reads of the interrupted-turn, resume and stopped-by-parent notes with `json_valid`, and name each note query with `.context`.
- [x] 1.2 `Actor::prompt` leaves out a note that fails, and logs it with the session id.
- [x] 1.3 `start_failed` holds the input it would have taken and records `start_failed_at` and `failed_starts`; Retry keeps them, Skip, a hold and the next turn clear them.

## 2. Desktop

- [x] 2.1 The error card shows when the start last failed, to the second.

## 3. Tests

- [x] 3.1 Runs whose `detail` and `messages` are not JSON: the turn starts, and the stopped-by-parent note that cannot be read is logged by name.
- [x] 3.2 A Retry whose start fails again counts a second failure; Skip cancels the failed input and keeps a message sent since; the card's wording differs within one second.
