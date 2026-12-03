## ADDED Requirements

### Requirement: The human attaches files to the Assistant
The Assistant's chat SHALL take files dropped anywhere on it, tinting while files are dragged over, and Cmd+V in its composer SHALL attach files copied in Finder and an image on the clipboard, as a project chat does (see native-workspace, "Dropped and pasted files are copied when attached"), with the same staged copies, checks and limits: files only, at most 50 MB each, no two with the same name. Pending files SHALL show above the composer's text as chips, a thumbnail for an image, each with × to remove it; refused files SHALL be named with their reason and the rest attached. A draft with only files SHALL be sendable. A send pressed while dropped files are still being checked SHALL wait for the check. A failed send SHALL keep the text, the files and the picked Space in the draft. The human's sent message SHALL show its files under the bubble, and clicking one SHALL open it, from a remote host too. On a remote host the files SHALL go as uploads (see remote-access). The issue-thread composer SHALL take no files.

#### Scenario: A screenshot and a report
- **WHEN** the human drops a screenshot and a PDF on the Assistant's chat and sends with no text
- **THEN** the message is stored with both files, the turn receives the image, and the chat shows the two files under the human's message

#### Scenario: A folder in the drop
- **WHEN** the human drops a folder and a file together on the Assistant's chat
- **THEN** the folder is named with why it was refused, and the file is attached

#### Scenario: A send fails
- **WHEN** the human sends a draft with files and the host refuses it
- **THEN** the text, the files and the picked Space stay in the composer

#### Scenario: Send while a drop is checked
- **WHEN** the human presses Send while a dropped file is still being checked
- **THEN** the message goes once the check is done, with that file
