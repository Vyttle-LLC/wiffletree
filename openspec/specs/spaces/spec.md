# spaces Specification

## Purpose
Spaces are configured containers, such as Sage, Vyttle or Personal, that answer "where does this go?" for everything in Wiffletree: they hold the instructions, code repositories and default models for the projects, threads, jobs and issues in them, and one repository and folder that hold their tracker and brain, through which a team can share them.

## Requirements

### Requirement: A Space
A Space SHALL have a name; a description of what belongs in it; additions to every role's instructions in it, stored in `space.yaml` as `instructions:`, the key every release reads, and the Behaviors it sets (see `settings-cascade`); for each code repository it lists, optional Behaviors and additions for that repository's tickets; one repository, private on GitHub as `owner/name` or local to this Mac, and one folder in it; the code repositories it covers, by identity (`owner/name`), never by path; the rows of Who runs what it overrides and what it sets about its tickets' reviews (see `settings-cascade`); and a list of sources its threads may use. Two Spaces MAY name the same repository and SHALL then share its folder. A Space SHALL NOT be called a project anywhere in the interface.

#### Scenario: Two Spaces, one brain
- **WHEN** the Sage and Sage Watch Spaces both name `Sage-Social/wiffletree-storage`
- **THEN** projects in both log to the one brain in its folder

#### Scenario: Instructions from an older store
- **WHEN** this host reads a `space.yaml` an older host wrote, with `instructions:`
- **THEN** the Space's additions are those instructions, and a save here writes them back under `instructions:` with no `additions:` key, so the older host keeps reading them

### Requirement: Only the user creates or edits a Space
Spaces SHALL be created, edited and removed only on the Spaces page of Settings, by the user, apart from the Spaces the host creates at upgrade, the default "Personal" Space, and the repositories a rule the human set adds (see "A Space can follow root folders"). No agent, the Assistant, issue thread, job run or workspace tool SHALL create, change or remove a Space or read its machine-local facts. The Assistant core SHALL say not to edit a Space's files in its storage clone, as an instruction the host does not enforce, as for every YOLO agent. Removing a Space SHALL ask first, SHALL be refused while a non-archived project belongs to it, an Assistant work item included, or when it is the last Space, SHALL move its archived projects to the "Personal" Space, creating it if it was removed, and SHALL leave its repository unchanged. Removing "Personal" itself SHALL be refused while archived projects belong to it, because they would have nowhere to go.

#### Scenario: A fresh install
- **WHEN** Wiffletree starts with no Space, on a new Mac or after an upgrade with no projects
- **THEN** the host creates a Space named "Personal" on this Mac alone, with issues, logs and a wiki, so New project has a Space

#### Scenario: The last Space
- **WHEN** the user removes the only Space left
- **THEN** the removal is refused, saying at least one Space must exist

#### Scenario: An agent asks to change instructions
- **WHEN** a coordinator or the Assistant is asked to add a rule to a Space's instructions
- **THEN** no tool lets it, the Assistant does not edit the Space's file, and it can only suggest the user edit the Space in Settings

#### Scenario: Removing a Space with a project
- **WHEN** the user removes a Space that one open project belongs to
- **THEN** the removal is refused, naming the project

#### Scenario: Removing a Space with running Assistant work
- **WHEN** the user removes Celadon while an Assistant work item runs in it
- **THEN** the removal is refused, naming the work item

#### Scenario: Removing a Space with only archived projects
- **WHEN** the user removes the Woodworking Space, whose two projects are archived, and confirms
- **THEN** the Space is removed, both archived projects belong to Personal, and restoring one later puts it in Personal

#### Scenario: Removing Personal with archived projects
- **WHEN** the user removes Personal, which holds one archived project, while Sage also exists
- **THEN** the removal is refused, saying its archived projects would have nowhere to go, and nothing changes

### Requirement: The Spaces page
Settings SHALL have a Spaces section listing every Space with its name, whether it is shared, its repository and folder, and its code repositories. A Space's page SHALL edit its name, description, instructions, code repositories and sources, and SHALL show one Repository box with where it is, the repository and folder; its sync status, such as "Synced 30 seconds ago"; who can read it and therefore its issues, logs and wiki; the issues, as prefix and count; the logs, as the count of entries and how many wait for the next compile; the wiki, as its page count and when and on which Mac it last compiled; the compile time and how many Macs compile it, with "Change on Brains →"; the other Spaces on this Mac that share the folder; and whether it is also this Mac's settings repository. The box SHALL offer Sync now, Import from Linear…, Bring in a brain… and Move…. The Brain, Folder, Brain compile and Brain gate rows SHALL NOT appear. For a shared Space the page SHALL say "Anyone who can push to ‹repository› can change these instructions for everyone in this Space". The section SHALL offer Add Space with "New" and "From a repository".

#### Scenario: A shared Space's page
- **WHEN** the user opens the Vyttle Space, whose repository is `Vyttle-LLC/vyttle-wiffletree-storage` with prefix VYT
- **THEN** the Repository box shows `Vyttle-LLC/vyttle-wiffletree-storage · wiffletree/`, that 3 members of Vyttle-LLC can read it, "Prefix VYT · 48 issues", "214 entries · 9 waiting for the next compile" and "Compiled today at 06:04 on Michael's Mac", and the page says that anyone who can push to it can change these instructions for everyone in this Space

#### Scenario: A personal Space's page
- **WHEN** the user opens Personal, whose repository is local
- **THEN** the Repository box says it is only on this Mac with no remote, and that only the user, on this Mac, can read its issues, logs and wiki

### Requirement: Storage is a Git repository, local by default
A Space's repository SHALL be a Git repository holding `spaces/<space>/space.yaml`, and the folders `spaces/<space>/jobs/` and `spaces/<space>/boards/` when jobs and boards exist (see `scheduled-jobs`, `boards`), all inside its folder (see `shared-repositories`, "A repository holds one Wiffletree folder"). A new Space SHALL get a local repository at `<data folder>/repos/local-<id>/` with no remote unless the user chooses a GitHub repository. One repository MAY hold several Spaces, a folder each under `spaces/`.

