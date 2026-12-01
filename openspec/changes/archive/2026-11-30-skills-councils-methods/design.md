## Context

Today a row of Who runs what decides who runs a job, and the role's skill decides how it works. The coordinator names a job and optionally small work, and `selection.rs` picks the first choice unless it is spent, then the then choice, or waits, or for a verifier row skips. A ticket owns one worktree and one branch. Reviews are the only way to judge work, and they only pass or fail it. Skills are the five role skills; verifier instructions are free text the host never checks.

## Goals / Non-Goals

**Goals:** let a coordinator ask for a provider without choosing a model; let it run up to three attempts at one ticket; let it ask a council which version is better and what to improve; put every judgement and wording in skills the human can edit; check that a skill an instruction names is installed for the provider that will run it.

**Non-Goals:** councils shipped in a Space's repository; approving a rubric; methods the human writes; a Convene button; replacing `verify_ticket` with a gate council.

## Decisions

### The split rule

A Wiffletree ability is anything a skill cannot do safely: starting a session on a provider, creating branches and worktrees, keeping members read-only, capping counts, combining replies and storing results. Everything that is judgement or wording, such as when to use a method, who sits on a council and what "better" means, is a skill or a rubric. The table still picks every model.

| Layer | Who writes it | What it decides |
|---|---|---|
| Wiffletree | the host | providers start, attempts exist, members stay read-only, caps hold, results combine and persist |
| Council skill | the human, on the Skills page | members by provider, their duties, independent or rounds, wait or skip |
| Method skill | Wiffletree, with the human's rules | when to use it, which council to convene when, what to do with the result |
| Rubric | the coordinator, per run | what "better" means this time; frozen for the run |

### Provider choice

`assign_ticket` takes an optional `provider` (`claude` or `codex`) and a `reason`, one short line, required when `provider` is given. `verify_ticket` does not: the human decided that a review keeps its rows' own choices, and a coordinator that wants a second view on one provider assigns a reviewer or convenes a council. `verify_ticket` keeps refusing `profile`, `reason` and the other old arguments, and refuses `provider` with a message pointing to `assign_ticket` or a council. Resolution with a provider works on one choice only:

1. Pick the row and its line as today: the Space's row or this Mac's, the small-work line when asked for and present, else the main line.
2. Take that line's choice on the named provider: its first choice when that is the provider's, else its then choice when that is a model on the provider. With neither, refuse, naming the rows whose line in use has one, as "That row has no Codex choice. Rows with one: Implementer, Tester, Tests, Style, Council."
3. A provider that is not signed in on this Mac refuses, naming why. It never moves to the other provider.
4. A provider at or past the switch threshold is spent exactly as today. The agent is pinned to the requested choice and waits for that provider's reset, with its parent told once; a reviewer on a skip row waits, as any reviewer started with `assign_ticket` does.

The provider is strict because a coordinator asks for one for a reason, such as a second opinion or a bake-off's other attempt. Moving to the other provider would defeat it silently.

The agent records the chooser Wiffletree and a reason that quotes the coordinator: "the coordinator asked for Codex: ‹reason›. Implementer row's Codex choice: GPT 6.1 Sol · high." A waiting agent's Blocked reason adds that it waits because the coordinator asked for that provider. Without `provider`, resolution is today's, and `reason` alone is still refused.

This narrows the rule "coordinators never choose models": they may choose a provider, never a model or effort.

### The Council row

Who runs what gains an optional Council row. It holds at most one choice per provider, stored in the table's row shape as a first choice and a then choice on the other provider or wait, so the table's rules and Space overrides apply unchanged. Its order means nothing: a member names a provider and uses that provider's choice. It has no small-work line and no skip. The suggested setup with both providers is Opus · high and GPT 6.1 Sol · high. A table saved before the row existed loads with no Council row, and convening says to choose one on the Models page.

### Councils

`convene_council(ticket_id, council, mode, subject, rubric)`:

- **mode** `compare`: `subject.commits` is two commits, the best so far and the candidate. Each member judges the candidate against the best so far.
- **mode** `rank`: `subject.commits` is any two or three commits of the ticket, lettered A, B and C in the order given; the heads of its open attempts are one use. Each member ranks them.
- **rubric**: one to eight criteria, each one line. When the ticket has a method run, the run's rubric and council are used, and a different rubric is refused, since changing it starts a new run.

