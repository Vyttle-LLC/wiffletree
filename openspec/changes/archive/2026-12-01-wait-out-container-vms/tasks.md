## 1. Host

- [x] 1.1 Name a `com.apple.Virtualization` holder as the container VM.
- [x] 1.2 Give a VM-only holder set its own reason, and raise no inbox card for it.
- [x] 1.3 Unit test: VM-only waits quietly; a mixed set still reports.

## 2. Contract

- [x] 2.1 Communication contract v16: never bind-mount a worktree into a container; copy files in.
- [x] 2.2 Update `tests/contracts.rs` and the desktop's contract tab.