#### Scenario: A new personal Space
- **WHEN** the user creates "Personal" as Only this Mac
- **THEN** its repository is local with no remote, and nothing is pushed

#### Scenario: A public repository
- **WHEN** the user chooses a public repository as a Space's repository
- **THEN** it is refused and nothing is written

#### Scenario: A brain as storage
- **WHEN** the user chooses `Vyttle-LLC/vyttle-docs`, which an older Space names as its brain, as a Space's repository
- **THEN** it is checked like any other, and a Space may use it

### Requirement: A storage repository is also the Space's tracker
A Space's repository SHALL be its Spaces' tracker: it SHALL hold `wiffletree-issues.yaml` and `issues/` in its folder, beside `spaces/` (see `shared-issues`). Every Space stored in one repository SHALL share its issues and its prefix. A local repository SHALL be a local tracker that is never pushed. There SHALL be no other list of trackers and no tracker setting outside a Space. The first commit to a new local repository SHALL add the Space's `space.yaml` and `wiffletree-issues.yaml`, and the first push of a Space to a GitHub repository without a tracker SHALL add `wiffletree-issues.yaml` beside the Space's folder, each in a commit of its own as every commit holds one rule set's files (see `shared-repositories`), with a prefix of 2 to 5 capital letters, which the Space form SHALL propose from the Space's name and the user MAY change. `wiffletree-issues.yaml` SHALL also hold what the folder's Spaces share about their wiki: `compile`, the time and timezone, and `allowed_email_domains`; a write SHALL keep keys this release does not know. A prefix SHALL be unique among the repositories on this Mac. A GitHub tracker's prefix SHALL change only while it has no issue. A local tracker's prefix SHALL be renamable on its Space's page at any time, and renaming SHALL rewrite its issue IDs, folders and every reference to them in its own issues, `notes/` and `STATUS.md`, leaving log entries as they were, because nothing outside this Mac refers to them. A repository added without `wiffletree-issues.yaml` SHALL offer Set up issues on the Space's page, which SHALL ask for a prefix, ask first, and commit only that file.

#### Scenario: Two Spaces, one storage repository
- **WHEN** Sage and Sage Watch are both stored in `Sage-Social/wiffletree-storage`, whose prefix is SAGE
- **THEN** both Space pages show prefix SAGE and the same issue count, and an issue filed in either is SAGE-numbered

#### Scenario: A duplicate prefix
- **WHEN** the user creates a Space with a new repository and prefix SAGE on a Mac where another repository uses SAGE
- **THEN** the form refuses it, asking for a prefix no other repository on this Mac uses

#### Scenario: Joining storage with no tracker
- **WHEN** the user adds a Space from a repository that has `wiffletree/spaces/` but no `wiffletree/wiffletree-issues.yaml`
- **THEN** the Space's page offers Set up issues, and nothing is written until the user chooses a prefix and confirms

#### Scenario: Renaming a local prefix with a wiki
- **WHEN** the user renames Personal's prefix from ME to MY, a wiki page names ME-4 and a log entry names ME-4
- **THEN** the page says MY-4, the entry still says ME-4, and every issue folder is renamed

### Requirement: Every project belongs to a Space
Every Wiffletree project SHALL belong to exactly one Space, shown and changeable in the project's Overview. New project SHALL show a Space, defaulting to the Space last used for a new project, and SHALL show that Space's repositories as plain rows that cannot be unticked, listing the ones not cloned on this Mac as such. Changing the Space in New project SHALL replace those rows with the new Space's and keep what the user added. The user MAY add other workspace repositories to the project with Add another repository…. A project's coordinator SHALL log to its Space's brain. Moving a project to another Space SHALL ask first, naming the repositories it gains, loses and keeps; SHALL change where its future entries go, leaving earlier entries where they are; and SHALL never be refused for its repositories or tickets.

#### Scenario: A project's log
- **WHEN** a coordinator in a project of the Vyttle Space records a decision
- **THEN** the entry goes to the Vyttle Space's brain

#### Scenario: Repositories from the Space
- **WHEN** the user opens New project with Sage last used, Sage lists `Sage-Social/mobile-app`, `Sage-Social/watch-app` and `Sage-Social/api`, and only the first two are workspace repositories here
- **THEN** mobile-app and watch-app are plain rows, api is listed as not cloned here, and no personal repository is listed

#### Scenario: Another Space
- **WHEN** the user added `simion/termic` in New project and switches its Space from Sage to Personal
- **THEN** the Sage rows give way to Personal's and termic stays, marked as added to this project

#### Scenario: Move says what it does
- **WHEN** the user moves a Personal project with one added repository and an open ticket in `pica-api` to Vyttle
- **THEN** the dialog lists what it gains from Vyttle, what it loses from Personal, and keeps the added repository and `pica-api`, naming the ticket

### Requirement: Existing projects get Spaces on upgrade
At the first start of this release, the host SHALL create one Space for each distinct brain folder attached to a project, named after the folder, with that folder as a local brain and local storage, and SHALL put each such project in it. Space names SHALL be unique: when two brain folders have the same name, or a folder is named "Personal", each such Space SHALL be named "‹parent folder›/‹folder›", and when that is still not unique, a number SHALL follow it. Projects with no brain SHALL go to a Space named "Personal" with no brain. Archived projects SHALL be included. Each Space created SHALL get a proposed prefix and SHALL list no repositories until the human confirms them. The upgrade SHALL suggest a Space for each existing workspace repository by its GitHub owner: the Space whose projects use that owner's repositories most, or Personal for the owner that is the human's own `gh` login, or No Space. The Repositories page SHALL show these suggestions on its first open after the upgrade, for the human to confirm or change; nothing SHALL be written to a Space's repositories before that. The upgrade SHALL push nothing, SHALL keep each project's export records so nothing is exported twice, and SHALL run once.

#### Scenario: Two brains
- **WHEN** three projects use `~/dev/sage/team-brain`, one uses `~/dev/vyttle/vyttle-brain` and two have none
- **THEN** the Spaces page lists "team-brain" with three projects, "vyttle-brain" with one and "Personal" with two, and the user can rename them