Each member is started as a fresh session with the communication contract, a new council member core and the council skill's text, then its own duty, the rubric and the subject. It runs read-only in detached worktrees of its own the host makes at each subject commit, removed when the council ends. As for verifiers, the host checks a member's worktrees are clean at their commits when it replies, and discards the reply of a member that changed one; no other member's reply is affected. A member's only coordination tool is `reply_to_council`; it cannot message, assign, commit or push. Members in `rounds` mode answer twice, the second time seeing every member's first reply; the second is the one combined.

The reply format is fixed by Wiffletree, so results can be combined and shown the same way whatever the council's text says:

```
reply:
  criteria:            # one entry per rubric criterion, in order
    - id: R1
      verdict: better | same | worse        # compare
      order: [A, B, C]                      # rank: every attempt once
      why: one line
  overall: better | same | worse            # compare only
  next: one line, the change that would help most
```

The host refuses a reply that misses a criterion, names an attempt twice or leaves `why` or `next` empty, and the member answers again in the same turn.

Combining is deterministic:

- **compare**: per criterion, the verdict most members gave; a tie is `same`. The council's overall verdict is the majority of members' `overall`, a tie being `same`. A council is a gain only when its overall verdict is `better`.
- **rank**: per criterion, commits are ordered by how many members ranked each first; ties are broken by first places across all criteria, then by letter, so the order is always defined and never cycles. The overall order is by criteria won, then by first places across all criteria, then by letter. Summing positions is not used, because it can overrule a majority: three members ranking A, B, C and two ranking B, C, A would put B first.
- **dissent**: every member whose verdict or first place differs from the combined one, with its `why`, is kept.
- **next**: every member's `next`, the most shared first.

### Members on providers

A member names `claude`, `codex` or `other`. `other` is the provider the implementer did not use, and is refused in rank mode when the ranked commits' implementers used both. A member uses the Council row's choice on its provider and never moves to the other one. When that provider is spent, the council's `if spent` says what happens: `wait` pins the member and holds it until the reset, and `skip` leaves it out with its reason. A member whose provider is not signed in is left out with its reason. When no member is left, or the Council row has no choice on a member's provider, convening is refused with each reason.

### Caps

- At most 5 members a council, refused on save and on convening.
- At most 3 attempts a ticket.
- At most one council running on a ticket at a time.
- A method run's round cap is 1 to 5; Hill climb's stock default is 4. Convening a run's council past its cap is refused.
- `rounds` mode is two passes, no more.

### Why council results never gate

A council judges which version is better and what to try next. Review judges whether a version may ship. Keeping the two apart keeps one rule for accepting and publishing, "the latest cycle passed", which every other guard already rests on. A council has no findings ledger, no evidence rule and no round-trip with the implementer, so letting it gate would bring a second, weaker bar. Every method therefore ends with the ordinary `verify_ticket` review on the commit it chose. `accept_ticket` and `publish_ticket` do not read council results.

To let review become a "gate council" later, the member lifecycle (start read-only, give subject and rubric, collect a fixed reply) is kept separate from the combining rule, and the result record carries its `mode`. A later `gate` mode could combine to pass or fail without changing how members run. This change does not specify it.

### Method runs and rubrics

`start_method(ticket_id, method, council, rounds, rubric)` records a run on the ticket. Standard needs no run. A run is numbered, and a new `start_method` on the same ticket ends the previous run and starts the next, which is how a rubric changes. The coordinator writes the rubric from the brief, the acceptance criteria and the approved mockup; it is shown on the ticket and needs no approval.

The run keeps its best commit, the ticket's head when the run starts. A compare council whose overall verdict is `better` makes its candidate the best; any other result leaves it. Going back to the best commit is the implementer's work, on the coordinator's instruction: it resets its own branch to the best commit, which is allowed before the ticket's pull request opens. Stopping after a round with no gain is the Hill climb skill's rule, not the host's; the host holds only the round cap.

The mockup shows `start_method`, which the brief's list of three abilities does not name. It is bookkeeping for the councils and attempts abilities, a frozen rubric and a round cap the host enforces, not a fourth ability.

### Attempts

Attempt A is the ticket's own branch and worktree. `create_attempt(ticket_id)` adds attempt B, then C, each a new branch named after the ticket's with `-b` or `-c` and a worktree, both from the commit the ticket started from. The coordinator then assigns an implementer to it with `assign_ticket(..., attempt: "B", provider: …, reason: …)`. Attempts may be added only while the ticket has no verification cycle and no pull request.

