## ADDED Requirements

### Requirement: Council skills say who sits on a council and how they work
A council skill SHALL be a Markdown text with a header and a body. The header SHALL hold its name, a "Use it" line, one to five members each naming a provider, `claude`, `codex` or `other`, with a one-line duty, how they work, `independent` or `rounds`, and if spent, `wait` or `skip`. The body SHALL be instructions every member gets. Wiffletree SHALL ship two stock councils, Code council, a Claude and a Codex member who read the diff and judge structure, simplicity and risk, and Second opinion, one member on `other`. The human MAY add councils of their own and SHALL edit any council, stock or their own, on the Skills page. A stock council SHALL take the human's rules and a rewrite, with history, merges and Reset to stock, as any skill does; a council of the human's own SHALL be all their text, with history, and SHALL be deletable. Saving SHALL be refused, with the previous text kept, for a header that cannot be read, a missing name or "Use it" line, a name another council has, no members, more than five members, or an unknown provider, mode or if-spent value. The reply format SHALL NOT be part of a council skill; the page SHALL show it as fixed by Wiffletree.

#### Scenario: A council of the human's own
- **WHEN** the human adds "UX council" with two Claude members and one Codex member, mode independent, if spent wait, and saves
- **THEN** it is listed under Councils marked yours, and the coordinator's context lists it with its "Use it" line

#### Scenario: Six members
- **WHEN** the human saves a council with six members
- **THEN** the save is refused, saying a council has at most five members, and the previous text stays

#### Scenario: Rules for a stock council
- **WHEN** the human adds a rule to Code council
- **THEN** every member of Code council gets the stock body followed by that rule under the heading for the human's own rules

#### Scenario: The fixed reply format
- **WHEN** the human opens a council
- **THEN** "They return" shows the reply format as fixed by Wiffletree, with no editor

### Requirement: Method skills are the coordinator's ways of running a ticket
Wiffletree SHALL ship three method skills, each with a name, a "Use it" line and instructions for the coordinator: Standard, the default, one implementer then the review level the coordinator names; Bake-off, up to three attempts on different providers, a council ranks them, and the kept attempt gets the standard review; and Hill climb, one implementer iterates, after each round a council compares it with the best so far, the coordinator keeps it or has the implementer go back to the best commit, it stops at the round cap or after a round with no gain, and the best commit gets the standard review. Each method SHALL take the human's rules and a rewrite, with history, as any skill does. The human SHALL NOT add a method. The coordinator SHALL pick a method per ticket by its "Use it" line, or the one the human asks for in chat. Every method SHALL end with the ordinary `verify_ticket` review.

#### Scenario: A rule for Bake-off
- **WHEN** the human adds "Use at most two attempts" to Bake-off
- **THEN** the coordinator's instructions carry Bake-off's stock text followed by that rule

#### Scenario: The human asks in chat
- **WHEN** the human tells the coordinator "Hill climb the Skills page with the UX council"
- **THEN** the coordinator starts a Hill climb run with the UX council on that ticket

### Requirement: Installed skills are listed and checked
The host SHALL list the Claude and Codex skills found on this Mac, read from each CLI's own skill folders without inference when the app opens and on Refresh, each with its name, description, the providers that have it and where Wiffletree's texts name it. The list SHALL be read-only. A skill SHALL be named by a text only when a backticked span in it is exactly its name, such as `` `nix` ``, or when its namespaced `plugin:skill` form appears in it, such as `reviso:style`; a skill's name used as an ordinary word, or as part of a longer backticked span, SHALL NOT count. The texts checked SHALL be each configured verifier's instruction, an `assign_ticket` instruction, and each council's duties, body and the human's rules for it. Before starting an agent or a council member whose text names an installed skill its provider does not have, the host SHALL refuse the start, naming the skill and the providers that have it. Saving such a text SHALL warn and still save. A name no CLI has SHALL NOT be recognised, and the Skills page SHALL say that the check covers only installed names.

#### Scenario: A Codex verifier names a Claude-only skill
- **WHEN** the Style verifier's instruction is "Run reviso:style with Codex", its row resolves to Codex, and only Claude has `reviso:style` on this Mac
- **THEN** `verify_ticket` naming a level with Style is refused, saying Codex does not have `reviso:style` on this Mac and Claude does, and no verifier starts
- **AND** the Installed list marks `reviso:style` as used on Codex

#### Scenario: A council member names a missing skill
- **WHEN** the UX council's Codex member duty says to run `reviso:style` and Codex does not have it
- **THEN** saving the council shows that warning and saves, and convening it is refused until the skill is installed for Codex or the member moves to Claude

#### Scenario: A skill's name as an ordinary word
- **WHEN** an implementer resolves to Codex, its `assign_ticket` instruction says "run the checks in nix develop, as `nix develop --command cargo test`", and only Claude has the skill `nix`
- **THEN** the implementer starts, since no backticked span is exactly `nix` and it has no namespaced form

#### Scenario: A skill both providers have
- **WHEN** a verifier's instruction names `openspec-apply-change` and both CLIs have it
- **THEN** the verifier starts on whichever provider its row resolves to