#### Scenario: Two brains with the same folder name
- **WHEN** one project uses `~/dev/sage/brain` and another uses `~/dev/vyttle/brain`
- **THEN** the upgrade creates the Spaces "sage/brain" and "vyttle/brain"

#### Scenario: A second start
- **WHEN** the host starts again after the upgrade ran
- **THEN** no Space is created or changed

#### Scenario: Repositories after the upgrade
- **WHEN** after the upgrade three Sage projects use `Sage-Social/mobile-app` and `Sage-Social/api`, and the human's `gh` login is `MHohlios`, which owns `MHohlios/dotfiles`
- **THEN** the first open of the Repositories page suggests Sage for both Sage-Social repositories and Personal for dotfiles, and no Space lists them until the human confirms

### Requirement: Repositories belong to Spaces by identity
Workspace repositories SHALL stay a separate record kept on this Mac, with their clone path, base and checks commands; Spaces SHALL NOT hold them. A Space SHALL list its repositories by `owner/name` only, in `space.yaml`, and that list SHALL be the one shared fact about which Spaces a repository is in. A repository MAY be in several Spaces, or in none. The Repositories page SHALL group repositories into one section per Space and a "No Space" section, listing a repository in several Spaces under each, and each row SHALL show one chip per Space it is in. Clicking a chip SHALL let the human add or remove Spaces, editing the same list as the Space page's Code repositories. Adding a repository SHALL suggest a Space from its GitHub owner, which the human SHALL confirm or change: a Space whose repositories share that owner, or No Space when none does. The owner SHALL only suggest, as it does for a Space's brain, and SHALL never decide. Only the human SHALL change which Spaces a repository is in, on either page, except that a rule the human set MAY add one (see "A Space can follow root folders"); no agent, thread or workspace tool SHALL.

#### Scenario: Grouped by Space
- **WHEN** `Sage-Social/api` is in Sage and Sage Watch, `Vyttle-LLC/site` in Vyttle, and `octo/scratch` in no Space
- **THEN** the Repositories page lists api under Sage and under Sage Watch with both chips, site under Vyttle, and scratch under No Space

#### Scenario: Adding a repository
- **WHEN** the human adds `Sage-Social/watch-app` while Sage lists other `Sage-Social` repositories
- **THEN** the add form suggests Sage, and the repository joins Sage only when the human confirms

#### Scenario: No match
- **WHEN** the human adds `octo/scratch` and no Space lists an `octo` repository
- **THEN** the suggestion is No Space

#### Scenario: A chip edits the Space
- **WHEN** the human removes the Sage chip from `Sage-Social/api` on the Repositories page
- **THEN** Sage's Code repositories no longer list it, the change is a commit to Sage's `space.yaml`, and the repository's clone path, base and checks are unchanged

#### Scenario: An agent cannot move a repository
- **WHEN** any agent calls any workspace tool
- **THEN** no tool adds a repository to a Space or removes one

### Requirement: Shared Spaces live in their storage repository
A Space whose repository is on GitHub SHALL keep its definition in that repository's `space.yaml`, so that every Mac that adds it reads the same name, description, instructions, repositories, model rows, review settings and sources. Everything SHALL run on each user's own Mac; there SHALL be no cloud or headless host. A Space whose repository other people can read SHALL be shown as shared.

#### Scenario: Sage's storage
- **WHEN** the Sage Space's repository is `Sage-Social/wiffletree-storage`, which every member of Sage-Social can read
- **THEN** `wiffletree/spaces/sage/space.yaml` in that repository holds the Space's definition, and the Spaces page marks Sage as shared

### Requirement: Joining a shared Space
"Add Space → From a repository" SHALL take one GitHub repository, check it as for a Space's repository, find its folder (see `shared-repositories`), list the Spaces it holds with each one's prefix, issue count and wiki page count, and add the ones the user ticks. For each, the user SHALL say where each code repository is cloned on this Mac, or leave it missing. The form SHALL offer Also on this Mac for compiling, off by default, saying how many Macs compile the wiki now and that turning it on uses the user's model subscription. A row of the definition none of whose choices is signed in on this Mac SHALL fall back to this Mac's row, with a note naming both. Joining SHALL be refused when the repository's prefix is used by another repository on this Mac, naming it; when that one is a local tracker, the refusal SHALL tell the human to rename its prefix and offer to open its Space's page.

#### Scenario: A teammate joins
- **WHEN** a teammate adds `Vyttle-LLC/vyttle-wiffletree-storage` and ticks Vyttle
- **THEN** the form says "Found in `wiffletree/`" and shows Vyttle with prefix VYT, that Mac gets Vyttle's description, instructions, issues, logs and wiki, it asks only where each code repository is cloned, and compiling stays off until it is chosen there

#### Scenario: A local prefix clashes with a shared one
- **WHEN** Personal's local tracker uses SAGE with 12 issues, and the human adds `Sage-Social/wiffletree-storage`, whose prefix is also SAGE
- **THEN** joining is refused, telling the human to rename Personal's prefix; after renaming it to ME, Personal's issues are ME-1 to ME-12 with their links rewritten, and joining succeeds

#### Scenario: A model this Mac lacks
- **WHEN** the Sage definition names Opus · high for jobs and the teammate has only Codex signed in
- **THEN** the Space page and the Models page at Sage note "Sage asks for Opus · high for the Job row, but Claude is not signed in on this Mac, so it uses this Mac's row until then"

### Requirement: What stays on this machine
Where each repository is cloned, whether the Space is on here, which root folders it follows, and this Mac's credentials and keys SHALL stay on this Mac and SHALL NOT be written to the repository. Whether this Mac compiles a wiki SHALL be chosen on this Mac and published as its one file in `compilers/` (see `brain-registry`), holding only its machine name and login.

#### Scenario: Clone paths
- **WHEN** two teammates clone `mobile-app` in different folders
- **THEN** `space.yaml` names `Sage-Social/mobile-app` and no path

