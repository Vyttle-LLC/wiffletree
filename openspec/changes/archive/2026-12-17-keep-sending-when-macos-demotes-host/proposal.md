## Why

The human could not send to their agents, and the app seemed to lock up. On their Mac, from about 13:05 to 15:21 on December 17, 2026, macOS ran the installed host and every agent it had started at Darwin background: every thread at priority 4, disk I/O throttled. Every send and every update the app shows goes through the host. Measured with the host demoted and agent-priority builds running, a send took up to 13 s to answer and a snapshot up to 41 s. The app kept the message in the composer with Send disabled until the host answered.

The same demotion broke turns outright. The host wrote a provider's prompt into a pipe from a thread after starting it. Claude `-p` waits only 3 s for stdin, and then resumes with no prompt and fails ("no stdin data received in 3s … No deferred tool marker found"). A starved host missed that window five times that day, and the human's message sat queued while each failed run ran.

## What Changes

- **Providers read their input before they start.** The host writes a run's whole input to an unlinked temporary file and gives it to the provider as stdin. Only a Codex compaction, whose app-server exits when its input closes, still writes a pipe from a thread.
- **The host keeps its disk priority in Darwin background.** At start it sets the disk I/O policy macOS applies while the process is in Darwin background to important. Its agents keep their own utility I/O policy.
- **The host holds agents' new builds while it is demoted.** It recognizes the demotion from its own base priority, 4, whatever caused it. The build gate admits no new build or test while the host is in Darwin background, saying once why, so the host's demoted agents do not outcompete it.
- **The Inbox says so, once each time.** A card says macOS is running Wiffletree in the background and that new builds wait, and the host answers it when the demotion ends.
- **A sent message shows at once.** Sending words, with no files, empties the composer and shows the message in the transcript as "Sending" in the same frame. Further messages can be sent while the host still holds the first. A message the host refuses leaves the transcript and goes back to the composer. A message with files keeps today's behaviour: one at a time, files kept on the draft until the host has them.
- **A repeatable check,** `scripts/measure_demoted_send.py`, times the human's commands and the agents' turn starts against the many-agents fixture, with or without the host in Darwin background.

## Capabilities

### Modified Capabilities

- `workspace-host`: providers read their input before they start; the host stays served while macOS runs it in the background.
- `native-workspace`: a sent message shows at once and the composer stays free.

## Impact

- `workspace-host`: `provider.rs` (`written_input`, `run_turn`, `answer_run`), `runtime.rs` (`keep_disk_priority_in_background`), `main.rs`, `processes.rs` (`in_darwin_background`), `build_gate.rs`, new `background.rs`, `service.rs`, `lib.rs`; `workspace-core` gains `HOST_BACKGROUND_OPERATION`.
- `workspace-desktop`: `conversation.rs`, `transcript.rs`.
- While macOS keeps the host in Darwin background, agents' new builds wait. Builds already running go on.
- No stored data, protocol or setting changes.
