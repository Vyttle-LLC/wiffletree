## ADDED Requirements

### Requirement: A turn-start note never stops a turn
The notes a turn's prompt carries about its past (the interrupted turn its input came from, the restart's resume note with its timers and missed fires, the stop by its parent, and a timer fire's status) SHALL NOT stop the turn. Their queries SHALL read a run's `detail` and `messages` only where those hold valid JSON, so one bad row in any session cannot fail them. A note that cannot be built SHALL be left out of the prompt, the turn SHALL start, and the host SHALL log the error, naming the note, with the session's id, in its log and in the session's activity.

#### Scenario: Another session's run is not JSON
- **WHEN** a session's failed run has `detail` and `messages` that are not JSON, and another agent's turn starts
- **THEN** the turn starts, and its interrupted-turn note is built from the valid rows

#### Scenario: A note cannot be read
- **WHEN** an agent's last turn was stopped by its parent and that run's `detail` is not JSON
- **THEN** the turn starts without the stopped-by-parent note, and the activity names "The stopped-by-parent note" and its error

### Requirement: A failed start says so again on each Retry
A turn that could not start SHALL keep its input held and SHALL record on the session's runtime the time it failed, which the error card SHALL show to the second. Retry SHALL queue the input again; when that start fails too, the card SHALL show the new failure's time. Skip SHALL cancel the input the failed start would have taken, so it never starts again on its own. Retry, Skip, a hold and the next turn that starts SHALL clear the time with the error.

#### Scenario: Retry fails again
- **WHEN** a coordinator's turn could not start, and the human presses Retry and the start fails again
- **THEN** the session is disconnected again with its input queued, and the card shows a later time than before

#### Scenario: Skip after a failed start
- **WHEN** a turn could not start and the human presses Skip
- **THEN** its input is cancelled, the error and its time are cleared, and no turn starts for it
