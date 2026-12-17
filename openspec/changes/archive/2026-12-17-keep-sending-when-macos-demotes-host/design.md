## Context

On the human's Mac (Apple M4, macOS 27, host 0.27.0 as the Interactive launchd job `com.vyttle.wiffletree.host`), the host and every agent it had started ran at Darwin background from about 13:05 to 15:21 on December 17, 2026. The app stayed at 46–54. The load average was 11–19 from agents' builds and World of Warcraft.

### What demoted the host

Read without root from an agent's shell:

- **One coalition.** `proc_pidinfo(PROC_PIDCOALITIONINFO)` puts the host, every agent `claude` it started and the agents' shells in one resource coalition. The demotion covered exactly that tree, while a fresh Interactive launchd job, in a coalition of its own, ran normally. `taskpolicy -B -p`, which clears a per-process Darwin background, could not lift it. A coalition-wide suppression to Darwin background fits all three. Reading a coalition's policy back (`coalition_policy_get`) needs an entitlement and returned `EPERM`, and `taskinfo` needs root.
- **Game Mode, most likely.** It is the only system policy active that lowers background work. `gamepolicyd` logged "Game mode enabled", "paused" and "disabled" dozens of times an hour as the human moved in and out of the fullscreen game. The host came back to 31 at 15:21:00, 0.2 s after Game Mode paused as the app came to the front. It stayed at 31 after Game Mode came back on at 15:21:29, though, so "Game Mode on" alone does not demote it.
- **Not App Nap.** The app also falls to priority 4 a minute after it loses focus, but its flags show App Nap's suppression and its base priority stays 31.
- **Not Wiffletree.** The host sets no Darwin background policy.

Confirming the caller needs the human, while the host shows priority 4:

1. Run `sudo taskinfo <host pid> | head -40` and keep its effective-policy and darwinbg lines.
2. Turn Game Mode off from its menu bar item and see whether the host is back at 31 within about 20 seconds.

Until then the app's notices name no cause.

### The send path while demoted

`scripts/measure_demoted_send.py` runs `many_agents latency` against the fixture's host (40 agents kept working by `busy_provider.py`), puts the host in Darwin background with `taskpolicy -b -p` as it starts, and starts one `yes` per core at agent priority (niceness 10 under the utility clamp). Figures are milliseconds as p50 / p95 / max, with the sample count; other sessions kept the Mac's load between 11 and 60:

| Case | Send | Snapshot | Turn start |
| --- | --- | --- | --- |
| Not demoted, 10 burners | 1.5 / 11.6 / 26.8 (59) | 6.9 / 13.8 / 46 (59) | 8 / 16 / 19 (28) |
| Demoted, 10 burners | 594 / 1457 / 12977 (6) | 1677 / 1999 / 41207 (6) | 348 / 894 / 894 (5) |
| Demoted, 10 burners, disk priority kept | 126 / 1773 / 2600 (21) | 592 / 3764 / 5368 (21) | 186 / 521 / 521 (5) |
| Demoted, no builds, disk priority kept | 3.2 / 111 / 172 (55) | 27.5 / 183 / 259 (55) | 42 / 143 / 193 (30) |

Turn start is how long a human message waited for its agent's turn to start once the agent was free. Demoted, the host's 140 threads sat at 4 and got 3.6 s of CPU in five minutes.

## Decisions

### Input before the start

Claude `-p` gives up on stdin after 3 s. A pipe that a host thread fills after the start is only as quick as macOS schedules that thread, which demoted was not. An unlinked temporary file, written before the spawn and given as stdin, is complete when the provider starts, whatever the scheduling, and leaves nothing on disk. Only a Codex compaction keeps the pipe and its writer, because its app-server exits when its input closes and must be held open until its outcome is read. The test's provider checks how many bytes are waiting on stdin at its first line, and its input is larger than a pipe holds (64 KB), so only input written before the start passes.

### Disk priority in Darwin background

`setiopolicy_np(IOPOL_TYPE_DISK, IOPOL_SCOPE_DARWIN_BG, IOPOL_IMPORTANT)` sets the disk policy macOS applies while the process is in Darwin background. Each send waits on a SQLite commit. Keeping that commit unthrottled cut median Send from 594 to 126 ms and the worst from 13 s to 2.6 s. Agents inherit the setting, but the effective tier is the lowest of their policies, and their process-wide utility policy still applies.

### Holding agents' builds

The host cannot lift itself out of a Darwin background someone else imposed, so the CPU priority of 4 stays. What it can remove is the competition it causes. Its agents are demoted with it, and their builds compete with the host on equal terms. With no agent-priority work beside it, the demoted host answered every Send within 172 ms. So the build gate, which every agent build already passes, admits no new build or test while the host is in Darwin background, looking again every 2 s. Builds already running go on.

The host recognizes the demotion from its base priority (`proc_taskinfo.pti_priority`), which every Darwin background sets to 4 (`MAXPRI_THROTTLE`). The `proc_bsdinfo` flags name only who asked for it: `taskpolicy -b` sets one flag, `taskpolicy -b -p` another, and a coalition-wide suppression may set neither. App Nap leaves the base priority alone.

### One Inbox card

The host looks at its own base priority as it handles events, at most every 5 s, with no timer of its own: an idle host starts no builds, and the gate looks for itself. The first time it finds itself demoted it raises one Inbox card, the way the disk-space hold does, and answers it when the demotion ends.

### The app shows a send at once

A send of words alone clears the composer and shows the message as "Sending" in the same frame, appended after its conversation's newest page until a page from the host holds it. It no longer blocks the next message to the same agent. A message with files keeps today's one-at-a-time rule, since its files stay on the draft until the host has them. A refused message leaves the transcript and returns to the composer, or to the agent's saved draft, unless something else was typed there since.

### Not done

- **Lending the app's importance to the host** (XPC importance donation) lifts only Adaptive launchd jobs. It does not lift a Darwin background imposed from outside.
- **Moving serving into the app's process** is a re-architecture the numbers above do not call for.

## Risks

- While macOS keeps the host in Darwin background, which lasted over two hours here, agents' new builds wait. The Inbox card says so.
- The cause is not confirmed. If a future macOS demotes the host without lowering its base priority, the gate does not hold, and the disk policy and the app's immediate send still apply.