#### Scenario: A list of models from an earlier release
- **WHEN** this Mac kept a list of the models it may use in Sage
- **THEN** the list no longer limits any model, a model being usable when its provider is signed in here, it stays stored, and the Models page notes once that Sage had one

#### Scenario: Followed root folders
- **WHEN** a Space follows `~/dev/vyttle`
- **THEN** `space.yaml` holds no path, and an older store with no followed roots loads unchanged

#### Scenario: A volunteer's file
- **WHEN** Michael's Mac turns compiling on for Vyttle
- **THEN** `wiffletree/compilers/<host id>.yaml` holds "Michael's Mac" and Michael's login, and no path, key or token

### Requirement: Edits to a shared Space follow the settings repository's rules
Files under `spaces/` of a GitHub storage repository SHALL sync with the settings repository's rules (see `shared-repositories`): choosing the repository allows the push; a file changed on two machines, or outside Wiffletree on this machine, pauses with a workspace note offering Compare and the same choices; and a file this machine cannot read is held. Space sync SHALL commit only the files of Spaces this Mac added.

#### Scenario: Two people edit instructions
- **WHEN** two members change Sage's instructions before either pulls
- **THEN** the second to sync keeps its own, pauses `space.yaml` with a workspace note, and every other file keeps syncing

#### Scenario: A shell edit
- **WHEN** an agent's shell changes `spaces/sage/space.yaml` in the storage clone
- **THEN** the change is not pushed until the user chooses Sync this version

### Requirement: Personal stays personal
A Space SHALL sync only to the storage repository the user chose for it. An output, job, issue or entry SHALL NOT move from one Space to another unless the user chooses it with a confirmation that names the destination and who can read it.

#### Scenario: A local Space
- **WHEN** the user files issues and edits instructions in Personal, whose storage is local
- **THEN** nothing is pushed anywhere

### Requirement: Sources a Space allows
A Space's sources SHALL list the MCP servers and local CLIs its loops, the Assistant and its projects' coordinators and implementers may use, in the format job recipes use (see `scheduled-jobs`), each with its read tools or command prefixes and, optionally, its act tools or command prefixes, some of which the human may mark "Do without asking". Tools and prefixes saved before act lists existed SHALL read as read tools. The Space's page SHALL edit them. Job runs in the Space SHALL use only read tools and prefixes, as their recipe allows; act lists and marks SHALL never reach a loop. The Assistant SHALL use every Space's sources as assistant says ("The Assistant uses apps through Space sources", "Reading is free; acting needs a card"). For an MCP server reached by URL, the Assistant's first turn that meets a tool Wiffletree has not seen SHALL stop before the model acts and start again with that tool denied, and its act tools SHALL run through the one-tool Claude run assistant describes ("The Assistant uses apps through Space sources"). A source MAY name a claude.ai connector, such as `claude.ai Google Calendar`, by the name `claude mcp list` shows; the Assistant on Claude SHALL use it as assistant describes, and on Codex it SHALL be unavailable. A loop whose recipe lists a connector SHALL run only on Claude, and SHALL be offered that connector's read tools alone, with every other tool of it and every server its recipe does not list denied, and with none of the human's own Claude settings loaded; a start that offers a server or tool not yet denied SHALL stop before the model acts and start again with it denied. A loop SHALL never be offered a connector's act tools. Issue threads SHALL use no source. A project's coordinator and implementers on Claude SHALL use the read tools of the MCP sources of their own project's Space alone, and on Codex no source, as workspace-host says ("Project agents load only their Space's MCP sources"); its act lists and marks, its CLI sources and its claude.ai connectors SHALL never reach them. Only the human's client SHALL change a Space's sources, act lists or marks.

#### Scenario: Linear in Sage
- **WHEN** the user adds the Linear MCP server with its list and read tools to Sage's sources
- **THEN** `space.yaml` lists the server and those tools, no other Space's sources change, and the Assistant's next turn is offered those Linear tools and no others

#### Scenario: Gmail with an act tool
- **WHEN** the user adds a Gmail MCP server to Personal with `search_threads` and `read_thread` as read tools and `send_message` as an act tool
- **THEN** the Assistant can read mail at once, its provider is not offered `send_message`, and a send reaches Gmail only through an action card

#### Scenario: Gmail reached by URL
- **WHEN** the same Gmail source is an HTTP MCP server that also offers `delete_thread`, not seen before
- **THEN** the Assistant's first turn stops before the model acts and starts again with `delete_thread` denied, it reads mail with `search_threads` and `read_thread`, and an `act` for `send_message` raises a card whose Run sends through a Claude run offered only `send_message`, held to the card's exact arguments

#### Scenario: Google Calendar as a claude.ai connector
- **WHEN** the user adds `claude.ai Google Calendar` to Personal with `list_events` read and `create_event` act
- **THEN** the Assistant on Claude reads events with `list_events` and is offered no other Calendar tool and no connector Personal does not list, and Run on a `create_event` card goes through a Claude run offered only that tool

#### Scenario: A morning brief through claude.ai connectors
- **WHEN** Personal's Morning brief loop lists `claude.ai Gmail` with `search_threads` and `claude.ai Google Calendar` with `list_events`
- **THEN** its run starts on Claude, reads mail and events with those tools only, is offered no other tool of either connector and no other server of the human's, and on a Codex-only Job row does not start, saying Codex cannot reach a claude.ai connector

#### Scenario: A loop on the same source
- **WHEN** a Personal loop lists the Gmail source
- **THEN** its runs are offered `search_threads` and `read_thread` only

#### Scenario: Mixpanel for a project's agents
- **WHEN** Sage lists a Mixpanel MCP server with `get_events` as a read tool and `create_dashboard` as an act tool, and a project in Sage and one in Personal each have a coordinator and an implementer on Claude
- **THEN** the Sage project's two agents can call `get_events` and never `create_dashboard`, and the Personal project's agents are offered no Mixpanel tool

