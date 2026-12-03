## MODIFIED Requirements

### Requirement: The desktop reads host files only through the host
The desktop SHALL learn whether a linked path exists and whether opening it would run it, read attachment thumbnails, list folders for a chooser and read the core instructions' versions only through host commands. The host SHALL read files for a client only under an attachment store (a project's, `<data folder>/projects/<project-id>/attachments/`, or the Assistant's, `<data folder>/assistant/attachments/`), a project home, a ticket worktree, an attached repository or the workspace folder, and at most 50 MB of one file. It SHALL resolve symlinks and `..` before checking, and SHALL refuse a path whose resolved form is not under a resolved allowed root. Over every root, it SHALL refuse a resolved path inside a fixed deny list of credential locations: `~/.ssh`, `~/.config/gh`, `~/.gnupg`, `~/.aws`, `~/.netrc`, `~/.git-credentials`, `~/.config/git/credentials` (and `$XDG_CONFIG_HOME/git/credentials` when that is set), the Claude and Codex auth files (`~/.claude/.credentials.json`, `~/.claude.json` and `$CODEX_HOME/auth.json`, by default `~/.codex/auth.json`) and `~/Library/Keychains`. Folder listings SHALL apply the same deny list. It SHALL NOT read for a client the store, its journal files or earlier copies, its backups, or any other file in the data folder outside the attachment stores and project homes. A folder listing SHALL name only folders and whether each is a Git repository, SHALL be resolved and checked the same way, and SHALL be limited to the same roots, except that the host itself and a Control device may list folders under the host's home folder. The host SHALL adopt the user's login-shell environment at its own start.

#### Scenario: A link to a worktree file
- **WHEN** an agent's reply names `src/lib.rs` and the ticket worktree holds that file
- **THEN** the host answers that it exists and opens normally, and the desktop on the host's Mac opens it

#### Scenario: A file outside what the host serves
- **WHEN** a client asks the host to read `/etc/hosts`
- **THEN** the host refuses and reads nothing

#### Scenario: An attachment of a project whose home is elsewhere
- **WHEN** a project's home is `~/wiffletree/projects/tide-alerts` and the desktop asks for the thumbnail of an image stored with one of its messages under `<data folder>/projects/<project-id>/attachments/`
- **THEN** the host returns the image

#### Scenario: An attachment sent to the Assistant
- **WHEN** the desktop asks for the thumbnail of an image stored with the human's message to the Assistant under `<data folder>/assistant/attachments/`
- **THEN** the host returns the image

#### Scenario: A symlink out of a worktree
- **WHEN** a ticket worktree holds `creds`, a symlink to `~/.config/gh/hosts.yml`, and a client asks the host to read `creds` in that worktree
- **THEN** the host refuses and reads nothing

#### Scenario: A credential under a root
- **WHEN** the workspace folder is set to `~` and a client asks the host to read `~/.config/gh/hosts.yml`
- **THEN** the host refuses and reads nothing

#### Scenario: Too large
- **WHEN** a client asks the host to read a 60 MB file in a worktree
- **THEN** the host refuses it as over 50 MB

#### Scenario: The database
- **WHEN** a client asks the host to read `workspace.sqlite3`, its `-wal` file or a file under `backups/` in the data folder
- **THEN** the host refuses and reads nothing

#### Scenario: Core versions
- **WHEN** the Skills page opens
- **THEN** the core instructions' names and versions it shows are those of the running host

#### Scenario: Launched by launchd
- **WHEN** the host starts under launchd with launchd's minimal `PATH`
- **THEN** the providers it starts find the tools on the user's login-shell `PATH`
