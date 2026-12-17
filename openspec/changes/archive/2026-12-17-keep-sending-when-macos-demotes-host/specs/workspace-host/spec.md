## ADDED Requirements

### Requirement: Providers read their input before they start
The host SHALL write a provider run's whole input before it starts the provider, and give it to the provider as stdin, so that the provider finds all of it at once however late macOS runs the host's threads. A Codex compaction, whose app-server exits when its input closes, SHALL keep its input open until its outcome is read.

#### Scenario: A turn while macOS runs the host late
- **WHEN** the host starts Claude for a turn and its threads do not run for several seconds
- **THEN** Claude reads the whole prompt from stdin at once and the turn runs

#### Scenario: Input larger than a pipe holds
- **WHEN** a turn's input is larger than a pipe's buffer
- **THEN** the provider finds every byte of it waiting on stdin when it starts

### Requirement: The host stays served while macOS runs it in the background
On macOS the host SHALL keep its disk I/O unthrottled while macOS runs it at Darwin background. While its base priority is the throttled one, the build gate SHALL admit no new agent build or test, saying once why, and builds already running SHALL go on. The host SHALL raise one Inbox card each time it finds itself in Darwin background, saying that macOS runs Wiffletree in the background and new builds wait, and SHALL answer it when the demotion ends.

#### Scenario: macOS demotes the host
- **WHEN** macOS runs the host and its agents at Darwin background
- **THEN** an agent's next `cargo build` waits at the build gate and says why once, and the Inbox shows one card saying so

#### Scenario: The demotion ends
- **WHEN** the host's base priority is restored
- **THEN** waiting builds take slots again and the host answers the Inbox card

#### Scenario: A process demoted from outside
- **WHEN** another process sets Darwin background on the host
- **THEN** the host recognizes it as it does a demotion it set itself