### Requirement: A project uses its Space's repositories
A project SHALL use a repository when any of these holds: its Space lists the repository and it is in this Mac's workspace, matched by GitHub identity; the human added it to this project; or an open ticket of this project works there, whether or not the project is archived. The first SHALL be worked out when it is read, so that a Space edit, including one synced from another Mac, takes effect with no write to projects. A project SHALL NOT use fewer repositories than its Space lists on this Mac, and no setting SHALL give a project every workspace repository. Only the human SHALL change a project's added repositories or a Space's list. New tickets in a repository an open ticket holds SHALL be allowed until the last open one there closes, when it SHALL leave the project unless it was added.

#### Scenario: A repository joins a Space
- **WHEN** the human adds `Vyttle-LLC/wiffletree` to Vyttle, or that edit arrives from another Mac
- **THEN** every project in Vyttle can create a ticket there at once, and no project is written

#### Scenario: A repository leaves a Space
- **WHEN** the human removes a repository from a Space while a project in it has an open ticket there
- **THEN** that ticket's agents and reviewers still start, a new ticket there is allowed, and once the last open ticket there closes the repository leaves the project unless it was added

#### Scenario: A repository in no Space
- **WHEN** a project needs a repository that no Space lists
- **THEN** it reaches it only through Add to this project, or a coordinator's `request_repository` the human approves in the Inbox, and moving Space keeps it

#### Scenario: An addition the Space later lists
- **WHEN** the human added a repository, its Space later lists it, the human edits the project's other additions, and the Space then drops it
- **THEN** the project still uses it

#### Scenario: A repository in several Spaces
- **WHEN** two Spaces list a repository
- **THEN** a project reads only its own Space's list

#### Scenario: A Space entry not cloned here
- **WHEN** a Space lists a repository not cloned on this Mac
- **THEN** Overview shows it as not cloned here and it is unusable, until it joins the workspace, when it appears by itself

#### Scenario: A Space that lists nothing here
- **WHEN** a project's Space lists no repository on this Mac and nothing was added to the project
- **THEN** the project uses nothing, and Overview says so and says to add to the Space or the project

### Requirement: Overview shows where each repository comes from
A project's Overview SHALL group its repositories: "From <Space>" with Edit on Repositories, holding the Space's repositories here and its entries not cloned here; "Added to this project", each with Remove; and "An open ticket works here", naming the ticket, shown only when that applies. A repository SHALL appear once, in the first group that applies. The Add menu SHALL offer Add to this project…, Add repositories… and Attach one with a custom base…. Add to this project SHALL show the Space's repositories ticked and disabled and the others tickable, and SHALL NOT change the Space.

#### Scenario: Removing an added repository with an open ticket
- **WHEN** the human removes an added repository an open ticket works in
- **THEN** the repository moves to "An open ticket works here" and the ticket carries on

#### Scenario: Adding from Overview
- **WHEN** the human uses Add repositories… from a project's Overview for a repository its Space does not list
- **THEN** the repository joins the workspace and is added to that project

### Requirement: The upgrade to inherited repositories runs once
At the first start of this release, the host SHALL set each project's added repositories, archived projects included, to the repositories it named plus those of its open tickets, minus those its Space lists on this Mac. A project that used every repository named none, and an empty selection named none. The upgrade SHALL run once, in one transaction, and SHALL NOT change any Space's list. A store of any earlier schema SHALL still open.

#### Scenario: A project with every repository and open tickets elsewhere
- **WHEN** a Personal project used every repository and has open tickets in mudling, which only Vyttle lists
- **THEN** it uses Personal's repositories and has mudling added

#### Scenario: A selection inside its Space
- **WHEN** a Vyttle project named wiffletree and wiffletree-website, both of which Vyttle lists
- **THEN** nothing is added and it uses all of Vyttle's repositories on this Mac

#### Scenario: An archived project
- **WHEN** an archived Personal project has an open ticket in wiffletree
- **THEN** it has wiffletree added

### Requirement: Choosing a Space's repositories
A Space's page SHALL list the form's repositories, each with ×, showing at most six and then "and N more", which SHALL open the dialog, and SHALL offer Choose repositories… below them. The dialog SHALL list the workspace's repositories grouped by the folder that holds them, shown with `~`. Folders with a ticked repository SHALL come first and open, and the rest SHALL start closed and be able to open. Each row SHALL show a checkbox, the repository's name, its `owner/name` and a chip for each other Space listing it. A folder SHALL show a tri-state tick and a count.

The filter SHALL match name, `owner/name` and path, ignoring case, and SHALL accept `~/dev/vyttle` and `~/dev/vyttle/*`. Matching folders SHALL open. A folder's tick SHALL cover only the rows shown.

Space entries with no workspace repository SHALL be in a "Not cloned on this Mac" group, ticked, with the existing warning, and a box at the bottom SHALL add an `owner/name`, validated as on the Space's page before. A repository not on GitHub SHALL be shown and SHALL NOT be tickable, saying "Not on GitHub, so in no Space". Two clones of one identity SHALL tick together, and identities SHALL compare ignoring case. The footer SHALL count what is selected and what is new, and "Not listed? Add it on the Repositories page." SHALL link there. Cancel SHALL discard the dialog's changes. Done SHALL change the form's draft only, and Save SHALL write it, followed roots included.

#### Scenario: The dialog opens
- **WHEN** the human opens Choose repositories… on Vyttle, which lists 4 of the 25 repositories in `~/dev/vyttle`
- **THEN** `~/dev/vyttle` comes first and open with a half tick and "4 of 25", the other folders are closed, and the footer says "4 selected."

#### Scenario: A folder's tick on a filter
- **WHEN** the human filters by `pica`, which shows 7 of a folder's 25 rows, and ticks the folder
- **THEN** only those 7 are ticked

#### Scenario: A folder pattern
- **WHEN** the human filters by `~/dev/vyttle/*` and `~/dev/vyttle-llc` is also a folder
- **THEN** only the rows of `~/dev/vyttle` show

#### Scenario: Not on GitHub
- **WHEN** a workspace repository has no GitHub origin
- **THEN** its row says "Not on GitHub, so in no Space", its checkbox is disabled, and its folder's tick leaves it out

