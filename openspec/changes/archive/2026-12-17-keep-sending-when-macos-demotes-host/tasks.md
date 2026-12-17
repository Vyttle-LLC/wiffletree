## 1. Cause and measurement

- [x] 1.1 Read `gamepolicyd` and `runningboardd` logs, the host's coalition and its Darwin background state without root; record what is and is not confirmed.
- [x] 1.2 `scripts/measure_demoted_send.py`: the human's commands and turn starts against the many-agents fixture, with or without the host in Darwin background, beside agent-priority work.

## 2. Turns

- [x] 2.1 `provider::written_input`: a turn's and an answer run's input in an unlinked temporary file, written before the start; a Codex compaction keeps its piped writer.
- [x] 2.2 Test: a provider that fails unless its whole input, larger than a pipe holds, waits on stdin at its first line.

## 3. Host

- [x] 3.1 `runtime::keep_disk_priority_in_background` at serve start.
- [x] 3.2 `processes::in_darwin_background` from the base priority; test with Darwin background set by the process and from outside.
- [x] 3.3 The build gate waits while the host is in Darwin background, saying once why; test.
- [x] 3.4 `background.rs`: the Inbox card, once each time, answered when it ends; test.

## 4. App

- [x] 4.1 A send of words clears the composer and shows the message as sending at once; further sends go while the host holds the first; a refused message returns to the composer. Test with a host that holds every reply.

## 5. Record

- [x] 5.1 docs/DEVELOPMENT.md and `docs/performance/demoted-host.md`.
- [x] 5.2 fmt, clippy, the workspace tests, the communication checks and `openspec validate --all --strict`.
