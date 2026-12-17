# Sending while macOS runs the host in the background

Measured December 17, 2026 on an Apple M4, 4 performance and 6 efficiency cores, macOS 27,
release builds. These are development-machine samples, not a performance guarantee. Other
sessions' builds kept the load average between 11 and 60 throughout.

## Why it was measured

From about 13:05 to 15:21 that day, macOS ran the installed host and every agent it had started
at Darwin background: every thread at priority 4 and disk I/O throttled. The human could not
send to their agents. Five turns failed because Claude gave up waiting for its prompt on stdin.
What is known of the cause is in the `keep-sending-when-macos-demotes-host` change's design: a
coalition-wide demotion, most likely by Game Mode, which needs root to confirm.

## Method

```sh
cargo build --locked --release -p workspace-host --bin wiffletree-host --example many_agents
python3 scripts/measure_demoted_send.py [--demote] [--burners N] [--seconds 90]
```

The script seeds the many-agents fixture, 40 agents kept working by `busy_provider.py`, and runs
`many_agents latency` against its host for 90 s: one of the human's commands every 250 ms, each
timed to its reply. `--demote` puts the host in Darwin background with `taskpolicy -b -p` as it
starts, so its agents inherit it, as on the human's Mac. Burners are one `yes` per core at agent
priority: niceness 10 under the utility clamp. They stand in for agents' builds, and outrank a
demoted host, as its own demoted agents' builds match it. "Turn start" is read from the fixture's
store: how long a human message waited for its agent's turn to start once the agent was free.

## Results

Milliseconds as p50 / p95 / max, with the sample count:

| Case | Send | Snapshot | Turn start |
| --- | --- | --- | --- |
| Not demoted, 10 burners | 1.5 / 11.6 / 26.8 (59) | 6.9 / 13.8 / 46 (59) | 8 / 16 / 19 (28) |
| Demoted, 10 burners, before | 594 / 1457 / 12977 (6) | 1677 / 1999 / 41207 (6) | 348 / 894 / 894 (5) |
| Demoted, 10 burners, disk priority kept | 126 / 1773 / 2600 (21) | 592 / 3764 / 5368 (21) | 186 / 521 / 521 (5) |
| Demoted, builds held, disk priority kept | 3.2 / 111 / 172 (55) | 27.5 / 183 / 259 (55) | 42 / 143 / 193 (30) |

The demoted host answered only six commands of each kind in 90 s, because each waited for the
last. Its 140 threads got 3.6 s of CPU in five minutes. Keeping its disk I/O unthrottled cut the
median Send fivefold. With no agent-priority work beside it, which is what the build gate
leaves while the host is demoted, every Send was answered within 172 ms and every turn started
within 193 ms.

The app no longer waits for any of this to show a send: a message of words shows as sending,
and the composer empties, in the frame of the key (`conversation.rs`,
`a_sent_message_shows_at_once_while_a_busy_host_holds_it_and_comes_back_if_refused`).