#### Scenario: Two clones
- **WHEN** two workspace repositories in different folders are clones of `Vyttle-LLC/site`, and the human ticks one
- **THEN** both show ticked and the Space lists `Vyttle-LLC/site` once

#### Scenario: Not cloned here
- **WHEN** a Space lists `Vyttle-LLC/example-web`, which is not in the workspace
- **THEN** it is ticked under "Not cloned on this Mac" with the warning, and unticking it and clicking Done takes it out of the draft

#### Scenario: Cancel
- **WHEN** the human ticks repositories and clicks Cancel
- **THEN** the form's draft is as it was

#### Scenario: Done is not Save
- **WHEN** the human clicks Done
- **THEN** the page shows the new rows and says the changes are kept on Save, and nothing is written until Save

### Requirement: A Space can follow root folders
A Space MAY follow any number of root folders, and two Spaces MAY follow the same root. The rule SHALL be a list of root paths in the Space's machine-local facts and SHALL NOT be written to `space.yaml`; the Space's `owner/name` list SHALL stay the one record of what it covers.

In the dialog, Follow SHALL show on root folders only, and only when all the folder's rows are shown. Turning it on SHALL tick every repository in the folder, and unticking one afterwards SHALL be allowed and SHALL keep it out. Turning it off SHALL leave the ticks. A Space's page SHALL show a line for each followed root, "Following ‹folder›: new repositories there join ‹Space›", with × to stop following, which SHALL keep the repositories.

Only a root check SHALL act on the rule. When it first adds a repository to the workspace, and no workspace repository already had that identity, its `owner/name` SHALL be appended to each Space following a root the check found it under, through the same write as any edit of the Space, so that it is an ordinary `space.yaml` commit. A toast SHALL name each repository that joins. A repository added by hand SHALL get the existing suggestion and nothing else. If writing to the Space fails, the repository SHALL stay in the workspace, the human SHALL see a warning, and it SHALL NOT be retried. Removing a root SHALL drop it from every Space's followed list and SHALL keep its repositories.

Only the human SHALL set a Space's followed roots. No agent, thread or workspace tool SHALL, and a paired device SHALL need Control.

#### Scenario: Follow selects a folder
- **WHEN** the human clicks Follow on `~/dev/vyttle`, then Done, then Save
- **THEN** its 25 repositories are listed in `space.yaml`, the Space follows the root, and the page shows "Following ~/dev/vyttle: new repositories there join Vyttle"

#### Scenario: Follow on a partial filter
- **WHEN** the filter `pica` shows some of a root folder's rows
- **THEN** that folder offers no Follow, and with `~/dev/vyttle/*` it does

#### Scenario: Not a root folder
- **WHEN** a workspace repository is in `~/dev/scratch`, which is not a root folder
- **THEN** that folder offers no Follow

#### Scenario: A new repository in a followed root
- **WHEN** Vyttle follows `~/dev/vyttle` and `~/dev/vyttle-llc`, and a new repository appears in either
- **THEN** the next root check adds it to the workspace and to Vyttle, with a `space.yaml` commit and the toast "pica-web joined Vyttle from ~/dev/vyttle."

#### Scenario: Two Spaces on one root
- **WHEN** Vyttle and Personal both follow `~/dev/vyttle` and a new repository appears there
- **THEN** it joins both

#### Scenario: A repository taken out stays out
- **WHEN** the human removes a repository from a following Space
- **THEN** later root checks do not add it back, and neither does another clone of it found in the root

#### Scenario: A repository added by hand
- **WHEN** the human adds a repository from a followed root by hand
- **THEN** it gets the existing suggestion and joins no Space by itself

#### Scenario: A repository not on GitHub
- **WHEN** a repository with no GitHub origin appears in a followed root
- **THEN** it joins the workspace and no Space

#### Scenario: The Space cannot be written
- **WHEN** a root check finds a repository and writing to a following Space fails
- **THEN** the repository stays in the workspace, the human sees a warning, and later root checks do not try again

#### Scenario: A repository joins while the form holds a draft
- **WHEN** the human has an unsaved change to a Space's repositories, or the dialog open, and a root check adds a repository to that Space
- **THEN** Done and Save keep the repository that joined and apply the human's own change

#### Scenario: Removing a root
- **WHEN** the human removes a root that two Spaces follow
- **THEN** neither Space follows it and their repositories stay listed

#### Scenario: Stopping following
- **WHEN** the human clicks × on a Following line and saves
- **THEN** the Space no longer follows that root and its repositories stay listed

#### Scenario: A shared Space
- **WHEN** a repository joins a shared Space on one Mac
- **THEN** it reaches teammates as any edit does, and their Macs follow nothing unless they turn it on

#### Scenario: An agent cannot set the rule
- **WHEN** a connection without the app's credential sends the command that sets a Space's followed roots
- **THEN** the host refuses it, and no workspace tool offers it

### Requirement: Every Space has issues, logs and a wiki
Every Space SHALL have issues, log entries and a wiki, in its one repository and folder. There SHALL be no Brain field and no way to turn any of the three off. A Space on this Mac alone SHALL have all three, because none needs GitHub: its compile runs on this Mac, and nothing is pushed. Spaces in one folder SHALL share one set of issues, one log and one wiki.

#### Scenario: A Space on one Mac
- **WHEN** the user creates "Woodworking" as Only this Mac
- **THEN** its repository holds `wiffletree/spaces/woodworking/`, `wiffletree/issues/`, `wiffletree/wiffletree-issues.yaml` and `wiffletree/second-brain/`, nothing is pushed, and a project in it can log and query

#### Scenario: Two Spaces, one folder
- **WHEN** Sage and Sage Watch are both in `Sage-Social/wiffletree-storage`, folder `wiffletree/`
- **THEN** a log entry from a project in either is in the same `second-brain/logs/`, and both read the same wiki and issues

