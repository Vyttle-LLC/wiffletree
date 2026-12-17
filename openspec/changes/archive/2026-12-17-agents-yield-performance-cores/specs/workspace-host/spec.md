## ADDED Requirements

### Requirement: Agents yield the performance cores on macOS
On macOS the host SHALL start every provider process, and every probe that runs a provider's CLI, under the utility QoS clamp, so that the process and everything it starts, such as Cargo, rustc, test binaries and Git, run at utility QoS or below. It SHALL keep their niceness of 10, utility disk I/O and build caps. The host's service actor and the threads serving its socket connections SHALL run at user-initiated QoS. On other systems the host SHALL start them as before.

#### Scenario: A build an agent's tool command starts
- **WHEN** an agent's Bash tool starts `cargo build`, leading its own process group, and Cargo starts rustc
- **THEN** rustc runs at utility QoS and niceness 10

#### Scenario: The app waits on the host during a build
- **WHEN** agents' builds keep every core busy and the app asks the host for a snapshot
- **THEN** the actor answering it runs at user-initiated QoS, above the builds' threads