`keep_attempt(ticket_id, attempt)` makes that attempt the ticket's branch and worktree, sets the ticket's state to the kept attempt's last reported state, so a closed attempt's later report cannot decide whether review may start, and closes the others as `close_ticket` closes a ticket: their agents are archived with conversations kept, their worktrees removed and their branches kept. It refuses while another attempt's agent is Working or its worktree holds uncommitted files. While a ticket has more than one open attempt, `verify_ticket`, `accept_ticket`, `publish_ticket` and `merge_ticket` refuse, naming `keep_attempt`. After it, the ticket is ordinary.

### Data shapes

Council skill header, YAML front matter before the members' instructions:

```yaml
name: UX council
use_it: when the change is something a person sees
members:            # 1 to 5
  - provider: claude      # claude | codex | other
    duty: Runs the app and judges from screenshots, against the mockup.
  - provider: codex
    duty: Same as the first, on Codex, for a second view.
mode: independent         # independent | rounds
if_spent: wait            # wait | skip
```

Council result record, stored with the ticket in the database:

```
CouncilResult {
  id, ticket_id, run: Option<run number>, council, council_version,
  mode: compare | rank, rubric: [Criterion { id, text }], subject: [commit],
  started_at, finished_at, state: running | done | refused,
  members: [Member { provider, duty, profile, state: replied | skipped | waiting | discarded,
                     reason, reply }],
  combined: { per_criterion, overall | order, dissent, next },
}
```

Attempt record:

```
Attempt { ticket_id, letter: A | B | C, branch, worktree, start_commit, last_report_state,
          implementer: Option<agent id>, provider: Option<Provider>,
          state: open | kept | closed, closed_at }
```

Method run record:

```
MethodRun { ticket_id, number, method, council, round_cap, rubric,
            best_commit, councils: [result id], state: running | ended }
```

### Installed skills

The host lists the skills each CLI finds on this Mac, from each CLI's user and plugin skill folders, read without inference when the app opens and on Refresh. Stage 2 confirmed the folders on this Mac, with Claude Code's skill listing and with `codex debug prompt-input`, which prints the skill roots Codex 0.160 loads:

| CLI | Folder | Name |
|---|---|---|
| Claude | `~/.claude/skills/<name>/SKILL.md`, entries often links | the front matter's `name`, else the folder's |
| Claude | `~/.claude/commands/**/*.md` | the file's, a subfolder adding `folder:`, as `opsx:apply` |
| Claude | each plugin `enabledPlugins` in `~/.claude/settings.json` turns on, at its `installPath` in `plugins/installed_plugins.json`: `skills/*/SKILL.md` and `commands/*.md` | `plugin:name`, as `reviso:style` |
| Codex | `~/.agents/skills`, at any depth | the front matter's `name`, else the folder's |
| Codex | `~/.codex/skills`, at any depth, with its bundled `.system` skills | likewise |
| Codex | each plugin `[plugins."name@marketplace"] enabled = true` in `~/.codex/config.toml` turns on, at `~/.codex/plugins/cache/<marketplace>/<name>/<version>/skills/*/SKILL.md`, its newest version | `plugin:name` |

`CLAUDE_CONFIG_DIR` and `CODEX_HOME` move `~/.claude` and `~/.codex` as they do for the CLIs. Codex reads no plugin commands, so the same Reviso plugin gives Claude `reviso:style` and Codex only `reviso:reviso`. Project folders, a repository's `.claude/skills` and `.agents/skills`, are not read: the list is this Mac's, and a ticket's repository is not known when the page is drawn. A folder that exists but cannot be read is named on the page, and the rest are still listed.

A skill is named by an instruction only when a backticked span is exactly its name, or its namespaced `plugin:skill` form appears, such as `reviso:style`. Plain words do not count, because many skill names are ordinary words: "run the checks in nix develop" must not refuse a Codex start because Claude has a `nix` skill. The texts checked are a verifier's configured instruction, an `assign_ticket` instruction and a council's duties and body. Before an agent or member starts, a named skill its provider does not have refuses the start, naming the skill and the providers that have it. Saving such a text warns and saves. A name neither CLI has is not recognised, which the Skills page says.

### The Skills page

