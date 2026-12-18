## Context

Measured December 17, 2026 on the human's Mac: Apple M4, 4 performance and 6 efficiency cores, macOS 27, with a game and Spotlight indexing busy throughout. `ps -M` showed the app's main thread at priority 47, user-interactive, and every host thread at 31, the default class. A nice-10 `sleep` also ran at 31: niceness does not move a thread's class or base priority.

## Decisions

### The clamp, through `taskpolicy`

Three mechanisms were tried on a child the host forks, each followed by an exec and a further fork and exec, as Cargo starts rustc:

| Mechanism | After exec | In a grandchild |
| --- | --- | --- |
| `pthread_set_qos_class_self_np(UTILITY)` after fork | refused with EPERM, and exec resets a thread's class anyway | default |
| `setpriority(PRIO_DARWIN_PROCESS, 0, PRIO_DARWIN_BG)` | background, priority 4 | background |
| `taskpolicy -c utility` (`posix_spawnattr_set_qos_clamp_np`) | utility, priority 20 | utility |

Darwin background throttles CPU and I/O hard, and the brief prefers utility. Only the clamp gives a process utility that its descendants keep. It is set by a spawn attribute, and `std::process::Command` uses fork and exec once a `pre_exec` hook is set, so it cannot pass one. `/usr/sbin/taskpolicy`, part of macOS, sets the attribute and executes the program in its own place: the process id, the process group, the niceness and I/O policy set in `pre_exec`, and the descriptors all carry over. `low_priority(program)` therefore builds the command around `taskpolicy` on macOS and around the program elsewhere, so callers make agents' commands only through it.

Rejected: calling `posix_spawn` with the private-but-exported `posix_spawnattr_set_qos_clamp_np` ourselves, which would mean replacing `Command` for every agent spawn and its descriptor, group and environment handling; and a task role through `setpriority(PRIO_DARWIN_ROLE, …)`, which is not a clamp and is not kept across exec.

### Utility, not background

`scripts/measure_responsiveness.py` built this workspace from clean while two probe threads slept 2 ms at a time, one at the app main thread's class and one at the host's. At the agents' half of the cores (5 jobs) the load stayed near 9 and neither probe was ever late by more than 8 ms, clamp or not; the clamp cost nothing (127 s against 126 s). With 20 jobs, standing in for several agents building at once, the load rose to 80:

| | No clamp | Utility clamp |
| --- | ---: | ---: |
| Default-class wake, p99 (median window) | 1.82 ms | 0.65 ms |
| Default-class wake, worst | 19.0 ms | 9.7 ms |
| User-interactive wake, worst | 14.4 ms | 3.5 ms |
| Build | 122 s | 166 s |

Utility protects both classes, so background, which would slow builds further, is not needed.

### The host's serving threads at user-initiated

A thread's class is not inherited by threads it creates (a user-initiated thread's `pthread_create` child reported the default class), so each thread raises itself with `serve_promptly()`: the service actor, which answers every request, the snapshot included, each socket connection's thread, and the thread that serializes and sends each reply. Processes the actor starts are not raised: exec resets the class, and agents get the clamp. Other host threads, such as Git readers and survey threads, stay at the default class, still above agents.

Run as an Interactive launchd job, as the installed app runs it, a release host had its actor thread at priority 37, user-initiated. A child host that an unsigned app started showed no thread at 37 in the desktop scenario; that path serves development builds only and was not pursued.

## Risks

- A build an agent runs on a saturated Mac takes longer. That is the point: the human's work comes first.
- A provider whose program is missing now fails after `taskpolicy` starts, as an exit with `taskpolicy`'s message, rather than at spawn. Every agent program is resolved to an existing file before it is started.
