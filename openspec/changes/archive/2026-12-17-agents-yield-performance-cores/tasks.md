## 1. Measure

- [x] 1.1 `scripts/measure_responsiveness.py`: a clean `cargo build` at agent priority, with or without a clamp, with wake-latency probes at the app's and the host's classes and the app's main-thread CPU.
- [x] 1.2 Try thread QoS after fork, Darwin background and the `taskpolicy` clamp on a forked, exec'd child and its own child.
- [x] 1.3 Baseline and clamped runs at half the cores and at 20 jobs; the many-agents desktop scenario during a build, with and without the clamp, and without a build.

## 2. Agents

- [x] 2.1 `runtime::low_priority(program)` replaces the `LowPriority` trait and starts the program through `taskpolicy -c utility` on macOS.
- [x] 2.2 Every caller builds its command through it: turns, answer runs, detection, the context probe, model and account reads.
- [x] 2.3 Test: a provider's tool command, leading its own group, starts a program that reports utility QoS.

## 3. Host

- [x] 3.1 `runtime::serve_promptly` raises the service actor, each socket connection's thread and each reply's thread to user-initiated QoS.

## 4. Record

- [x] 4.1 `docs/performance/agent-qos.md` with the numbers and the procedure.
- [x] 4.2 fmt, clippy, the workspace tests, the communication checks and `openspec validate --all --strict`.
