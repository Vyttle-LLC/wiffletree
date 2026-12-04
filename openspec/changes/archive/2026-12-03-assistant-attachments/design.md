## Context

The project chat (`conversation.rs`) keeps each session's attached files, the holds on their staged copies, the names of images still being pasted and the checks in flight, and sends a remote host's files as uploads from a worker thread. The Assistant's composer (`assistant_view.rs`) has none of it, and `ask::send_to_assistant` sends no files.

## Decisions

### 1. One module holds a draft's files for both composers

`draft_files.rs` holds what both composers need: `DraftFiles`, a draft's attached files, staged holds, pasted names and drop checks, keyed by draft (the project chat keys by session, the Assistant has one draft); the drop, paste and check steps, generic over a view that implements `AttachesFiles`; the pending chips with their ×; and the remote send that uploads the files from a worker thread and then sends the command the caller builds from the upload ids. Each view keeps what differs: which draft is shown, where refusals show, how a send is made and what a reply clears.

The project chat keeps its order of steps, its keys and its rule for clearing files after a send, so its behavior and tests stay as they were.

### 2. The Assistant's draft

The Assistant has one draft, its composer's, so its files are not per session. Its refusals show in red inside the composer, above the text, as the approved mockup draws them, and are replaced by the next drop's or cleared by the next send. A send pressed while files are being checked waits with its text, as in a project chat; a failed check drops that send and keeps the draft. On a failed send the text, files and picked Space stay. On success the composer is cleared and the files sent are taken out of the draft; files dropped while it was sending stay.

The drop target is the chat pane, conversation and composer together, not History, Loops or a docked issue thread. Paste is the chat composer's only; the issue-thread composer shares the text input but not the paste handler.

### 3. Uploads on `send_to_assistant`

`SendToAssistant` gets `uploads: Vec<String>`, which `Send` already has. The host resolves them as `Send` does, through one helper: a message sent again whose stored uploads are exactly these is answered from the store, otherwise each upload's file is attached after any local paths and the uploads are marked used. The uploads are recorded with the message in the same transaction. Remote access already refuses local `attachments` from a device; `uploads` pass, as for `Send`.

A host from before this change would read `send_to_assistant` and drop `uploads` unread, storing the message without its files. So the host lists a new capability, `assistant-uploads`, and a `SendToAssistant` with uploads needs it: the client refuses to send one to a host that does not list it, and the draft keeps its files.

### 4. The host serves the Assistant's attachment store

A sent message's image chip reads its thumbnail through the host (`read_file`), and a remote host's file is opened as a copy read the same way. The host served only project attachment stores, so the Assistant's `<data folder>/assistant/attachments/` joins the roots inside the data folder, with the same checks. Agents run as the same user and could already read it on disk; a device reads what it could already see in the conversation.

## Risks

- The worker thread that uploads keeps the staged copies' holds until the host has answered, so a window closed mid-upload still sends the message, as in a project chat.