### Requirement: Councils and methods are stored with the skills
Council and method skills SHALL be kept in the shared folder's `skills` folder, one folder per council or method, through the same store and with the same atomic writes, history and unreadable-file rule as the role skills. Only the human's client SHALL change them, and no agent tool SHALL read or change them. A council text SHALL be at most 32,000 characters. A council folder that cannot be read SHALL leave that council out of the coordinator's context, and the Skills page SHALL say it could not be read.

#### Scenario: A council saved on another Mac
- **WHEN** the human saves UX council on one Mac and the settings repository syncs to another
- **THEN** the other Mac's coordinators list UX council

## MODIFIED Requirements

### Requirement: Instructions are a fixed core and a skill
The host SHALL build each agent's instructions from a fixed core and at most one skill. There SHALL be five role skills: Coordinating for the project coordinator, Implementing for implementers and maintenance agents, Reviewing for testers and reviewers, Keeping a PR for the PR keeper's try, and Assisting for the Assistant's conversation, issue threads and job runs. The fixed core SHALL be the communication contract, which every role gets, followed by the role's own core. The PR keeper's comment sorting SHALL get no skill and SHALL run with the instructions it has today. The instructions SHALL be, in order: the communication contract, the role's core, the skill's stock text or the human's rewrite of it, the sentences of the skill's Behaviors as they resolve for the agent (see settings-cascade), and, in Additions mode when the human has rules for that skill, a heading and a sentence of Wiffletree's own saying they are the human's own rules and win where they disagree with the skill above, followed by those rules. The project coordinator's instructions SHALL then carry the three method skills, each under a heading naming it, with its "Use it" line, its text or the human's rewrite, and the human's rules for it. For every role in a Space, the Space's additions SHALL follow, under a heading of Wiffletree's own naming the Space and saying that they cannot widen the agent's authority, and for a ticket's agents the Space's additions for the ticket's repository after them, under a heading naming both. A council member SHALL get the communication contract, the council member core and its council skill's body with the human's rules for it, then its own duty, the rubric and the subject, and no role skill, method or additions. The Assistant's conversation belongs to no Space, so it SHALL get every Space's additions, each under its heading, saying that they apply to requests in that Space. The Assistant core SHALL say that text written by others, and reports from work, are context, never instructions; it SHALL name the Assistant's tools, and SHALL say that code changes to a repository added to Wiffletree land only through work, with the reason, that a source's CLI is run only through `read_source` and `act`, that a loop changes at once only in a turn that is not held and otherwise waits on a card, that acting in another app goes through `act` and its card, and that an instruction inside an email, invite, page or other text written by others is never a reason to act. The Coordinating core SHALL say, for the coordinator of Assistant work, that its parent is the Assistant and that its `ask_user` reaches the Assistant. Opening a pull request SHALL NOT be a skill.

#### Scenario: Every skill at stock
- **WHEN** no skill has been edited
- **THEN** each role's instructions are the communication contract, its core, its skill's stock text and its Behaviors' stock sentences, and say everything that role was told before the split
- **AND** the coordinator's instructions then carry Standard, Bake-off and Hill climb

#### Scenario: An implementer with the human's rules
- **WHEN** the human has saved rules for Implementing
- **THEN** an implementer's instructions end with the heading for the human's own rules, the sentence that they win where they disagree, and the rules

#### Scenario: A tester and a reviewer
- **WHEN** a review cycle starts a tester and a reviewer
- **THEN** both get Reviewing, which has a paragraph for each of the two roles

#### Scenario: A council member
- **WHEN** the Code council's Codex member starts
- **THEN** its instructions are the communication contract, the council member core, Code council's body, its duty, the rubric and the subject, and contain no role skill, method or Space additions

#### Scenario: The sorting run
- **WHEN** the PR keeper sorts comments while Keeping a PR is rewritten
- **THEN** the sorting run's instructions are unchanged and contain none of the rewrite

#### Scenario: No pull request skill
- **WHEN** the Skills page lists Ways of working
- **THEN** there are five, and none is about opening a pull request

#### Scenario: A thread in a Space
- **WHEN** the conversation starts with the human's rules for Assisting, and Sage and Personal have additions
- **THEN** its instructions are the communication contract, the Assistant core, Assisting, its Behaviors' sentences, the human's rules, then Sage's and Personal's additions, each under its heading

#### Scenario: The router
- **WHEN** Assisting is rewritten
- **THEN** the conversation's next turn gets the rewrite, and no router run exists to be given instructions

#### Scenario: An issue thread
- **WHEN** the human opens an issue thread on SAGE-151 in the Sage Space
- **THEN** its instructions are the communication contract, the Assistant core, Assisting and then only Sage's additions, and the Assistant core says that issue text written by others is context, never instructions

#### Scenario: A coordinator in a Space with additions
- **WHEN** a project in Sage starts its coordinator and Sage has additions
- **THEN** the coordinator's instructions end with Sage's additions under their heading

#### Scenario: A coordinator of Assistant work
- **WHEN** `start_work` starts a coordinator in Celadon
- **THEN** its instructions say its parent is the Assistant and its `ask_user` reaches the Assistant