### Requirement: New Space is one form
New Space SHALL ask for a name; where it lives, A private GitHub repository or Only this Mac; for GitHub, a repository, offering Create `<owner>/<name>-wiffletree-storage` with the owner taken from the Space's repositories or the `gh` login, or any private repository the user already has; the folder, `wiffletree/` by default; an issue prefix proposed from the name; and Compile the wiki, On this Mac ticked, daily at 06:00 in this Mac's timezone, saying that it uses the user's model subscription and that teammates can turn it on too. For GitHub it SHALL say, before anything is written, that choosing the repository lets Wiffletree push to its `main` only inside the folder, and that everyone who can read it can read its issues, logs and wiki. Creating a repository SHALL use `gh`, private, only when the user presses Create Space. A repository that already holds a Wiffletree folder SHALL fix the folder, the prefix and the compile time to what it holds, and the Space SHALL join them. Choosing a repository SHALL be what allows the host to push to it. An agent SHALL NOT reach this form.

#### Scenario: Vyttle's repository
- **WHEN** the user creates Vyttle on GitHub, choosing Create `Vyttle-LLC/vyttle-wiffletree-storage` with folder `wiffletree/` and prefix VYT
- **THEN** `gh` creates the repository as private, and the first pass pushes the Space's files under `wiffletree/`

#### Scenario: A second Space in a repository
- **WHEN** the user creates Sage Watch in `Sage-Social/wiffletree-storage`, which already holds Sage in `wiffletree/` with prefix SAGE
- **THEN** the form shows that folder and prefix and does not let them change, and Sage Watch joins them

#### Scenario: Compile off
- **WHEN** the user unticks On this Mac and creates the Space
- **THEN** the Space exists with no volunteer, and the Brains page says no Mac compiles its wiki

### Requirement: A repository is checked before it is used
Choosing a GitHub repository for a Space SHALL check it, read-only, before anything is written, and SHALL show each result:
- it is private, saying who can read it; a public repository SHALL be refused, saying issues and logs need a private repository;
- Wiffletree can write to its default branch, called `main` here; a repository whose rules there require pull requests, status checks, signed commits, a merge queue, deployments or workflows, or take no push, SHALL be refused, naming the rule and saying to choose another repository or turn that rule off on GitHub;
- whether history is protected; history that is not protected SHALL be a warning that does not refuse, offering Protect history.

A repository SHALL be usable whatever else it holds. A repository that is a code repository of a Space, or the settings repository, SHALL NOT be refused for that.

#### Scenario: A repository that can be used
- **WHEN** the user chooses `Vyttle-LLC/vyttle-wiffletree-storage`, private, with no rule on `main`
- **THEN** it says Can be used, that 3 members of Vyttle-LLC can read it and that Wiffletree can write to `main`, with a warning that history isn't protected and Protect history

#### Scenario: Pull requests required
- **WHEN** the user chooses `Vyttle-LLC/pica-api`, whose `main` requires pull requests
- **THEN** it says Can't be used, naming that rule, and nothing is written

#### Scenario: A public repository
- **WHEN** the user chooses `Vyttle-LLC/wiffletree`, which is public
- **THEN** it says Can't be used, because issues and logs need a private repository, and nothing is written

#### Scenario: A repository with other documents
- **WHEN** the user chooses `Vyttle-LLC/vyttle-docs`, whose `main` takes direct pushes
- **THEN** it can be used, and only `wiffletree/` is ever written

### Requirement: Protect history
Protect history SHALL add a GitHub ruleset on the default branch that blocks force-pushes and deleting the branch, and SHALL NOT require pull requests or any check. It SHALL need a repository admin. When GitHub refuses, by permission or by plan, the page SHALL say why in GitHub's words and keep showing the warning. It SHALL run only when the human presses it, and no agent tool SHALL reach it.

#### Scenario: An admin protects history
- **WHEN** an admin of `Vyttle-LLC/vyttle-wiffletree-storage` presses Protect history
- **THEN** a ruleset on `main` blocks force-pushes and deletion, the warning goes, and a direct push from Wiffletree still lands

#### Scenario: A plan that does not allow it
- **WHEN** GitHub refuses the ruleset for a private repository on the organization's plan
- **THEN** the page says so in GitHub's words, and the warning stays

### Requirement: A Space from an earlier release upgrades without losing anything
At the first start of this release, every Space SHALL keep its repository and gain a folder: `wiffletree` for local storage, which moves at that start, and for GitHub storage the empty folder of a repository not yet moved (see `shared-repositories`, "Files at a repository's root move into the folder once"). A store of any earlier schema SHALL still open, and an earlier build SHALL still open this store. A Space whose `space.yaml` names a brain SHALL keep working from its folder: its new entries SHALL land in its folder, its old brain SHALL never be written to again, `space.yaml` SHALL keep the `brain` key as it was read, as a record, and Bring in a brain… SHALL be filled in from it (see `brain-registry`). Its compile time, allowed email domains and compiler SHALL wait for Bring in, because they are written to shared files, and until then the Brains page SHALL say no Mac compiles its wiki. `space.yaml` SHALL keep every other key an older host reads, under the same name and in `format` 1. The upgrade SHALL push nothing but entries that were waiting to be sent.

#### Scenario: A Space with a separate brain and storage
- **WHEN** Sage names the brain `Sage-Social/sagehaven-docs` and the storage `Sage-Social/wiffletree-storage`, and a coordinator in Sage logs a decision after the upgrade
- **THEN** the entry is in Sage's folder of `wiffletree-storage`, `sagehaven-docs` is unchanged, `space.yaml` still has its `brain` key, and Sage's page offers Bring in a brain… filled in from it

#### Scenario: An old store
- **WHEN** Wiffletree starts with a store from before Spaces
- **THEN** it opens, its upgrades run in order, and each Space it creates has a folder, issues, logs and a wiki

#### Scenario: A new Space seen by an older host
- **WHEN** an older host reads a `space.yaml` this release wrote at a repository's root, with no `brain` key
- **THEN** it reads the instructions and repositories as before, shows no brain, and refuses `log_work`, writing nowhere

