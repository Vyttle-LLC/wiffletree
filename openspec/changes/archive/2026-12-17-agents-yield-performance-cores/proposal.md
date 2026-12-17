## Why

The human reports that Wiffletree is slow while agents build, and it must stay responsive at all times. Agents already run at niceness 10 with utility disk I/O and half the cores for Cargo and nextest. On macOS that does not keep their compiles off the performance cores: the scheduler places threads by QoS class, and niceness does not change it. A nice-10 `cargo build` runs at the default class, the same class as every host thread, so under load the host's replies, which the app waits on, queue behind rustc.

## What Changes

- **Agents run under the utility QoS clamp on macOS.** Every provider process, and so everything it starts, is started through `/usr/sbin/taskpolicy -c utility`. The clamp is a process attribute that fork and exec keep, so it reaches Cargo, rustc, test binaries and Git, and no descendant can raise itself above utility. Niceness, utility disk I/O and the caps stay.
- **The host's request-serving threads run at user-initiated QoS on macOS**: the service actor, which answers every request, and each socket connection's thread. The app's main thread is already user-interactive.
- **A repeatable check**, `scripts/measure_responsiveness.py`, runs a clean `cargo build` of this workspace at agent priority, with or without the clamp, and reports how late probe threads of the app's and the host's classes wake, the app's main-thread CPU and the build's time.
- Linux keeps today's behaviour.

## Capabilities

### Modified Capabilities

- `workspace-host`: agents yield the performance cores, and the host's serving threads run above them.

## Impact

- `workspace-host`: `runtime::low_priority` replaces the `LowPriority` trait and builds the command itself, since the clamp needs `taskpolicy` as the program; `runtime::serve_promptly`; `provider.rs`, `detection.rs`, `context.rs`, `socket.rs`, `service.rs`.
- Builds an agent runs while the Mac is saturated take longer, since they prefer the efficiency cores: 166 s instead of 122 s for a clean build with 20 jobs. At the agents' default of half the cores the build took the same time, 127 s against 126 s.
- No stored data, protocol or setting changes.
