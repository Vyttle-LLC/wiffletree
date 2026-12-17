# Agents and macOS QoS

Measured December 17, 2026 on the human's Mac: Apple M4, 4 performance and 6 efficiency cores,
macOS 27, debug builds of this workspace and release builds of the app. A game, Spotlight
indexing, CurseForge and, later, another agent's test suite ran throughout. These are
development-machine samples, not a performance guarantee.

## Why it was measured

The human reported Wiffletree "very slow" while an implementer's `cargo nextest` ran, with a load
average of 18 on 10 cores and the app near 100% of a core. Agents ran at niceness 10 with utility
disk I/O and half the cores, but macOS places threads on its performance or efficiency cores by
QoS class, and niceness does not change the class: a nice-10 `sleep` and the host's threads all
ran at priority 31, the default class. The app's main thread ran at 47, user-interactive.

## What changed

Agents start through `taskpolicy -c utility` (see
[the change's design](../../openspec/changes/archive/2026-12-17-agents-yield-performance-cores/design.md)
for why this mechanism), so they and everything they start run at utility QoS. The host's
service actor and socket threads raise themselves to user-initiated.

## How to measure

```sh
python3 scripts/measure_responsiveness.py --clamp none
python3 scripts/measure_responsiveness.py --clamp utility
python3 scripts/measure_responsiveness.py --clamp none --jobs 20
python3 scripts/measure_responsiveness.py --clamp utility --jobs 20
```

Each run cleans the debug build and builds the workspace at agent priority, with or without the
clamp, while two probe threads sleep 2 ms at a time: one at user-interactive QoS, the app main
thread's class, and one at the default class. It prints how late they wake, the app's
main-thread CPU and the build's time. `--jobs 20` stands in for several agents building at once.

Run it from a Terminal, not from an agent's shell: an agent's processes inherit the host's
niceness and scheduling, so neither the build nor the probes would be the ones measured. For the
app side, run `crates/workspace-desktop/examples/desktop_under_load.py --idle-host` meanwhile and
pass the LoadTest app's process id with `--pid`; leave its window on screen.

## Results

Build at half the cores (5 jobs), load about 9:

| | No clamp | Utility clamp |
| --- | ---: | ---: |
| User-interactive wake, worst | 3.6 ms | 2.7 ms |
| Default-class wake, worst | — | 7.5 ms |
| Build | 126 s | 127 s |

Neither class waits for a core at this load, and the clamp costs the build nothing.

Build with 20 jobs, load up to 81:

| | No clamp | Utility clamp |
| --- | ---: | ---: |
| User-interactive wake p99, median window | 0.65 ms | 0.60 ms |
| User-interactive wake, worst | 14.4 ms | 3.5 ms |
| Default-class wake p99, median window | 1.82 ms | 0.65 ms |
| Default-class wake p99, worst window | 5.50 ms | 1.36 ms |
| Default-class wake, worst | 19.0 ms | 9.7 ms |
| Build | 122 s | 166 s |

With the cores saturated, the clamp cuts how long a default-class thread, the class the host's
threads ran at, waits for a core to about a third at p99, and the user-interactive worst case by
three quarters. The build takes 36% longer, since it prefers the efficiency cores.

### The app during a build

The desktop scenario's stalls over 16 ms, each path's count over 16 ms and over 50 ms. The first
three runs had no agents streaming; the last two had the fixture's 40 agents streaming and ran
from an Interactive launchd job:

| Path | No build | Build, no clamp | Build, clamp | Streaming, build, no clamp | Streaming, build, clamp |
| --- | --- | --- | --- | --- | --- |
| Typing | 5 / 1 | 64 / 7 | 14 / 1 | 0 / 0 | 1 / 0 |
| Send | 3 / 0 | 54 / 7 | 15 / 2 | 0 / 0 | 13 / 0 |
| Inbox | 5 / 0 | 10 / 3 | 7 / 1 | 2 / 0 | 11 / 4 |
| Switching sessions | 10 / 0 | 10 / 1 | 9 / 1 | 1 / 0 | 11 / 2 |

Without streaming agents, the clamp cut typing and Send stalls about fourfold. The streaming pair
points the other way, but during its clamped run another agent's tests and a CurseForge renderer
at 92% of a core, at user-interactive QoS, joined the load, and its longest stalls spent most of
their time waiting, not computing (592 ms of wall time, 53 ms of CPU). Single runs on this shared
Mac do not settle the app-level effect; the probe results above are the controlled measurement.

### The app's CPU

The app's main thread never exceeded 27% of a core in any run, build or not. A `sample` of the
installed app, on screen during an agent's turn, had its main thread busy 22% of the time, almost
all of it GPUI laying out and painting the whole window; `Workspace::refresh` and
`WorkspaceIndex::new` together took 17 of 2,845 samples, 0.6%. The benchmark builds the index of
750 sessions in 0.2 ms (`host-baseline.md`). The index is not what loads the main thread, and no
100% burst was reproduced.

## Open finding

From about 13:05 that afternoon the installed host, `wiffletree-host` 0.27.0 under launchd, and
every agent it ran sat at priority 4 on all threads: Darwin background. A 2 ms sleep at
user-interactive QoS took about 120 ms in an agent's shell, and `taskpolicy -B` could not lift it.
At 12:30 the same host ran at 31. Wiffletree sets no Darwin background policy, and a fresh
Interactive launchd job ran normally meanwhile, so something outside the app demoted the host's
process tree. While it lasts, every reply the app waits on is served at background priority.
[Sending while the host is demoted](demoted-host.md) measures it and records what the host now
does about it.