### Requirement: Connecting a source is one form
A Space's page SHALL offer Add source, which lists the MCP servers configured for this Mac's Claude and Codex and a short list of well-known CLIs found on this Mac, and lets the human add one by hand. Choosing one SHALL start it as its provider would, list its tools, and show each with a suggested kind: read when the server marks it read-only or its name only reads, act otherwise, which the human may change, untick or mark Do without asking. When the server or CLI is not signed in, the form SHALL say so and show the sign-in command or link its own documentation gives, and SHALL check again on Try again; Wiffletree SHALL NOT run an app's sign-in flow itself or store its tokens. For a CLI, the form SHALL say that its act commands wait for a card only because the Assistant is told to run them through `act`, whereas an MCP server's act tools always do. Saving SHALL write the source to `space.yaml`.

#### Scenario: Adding Google Calendar
- **WHEN** the human chooses Add source on Personal and picks a configured Google Calendar MCP server
- **THEN** the form lists its tools with `list_events` as read and `create_event` and `respond_to_invite` as act, and saving writes them to Personal's `space.yaml`

#### Scenario: Not signed in
- **WHEN** the picked CLI reports it is not signed in
- **THEN** the form shows its own sign-in command and Try again, and Wiffletree opens no sign-in page of its own

### Requirement: A Space's repositories carry an app and a layer
Each repository a Space lists SHALL have an optional app and an optional layer, each one value from that Space's own vocabulary. `space.yaml` SHALL keep `repositories` as a list of `owner/name` strings and SHALL hold the rest in new keys: `apps` and `layers`, each the Space's ordered list of values, and `repository_tags`, mapping an `owner/name` to its `app` and `layer`. A missing key SHALL read as empty, so a Space file from before this change opens with no values and no tags. Edits SHALL be commits to `space.yaml` that sync as every other Space edit does, and two Macs editing the file SHALL pause as any other whole-file conflict does. A repository's tags SHALL be the same in every Space that lists it only when each Space sets them so: each Space keeps its own. Only the human SHALL change tags or vocabularies; no workspace tool SHALL.

#### Scenario: Tags are stored with the Space
- **WHEN** the human sets `celadon-theme/nvim` to app "nvim" and layer "frontend" in Celadon
- **THEN** Celadon's `space.yaml` lists "nvim" under `apps`, "frontend" under `layers`, and `repository_tags` maps `celadon-theme/nvim` to both, and its `repositories` list is unchanged

#### Scenario: An older Space file
- **WHEN** a Space file without `apps`, `layers` or `repository_tags` is read
- **THEN** the Space has no values and every repository is untagged, and nothing is written

#### Scenario: Two Spaces, two answers
- **WHEN** `celadon-theme/website` is in Celadon with layer "frontend" and in Vyttle with no tags
- **THEN** Celadon's projects read it as "frontend" and Vyttle's as untagged

### Requirement: Tags are edited on the Space's Repositories list
The Space's page SHALL show App and Layer beside each of its code repositories. Each SHALL be a menu of the Space's values with "None" and a field to type a new value; a typed value SHALL join the Space's vocabulary and be offered for every repository in the Space. Removing a value from the vocabulary SHALL first say which repositories use it, and on confirming SHALL clear it from them. When a repository is added to the Space, by the human or a followed root, the add SHALL suggest the tags of the Space's repository whose name shares the longest leading run of hyphen-separated words with it, the alphabetically first such name when several tie, and none when no name shares a first word. A suggestion from the human's add SHALL apply only once the human confirms it; a repository a followed root adds SHALL stay untagged.

#### Scenario: A typed value becomes a choice
- **WHEN** the human types "web" as the app of `celadon-theme/website`
- **THEN** "web" is offered as an app for every other repository in Celadon

#### Scenario: A suggestion
- **WHEN** the human adds `celadon-theme/palette-cli` to Celadon, where `celadon-theme/palette-api` has layer "backend" and no app
- **THEN** the add suggests no app and layer "backend", and the repository is tagged only once the human confirms

#### Scenario: A tie
- **WHEN** the human adds `celadon-theme/palette-cli` to Celadon, where `palette-build` and `palette-api` both share "palette" and nothing shares more
- **THEN** the add suggests the tags of `palette-api`

#### Scenario: Nothing to suggest
- **WHEN** the human adds `celadon-theme/wallpapers` and no repository in Celadon shares its first word
- **THEN** no tags are suggested

#### Scenario: Removing a value in use
- **WHEN** the human removes "backend" from Celadon's layers while two repositories use it
- **THEN** the page names both before asking, and on confirming both have no layer

### Requirement: A project's tags come from its tickets' repositories
The host SHALL derive a project's apps and layers as the union of the tags, in its Space, of the repositories of all its tickets, in any state, open, accepted or closed. A project with tickets but no app among its repositories SHALL be "no app", and one with no layer "no layer"; an untagged repository SHALL otherwise add nothing. A project with no tickets SHALL have no tags and SHALL be "not started". The tags SHALL be recomputed when a ticket is created, when its Space's tags change and when the project moves to another Space, SHALL be given on the project in every snapshot and in the coordinator's `workspace_context`, and SHALL never be set by hand.

#### Scenario: Two repositories
- **WHEN** "Contrast warnings" has a ticket in `nvim` (nvim, frontend) and a closed one in `palette-api` (no app, backend)
- **THEN** its app is "nvim", and its layers are "frontend" and "backend"

#### Scenario: No app
- **WHEN** "DNS: website Terraform" has tickets only in `celadon-infra` (no app, infra)
- **THEN** it has no app, so it is "no app", and its layer is "infra"

#### Scenario: Not started
- **WHEN** a project has no tickets
- **THEN** it has no tags and is "not started"

#### Scenario: Moving to another Space
- **WHEN** a project with a ticket in `celadon-theme/website`, layer "frontend" in Celadon and untagged in Vyttle, moves from Celadon to Vyttle
- **THEN** its next snapshot no longer gives it "frontend"

#### Scenario: Retagging a repository
- **WHEN** the human changes `google-chrome`'s app from "chrome" to "browser"
- **THEN** every project with a ticket there shows "browser" instead of "chrome" in its next snapshot
