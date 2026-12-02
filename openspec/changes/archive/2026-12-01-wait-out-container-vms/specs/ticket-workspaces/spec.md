## MODIFIED Requirements

### Requirement: Removing a ticket's worktree is whole whatever its size
Removing a ticket's worktree, on accept, close, archive, a pending removal or an approved leftover removal, SHALL either remove it completely or leave it whole at its path with all its files, whatever the size of its folder, including ignored build output. The host SHALL rename the folder aside on the same filesystem, have Git forget the worktree within the usual Git time limit, and then delete the renamed folder without a time limit and without holding up other host work. If Git fails, the host SHALL rename the folder back and run the same cleanliness check removal began with; if the worktree is as clean as it was checked to be, or the check succeeds for a worktree whose uncommitted work the human chose to discard, the removal SHALL fail as before with the worktree whole, and otherwise the host SHALL complete the removal, which loses nothing the check did not allow: the worktree had no uncommitted or untracked files, or the human chose to discard them. A worktree SHALL never be left broken at its path. Once the worktree is aside, the host SHALL delete the ticket's Xcode DerivedData folders and its agents' scratch folder the same way. Every such delete SHALL be durable: the host SHALL record the folder before renaming it, retry a failed delete with backoff while it runs and at every start, never delete a folder a process still uses, and after three failed attempts tell the human's inbox once which folder failed, why and how big it is. A container VM, the Virtualization.framework process that Docker Desktop, OrbStack, Colima and Podman run, keeps open every file a container touched through a bind mount until the VM restarts. The host SHALL name such a holder "the container VM (Podman or Docker)", never by its process id and command, and SHALL never signal or restart it. When a container VM is the only holder, the reason SHALL read "the container VM (Podman or Docker) keeps files in it open until it restarts", and the host SHALL keep retrying without telling the inbox, since the delete finishes once the VM restarts. A record SHALL be cleared only once its folder is proven gone. At startup the host SHALL record any `.removing-*` folder found beside a ticket's worktree, resume every recorded delete and have Git forget registrations a cut-off removal left. The ticket's branch SHALL never be deleted.

#### Scenario: A large worktree is removed whole
- **WHEN** a ticket whose worktree holds thousands of ignored build files is closed
- **THEN** the ticket is closed, its worktree path is gone, Git no longer lists the worktree, the renamed folder is deleted and the branch remains

#### Scenario: Git fails to forget the worktree
- **WHEN** Git fails while forgetting the worktree of a ticket being closed
- **THEN** the close fails, the ticket stays open, and the worktree is registered at its path with all its files and no unsaved changes

#### Scenario: Git fails after forgetting the worktree
- **WHEN** Git forgets the worktree of a ticket being closed and then fails, for example by reaching its time limit
- **THEN** the removal completes: the ticket is closed, its worktree path is gone and the renamed folder is deleted

#### Scenario: Git is cut off partway through forgetting the worktree
- **WHEN** Git, removing the worktree of a ticket being closed, leaves its registration incomplete and then fails
- **THEN** the removal completes: the ticket is closed, its worktree path is gone, its branch remains, and the next start has Git forget the registration

#### Scenario: A stop during deletion
- **WHEN** the host starts and a ticket's renamed-aside folder is still present
- **THEN** that folder is deleted and the ticket's worktree is untouched

#### Scenario: An Xcode project's ticket is removed
- **WHEN** a ticket whose worktree Xcode built is closed
- **THEN** its DerivedData folder for the worktree's path and its scratch folder are deleted with the worktree, and DerivedData folders for other paths are kept

#### Scenario: A delete keeps failing
- **WHEN** a renamed-aside folder cannot be deleted three times
- **THEN** the human's inbox names the folder, the reason and its size once, and the host keeps retrying

#### Scenario: Only a container VM holds the folder
- **WHEN** a renamed-aside folder cannot be deleted three times because only the container VM keeps files in it open
- **THEN** Settings › Disk lists the waiting delete with the reason "the container VM (Podman or Docker) keeps files in it open until it restarts", the inbox is not told, and the host keeps retrying until the VM restarts

#### Scenario: A container VM and another process hold the folder
- **WHEN** a renamed-aside folder cannot be deleted three times because a build and the container VM keep files in it open
- **THEN** the human's inbox is told once, with the reason naming the build by its process id and command and the VM as "the container VM (Podman or Docker)"
