## Why

A worktree delete failed and raised a Disk inbox card naming "54910 (com.apple.Virtualization.Virtua)". That process is the Podman machine's Linux VM, which shares /Users over virtio-fs. An agent had bind-mounted the worktree into a container, and the VM keeps open every file the container touched until the VM restarts. The card asked the human to act on something that resolves itself at the next VM restart, and named it in terms the human does not use.

## What Changes

- The host names a holder whose command starts with `com.apple.Virtualization` as "the container VM (Podman or Docker)", in deletes and in reclaims.
- When the container VM is the only holder, the reason reads "the container VM (Podman or Docker) keeps files in it open until it restarts", and the host keeps retrying with its usual backoff without raising the inbox card. Settings › Disk still lists the waiting delete.
- When another process also holds the folder, the card is raised as before.
- The communication contract (v16) tells agents never to bind-mount a worktree or a folder in it into a container, and to copy files in instead.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `ticket-workspaces`: a delete only a container VM holds waits without telling the inbox, and the VM is named in the human's terms.

## Impact

- `crates/workspace-host/src/worktree_deletions.rs`: `holder`, `held_reason`, `record_attempt`.
- `crates/workspace-host/skills/core/communication.md` (v16), `tests/contracts.rs`, and the desktop's contract tab label.