The sidebar gains a Skills row after Behaviors. It has two groups: Wiffletree (Methods, Councils, Ways of working, Brain procedures) and This Mac (Installed). Ways of working are the five role skills, moved from Behaviors' Advanced disclosure with every control they have today. Brain procedures are listed read-only, as the compile procedure is bundled and not editable today. Behaviors keeps its scope bar and loses Advanced.

### Councils as built (Stage 3)

- **Where councils live.** Each council is a folder `skills/councils/<slug>/` of the shared folder, written through the skill store's atomic writes with a history entry per change. A stock council's folder holds the human's rules (`additions.md`) or rewrite (`rewrite.md` with `base.md`), as a role skill's does; a council of the human's own keeps all its text as `rewrite.md` with an empty base, and deleting it records a Deleted entry and keeps the history. The page edits a council's header as a form and saves the whole text; saving a stock council's form moves its rules into the rewrite's end, as starting a role skill's rewrite does. A result records the council's version: the stock version, or the newest history entry's name once the human changed it.
- **No merges yet for stock councils.** Code council and Second opinion are at v1, so no release has a newer stock text to merge into a rewrite. Their automatic and model merges come with the first release that changes a stock council's text; until then a rewrite is never out of date.
- **Members.** A member is a session of role `council_member`: the coordinator's child and a ticket agent, so accepting or closing the ticket archives it with the others, and doing so ends a running council with no result. Its instructions and briefing are the council's as convened, kept on the result, so a later edit of the council does not change a running council. Its MCP server lists only `reply_to_council`, and the host refuses it any other tool.
- **Worktrees.** Each member that starts gets its own detached worktree per subject commit at `.<ticket folder>-council-<n>/<member>/a`, `b` and `c`, beside the ticket's worktree; `<member>` is its working folder. The leading dot keeps the council's folder out of reach of ticket folders, which are slugs of their titles and never start with one, so a ticket titled "Search council 2" is never taken for a council's. They are removed when the council ends. A reply given while one of the member's own worktrees is off its commit, or holds uncommitted or untracked files, is discarded; the other members' worktrees, replies and files are never touched. A council folder that exists when a council of that number is convened holds no saved council, since the number is the ticket's count of councils plus one, so it is a leftover of a host that stopped mid-convening, and it is removed with the worktrees Git registered in it.
- **Commits and base.** A subject commit must be the ticket's: the ticket's branch reaches it, and it is past the commit where the branch left its base (`git merge-base` of the base and the branch). That commit, with the base's name, is in every member's briefing, so members read each commit's diff from there.
- **`other`.** Until attempts exist, the subject's authors are the ticket's implementer sessions: `other` is the provider none of them used, and it is refused, in either mode, when the ticket has no implementer or its implementers used both providers. Stage 4 names each attempt's implementer instead.
- **No reply.** Only a turn that finishes counts: one that fails or is stopped does not. After one, the member is reminded; after a second, it is recorded as giving no reply. A turn that gave an accepted reply is not counted, even when that reply started the second pass; the mark is cleared when each turn starts, so a reply from a turn a restart interrupted never excuses the turn that resumes it.
- **Restart.** A council's record is on its ticket, so replies survive. A member mid-turn when the host stopped runs its turn again, rather than waiting for its coordinator to reconcile it, since a member changes nothing: its input is queued again and the service's recovery of unfinished turns leaves it Ready, not Disconnected.
- **Archiving.** `archive_agent` refuses a member its running council still needs, as it refuses a verifier its running cycle needs; the council archives its members when it ends.
- **Installed marks read the Workspace's rows** (Stage 2 follow-up F8). The Installed list's marks and the Models page's verifier warnings resolve each verifier's row as the Workspace has it, and the page says so; `verify_ticket` checks the ticket's Space's row when its review starts, and refuses there. Resolving every Space's rows for the marks would show one mark per Space for the same skill, which the page has no way to tell apart, so the simpler choice is to say plainly which rows they read.
- **Method runs do not hold councils forever** (follow-up F18). Stage 3 has no method runs, so every council convenes freely. Stage 4 ends a run when a new run starts, at its round cap and when its ticket keeps an attempt, so no run's rubric outlives its method.

### Attempts and methods as built (Stage 4)