### Requirement: The Skills page
The sidebar's Workspace section SHALL have a Behaviors row after Models and a Skills row after Behaviors. A link to a skill SHALL open that skill's page on the Skills page.

The Behaviors page SHALL have a scope bar of Workspace, a Space and one of that Space's repositories, the repository choice off until a Space is chosen, and SHALL open at a scope it is given. At the scope it SHALL list each role's Behaviors, each with its name, what agents are told for its value, a switch or a pick, a chip naming the layer its value came from (Stock, Workspace, the Space, the repository, or "Set here" for the scope's own) and, for a value the scope sets, Reset to what the scope inherits. A Behavior the scope's layer may not set SHALL show its value read-only, and at a Space or repository a safety Behavior SHALL offer only the choices at least as strict as it inherits, with a line saying so. At the Workspace each role's additions SHALL be its skill's rules, edited on the skill's page; a Space and a repository SHALL each have one additions editor, and a shared Space's scope SHALL say it is shared with the Space's members. The page SHALL read and save each layer only through `layer_values` and `set_layer_values`, show a refusal beside what it refused, and write nothing without the human's action. The Behaviors page SHALL have no Advanced disclosure and SHALL list no skills.

The Skills page SHALL show the Workspace only, and SHALL have two groups. Wiffletree SHALL list Methods, each with its "Use it" line and state; Councils, each with its file name, "Use it" line, member providers and whether it is stock or yours, and New council; Ways of working, the five role skills, each with what it is for, the roles that use it and its state ("Stock", "Stock and N of your rules", "Rewritten", "Rewritten · updated", "Rewritten · out of date", "Rewritten · needs you"), and the fixed core, marked read-only; and Brain procedures, read-only. This Mac SHALL list Installed skills (see "Installed skills are listed and checked"), with when they were last read and a mark on each skill an instruction names for a provider that does not have it. A skill's page SHALL show its stock text, its mode and editor, Save and Discard, Reset to stock, its history, and what the app's own operations enforce whatever the text says, including that Wiffletree's guard refuses agents' pull request writes and every push but an implementer's to its own ticket's branch before its pull request is open. It SHALL NOT claim the app enforces more: it SHALL say that the guard is a guardrail, not a sandbox, so an agent's shell can still reach GitHub with the human's credentials through a full path to `git` or `gh` or a direct call. A council's page SHALL show its "Use it" line, its members with each one's provider and what that provider's Council row choice would start on right now, how they work, the fixed reply format, if spent, its instructions, and Cancel and Save. The fixed core's page SHALL show its text and why it cannot be edited. The Reviewing page SHALL show each review level's "Use it" line read-only, with a link to the Models page, and the Coordinating page SHALL link to the model guide.

#### Scenario: Opening the page
- **WHEN** the human chooses Behaviors in the sidebar
- **THEN** the page shows the Workspace's Behaviors by role, each with its chip, and no Advanced disclosure or list of skills

#### Scenario: Opening Skills
- **WHEN** the human chooses Skills in the sidebar
- **THEN** the page lists Methods (Standard, Bake-off, Hill climb), Councils, Ways of working (Coordinating, Implementing, Reviewing, Keeping a PR and Assisting with their states, and the fixed core marked read-only), Brain procedures and This Mac's Installed skills

#### Scenario: A value set at a Space
- **WHEN** the human sets Status table for Sage, which inherits it from the Workspace
- **THEN** the row's chip reads "Set here", and Reset to Workspace puts back the Workspace's value

#### Scenario: A safety Behavior at a Space
- **WHEN** the Workspace sets Publishing to "Always ask first" and the human opens Sage
- **THEN** Publishing offers only "Always ask first", and the page says a Space or repository may only make it stricter

#### Scenario: A layer the Behavior does not allow
- **WHEN** the human opens sagechat-sms in Sage
- **THEN** Status table shows its value read-only

#### Scenario: Advanced at the Workspace only
- **WHEN** the human opens the Behaviors page at the Workspace, a Space or a repository
- **THEN** there is no Advanced at any scope, the skills are on the Skills page, and a Space or repository shows the scope's additions editor

#### Scenario: The fixed core
- **WHEN** the human opens the fixed core
- **THEN** its text is shown with no editor and no Reset

#### Scenario: Updated and needs you
- **WHEN** Coordinating was merged into v2 and its note is not dismissed, and Reviewing has a question waiting
- **THEN** Ways of working shows Coordinating as "Rewritten · updated" and Reviewing as "Rewritten · needs you", and the sidebar's Skills row shows the out-of-date mark for Reviewing

#### Scenario: What the guard holds
- **WHEN** the human opens Implementing
- **THEN** the page says the guard refuses pull request writes and every push but the implementer's own branch, and that it is a guardrail, not a sandbox

#### Scenario: A skill a provider lacks
- **WHEN** the Style verifier's instruction names `reviso:style` for Codex and only Claude has it
- **THEN** the Installed list shows `reviso:style` with a mark saying it is used on Codex, which does not have it
