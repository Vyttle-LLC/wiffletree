## ADDED Requirements

### Requirement: A turn-start note never stops a turn
The notes a turn's prompt carries about its past (the interrupted turn its input came from, the restart's resume note with its timers and missed fires, the stop by its parent, a timer fire's status, and the reminder of its open questions) SHALL NOT stop the turn. An inbox item whose data is not JSON SHALL be left out of the open questions rather than fail them. Their queries SHALL read a run's `detail` and `messages` only where those hold valid JSON, so one bad row in any session cannot fail them. A note that cannot be built SHALL be left out of the prompt, the turn SHALL start, and the host SHALL log the error, naming the note, with the session's id, in its log and in the session's activity.

#### Scenario: Another session's run is not JSON
- **WHEN** a session's failed run has `detail` and `messages` that are not JSON, and another agent's turn starts
- **THEN** the turn starts, and its interrupted-turn note is built from the valid rows

#### Scenario: A note cannot be read
- **WHEN** an agent's last turn was stopped by its parent and that run's `detail` is not JSON
- **THEN** the turn starts without the stopped-by-parent note, and the activity names "The stopped-by-parent note" and its error

### Requirement: A failed start says so again on each Retry
A turn that could not start SHALL hold the input it would have taken, and only that input, and SHALL record on the session's runtime when it failed and how many starts in a row failed, which the error card SHALL show. Retry SHALL queue that input again; when that start fails too, the card SHALL show the new count and time, so it changes even within the same second. Skip SHALL cancel the held input alone, leaving messages queued beyond it or since, even when an earlier hold had marked the session held. Skip, a hold and the next turn that starts SHALL clear the count and time.

#### Scenario: Retry fails again
- **WHEN** a coordinator's turn could not start, and the human presses Retry and the start fails again
- **THEN** the session is disconnected again with its input held, and the card says it could not start 2 times, with the last time

#### Scenario: Skip after a failed start
- **WHEN** a turn could not start, a message arrives for the session, and the human presses Skip
- **THEN** the failed start's input is cancelled, the new message stays queued, and the error, count and time are cleared
