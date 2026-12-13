## MODIFIED Requirements

### Requirement: A revoke ends a device's sessions at once
Turning a device's Terminal off, allowing it another key, View only, Remove, pairing it again, removing the network it is attached from and turning remote access off SHALL end its sessions with `revoked`, and SHALL leave no window for a command already on its way to open or attach. Unless a session exited or its device closed it, no more of its output SHALL be sent once it ends, what waits for a slow device included. A connection that still holds output shortly after its device's access was taken away SHALL be closed. A session with no connection SHALL end after 10 minutes, and all SHALL end when the host stops. Any Control device SHALL be able to stop or turn off another's, and SHALL NOT be able to open, allow or turn on anything. Taking access away SHALL act on what is in memory first, so that a store that cannot be read or written does not stop it. What the store refused SHALL stay denied until the same change is saved or the host restarts. A Terminal key or network SHALL deny Terminal only, a Control key or exemption nothing of Terminal, also when it could not be deleted for want of the switch's row, which no Terminal key or network needs, and a level or row both: a level SHALL count as View only and a row as unpaired, at sign-in too. The host SHALL keep trying to save it while it runs, SHALL say in the answer that access is refused only until it restarts, and SHALL record and note once that it was not saved if the store takes that. After a restart the stored row SHALL decide. No history entry or note SHALL make the host wait for a locked store or be lost while it runs, up to 1,000 of them, and a count of any lost SHALL be recorded. Turning remote access off SHALL void every setup code and request, and nothing SHALL be allowed while it is off.

#### Scenario: A damaged store
- **WHEN** the keys cannot be read, or the device's row is gone, and the human stops or turns off its terminal
- **THEN** the session ends, and what the store refused is reported after

#### Scenario: An open on its way
- **WHEN** a device is turned off while its shell is starting
- **THEN** the shell is ended unseen and the open is refused

#### Scenario: A Control key the store did not forget
- **WHEN** the store refuses to forget a device's Control key
- **THEN** its Terminal works as before

### Requirement: Releases have no terminals until they are turned on
One constant SHALL decide whether a release, the beta included, has terminals, and another whether it sets Face ID for Control up; both SHALL be off; no other line SHALL turn either on; a local build SHALL have both. A build whose constants give a release terminals and do not set Face ID for Control up SHALL NOT compile. The one for terminals SHALL be turned on only once a release that carries Face ID for Control exists, and the human was then asked again and said yes. Neither constant SHALL decide whether the check is made, or what the switch's row gives. A host without terminals SHALL NOT offer `terminal`, count a key or start a session, and SHALL refuse every command that gives access or uses a terminal before it reads or writes anything. What only reads and what only takes access away SHALL work. A test SHALL fail, in ordinary CI and in the release's own run, when a host offers terminals as a release would and does not refuse an unchecked device's change while the switch is on. This guards against a mistake, not against a program running as the user, who can run a local build.

#### Scenario: A release asked for a setup code
- **WHEN** the human at a release asks to set up Terminal for a device
- **THEN** it is refused with "Terminal is not available in this version of Wiffletree" and nothing changes

#### Scenario: A store that already holds keys
- **WHEN** a release opens a store a local build allowed a key in
- **THEN** the key is listed and counts for nothing, and can be turned off

#### Scenario: Terminals on without the check
- **WHEN** both constants are true and the check is not compiled in or not called
- **THEN** the test fails

#### Scenario: Terminals on without Face ID for Control
- **WHEN** the constant for terminals is true and the one for Face ID for Control is not
- **THEN** the build does not compile

#### Scenario: A release with the decision not taken
- **WHEN** a release whose constants are false starts where Require Face ID for Control is on
- **THEN** it still checks every change, and check, resume, recovery and switching off work
