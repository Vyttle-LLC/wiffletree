## Context

`docs/remote-protocol.md` holds the wire contract. This is how the host keeps it.

## Decisions

1. **The actor owns every session and decides everything.** It checks level, key and network in the store for each command, and changes a session's state under a lock no thread holds while it waits. A revoke is one step of the actor, so a command is either before it, and its session is ended, or after it, and refused. A shell starts on a thread and reports back; if its terminal was revoked meanwhile it is hung up unseen.
2. **Threads do what can wait.** Each session has one that reads the shell, one that writes to it, one that resizes it and one that waits for it, and each attachment has one that sends. A flood, a program that does not read and a slow device each stop only their own thread.
3. **One sender per attachment.** A dead connection's sender may be stuck; a takeover starts another. Senders to the same connection run in order, so what an earlier one is sending goes out before the answer to the next attach.
4. **The answer goes first.** A request's thread closes a channel once it has sent the reply, and the sender waits for that before any output.
5. **The ring never drops what the attached connection is still owed,** so replay after an attach is exact even if a read was under way. It exceeds 1 MiB by at most one read.
6. **A key is the switch.** A device with an allowed key is on; turning it off forgets the key. There is no state in which one is there without the other, except a key whose removal was not saved, which is off (decision 13).
7. **Setup requests and secrets are in memory.** Their deadlines are on a clock that starts with the machine, and the secret must not be written down.
8. **The clock is injected.** `uptime` counts time asleep, which Rust's `Instant` does not on macOS. Deadlines are checked when a command comes and once a second.
9. **The `terminal` event and notes are opted into.** The notes go to a client whose `Hello` lists `terminal`, and the event only if it also has the app's credential: an app one release behind would fail on a kind it does not know. The `attention` count includes the notes for everyone.
10. **TCP keepalive on device connections, and a limit on what goes unacknowledged.** Without them a device that vanished silently would stay attached for ever, and its session with it. Keepalive alone leaves a connection with unacknowledged data alone.
11. **A revoke reaches what waits.** Each output message carries its attachment's `dropped` flag, read when the connection's thread takes it, so a removed network also reaches a connection that was taken over from another. Sessions that exited are kept while any of it may be going out, so a revoke reaches them too.
12. **A row counts only with a tag.** The store gives rows as they are, of whatever type, and the actor checks each tag with the key remote access already holds, so the store knows nothing of the Keychain. What was noted is kept in memory: in the store, whoever plants a row could mark it noted, so a host restarted notes it again. A row is in force only as the host writes it, text and the network's one spelling, so that no copy of it outlasts turning it off.
13. **What is taken away goes from memory first.** A store another program damaged may fail every read and write. Ending a session needs neither: names are looked up after, and a failure is reported last. A read that only lists gives nothing on failure, which allows nothing. What the store refused is kept in memory as denied, so it fails closed, and is tried again every few seconds without waiting for the store. After a restart the stored row decides: what was not saved is known only to the host that could not save it.
14. **One list of what is still to be written, and one writer.** Every history entry and note goes there, and is written after the event, on each retry and at quit, without waiting for a lock. Those about one thing stay in order, one that fails holds back no other, and it is dropped only when written. The writer runs before a retry, so a change is said not to be saved before it is. The writes that decide wait 0.2 seconds by the clock: SQLite's timeout counts the sleeps it asked for, which can take several times as long.
15. **Off in releases by one constant.** It is checked first, where a device's command and the host's own come in, against a list of what still works, so a new command is refused until it is put there. A key and a network count for nothing then, and are still listed and removed. It guards against a mistake, not against a program running as the user, who can run a local build.

## Risks

- A program running as the same user can read the pseudo-terminal. Accepted.
- The host cannot tell where an enrolled key is kept. Accepted.
- A tag stops a row written or copied into the store, and not what `docs/remote-protocol.md` lists. Accepted.
- What the connection's thread has handed to TLS and the network when a revoke comes still arrives.
