## ADDED Requirements

### Requirement: One decision releases Terminal and Face ID for Control
One constant SHALL decide whether releases, the beta included, have terminals and the setting up of Face ID for Control, and no other line SHALL turn either on. A test SHALL fail, in ordinary CI and in the release's own run, when a host offers terminals as a release would and does not refuse an unchecked device's change while the switch is on.

#### Scenario: Terminals on without the check
- **WHEN** the constant is true and the check is not compiled in or not called
- **THEN** the test fails

#### Scenario: A release with the decision not taken
- **WHEN** a release whose constant is false starts where Require Face ID for Control is on
- **THEN** it still checks every change, and check, resume, recovery and switching off work