- **Attempts.** `Ticket.attempts` is empty for a ticket with one attempt; the first `create_attempt` records A, the ticket's own branch and worktree, with its implementer, then B. B's and C's worktrees are `<ticket worktree>-b` and `-c` beside the ticket's, and a new ticket's folder and branch already avoid names that exist. An agent's `SessionRuntime.attempt` records its attempt, none meaning A, and the lookup compares it with the attempt named, or the ticket's own. An implementer's report sets its attempt's last report as well as the ticket's state, and `keep_attempt` gives the ticket the kept attempt's. An attempt's implementer's shell may push only its attempt's branch. Closing a ticket closes its other open attempts too, keeping their branches, so no worktree is left behind; restoring an archived project re-creates only the ticket's own worktree.
- **Ending a run** (proposal review F18). A run ends at its round cap once its last compare council has ended, when an attempt is kept, when `verify_ticket` starts on the ticket, which is how a hill climb keeps its best commit, when a new run starts, and when the ticket is accepted or closed. After that a council convenes freely, except another compare round of a run that ended at its cap, the same council and rubric, which is refused, so the cap still holds without a run holding the ticket's councils.
- **Inside a run.** `convene_council` may leave out `council` and `rubric`, which are the run's, and a compare council must name the run's best commit first, since that is what "better" is measured against.
- **Which attempt a commit is.** A council on a ticket with attempts records, per subject commit, the attempt whose branch holds it, so the bake-off view places each attempt from the ranking without assuming the order the coordinator gave. Subject commits may be any open attempt's, and `other` is the provider none of the subject's attempts' implementers used.
- **Parallel members** (Stage 3 follow-up F17). The scheduler's one writer per worktree is kept per attempt: a session's place is its ticket and attempt, and a council member, like a PR keeper agent, has none, since it works in folders of its own. Members of one council run at once and beside the implementer, and attempts' implementers run at once.
- **Methods are skills of the store.** Standard, Bake-off and Hill climb are `Skill` values beside the five role skills, in `skills/standard`, `skills/bake-off` and `skills/hill-climb`, so rules, rewrites, history, merges and sync come with the store; `Skill::ROLES` lists the role skills where only those apply, such as Behaviors. The coordinator's bundled instructions carry their stock texts.

## Conflicts with the current specs

These are recorded rather than redesigned:

- **`reason` and `provider` are refused today.** workspace-host's "Assignment tools ask for a job, not a model" refuses both on `assign_ticket` and `verify_ticket`, and ticket-verification refuses `reason`. This change accepts them together on `assign_ticket` only, and still refuses `reason` alone. `verify_ticket` keeps refusing both.
- **The mockup and the brief put `provider` on `verify_ticket` too.** The human later decided it goes on `assign_ticket` only, so the mockup's refusal of `provider: "codex"` on the Claude verifier row applies to `assign_ticket` for that reviewer. The mockup is copied unchanged.
- **Another open change edits the same requirement.** `coordinator-repository-requests` also modifies ticket-workspaces' "A ticket is a workspace". This change's text includes that change's refusal message, so it should be archived after it.
- **"Coordinators never choose models"** in model-routing's purpose and the PRD. This change narrows it to "never a model or effort".
- **One worktree and one branch for a ticket's whole life** in ticket-workspaces. Attempts give a ticket up to three until one is kept, and keeping B or C changes the ticket's branch name.
- **Five skills** in skills. Council members get a council skill, and the coordinator also gets the method skills.
- **The mockup's Skills page shows a Space selector**, while this change keeps councils and methods in the shared settings only. The page has no Space layer in this change.
- **The mockup's hill-climb round 2** shows R2 as worse for the council while its dissent line says only the Codex member judged it worse. The combining rule above would show R2 as same or better. The mockup is copied unchanged.
- **Codex has no installed skills on this Mac** in `~/.codex/skills`, while `~/.agents/skills` holds some. Stage 2 confirmed that Codex reads both, and its enabled plugins' skills; see "Installed skills".

## Risks / Trade-offs

- **A strict provider can wait long.** A coordinator that asks for Codex while Codex is spent waits for its reset. That is the point, and the parent is told once with the reset time.
- **Councils cost a session per member.** Five members on high effort is expensive. The cap, one council per ticket at a time and the round cap bound it, and the skills say when a council is worth it.
- **A member's read-only worktree can be dirtied by a build.** Ignored build output does not count as a change; anything else discards that member's reply. Each member has its own worktrees, which costs a checkout per member and commit.
- **Explicit-form skill matching** misses a skill named as a plain word, such as "use the nix skill". The check is a guardrail, as the guard is, and the page says so.
