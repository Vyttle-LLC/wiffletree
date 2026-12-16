//! The settings repository: checking a candidate, setting one up from this machine, joining one
//! set up elsewhere, and the settings rule set its clone's sync engine runs (see `repos`). Git
//! and `gh` run through `Tools`, off the host's command thread; only putting a prepared clone in
//! place runs on it.
use crate::shared::SharedStore;
use crate::skills::{Change, Line, SkillStore};
use crate::*;
use github_access::run;
use publish::{GitTool, Tools};
use repos::{Content, Record, Remote, RuleSet};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

/// The only paths a settings commit may change, as decision 2 lays them out.
const SHARED_PATHS: [&str; 3] = ["wiffletree.json", "settings", "skills"];

/// How often the settings repository is fetched.
pub(crate) const CADENCE_MS: i64 = 300_000;

fn is_shared(path: &str) -> bool {
    path == SHARED_PATHS[0] || path.starts_with("settings/") || path.starts_with("skills/")
}

/// Removes the staging clones a host that stopped while preparing one left in the data folder.
pub(crate) fn remove_staging(home: &Path) -> Result<()> {
    for entry in fs::read_dir(home)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("shared-staging-")
        {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}

/// This computer's name, which sync's commits name the machine by.
pub(crate) fn machine_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(read_machine_name).clone()
}
fn read_machine_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Unnamed machine".into())
}

/// What GitHub and Git say about the repository, with a clone of its branch in a new folder of
/// the data folder that is removed when dropped.
fn read(home: &Path, input: &str, tools: &Tools) -> Result<(SettingsRepositoryCheck, TempDir)> {
    let public = "Choose a private repository. Your skills and settings would be public.";
    let repos::Staging {
        repository,
        organization,
        clone: staging,
        ..
    } = repos::clone_to_staging(home, input, public, tools)?;
    for path in SHARED_PATHS {
        refuse_links(staging.path(), Path::new(path))?;
    }
    let held = SharedStore::at(staging.path().into());
    let joining = match held.holds_settings() {
        true => Some(joining(&held, &SharedStore::of(home), staging.path())?),
        false => None,
    };
    let check = SettingsRepositoryCheck {
        repository,
        organization,
        joining,
    };
    Ok((check, staging))
}

/// Checks a candidate repository and writes nothing that outlasts the check.
pub(crate) fn check(home: &Path, input: &str, tools: &Tools) -> Result<SettingsRepositoryCheck> {
    Ok(read(home, input, tools)?.0)
}

fn joining(held: &SharedStore, mine: &SharedStore, clone: &Path) -> Result<Joining> {
    let committed = runtime::git_output(clone, &["log", "-1", "--format=%ct", "--", shared::GUIDE]);
    let committed = (committed.ok()).and_then(|at| Some(at.trim().parse::<i64>().ok()? * 1000));
    let same_guide = held.guide() == mine.guide();
    let saved = if same_guide {
        committed
    } else {
        mine.guide_saved_at()
    };
    let guide = |store: &SharedStore, at: Option<i64>, format: &str| {
        let at = at.and_then(chrono::DateTime::from_timestamp_millis);
        let edited = at.map(|at| at.with_timezone(&chrono::Local).format(format).to_string());
        guide_summary(store.guide(), edited)
    };
    // Two guides edited on one day read apart by the time.
    let day = "Edited %-d %b";
    let format = match !same_guide && guide(held, committed, day) == guide(mine, saved, day) {
        true => "Edited %-d %b %H:%M",
        false => day,
    };
    let settings = summaries(held, guide(held, committed, format))
        .into_iter()
        .zip(summaries(mine, guide(mine, saved, format)))
        .map(
            |((setting, repository), (_, this_machine))| SettingComparison {
                setting,
                repository,
                this_machine,
            },
        )
        .collect();
    let last = runtime::git_output(clone, &["log", "-1", "--format=%ct%x00%an%x00%s"])?;
    let mut fields = last.trim_end().splitn(3, '\0');
    let at = fields.next().unwrap_or_default().parse::<i64>()? * 1000;
    let author = fields.next().unwrap_or_default();
    Ok(Joining {
        settings,
        last_machine: named(author, fields.next().unwrap_or_default()).to_owned(),
        last_changed_at: at,
    })
}

/// A guide other than a starter one reads as when it was `edited`.
fn guide_summary(guide: Option<String>, edited: Option<String>) -> String {
    let starter =
        |guide: &str| guide == STARTER_GUIDE || retired_starter_guides().iter().any(|g| g == guide);
    match guide {
        Some(guide) if !starter(&guide) => edited.unwrap_or_else(|| "Edited".into()),
        _ => "Starter guide".into(),
    }
}

/// Each shared setting in a word or two, in the order the Settings window lists them, with the
/// guide as `guide_summary` gives it.
fn summaries(store: &SharedStore, guide: String) -> Vec<(String, String)> {
    let levels: Vec<String> = store.review().levels.into_iter().map(|l| l.name).collect();
    let (child, human) = store.check_ins();
    let keeper = store.keeper();
    let triggers = [
        (keeper.rebase, "rebase"),
        (keeper.comments, "comments"),
        (keeper.conflicts, "conflicts"),
        (keeper.checks, "failed checks"),
    ];
    let on: Vec<&str> = triggers.iter().filter(|t| t.0).map(|t| t.1).collect();
    let mut rows = vec![
        ("Review".into(), levels.join(", ")),
        ("Model guide".into(), guide),
        (
            "Check-ins".into(),
            format!("every {child} and {human} turns"),
        ),
        (
            "PR keeper".into(),
            match on.is_empty() {
                true => "every trigger off".to_owned(),
                false => format!("on: {}", on.join(", ")),
            },
        ),
    ];
    let skills = SkillStore::new(store.skills_folder());
    rows.extend(Skill::ALL.map(|skill| {
        let state = skills.state(skill);
        let count = state.rules.lines().filter(|l| !l.trim().is_empty()).count();
        let held = match (state.rewrite, count) {
            (Some(_), _) => "rewritten".to_owned(),
            (None, 0) => "stock".to_owned(),
            (None, n) => format!("{n} of your rules"),
        };
        (skill.name().to_owned(), held)
    }));
    rows
}

/// Refuses a symbolic link at or under `path` in the clone, so sync never follows one.
fn refuse_links(clone: &Path, path: &Path) -> Result<()> {
    let Ok(metadata) = fs::symlink_metadata(clone.join(path)) else {
        return Ok(());
    };
    ensure!(
        !metadata.is_symlink(),
        "The repository's {} is a symbolic link, which sync never follows",
        path.display()
    );
    if metadata.is_dir() {
        for entry in fs::read_dir(clone.join(path))? {
            refuse_links(clone, &path.join(entry?.file_name()))?;
        }
    }
    Ok(())
}

/// Copies `from` to `to`, refusing a symbolic link; with `kept`, the clone's root, a file
/// already in the clone is refused.
fn copy_tree(from: &Path, to: &Path, kept: Option<&Path>) -> Result<()> {
    let metadata = fs::symlink_metadata(from)?;
    ensure!(
        !metadata.is_symlink(),
        "{} is a symbolic link, which sync never follows",
        from.display()
    );
    if metadata.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), kept)?;
        }
    } else {
        if let Some(clone) = kept.filter(|_| to.exists()) {
            let file = to.strip_prefix(clone).unwrap_or(to).display();
            bail!("The repository already has {file}: set up a repository without it");
        }
        fs::copy(from, to)?;
    }
    Ok(())
}

/// Removes the file or folder at `path`, if any, without following a link.
fn remove_path(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path)?,
        Ok(_) => fs::remove_file(path)?,
        Err(_) => {}
    }
    Ok(())
}

/// How a prepared clone was put in place.
#[derive(PartialEq)]
enum Placed {
    Moved,
    Reused,
}

/// Puts a prepared `staging` clone where the repository's `clone` lives: by moving it there, or,
/// when the repository already has a clone, by bringing that clone to the staging clone's
/// commit, with the settings files as the staging clone holds them and the files of no rule set
/// as that commit holds them.
fn place_clone(staging: &Path, clone: &Path) -> Result<Placed> {
    if !clone.exists() {
        fs::create_dir_all(clone.parent().context("A clone is in a folder")?)?;
        fs::rename(staging, clone)?;
        return Ok(Placed::Moved);
    }
    let from = staging
        .to_str()
        .context("The data folder's path is not UTF-8")?;
    runtime::git_output(clone, &["fetch", "--quiet", "--no-tags", from, "HEAD"])?;
    let head = runtime::git_output(clone, &["rev-parse", "FETCH_HEAD"])?;
    let previous = runtime::git_output(clone, &["rev-parse", "HEAD"])?;
    let (head, previous) = (head.trim(), previous.trim());
    repos::take_other_files(clone, previous, head, &is_shared)?;
    runtime::git_output(clone, &["reset", "--quiet", head])?;
    for path in SHARED_PATHS {
        remove_path(&clone.join(path))?;
        if fs::symlink_metadata(staging.join(path)).is_ok() {
            copy_tree(&staging.join(path), &clone.join(path), None)?;
        }
    }
    Ok(Placed::Reused)
}

/// Puts this machine's shared paths in the clone. Replacing removes the clone's first; setting
/// up keeps every file there and refuses to overwrite one.
fn put_this_machines(clone: &Path, mine: &Path, replace: bool) -> Result<()> {
    for path in SHARED_PATHS {
        let (from, to) = (mine.join(path), clone.join(path));
        match to.is_dir() {
            true if replace => fs::remove_dir_all(&to)?,
            false if replace && to.exists() => fs::remove_file(&to)?,
            _ => {}
        }
        if fs::symlink_metadata(&from).is_ok() {
            copy_tree(&from, &to, (!replace).then_some(clone))?;
        }
    }
    Ok(())
}

/// Every file under `folder` but Git's own, with its content.
fn contents(folder: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() && !path.ends_with(".git") {
            files.extend(contents(&path)?);
        } else if kind.is_file() {
            files.insert(path.clone(), fs::read(&path)?);
        }
    }
    Ok(files)
}

/// Adds this machine's skill history entries that the clone lacks, so both histories are kept.
fn add_missing_history(clone: &Path, mine: &Path) -> Result<()> {
    for skill in Skill::ALL {
        let history = Path::new("skills").join(skill.folder()).join("history");
        let Ok(entries) = fs::read_dir(mine.join(&history)) else {
            continue;
        };
        fs::create_dir_all(clone.join(&history))?;
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let from = entry.path();
            let entry = fs::read(&from)?;
            let stem = from.file_stem().context("A history entry has a name")?;
            // Two machines can write an entry in the same millisecond; both are kept.
            for n in 1.. {
                let name = match n {
                    1 => format!("{}.json", stem.display()),
                    n => format!("{}-{n}.json", stem.display()),
                };
                let to = clone.join(&history).join(name);
                match fs::read(&to) {
                    Ok(held) if held == entry => break,
                    Ok(_) => continue,
                    Err(_) => {
                        fs::write(&to, &entry)?;
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The shared paths the clone has or tracks.
fn shared_paths(clone: &Path) -> Result<Vec<String>> {
    let tracked = runtime::git_output(clone, &["ls-files", "-z", "--", "settings", "skills"])?;
    Ok(SHARED_PATHS
        .into_iter()
        .filter(|path| {
            clone.join(path).exists() || tracked.split('\0').any(|f| f.starts_with(path))
        })
        .map(str::to_owned)
        .collect())
}

/// Commits `paths` as the clone holds them, with the human's Git identity; `false` when nothing
/// changed.
fn commit(clone: &Path, paths: &[String], message: &str, git: &GitTool) -> Result<bool> {
    let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    let literal: Vec<&str> = literal.iter().map(String::as_str).collect();
    run(
        git,
        clone,
        &[&["add", "--all", "--"], &literal[..]].concat(),
    )?;
    repos::commit_staged(clone, message, git)
}

/// Pushes the clone's HEAD to the recorded branch at the recorded push URL, with no tags or
/// submodules and never forced: only commits on top of the branch's head on GitHub that change
/// nothing outside the shared paths.
pub(crate) fn push(clone: &Path, repository: &SettingsRepository, git: &GitTool) -> Result<()> {
    let only_settings = |path: &str| is_shared(path).then_some(0);
    repos::push(clone, &remote(repository), &only_settings, git)
}

fn remote(repository: &SettingsRepository) -> Remote<'_> {
    Remote {
        url: &repository.push_url,
        branch: &repository.branch,
    }
}

/// What the latest pass did, for the sync status.
#[derive(Default)]
pub(crate) struct Synced {
    at: Option<i64>,
    pulled: usize,
    pushed: usize,
    error: Option<String>,
    failed_at: Option<i64>,
    failing_since: Option<i64>,
    stopped: bool,
    pub(crate) next_pull_at: Option<i64>,
    pub(crate) syncing: bool,
}
impl Synced {
    fn failed(&mut self, at: i64, error: String) {
        self.failing_since.get_or_insert(at);
        self.failed_at = Some(at);
        self.error = Some(error);
    }
}

/// Why sync pulls and pushes nothing until the repository's `wiffletree.json` can be read.
#[derive(Debug)]
struct Stopped(String);
impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Stopped {}

/// A pass's input from the host thread: the clone, its repository, sync's record, and the
/// host's writes, counted at `since`.
pub(crate) struct Pass {
    clone: PathBuf,
    repository: SettingsRepository,
    commit: String,
    synced: BTreeMap<String, Content>,
    written: BTreeMap<String, Content>,
    /// The files paused as changed on two machines, which stay paused until settled or alike.
    two_machines: Vec<String>,
    writes: shared::SharedWrites,
    since: u64,
    running: Arc<Mutex<()>>,
    /// When the settings repository is also a Space's storage: what its Space and tracker rule
    /// sets compare, and the scans before their push.
    storage: Option<(storage::Input, scan::Scanner)>,
}

/// What a pass did, for the host thread to write and record.
pub(crate) struct Passed {
    repository: SettingsRepository,
    /// GitHub's head the pass read, and the commit pushed on it, if any.
    remote: String,
    pushed: Option<String>,
    /// Each file changed only on GitHub: this machine's content as read, then GitHub's.
    pulled: Vec<(String, Content, Content)>,
    /// Each file both sides now hold alike: changed the same on both, or committed here.
    alike: Vec<(String, Content)>,
    committed: Vec<(String, Content)>,
    /// Each file left alone, with why and GitHub's content.
    paused: Vec<(String, Paused, Content)>,
    /// Why committing or pushing failed; what was pulled still applies.
    error: Option<String>,
    /// Why the settings rule set compared nothing, while the repository's other rule sets went on.
    failed: Option<anyhow::Error>,
    /// What the storage rule sets found, when the repository is also storage.
    storage: Option<storage::Found>,
    /// The folder GitHub's head moved into, which ended the pass before it compared anything.
    moved_to: Option<folder::Root>,
    since: u64,
}

/// Sync's files: the shared paths, without hidden files such as `.DS_Store` or a write's
/// temporary file.
fn is_synced(path: &str) -> bool {
    is_shared(path) && !path.split('/').any(|part| part.starts_with('.'))
}

/// This machine's synced files, read whole.
fn files_here(clone: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for path in SHARED_PATHS {
        refuse_links(clone, Path::new(path))?;
        let at = clone.join(path);
        let found = match at.is_dir() {
            true => contents(&at)?,
            false => fs::read(&at).map_or_else(|_| BTreeMap::new(), |c| BTreeMap::from([(at, c)])),
        };
        for (file, content) in found {
            let name = file.strip_prefix(clone)?.to_str();
            let name = name.context("A shared file's path is not UTF-8")?;
            if is_synced(name) {
                files.insert(name.to_owned(), content);
            }
        }
    }
    Ok(files)
}

/// GitHub's synced files at `commit`, read whole.
fn files_at(clone: &Path, commit: &str) -> Result<BTreeMap<String, Vec<u8>>> {
    repos::files_at(clone, commit, &is_synced)
}

/// A paused file, with GitHub's content and the content last synced.
type PausedFile = (String, Content, Content);

/// The files paused and settled together: a skill's rules, rewrite and base, as its folder, or
/// one file.
fn unit(path: &str) -> &str {
    let mut parts = path.splitn(3, '/');
    match [(); 3].map(|()| parts.next()) {
        [Some("skills"), Some(skill), Some(file)] if skills::CURRENT.contains(&file) => {
            &path[..skill.len() + "skills//".len()]
        }
        _ => path,
    }
}

/// The machine a commit names after its " · ", or else its author.
pub(crate) fn named<'a>(author: &'a str, subject: &'a str) -> &'a str {
    subject
        .rsplit_once(" · ")
        .map_or(author, |(_, machine)| machine)
}

/// The machine that last changed `paths` on GitHub.
fn changed_by(clone: &Path, remote: &str, paths: &[&String]) -> String {
    let literal: Vec<String> = paths.iter().map(|p| format!(":(literal){p}")).collect();
    let mut args = vec!["log", "-1", "--format=%an%x00%s", remote, "--"];
    args.extend(literal.iter().map(String::as_str));
    let line = runtime::git_output(clone, &args).unwrap_or_default();
    match line.trim_end().split_once('\0') {
        Some((author, subject)) => named(author, subject).to_owned(),
        None => "another machine".into(),
    }
}

/// The settings `paths` hold, each once, as the Settings window names them.
fn names(paths: &[String]) -> Vec<String> {
    let mut names: Vec<&str> = vec![];
    for path in paths {
        let name = match path.as_str() {
            shared::REVIEW => "Review",
            shared::GUIDE => "Model guide",
            shared::CHECK_INS => "Check-ins",
            shared::KEEPER => "PR keeper",
            shared::MODELS => "Switch threshold",
            shared::ASSISTANT => "Assistant",
            shared::BEHAVIORS => "Behaviors",
            path => Skill::ALL
                .into_iter()
                .find(|skill| path.starts_with(&format!("skills/{}/", skill.folder())))
                .map_or(path, |skill| skill.name()),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.into_iter().map(str::to_owned).collect()
}

/// The skill and stock version of a "Merged" history entry at `path`.
fn merge_in(path: &str, content: &Content) -> Option<(Skill, String)> {
    let skill = Skill::ALL
        .into_iter()
        .find(|skill| path.starts_with(&format!("skills/{}/history/", skill.folder())))?;
    match serde_json::from_slice::<skills::Entry>(content.as_deref()?)
        .ok()?
        .change
    {
        Change::Merged { to, .. } => Some((skill, to)),
        _ => None,
    }
}

/// Whether this machine's only changes to the skill `unit` holds since it last synced are its
/// own automatic merges: each history entry written here since is one, or a new stock version.
/// Never for a unit that is not a skill, which has no history.
fn only_own_merges(
    unit: &str,
    here: &BTreeMap<String, Vec<u8>>,
    synced: &BTreeMap<String, Content>,
) -> bool {
    let history = format!("{unit}history/");
    let written_since = (here.iter()).filter(|(path, _)| {
        path.starts_with(&history) && synced.get(*path).is_none_or(Option::is_none)
    });
    let mut merged = false;
    for (_, content) in written_since {
        match serde_json::from_slice::<skills::Entry>(content).map(|entry| entry.change) {
            Ok(Change::Merged {
                automatic: true, ..
            }) => merged = true,
            Ok(Change::NewStockVersion { .. }) => {}
            _ => return false,
        }
    }
    merged
}

/// Whether this machine undid a merge of the skill `unit` holds, or restored its rewrite from
/// before one, since it last synced. That is a change to the skill even when its files are back
/// to the version last synced. Never for a unit that is not a skill.
fn went_back_here(
    unit: &str,
    here: &BTreeMap<String, Vec<u8>>,
    synced: &BTreeMap<String, Content>,
) -> bool {
    let folder = format!("{unit}history/");
    let unsynced = |path: &str| synced.get(path).is_none_or(Option::is_none);
    if !(here.keys()).any(|path| path.starts_with(&folder) && unsynced(path)) {
        return false;
    }
    // By name, the time each was written, as the paths sort.
    let history: Vec<(String, skills::Entry)> = (here.iter())
        .filter_map(|(path, content)| {
            let name = path.strip_prefix(&folder)?.strip_suffix(".json")?;
            Some((name.to_owned(), serde_json::from_slice(content).ok()?))
        })
        .collect();
    (history.iter())
        .filter(|(name, _)| unsynced(&format!("{folder}{name}.json")))
        .any(|named| skills::stops(&history, named).is_some())
}

/// What a commit of `committed` changes, as the Settings window names it, and a skill's merge
/// as "Coordinating: merged v2 into your rewrite".
fn subject(committed: &[(String, Content)]) -> String {
    let paths: Vec<String> = committed.iter().map(|(p, _)| p.clone()).collect();
    let merges: Vec<_> = (committed.iter())
        .filter_map(|(path, content)| merge_in(path, content))
        .collect();
    let named = |name: String| match merges.iter().rfind(|(skill, _)| skill.name() == name) {
        Some((_, to)) => format!("{name}: merged {to} into your rewrite"),
        None => name,
    };
    names(&paths)
        .into_iter()
        .map(named)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The settings rule set: `wiffletree.json`, `settings/` and `skills/`, each file compared whole
/// with the version last synced. A skill's rules, rewrite and base are compared as one. What
/// changed on both sides, changed outside Wiffletree, or arrived in a form this machine refuses
/// is paused and kept here, except a skill whose only change here is this machine's own
/// automatic merge, which takes GitHub's version. What the host wrote while the pass ran is left
/// for the next one.
struct Settings {
    synced: BTreeMap<String, Content>,
    written: BTreeMap<String, Content>,
    two_machines: Vec<String>,
    writes: shared::SharedWrites,
    since: u64,
    passed: Passed,
    /// Why a file this Mac would refuse was not committed.
    refused: Option<String>,
}
impl RuleSet for Settings {
    fn claims(&self, path: &str) -> bool {
        is_shared(path)
    }
    fn compare(&mut self, clone: &Path, remote: &str) -> Result<()> {
        let (synced, written) = (&self.synced, &self.written);
        let (two_machines, passed) = (&self.two_machines, &mut self.passed);
        let (here, there) = (files_here(clone)?, files_at(clone, remote)?);
        if let Some(format) = there.get(shared::FORMAT) {
            match shared::format(format) {
                Ok(1) => {}
                Ok(_) => Err(Stopped(
                    "This repository was written by a newer Wiffletree. Update to keep syncing."
                        .into(),
                ))?,
                Err(error) => Err(Stopped(format!(
                    "The repository's wiffletree.json can't be read: {error:#}. Sync waits until it is fixed on GitHub."
                )))?,
            }
        }
        passed.remote = remote.to_owned();
        let mut units: BTreeMap<&str, Vec<&String>> = BTreeMap::new();
        for path in synced.keys().chain(here.keys()).chain(there.keys()) {
            let paths = units.entry(unit(path)).or_default();
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        let version =
            |map: &BTreeMap<String, Content>, path: &String| map.get(path).cloned().flatten();
        for (unit, paths) in units {
            let files: Vec<_> = (paths.iter())
                .map(|&path| {
                    let (base, mine) = (version(synced, path), here.get(path).cloned());
                    (path, base, mine, there.get(path).cloned())
                })
                .collect();
            let outside = (files.iter())
                .any(|(path, base, mine, _)| mine != base && *mine != version(written, path));
            let refused = (files.iter())
                .filter(|(_, base, _, theirs)| theirs != base)
                .find_map(|(path, _, _, theirs)| shared::check(path, theirs.as_ref()?).err());
            let changed_here = went_back_here(unit, &here, synced)
                || files.iter().any(|(_, base, mine, _)| mine != base);
            let changed_there = files.iter().any(|(_, base, _, theirs)| theirs != base);
            let was_paused = paths.iter().any(|path| two_machines.contains(path));
            // GitHub's version supersedes a merge of the version both last synced.
            let own_merge = changed_there && only_own_merges(unit, &here, synced);
            let paused = match () {
                _ if files.iter().all(|(_, _, mine, theirs)| mine == theirs) => None,
                _ if outside => Some(Paused::OutsideWiffletree),
                _ => match refused {
                    Some(reason) => Some(Paused::CannotBeRead {
                        machine: changed_by(clone, remote, &paths),
                        reason: format!("{reason:#}"),
                    }),
                    None if changed_here && changed_there && !own_merge || was_paused => {
                        Some(Paused::TwoMachines {
                            machine: changed_by(clone, remote, &paths),
                        })
                    }
                    None => None,
                },
            };
            for (path, base, mine, theirs) in files {
                let path = path.clone();
                match &paused {
                    Some(why) => passed.paused.push((path, why.clone(), theirs)),
                    None if mine == theirs && mine != base => passed.alike.push((path, mine)),
                    None if mine == theirs => {}
                    None if mine == base || own_merge => passed.pulled.push((path, mine, theirs)),
                    None => passed.committed.push((path, mine)),
                }
            }
        }
        Ok(())
    }
    /// Run once the clone is at GitHub's head: leaves what the host wrote meanwhile for the next
    /// pass, and holds back a file this Mac would refuse.
    fn commit(&mut self) -> Option<(Vec<(String, Content)>, String)> {
        let passed = &mut self.passed;
        {
            let writes = shared::lock(&self.writes);
            let read = |path: &String| !writes.touched(path, self.since);
            passed.pulled.retain(|(path, ..)| read(path));
            passed.alike.retain(|(path, _)| read(path));
            passed.committed.retain(|(path, _)| read(path));
            passed.paused.retain(|(path, ..)| read(path));
        }
        let refused = &mut self.refused;
        passed.committed.retain(|(path, content)| {
            let Some(Err(error)) = content.as_deref().map(|c| shared::check(path, c)) else {
                return true;
            };
            *refused = Some(format!(
                "{path} was not pushed: this Mac would refuse it: {error:#}"
            ));
            false
        });
        if passed.committed.is_empty() {
            return None;
        }
        let message = format!("{} · {}", subject(&passed.committed), machine_name());
        Some((passed.committed.clone(), message))
    }
    fn failed(&mut self, error: anyhow::Error) {
        self.passed.failed = Some(error);
    }
    fn reset(&mut self) {
        let passed = &mut self.passed;
        passed.pulled.clear();
        passed.alike.clear();
        passed.committed.clear();
        passed.paused.clear();
        passed.failed = None;
        self.refused = None;
    }
    fn sit_out(&mut self) {
        self.passed.committed.clear();
    }
}

/// Runs the settings repository's engine with its settings rule set and, when it is also a
/// Space's storage, the Space and tracker rule sets, scanning what those push. Files to pull are
/// returned for the host thread to write.
pub(crate) fn pass(pass: Pass, tools: &Tools) -> Result<Passed> {
    let Pass {
        clone,
        repository,
        commit: previous,
        synced,
        written,
        two_machines,
        writes,
        since,
        running,
        storage,
    } = pass;
    // Held for the whole pass, so no clone is adopted in its place until the pass is done. A
    // pass the host started before an adoption changes nothing, and the host drops it.
    let _running = running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut settings = Settings {
        synced,
        written,
        two_machines,
        writes,
        since,
        passed: Passed {
            repository: repository.clone(),
            remote: previous.clone(),
            pushed: None,
            pulled: vec![],
            alike: vec![],
            committed: vec![],
            paused: vec![],
            error: None,
            failed: None,
            storage: None,
            moved_to: None,
            since,
        },
        refused: None,
    };
    if shared::lock(&settings.writes).touched("", since) {
        return Ok(settings.passed);
    }
    repos::remove_stale_index_lock(&clone, &repos::key(&repository.name));
    let (input, scanner) = storage.unzip();
    let mut stored = input.map(|mut input| {
        input.read_claim(&clone, &repository.push_url, &tools.git);
        storage::RuleSets::new(input, true)
    });
    let outcome = {
        let mut rule_sets: Vec<&mut dyn RuleSet> = vec![&mut settings];
        if let Some(stored) = &mut stored {
            rule_sets.extend(stored.as_mut());
        }
        repos::pass(
            &clone,
            remote(&repository),
            &previous,
            &mut rule_sets,
            scanner.as_ref(),
            &tools.git,
        )?
    };
    let Settings {
        mut passed,
        refused,
        ..
    } = settings;
    let fetched = runtime::git_output(&clone, &["rev-parse", "FETCH_HEAD"])?;
    passed.remote = fetched.trim().to_owned();
    match outcome.pushed {
        Ok(head) => passed.pushed = head,
        Err(error) => passed.error = Some(error),
    }
    passed.error = passed.error.or(refused);
    passed.storage = stored.map(|stored| stored.found(outcome.held, outcome.refused));
    passed.moved_to = outcome.moved_to;
    Ok(passed)
}

/// Holds off sync passes while the host changes what they sync with. Refused while one runs,
/// which can take minutes.
pub(crate) fn no_pass_running(passes: &Mutex<()>) -> Result<std::sync::MutexGuard<'_, ()>> {
    match passes.try_lock() {
        Ok(none) => Ok(none),
        Err(std::sync::TryLockError::Poisoned(none)) => Ok(none.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => {
            bail!("Sync is running. Try again in a moment.")
        }
    }
}

/// A clone holding the shared settings this machine will use, committed and pushed.
pub(crate) struct Prepared {
    staging: TempDir,
    repository: SettingsRepository,
    /// This machine's shared folder as it was read, so a save made since is never undone.
    read_from: BTreeMap<PathBuf, Vec<u8>>,
}

/// Sets up the repository from this machine, with no `with`, or joins it keeping `with`'s.
pub(crate) fn prepare(
    home: &Path,
    input: &str,
    with: Option<JoinWith>,
    tools: &Tools,
) -> Result<Prepared> {
    let (check, staging) = read(home, input, tools)?;
    // Before anything is pushed.
    repos::refuse_another(home, &check.repository)?;
    let (clone, mine) = (staging.path(), shared::folder(home));
    let read_from = contents(&mine)?;
    let change = match (check.joining.is_some(), with) {
        (false, None) => "Set up the shared settings",
        (true, Some(JoinWith::ThisMachine)) => "Replaced the shared settings",
        (true, Some(JoinWith::Repository)) => "Skills: kept this machine's history",
        (false, Some(_)) => bail!("The repository holds no shared settings yet: set it up"),
        (true, None) => bail!("The repository already holds shared settings: join it"),
    };
    match with {
        Some(JoinWith::Repository) => add_missing_history(clone, &mine)?,
        with => put_this_machines(clone, &mine, with.is_some())?,
    }
    let message = format!("{change} · {}", machine_name());
    if commit(clone, &shared_paths(clone)?, &message, &tools.git)? {
        push(clone, &check.repository, &tools.git)?;
    }
    Ok(Prepared {
        staging,
        repository: check.repository,
        read_from,
    })
}

impl Host {
    /// `prepare` and `adopt_settings_repository` in turn, on this thread.
    pub(crate) fn choose_settings_repository(
        &mut self,
        input: &str,
        with: Option<JoinWith>,
        tools: &Tools,
    ) -> Result<HostSettings> {
        let prepared = prepare(&self.home, input, with, tools)?;
        self.adopt_settings_repository(prepared)
    }
    /// Makes a prepared clone, at `<data folder>/repos/github.com/<owner>/<name>/`, the shared folder, and
    /// records the repository in this machine's settings. With another settings repository
    /// chosen, its settings files are first copied to `<data folder>/shared/`, as Stop syncing
    /// does, and its clone stays where it is. Then the settings files of `<data folder>/shared/`
    /// move to `backups/`; no clone ever does. A shared setting saved since the clone was
    /// prepared refuses it, and a failure leaves the shared folder in use as it was.
    pub(crate) fn adopt_settings_repository(&mut self, prepared: Prepared) -> Result<HostSettings> {
        // One that ran before is dropped, not recorded against the new clone.
        let passes = self.sync_passes.clone();
        let _no_pass = no_pass_running(&passes)?;
        let _writing = shared::Writing::start(&self.shared_writes, "");
        ensure!(
            contents(&self.shared_folder())? == prepared.read_from,
            "A shared setting changed meanwhile, and stays as you saved it here. The repository has the earlier settings: join it with this Mac's to push yours."
        );
        // A clone in the way may have appeared since `prepare` checked.
        repos::refuse_another(&self.home, &prepared.repository)?;
        self.copy_settings_to_shared_folder()?;
        let clone = repos::clone_folder(&self.home, &prepared.repository.name);
        let placed = place_clone(prepared.staging.path(), &clone)?;
        let settings = HostSettings {
            settings_repository: Some(prepared.repository.clone()),
            ..self.settings()
        };
        if let Err(error) = self.save_settings(&settings) {
            if placed == Placed::Moved {
                let _ = fs::rename(&clone, prepared.staging.path());
            }
            return Err(error);
        }
        self.record_clone()?;
        self.recall_skill_histories();
        self.back_up_settings_files()?;
        Ok(self.settings())
    }
    /// Copies the settings repository's settings files, exactly as they are, to
    /// `<data folder>/shared/`, in place of the ones there; nothing without one.
    fn copy_settings_to_shared_folder(&self) -> Result<()> {
        if self.settings().settings_repository.is_none() {
            return Ok(());
        }
        let (clone, shared) = (self.shared_folder(), self.home.join(shared::FOLDER));
        // A clone the first start could not move is still in `shared/`, settings and all.
        if clone == shared {
            return Ok(());
        }
        // Gone once the clone moved out of it at the first start.
        fs::create_dir_all(&shared)?;
        for path in SHARED_PATHS {
            remove_path(&shared.join(path))?;
            if fs::symlink_metadata(clone.join(path)).is_ok() {
                copy_tree(&clone.join(path), &shared.join(path), None)?;
            }
        }
        Ok(())
    }
    /// Moves the settings files of `<data folder>/shared/` to `backups/shared-<time>/`.
    fn back_up_settings_files(&self) -> Result<()> {
        let folder = self.home.join(shared::FOLDER);
        let at = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S%.3fZ");
        let backup = self.home.join("backups").join(format!("shared-{at}"));
        for path in SHARED_PATHS {
            if fs::symlink_metadata(folder.join(path)).is_ok() {
                fs::create_dir_all(&backup)?;
                fs::rename(folder.join(path), backup.join(path))?;
            }
        }
        Ok(())
    }
    /// Stops syncing settings on this machine and forgets the repository chosen. The settings
    /// files are copied from the clone to `<data folder>/shared/`, which is the shared folder from
    /// then on, so every setting keeps its value. The clone stays where it is, the notes about
    /// paused files close, and GitHub is left unchanged.
    pub(crate) fn stop_settings_sync(&mut self) -> Result<HostSettings> {
        let passes = self.sync_passes.clone();
        let _no_pass = no_pass_running(&passes)?;
        // A pass started before this, still to take the lock, then reads nothing and pushes nothing.
        let _writing = shared::Writing::start(&self.shared_writes, "");
        self.copy_settings_to_shared_folder()?;
        let settings = HostSettings {
            settings_repository: None,
            ..self.settings()
        };
        let key = self.settings_key().unwrap_or_default();
        self.save_settings(&settings)?;
        // Only the settings rule set stops: a Space stored in the clone keeps its pauses.
        let paused: Vec<String> = (self
            .db
            .prepare("SELECT path FROM sync_paused WHERE repository=?1")?)
        .query_map([&key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
        for path in paused.iter().filter(|path| is_shared(path)) {
            self.db.execute(
                "DELETE FROM sync_paused WHERE repository=?1 AND path=?2",
                params![key, path],
            )?;
        }
        self.sync = Synced::default();
        Ok(self.settings())
    }
    /// At the first start of the release that put clones under `repos/`, moves the settings
    /// repository's clone there from `<data folder>/shared/`. The move is one rename within the
    /// data folder, so a start cut short leaves the clone in `shared/` and the next start moves
    /// it. Without a settings repository, `shared/` stays a plain folder.
    pub(crate) fn move_settings_clone(&self) -> Result<()> {
        let Some(repository) = shared::chosen(&self.home) else {
            return Ok(());
        };
        let (from, to) = (
            self.home.join(shared::FOLDER),
            repos::clone_folder(&self.home, &repository.name),
        );
        if !from.join(".git").exists() {
            return Ok(());
        }
        if to.exists() {
            // `shared::folder` uses `to` only when it is the repository's clone, and else `from`.
            match repos::holds(&to, &repository) {
                true => eprintln!(
                    "Not moving {}: {} is already the settings repository's clone",
                    from.display(),
                    to.display()
                ),
                false => eprintln!(
                    "Not moving the settings repository's clone from {}: {} holds a clone of another repository. Move it aside and start again.",
                    from.display(),
                    to.display()
                ),
            }
            return Ok(());
        }
        eprintln!(
            "Moving the settings repository's clone from {} to {}",
            from.display(),
            to.display()
        );
        fs::create_dir_all(to.parent().context("A clone is in a folder")?)?;
        fs::rename(&from, &to)?;
        eprintln!("Moved the settings repository's clone to {}", to.display());
        // An older release may have left a former name GitHub redirects as `origin`.
        if repos::holds(&to, &repository) {
            repos::name_origin(&to, &repository.name)?;
        }
        Ok(())
    }
    /// The pass sync runs next, or `None` while no settings repository is chosen.
    pub(crate) fn sync_pass(&mut self) -> Result<Option<Pass>> {
        if self.storage_moving {
            return Ok(None);
        }
        let Some(repository) = self.settings().settings_repository else {
            return Ok(None);
        };
        let key = repos::key(&repository.name);
        let record = match Record::read(&self.db, &key)? {
            Some(record) => record,
            None => {
                // A repository chosen before sync's record existed.
                self.record_clone()?;
                Record::read(&self.db, &key)?.context("Sync's record has no commit")?
            }
        };
        let Record {
            commit,
            mut synced,
            mut written,
        } = record;
        // The record also holds the files of a Space stored in the clone, which are not settings.
        synced.retain(|path, _| is_shared(path));
        written.retain(|path, _| is_shared(path));
        let storage = match self.storage_input(&key)? {
            Some(input) => {
                let scanner = scan::Scanner::bundled(&self.home, self.scan_path.clone())?;
                let scanner = scanner.in_folder(input.root.clone(), self.scan_domains(&key));
                Some((input, scanner))
            }
            None => None,
        };
        Ok(Some(Pass {
            clone: self.shared_folder(),
            repository,
            commit,
            synced,
            written,
            two_machines: (self.db.prepare(
                "SELECT path FROM sync_paused WHERE repository=?1 AND json_extract(why,'$.kind')='two_machines'",
            )?)
            .query_map([&key], |r| r.get(0))?
            .filter(|path| path.as_ref().is_ok_and(|path: &String| is_shared(path)))
            .collect::<rusqlite::Result<_>>()?,
            writes: self.shared_writes.clone(),
            since: shared::lock(&self.shared_writes).ended(),
            running: self.sync_passes.clone(),
            storage,
        }))
    }
    /// Writes what a pass pulled and records what it synced and paused; `true` when the status
    /// or a setting changed. What the host wrote or settled during the pass is left for the
    /// next one, and a pass that started before a clone was adopted is dropped.
    pub(crate) fn finish_sync(&mut self, at: i64, passed: Result<Passed>) -> Result<bool> {
        let mut passed = match passed {
            Ok(passed) => passed,
            Err(error) => {
                self.sync.stopped = error.is::<Stopped>();
                self.sync.failed(at, format!("{error:#}"));
                if let Some(key) = self.settings_key() {
                    self.compile_pull_failed(&key)?;
                }
                self.merge_after_pass(&[]);
                return Ok(true);
            }
        };
        let writes = self.shared_writes.clone();
        let touched = |path: &str| shared::lock(&writes).touched(path, passed.since);
        if self.settings().settings_repository.as_ref() != Some(&passed.repository) || touched("") {
            return Ok(false);
        }
        let key = repos::key(&passed.repository.name);
        if let Some(root) = passed.moved_to.take() {
            self.finish_move(&key, &root)?;
            self.merge_after_pass(&[]);
            return Ok(true);
        }
        let synced_before = self.brain_commit(&key)?;
        let stored = passed.storage.take();
        let held_storage = stored.is_some();
        if let Some(found) = stored {
            self.finish_storage(found, passed.pushed.as_deref())?;
        }
        if let Some(error) = passed.failed.take() {
            // The other rule sets' commits were pushed; only settings waits.
            let commit = passed.pushed.unwrap_or(passed.remote);
            self.db.execute(
                "UPDATE sync_record SET synced=?2 WHERE repository=?1 AND path=''",
                params![key, commit.as_bytes()],
            )?;
            if held_storage {
                self.after_storage(&key, synced_before.as_deref(), &commit)?;
            }
            self.sync.stopped = error.is::<Stopped>();
            self.sync.failed(at, format!("{error:#}"));
            self.merge_after_pass(&[]);
            return Ok(true);
        }
        let sorting = self.settings().keeper.comments;
        let shared = self.shared_folder();
        // A skill's rules, rewrite and base are pulled together or not at all.
        let skipped: std::collections::BTreeSet<String> = (passed.pulled.iter())
            .filter(|(path, here, _)| fs::read(shared.join(path)).ok() != *here || touched(path))
            .map(|(path, ..)| unit(path).to_owned())
            .collect();
        let mut pulled = vec![];
        for (path, _, there) in passed.pulled {
            let file = shared.join(&path);
            if skipped.contains(unit(&path)) {
                continue;
            }
            match &there {
                Some(content) => shared::write_atomically(&file, content)?,
                None => fs::remove_file(&file)?,
            }
            pulled.push((path, there));
        }
        let pushed = passed.pushed.is_some().then_some(passed.committed.len());
        let mut synced = passed.alike;
        synced.extend(passed.committed.into_iter().filter(|_| pushed.is_some()));
        let commit = passed.pushed.unwrap_or(passed.remote);
        synced.push((String::new(), Some(commit.clone().into_bytes())));
        let tx = self.db.transaction()?;
        // The host wrote what it pulled; what it pushed or found alike keeps its last write.
        for (rows, written) in [(&pulled, "excluded.written"), (&synced, "written")] {
            for (path, content) in rows {
                tx.execute(
                    &format!("INSERT INTO sync_record(repository,path,synced,written) VALUES (?1,?2,?3,?3) ON CONFLICT(repository,path) DO UPDATE SET synced=excluded.synced, written={written}"),
                    params![key, path, content],
                )?;
            }
        }
        let paused: Vec<String> = (tx
            .prepare("SELECT path FROM sync_paused WHERE repository=?1")?)
        .query_map([&key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
        for path in paused
            .iter()
            .filter(|path| is_shared(path) && !touched(path))
        {
            tx.execute(
                "DELETE FROM sync_paused WHERE repository=?1 AND path=?2",
                params![key, path],
            )?;
        }
        for (path, why, theirs) in passed.paused.iter().filter(|(path, ..)| !touched(path)) {
            tx.execute(
                "INSERT OR REPLACE INTO sync_paused(repository,path,why,theirs) VALUES (?1,?2,?3,?4)",
                params![key, path, serde_json::to_string(why)?, theirs],
            )?;
        }
        tx.commit()?;
        if held_storage {
            self.after_storage(&key, synced_before.as_deref(), &commit)?;
        }
        if !sorting && self.settings().keeper.comments {
            self.restart_comments()?;
        }
        if pulled.iter().any(|(path, _)| path.contains("/history/")) {
            self.recall_skill_histories();
        }
        self.sync = Synced {
            // A pass that ended in an error is not a sync: the last one that reached GitHub stays.
            at: if passed.error.is_none() {
                Some(at)
            } else {
                self.sync.at
            },
            pulled: pulled.len(),
            pushed: pushed.unwrap_or_default(),
            failing_since: self.sync.failing_since,
            next_pull_at: self.sync.next_pull_at,
            syncing: self.sync.syncing,
            ..Synced::default()
        };
        match passed.error {
            Some(error) => self.sync.failed(at, error),
            None => self.sync.failing_since = None,
        }
        self.merge_after_pass(&pulled);
        Ok(true)
    }
    /// Once a pass ended, reached GitHub or not: the merges held for this launch's first pass,
    /// and a merge of each skill whose files it pulled.
    fn merge_after_pass(&mut self, pulled: &[(String, Content)]) {
        let first = std::mem::take(&mut self.merges_wait_for_sync);
        let pulled = |skill: &Skill| {
            let unit = format!("skills/{}/", skill.folder());
            pulled.iter().any(|(path, _)| self::unit(path) == unit)
        };
        self.merge_due_skills(
            Skill::ALL
                .into_iter()
                .filter(|skill| first || pulled(skill)),
        );
    }
    /// Runs a pass on this thread, as a host with no service does for Sync now.
    pub(crate) fn sync_now(&mut self, tools: &Tools) -> Result<()> {
        if let Some(pass) = self.sync_pass()? {
            self.finish_sync(now(), self::pass(pass, tools))?;
        }
        Ok(())
    }
    /// Whether, with a settings repository, any of the shared `paths` holds what the host
    /// neither last wrote nor last synced, which the next pass pauses.
    pub(crate) fn changed_outside_wiffletree(&self, paths: &[String]) -> Result<bool> {
        let Some(key) = self.settings_key() else {
            return Ok(false);
        };
        let shared = self.shared_folder();
        for path in paths {
            let recorded = "SELECT synced,written FROM sync_record WHERE repository=?1 AND path=?2";
            let (synced, written): (Content, Content) = (self.db)
                .query_row(recorded, params![key, path], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .unwrap_or_default();
            let mine = fs::read(shared.join(path)).ok();
            if mine != synced && mine != written {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub(crate) fn sync_status(&self) -> Result<Option<SyncStatus>> {
        let Some(repository) = self.settings().settings_repository else {
            return Ok(None);
        };
        let key = repos::key(&repository.name);
        let waiting: Vec<String> = (self.db.prepare(
            "SELECT path FROM sync_record WHERE repository=?1 AND path<>'' AND written IS NOT synced AND path NOT IN (SELECT path FROM sync_paused WHERE repository=?1) ORDER BY path",
        )?)
        .query_map([&key], |r| r.get(0))?
        .filter(|path| path.as_ref().is_ok_and(|path: &String| is_shared(path)))
        .collect::<rusqlite::Result<_>>()?;
        Ok(Some(SyncStatus {
            repository,
            synced_at: self.sync.at,
            pulled: self.sync.pulled,
            pushed: self.sync.pushed,
            next_pull_at: self.sync.next_pull_at,
            error: self.sync.error.clone(),
            failed_at: self.sync.failed_at,
            failing_since: self.sync.failing_since,
            stopped: self.sync.stopped,
            syncing: self.sync.syncing,
            waiting: names(&waiting),
            machine: machine_name(),
        }))
    }
    /// One note per paused setting, a skill's rules, rewrite and base being one: two machines'
    /// changes first, then edits made outside Wiffletree, then what this machine cannot read.
    /// Then one per skill question, from `skills`, which are the skill states.
    pub(crate) fn workspace_notes(&self, skills: &[SkillState]) -> Result<Vec<WorkspaceNote>> {
        let rows: Vec<(String, String, String)> = (self
            .db
            .prepare("SELECT repository,path,why FROM sync_paused")?)
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
        let settings = self.settings_key().unwrap_or_default();
        let mut notes = BTreeMap::new();
        // An issue's paused file is an issue note, under Issues.
        let mut outside_issues = vec![];
        for row in rows {
            let root = self.root_of_key(&row.0)?;
            if !root
                .strip(&row.1)
                .is_some_and(|path| path.starts_with("issues/"))
            {
                outside_issues.push(row);
            }
        }
        for (key, path, why) in outside_issues {
            let path = unit(&path).to_owned();
            let paused: Paused = serde_json::from_str(&why)?;
            let repository = match key == settings && is_shared(&path) {
                true => None,
                false => Some(self.stored_repository_name(&key)?),
            };
            let setting = match &repository {
                None => self.setting(&path),
                Some(_) => self.stored_file_name(&key, &path)?,
            };
            // "rules" or "rewrite" for a skill.
            let own = setting
                .rsplit_once(" · your ")
                .map_or("version", |(_, own)| own);
            let others = match repository {
                None => "Other settings keep syncing.",
                Some(_) => "Other files keep syncing.",
            };
            let text = match &paused {
                Paused::TwoMachines { machine } => format!(
                    "{setting} changed on this Mac and on {machine} since they last synced. This Mac keeps using its own {own}. {others}"
                ),
                Paused::OutsideWiffletree => format!(
                    "{setting} was changed outside Wiffletree on this Mac, by an editor, a script or an agent’s shell. It isn’t sent to your other Macs until you choose. This Mac uses it as it is now."
                ),
                Paused::CannotBeRead { machine, reason } => format!(
                    "{setting} from {machine} can’t be used here: {reason}. This Mac keeps its own {own}."
                ),
            };
            let note = PausedSetting {
                path: path.clone(),
                setting,
                paused,
                text,
                repository,
            };
            notes.insert((key, path), note);
        }
        let mut notes: Vec<PausedSetting> = notes.into_values().collect();
        notes.sort_by_key(|note| match note.paused {
            Paused::TwoMachines { .. } => 0,
            Paused::OutsideWiffletree => 1,
            Paused::CannotBeRead { .. } => 2,
        });
        let questions = (skills.iter()).filter_map(|state| state.question.clone());
        let notes = notes.into_iter().map(WorkspaceNote::Paused);
        // A brain that cannot be read shows no cards; its problem is on the Brains page. A card
        // naming no project is in no Inbox, only on the Brains page and in the brain browser.
        let held_entries = self
            .held_entries()?
            .into_iter()
            .map(WorkspaceNote::HeldEntry);
        let conflicts = (self.conflict_cards()).unwrap_or_else(|error| {
            eprintln!("Brain conflicts: {error:#}");
            vec![]
        });
        let paired = self.paired_notices()?.into_iter();
        let terminal = self.terminal_notes().unwrap_or_else(|error| {
            eprintln!("Terminal notes: {error:#}");
            vec![]
        });
        let terminal = terminal.into_iter();
        let control = self.control_notes().unwrap_or_else(|error| {
            eprintln!("Face ID for Control notes: {error:#}");
            vec![]
        });
        let control = control.into_iter();
        Ok((paired.map(WorkspaceNote::DevicePaired))
            .chain(terminal.map(WorkspaceNote::Terminal))
            .chain(control.map(WorkspaceNote::Control))
            .chain(self.issue_notes()?)
            .chain(notes)
            .chain(self.held_notes()?)
            .chain(self.alert_notes()?)
            .chain(held_entries)
            .chain(questions.map(WorkspaceNote::SkillQuestion))
            .chain(
                conflicts
                    .into_iter()
                    .map(|card| WorkspaceNote::Conflict(Box::new(card))),
            )
            .collect())
    }
    /// A repository as `owner/name`, by its record key.
    pub(crate) fn stored_repository_name(&self, key: &str) -> Result<String> {
        let stored: Option<String> = (self.db)
            .query_row(
                "SELECT data FROM storage_repositories WHERE key=?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match stored {
            Some(data) => serde_json::from_str::<SettingsRepository>(&data)?.name,
            None => key.to_owned(),
        })
    }
    /// A paused file of a storage repository as the app names it, such as "Sage · Space".
    fn stored_file_name(&self, key: &str, path: &str) -> Result<String> {
        let root = self.root_of_key(key)?;
        let in_folder = root.strip(path).unwrap_or(path);
        if in_folder == storage::TRACKER {
            return Ok("Issue prefix".into());
        }
        for record in self.spaces()? {
            let space = &record.space;
            let folder = format!("spaces/{}/", space.storage.folder);
            if repos::key(&space.storage.repository.key()) == key
                && let Some(file) = in_folder.strip_prefix(&folder)
            {
                return Ok(match file {
                    "space.yaml" => format!("{} · Space", space.name),
                    file => format!("{} · {file}", space.name),
                });
            }
        }
        Ok(path.to_owned())
    }
    /// The record key and folder of the clone a note names: a storage repository's, or the
    /// shared folder's for `None`.
    fn paused_in(&self, repository: Option<&str>) -> (String, PathBuf) {
        match repository {
            None => (
                self.settings_key().unwrap_or_default(),
                self.shared_folder(),
            ),
            Some(name) => (repos::key(name), repos::clone_folder(&self.home, name)),
        }
    }
    /// A paused file as the app names it, such as "Implementing · your rules".
    fn setting(&self, path: &str) -> String {
        let name = names(&[path.to_owned()]).join("");
        let rewritten = self.shared_folder().join(path).join("rewrite.md");
        match path {
            _ if path.contains("/history/") => format!("{name} · a history entry"),
            _ if !path.ends_with('/') => name,
            _ if rewritten.exists() => format!("{name} · your rewrite"),
            _ => format!("{name} · your rules"),
        }
    }
    /// Why the file, or a skill's folder, a note names is paused, and each of its files.
    fn paused_unit(&self, key: &str, path: &str) -> Result<(Paused, Vec<PausedFile>)> {
        let mut rows: Vec<(String, String, Content, Content)> = (self.db.prepare(
            "SELECT p.path,p.why,p.theirs,r.synced FROM sync_paused p LEFT JOIN sync_record r USING(repository,path) WHERE p.repository=?1",
        )?)
        .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
        rows.retain(|(file, ..)| unit(file) == path);
        let (_, why, ..) = rows.first().context("That setting is not paused")?;
        let paused = serde_json::from_str(why)?;
        let files = rows
            .into_iter()
            .map(|(file, _, theirs, synced)| (file, theirs, synced));
        Ok((paused, files.collect()))
    }
    /// This machine's version beside the other, line by line, as a note's Compare shows them.
    pub(crate) fn compare_paused(&self, repository: Option<&str>, path: &str) -> Result<Vec<Line>> {
        if let Some(name) = repository.filter(|_| path.contains('#')) {
            return self.compare_part(name, path);
        }
        let (key, shared) = self.paused_in(repository);
        let (paused, files) = self.paused_unit(&key, path)?;
        for (file, ..) in &files {
            brain_sync::refuse_links(&shared, file)?;
        }
        // A skill's agents get its rewrite, or else its rules; `base.md` is never theirs to read.
        let text = |version: &dyn Fn(&PausedFile) -> Content| {
            let read = |rewrite: bool| {
                let file = files.iter().find(|(file, ..)| {
                    file.ends_with("/rewrite.md") == rewrite && !file.ends_with("/base.md")
                });
                file.and_then(version)
            };
            let content = read(true).or_else(|| read(false)).unwrap_or_default();
            String::from_utf8_lossy(&content).into_owned()
        };
        let mine = text(&|(file, ..)| fs::read(shared.join(file)).ok());
        let other = text(&|(_, theirs, synced)| match paused {
            Paused::OutsideWiffletree => synced.clone(),
            _ => theirs.clone(),
        });
        Ok(skills::line_diff(&mine, &other))
    }
    /// Settles a paused file, or a skill's rules, rewrite and base together, as its note offers.
    /// The next pass, due five seconds later, pushes or pulls what the choice leaves.
    pub(crate) fn settle_paused(
        &mut self,
        repository: Option<&str>,
        path: &str,
        settle: Settle,
    ) -> Result<()> {
        if let Some(name) = repository.filter(|_| path.contains('#')) {
            return self.settle_part(name, path, settle);
        }
        let (key, shared) = self.paused_in(repository);
        let (paused, mut rows) = self.paused_unit(&key, path)?;
        for (file, ..) in &rows {
            brain_sync::refuse_links(&shared, file)?;
        }
        let offered = match paused {
            Paused::TwoMachines { .. } => [Settle::KeepThisMachines, Settle::UseTheOthers],
            Paused::OutsideWiffletree => [Settle::SyncThisVersion, Settle::PutBackSynced],
            Paused::CannotBeRead { .. } => [Settle::KeepThisMachines; 2],
        };
        ensure!(
            offered.contains(&settle),
            "That note does not offer this choice"
        );
        let stored = repository.is_some();
        let writes = self.shared_writes.clone();
        let _writing = (!stored).then(|| shared::Writing::start(&writes, path));
        let mine = |file: &str| fs::read(shared.join(file)).ok();
        if settle == Settle::SyncThisVersion {
            for (file, ..) in &rows {
                if let Some(content) = mine(file) {
                    let checked = match stored {
                        true => {
                            let root = self.root_of_key(&key)?;
                            storage::check(root.strip(file).unwrap_or(file), &content)
                        }
                        false => shared::check(file, &content),
                    };
                    checked.with_context(|| format!("{file} can't be synced"))?;
                }
            }
        }
        // `rewrite.md` decides a skill's mode, so it changes last.
        rows.sort_by_key(|(file, ..)| file.ends_with("/rewrite.md"));
        let mut taken = vec![];
        for (file, theirs, synced) in rows {
            let at = shared.join(&file);
            let (written, synced) = match settle {
                Settle::KeepThisMachines => (None, Some(theirs)),
                Settle::UseTheOthers => (Some(theirs.clone()), Some(theirs)),
                Settle::SyncThisVersion => (Some(mine(&file)), Some(theirs)),
                Settle::PutBackSynced => (Some(synced), None),
            };
            if let Some(content) = written {
                if settle != Settle::SyncThisVersion {
                    match &content {
                        Some(content) => shared::write_atomically(&at, content)?,
                        None => drop(fs::remove_file(&at)),
                    }
                }
                taken.push((file.clone(), content.clone()));
                match stored {
                    true => Record::wrote(&self.db, &key, &file, content.as_deref())?,
                    false => self.recorder().wrote(&at, content.as_deref())?,
                }
            }
            if let Some(synced) = synced {
                self.db.execute(
                    "INSERT INTO sync_record(repository,path,synced) VALUES (?1,?2,?3) ON CONFLICT(repository,path) DO UPDATE SET synced=excluded.synced",
                    params![key, file, synced],
                )?;
            }
            self.db.execute(
                "DELETE FROM sync_paused WHERE repository=?1 AND path=?2",
                params![key, file],
            )?;
        }
        match repository {
            Some(name) => {
                let storage = storage::github(name);
                for (file, content) in taken {
                    self.take_pulled(&storage, &file, content.as_deref())?;
                }
                self.follow_pending_work(&storage);
                self.storage_written.borrow_mut().insert(key);
            }
            None => self.shared_written.set(true),
        }
        Ok(())
    }
    /// Starts sync's record of the settings files afresh from the clone: each file as its head
    /// holds it is synced, and as the folder holds it written, so a change not yet committed
    /// waits to be pushed. A Space stored in the clone keeps its record, pauses and holds.
    fn record_clone(&mut self) -> Result<()> {
        let clone = self.shared_folder();
        let head = runtime::git_output(&clone, &["rev-parse", "HEAD"])?;
        let head = head.trim();
        let (synced, written) = (files_at(&clone, head)?, files_here(&clone)?);
        let key = self.settings_key().unwrap_or_default();
        Record::restart(&self.db, &key, head, &synced, &written, &is_shared)
    }
    /// What this machine lacks to run the settings it shares through a repository, one line each.
    /// Every line is about this machine's models, which Models chooses.
    pub(crate) fn still_needs(&self) -> Result<Vec<StillNeed>> {
        let settings = self.settings();
        let mut needs = vec![];
        if settings.settings_repository.is_none() {
            return Ok(vec![]);
        }
        let selection = self.model_selection()?;
        needs.extend(self.keeper_held());
        for focus in &selection.copied {
            needs.push(format!(
                "The {focus} verifier has no row in Who runs what on this machine; it uses a copy of another row until you check it and save"
            ));
        }
        let page = WorkspacePage::Models;
        Ok((needs.into_iter())
            .map(|text| StillNeed { text, page })
            .collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::github_access::{candidates, gh_login};
    use crate::publish::tests::{exit, git};
    use crate::test_support::without_background_maintenance;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    pub(crate) const NAME: &str = "MHohlios/wiffletree-storage";
    /// What `gh` says when the plan has no rulesets for a private repository.
    pub(crate) const PLAN_REFUSES: &str = "gh: Upgrade to GitHub Pro or make this repository public to enable this feature. (HTTP 403)";
    const URL: &str = "https://github.com/MHohlios/wiffletree-storage.git";
    const README: &str = "# My Wiffletree storage\n";

    /// A local bare repository standing in for GitHub, the answers a fake `gh` gives, and every
    /// command each tool was sent. No test reaches GitHub.
    pub(crate) type Hook = (&'static str, Box<dyn FnOnce() + Send>);

    pub(crate) struct GitHub {
        pub(crate) bare: PathBuf,
        pub(crate) repository: Value,
        organization: Option<Value>,
        identity: (&'static str, &'static str),
        gh: Mutex<Vec<Vec<String>>>,
        git: Mutex<Vec<Vec<String>>>,
        /// Git cannot reach GitHub.
        pub(crate) offline: AtomicBool,
        /// The Git protocol gh is configured with.
        protocol: Mutex<&'static str>,
        /// The beginnings of URLs Git cannot read the repository by, as without an SSH key or
        /// HTTPS login.
        unreadable: Mutex<Vec<&'static str>>,
        /// Runs before the next Git command of that name, as another machine's push or a
        /// save made meanwhile would.
        pub(crate) before: Mutex<Option<Hook>>,
        /// The rules GitHub reports on the default branch, or with `null` its refusal on a plan
        /// without rulesets for a private repository, and its classic branch protection.
        pub(crate) rules: Mutex<Value>,
        pub(crate) protection: Mutex<Option<Value>>,
    }
    impl GitHub {
        pub(crate) fn new(folder: &Path, readme: bool) -> Self {
            let bare = folder.join("github.git");
            git(
                folder,
                &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()],
            );
            if readme {
                let work = folder.join("created-on-github");
                git(
                    folder,
                    &["init", "-q", "-b", "main", work.to_str().unwrap()],
                );
                fs::write(work.join("README.md"), README).unwrap();
                git(&work, &["add", "."]);
                git(&work, &["commit", "-q", "-m", "Initial commit"]);
                git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
            }
            Self {
                bare,
                repository: json!({"full_name": NAME, "private": true, "default_branch": "main",
                    "owner": {"login": "MHohlios", "type": "User"}}),
                organization: None,
                identity: ("F", "f@example.invalid"),
                gh: Mutex::default(),
                git: Mutex::default(),
                offline: AtomicBool::new(false),
                protocol: Mutex::new("https"),
                unreadable: Mutex::default(),
                before: Mutex::default(),
                rules: Mutex::new(json!([])),
                protection: Mutex::default(),
            }
        }
        pub(crate) fn tools(self: &Arc<Self>) -> Tools {
            let github = self.clone();
            let gh = move |_: &Path, args: &[&str]| -> Result<runtime::GhAnswer> {
                github
                    .gh
                    .lock()
                    .unwrap()
                    .push(args.iter().map(|a| a.to_string()).collect());
                if args[0] == "config" {
                    assert_eq!(args, ["config", "get", "git_protocol", "-h", "github.com"]);
                    return Ok(runtime::GhAnswer {
                        status: exit(0),
                        output: format!("{}\n", github.protocol.lock().unwrap()),
                        error: String::new(),
                    });
                }
                assert_eq!(args[..3], ["api", "--hostname", "github.com"], "reads only");
                assert_eq!(args.len(), 4, "a GET with no fields: {args:?}");
                let endpoint = args[3];
                let protection = github.protection.lock().unwrap().clone();
                let rules = github.rules.lock().unwrap().clone();
                if endpoint.contains("/rules/branches/") && rules.is_null() {
                    return Ok(runtime::GhAnswer {
                        status: exit(1),
                        output: String::new(),
                        error: PLAN_REFUSES.into(),
                    });
                }
                let answer = match endpoint.split_once('/') {
                    _ if endpoint.contains("/rules/branches/") => Some(rules),
                    _ if endpoint.ends_with("/protection") => protection,
                    _ if endpoint.contains("/branches/") => {
                        Some(json!({"protected": protection.is_some()}))
                    }
                    Some(("repos", _)) => Some(github.repository.clone()),
                    _ => github.organization.clone(),
                };
                Ok(runtime::GhAnswer {
                    status: exit(if answer.is_some() { 0 } else { 1 }),
                    output: answer.as_ref().map(Value::to_string).unwrap_or_default(),
                    error: answer.map_or("HTTP 404: Not Found", |_| "").into(),
                })
            };
            let github = self.clone();
            let git = move |path: &Path, args: &[&str]| -> Result<runtime::GitAnswer> {
                github
                    .git
                    .lock()
                    .unwrap()
                    .push(args.iter().map(|a| a.to_string()).collect());
                let bare = github.bare.to_str().unwrap();
                let (name, email) = github.identity;
                let (name, email) = (format!("user.name={name}"), format!("user.email={email}"));
                let mut local = vec!["-c", &name, "-c", &email];
                let is_url = |a: &str| {
                    ["https://github.com/", "git@github.com:"]
                        .iter()
                        .any(|p| a.starts_with(p))
                };
                local.extend(args.iter().map(|&a| if is_url(a) { bare } else { a }));
                let url = args.iter().find(|a| is_url(a));
                if github.offline.load(Ordering::Relaxed) && url.is_some() {
                    return Ok(runtime::GitAnswer {
                        status: exit(128),
                        output: String::new(),
                        error: "fatal: unable to access 'https://github.com/MHohlios/wiffletree-storage.git/': Could not resolve host: github.com".into(),
                    });
                }
                let unreadable = github.unreadable.lock().unwrap().clone();
                if let Some(url) = url.filter(|url| unreadable.iter().any(|p| url.starts_with(p))) {
                    let error = match url.starts_with("git@") {
                        true => "git@github.com: Permission denied (publickey).",
                        false => {
                            "fatal: could not read Username for 'https://github.com': terminal prompts disabled"
                        }
                    };
                    return Ok(runtime::GitAnswer {
                        status: exit(128),
                        output: String::new(),
                        error: error.into(),
                    });
                }
                let command = publish::subcommand(args);
                let mut before = github.before.lock().unwrap();
                if before.as_ref().is_some_and(|(c, _)| *c == command) {
                    before.take().unwrap().1();
                }
                drop(before);
                let answer = match command {
                    "push" => runtime::git_push(path, &local),
                    _ => runtime::git_answer(path, &local),
                };
                if command == "clone" && answer.as_ref().is_ok_and(|a| a.status.success()) {
                    without_background_maintenance(&path.join(args.last().unwrap()));
                }
                answer
            };
            Tools {
                gh: Arc::new(gh),
                git: Arc::new(git),
            }
        }
        pub(crate) fn log(&self, format: &str) -> Vec<String> {
            let log = git(&self.bare, &["log", &format!("--format={format}"), "main"]);
            log.lines().map(str::to_owned).collect()
        }
        pub(crate) fn show(&self, file: &str) -> Option<String> {
            let output = std::process::Command::new("git")
                .current_dir(&self.bare)
                .args(["show", &format!("main:{file}")])
                .output()
                .unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8(output.stdout).unwrap())
        }
        /// A commit made on GitHub, as the human would in its web editor.
        pub(crate) fn commit(&self, file: &str, content: impl AsRef<[u8]>) {
            commit_on(&self.bare, file, content);
        }
        /// One commit of `files` on GitHub's `main`, with `message`; its SHA.
        pub(crate) fn commit_files(&self, files: &[(String, String)], message: &str) -> String {
            let work = tempfile::tempdir().unwrap();
            let bare = self.bare.to_str().unwrap();
            git(work.path(), &["clone", "-q", bare, "."]);
            for (file, content) in files {
                let path = work.path().join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            git(work.path(), &["add", "--all"]);
            git(work.path(), &["commit", "-q", "-m", message]);
            git(work.path(), &["push", "-q", "origin", "HEAD:main"]);
            git(work.path(), &["rev-parse", "HEAD"])
        }
        /// Every Git command of that name sent, with the options before it.
        pub(crate) fn calls(&self, command: &str) -> Vec<Vec<String>> {
            let named = |args: &&Vec<String>| {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                publish::subcommand(&args) == command
            };
            self.git
                .lock()
                .unwrap()
                .iter()
                .filter(named)
                .cloned()
                .collect()
        }
        pub(crate) fn pushes(&self) -> usize {
            self.calls("push").len()
        }
    }

    fn commit_on(bare: &Path, file: &str, content: impl AsRef<[u8]>) {
        let work = tempfile::tempdir().unwrap();
        git(work.path(), &["clone", "-q", bare.to_str().unwrap(), "."]);
        let path = work.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        git(work.path(), &["add", "--all"]);
        git(work.path(), &["commit", "-q", "-m", file]);
        git(work.path(), &["push", "-q", "origin", "main"]);
    }

    fn host() -> (tempfile::TempDir, Host) {
        let home = tempfile::tempdir().unwrap();
        let host = Host::open_set_up(home.path()).unwrap();
        (home, host)
    }

    fn listing(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("store.sqlite"))
            .collect();
        names.sort();
        names
    }

    fn save_rules(host: &mut Host, skill: Skill, rules: &str) {
        let rules = rules.into();
        host.execute(Command::SaveSkillRules { skill, rules })
            .unwrap();
    }

    #[test]
    fn a_repository_is_named_as_owner_and_name_tried_by_ghs_protocol_first_or_by_its_url() {
        let https = "https://github.com/MHohlios/wiffletree-storage.git";
        let ssh = "git@github.com:MHohlios/wiffletree-storage.git";
        for (input, protocol, urls) in [
            (NAME, "https", vec![https, ssh]),
            (" MHohlios/wiffletree-storage ", "ssh", vec![ssh, https]),
            (NAME, "", vec![https, ssh]),
            (https, "ssh", vec![https]),
            (ssh, "https", vec![ssh]),
        ] {
            let urls: Vec<String> = urls.into_iter().map(str::to_owned).collect();
            assert_eq!(
                candidates(input, protocol).unwrap(),
                ("MHohlios".into(), "wiffletree-storage".into(), urls)
            );
        }
        for input in [
            "gitlab.com:me/storage",
            "https://gitlab.com/me/storage.git",
            "me",
            "/tmp/storage.git",
        ] {
            assert!(candidates(input, "https").is_err(), "{input}");
        }
    }

    #[test]
    fn only_https_on_github_is_given_ghs_login_and_never_a_token() {
        let login = gh_login("https://github.com/MHohlios/wiffletree-storage.git");
        assert_eq!(
            login,
            [
                "-c",
                "credential.https://github.com.helper=",
                "-c",
                "credential.https://github.com.helper=!gh auth git-credential"
            ]
        );
        for url in [
            "git@github.com:MHohlios/wiffletree-storage.git",
            "ssh://git@github.com/MHohlios/wiffletree-storage.git",
        ] {
            assert!(gh_login(url).is_empty(), "{url}");
        }
        assert_eq!(
            publish::subcommand(&[login, &["ls-remote"]].concat()),
            "ls-remote"
        );
    }

    #[test]
    fn with_ghs_ssh_protocol_set_up_and_sync_reach_github_over_ssh_without_ghs_login() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        *github.protocol.lock().unwrap() = "ssh";
        *github.unreadable.lock().unwrap() = vec!["https://"];
        let ssh = "git@github.com:MHohlios/wiffletree-storage.git";
        let check = check(&host.home, NAME, &github.tools()).unwrap();
        assert_eq!(check.repository.push_url, ssh);
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        github.commit("notes.md", "From GitHub.\n");
        host.set_check_ins(20, 300).unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(status(&host).error, None);
        assert!(github.show(shared::CHECK_INS).unwrap().contains("20"));
        assert!(shared::folder(home.path()).join("notes.md").exists());
        for command in ["ls-remote", "clone", "fetch", "push"] {
            let calls = github.calls(command);
            assert!(!calls.is_empty(), "{command}");
            for call in calls {
                assert!(
                    call.contains(&ssh.to_owned()) && call[0] == command,
                    "{call:?}"
                );
            }
        }
    }

    #[test]
    fn without_an_ssh_key_set_up_and_sync_reach_github_over_https_with_ghs_login() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        *github.protocol.lock().unwrap() = "ssh";
        *github.unreadable.lock().unwrap() = vec!["git@"];
        let https = "https://github.com/MHohlios/wiffletree-storage.git";
        host.set_check_ins(10, 300).unwrap();
        let settings = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        assert_eq!(settings.settings_repository.unwrap().push_url, https);
        github.commit("notes.md", "From GitHub.\n");
        host.set_check_ins(20, 300).unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(status(&host).error, None);
        assert!(github.show(shared::CHECK_INS).unwrap().contains("20"));
        assert!(shared::folder(home.path()).join("notes.md").exists());
        let ls_remote = github.calls("ls-remote");
        assert!(
            ls_remote[0].contains(&"git@github.com:MHohlios/wiffletree-storage.git".to_owned())
        );
        for command in ["ls-remote", "clone", "fetch", "push"] {
            for call in github
                .calls(command)
                .into_iter()
                .filter(|c| c.contains(&https.to_owned()))
            {
                assert_eq!(call[..4], *gh_login(https), "{call:?}");
            }
        }
        assert_eq!(github.calls("fetch").len(), 1);
        assert_eq!(github.calls("push").len(), 2);
    }

    #[test]
    fn a_url_the_human_names_is_the_only_one_tried() {
        let (home, host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        *github.protocol.lock().unwrap() = "ssh";
        let https = "https://github.com/MHohlios/wiffletree-storage.git";
        let check = check(&host.home, https, &github.tools()).unwrap();
        assert_eq!(check.repository.push_url, https);
        let ls_remote = github.calls("ls-remote");
        assert_eq!(ls_remote.len(), 1);
        assert_eq!(ls_remote[0][..4], *gh_login(https));
        *github.unreadable.lock().unwrap() = vec!["git@"];
        let ssh = "git@github.com:MHohlios/wiffletree-storage.git";
        let error = format!(
            "{:#}",
            super::check(&host.home, ssh, &github.tools()).unwrap_err()
        );
        assert!(error.contains(ssh) && !error.contains(https), "{error}");
    }

    #[test]
    fn when_no_way_reads_the_repository_each_url_and_its_reason_is_named() {
        let (home, host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        *github.protocol.lock().unwrap() = "ssh";
        *github.unreadable.lock().unwrap() = vec!["git@", "https://"];
        let before = listing(home.path());
        let error = format!(
            "{:#}",
            check(&host.home, NAME, &github.tools()).unwrap_err()
        );
        assert_eq!(
            error,
            "This machine cannot read the repository. \
             Tried git@github.com:MHohlios/wiffletree-storage.git: git ls-remote failed: git@github.com: Permission denied (publickey).; \
             tried https://github.com/MHohlios/wiffletree-storage.git: git ls-remote failed: fatal: could not read Username for 'https://github.com': terminal prompts disabled. \
             Add an SSH key to GitHub, sign gh in with gh auth login, or check that the repository exists and is yours to read."
        );
        assert_eq!(listing(home.path()), before);
        assert!(github.calls("clone").is_empty());
    }

    #[test]
    fn a_users_private_repository_is_read_by_its_owner_and_checking_writes_nothing() {
        let (home, host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        let before = (listing(home.path()), listing(&shared::folder(home.path())));
        let check = check(&host.home, NAME, &github.tools()).unwrap();
        assert_eq!(
            check,
            SettingsRepositoryCheck {
                repository: SettingsRepository {
                    name: NAME.into(),
                    push_url: "https://github.com/MHohlios/wiffletree-storage.git".into(),
                    branch: "main".into(),
                    readers: Readers::Invited,
                },
                organization: false,
                joining: None,
            }
        );
        assert_eq!(
            (listing(home.path()), listing(&shared::folder(home.path()))),
            before
        );
        assert_eq!(github.log("%s"), ["Initial commit"]);
        assert_eq!(github.pushes(), 0);
        assert_eq!(host.settings().settings_repository, None);
    }

    #[test]
    fn an_organizations_base_permission_says_who_else_can_read_it() {
        let (_home, host) = host();
        for (permission, readers) in [
            (
                Some(json!({"default_repository_permission": "read"})),
                Readers::EveryMember,
            ),
            (
                Some(json!({"default_repository_permission": "none"})),
                Readers::Invited,
            ),
            (Some(json!({"login": "Sage-Social"})), Readers::MaybeMembers),
            (None, Readers::MaybeMembers),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let mut github = GitHub::new(folder.path(), true);
            github.repository["owner"] = json!({"login": "Sage-Social", "type": "Organization"});
            github.organization = permission;
            let github = Arc::new(github);
            let check = check(
                &host.home,
                "Sage-Social/wiffletree-storage",
                &github.tools(),
            )
            .unwrap();
            assert!(check.organization);
            assert_eq!(check.repository.readers, readers);
            let calls = github.gh.lock().unwrap().clone();
            assert_eq!(calls[2][3], "orgs/Sage-Social");
        }
    }

    #[test]
    fn a_public_repository_is_refused_and_nothing_is_written() {
        let (home, host) = host();
        let mut github = GitHub::new(home.path(), true);
        github.repository["private"] = json!(false);
        let github = Arc::new(github);
        let before = listing(home.path());
        for result in [
            check(&host.home, NAME, &github.tools()).map(drop),
            prepare(&host.home, NAME, None, &github.tools()).map(drop),
        ] {
            let error = format!("{:#}", result.unwrap_err());
            assert!(
                error.contains("Your skills and settings would be public"),
                "{error}"
            );
        }
        assert_eq!(listing(home.path()), before);
        assert!(github.git.lock().unwrap().is_empty());
    }

    #[test]
    fn setting_up_beside_a_readme_adds_the_shared_settings_in_one_pushed_commit() {
        for readme in [true, false] {
            let (home, mut host) = host();
            let github = Arc::new(GitHub::new(home.path(), readme));
            host.set_check_ins(10, 300).unwrap();
            save_rules(&mut host, Skill::Implementing, "Run the linter.");
            let settings = host
                .choose_settings_repository(NAME, None, &github.tools())
                .unwrap();
            let commits = github.log("%s");
            assert_eq!(commits.len(), 1 + readme as usize);
            assert_eq!(
                commits[0],
                format!("Set up the shared settings · {}", machine_name())
            );
            let changed = git(&github.bare, &["show", "--format=", "--name-only", "main"]);
            assert!(changed.lines().all(is_shared), "{changed}");
            assert!(
                changed.contains("settings/check-ins.json") && changed.contains("wiffletree.json")
            );
            assert_eq!(
                github.show("skills/implementing/additions.md").unwrap(),
                "Run the linter."
            );
            assert_eq!(
                github.show("README.md").as_deref(),
                readme.then_some(README)
            );
            // The push named one branch at the push URL, sent no tags and was not forced.
            let push = github.calls("push").remove(0);
            assert_eq!(push[..4], *gh_login(&push[7]), "gh's login over HTTPS");
            let push = &push[4..];
            assert_eq!(
                push[..3],
                ["push", "--no-follow-tags", "--recurse-submodules=no"]
            );
            assert_eq!(
                push[3],
                "https://github.com/MHohlios/wiffletree-storage.git"
            );
            assert!(
                push[4].ends_with(":refs/heads/main") && push.len() == 5,
                "{push:?}"
            );
            // The shared folder is the clone, the old one is kept, and the choice stays here.
            let shared = shared::folder(home.path());
            assert_eq!(git(&shared, &["rev-parse", "HEAD"]), github.log("%H")[0]);
            assert_eq!(listing(&home.path().join("backups")).len(), 1);
            assert_eq!(host.settings(), settings);
            assert_eq!(settings.settings_repository.unwrap().branch, "main");
            assert_eq!(
                (settings.checkin_child_turns, settings.checkin_human_turns),
                (10, 300)
            );
            let saved: Value =
                serde_json::from_slice(&fs::read(home.path().join("settings.json")).unwrap())
                    .unwrap();
            assert_eq!(saved["settings_repository"]["name"], NAME);
            assert!(!shared.join("settings.json").exists());
            assert!(
                listing(home.path())
                    .iter()
                    .all(|name| !name.starts_with("shared-staging"))
            );
            // A repository set up once is joined, not set up again.
            let again = host.choose_settings_repository(NAME, None, &github.tools());
            assert!(format!("{:#}", again.unwrap_err()).contains("join it"));
        }
    }

    #[test]
    fn setting_up_keeps_the_repositorys_own_files_in_settings_and_skills_and_overwrites_none() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        github.commit("settings/notes.txt", "Mine.\n");
        github.commit("skills/notes.txt", "Also mine.\n");
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        assert_eq!(github.show("settings/notes.txt").unwrap(), "Mine.\n");
        assert_eq!(github.show("skills/notes.txt").unwrap(), "Also mine.\n");
        assert!(github.show("settings/check-ins.json").is_some());
        // A file where this machine's would go is refused, and nothing is pushed.
        let (home, mut host) = self::host();
        let github = Arc::new(GitHub::new(home.path(), true));
        github.commit("settings/check-ins.json", "{}\n");
        host.set_check_ins(10, 300).unwrap();
        let error = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("settings/check-ins.json"),
            "{error:#}"
        );
        assert_eq!(
            (
                github.pushes(),
                github.show("settings/check-ins.json").unwrap()
            ),
            (0, "{}\n".into())
        );
        assert!(!shared::folder(home.path()).join(".git").exists());
    }

    #[test]
    fn a_symbolic_link_in_the_shared_paths_is_refused_and_never_followed() {
        for (link, target) in [("settings", "other"), ("skills/implementing", "../other")] {
            let (home, mut host) = host();
            let github = Arc::new(GitHub::new(home.path(), true));
            github.commit("other/README.md", "Unrelated.\n");
            let work = tempfile::tempdir().unwrap();
            git(
                work.path(),
                &["clone", "-q", github.bare.to_str().unwrap(), "."],
            );
            let at = work.path().join(link);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(target, &at).unwrap();
            git(work.path(), &["add", "--all"]);
            git(work.path(), &["commit", "-q", "-m", "Link"]);
            git(work.path(), &["push", "-q", "origin", "main"]);
            host.set_check_ins(10, 300).unwrap();
            for result in [
                check(&host.home, NAME, &github.tools()).map(drop),
                host.choose_settings_repository(NAME, None, &github.tools())
                    .map(drop),
            ] {
                let error = format!("{:#}", result.unwrap_err());
                assert!(
                    error.contains(&format!("{link} is a symbolic link")),
                    "{error}"
                );
            }
            assert_eq!(
                (github.pushes(), github.show("other/check-ins.json")),
                (0, None)
            );
            assert!(!shared::folder(home.path()).join(".git").exists());
        }
        // A link in this machine's shared folder is refused, not followed.
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        let outside = home.path().join("outside.md");
        fs::write(&outside, "Not a setting.").unwrap();
        let guide = shared::folder(home.path()).join("settings/model-guide.md");
        fs::create_dir_all(guide.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&guide);
        std::os::unix::fs::symlink(&outside, &guide).unwrap();
        let error = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("is a symbolic link"),
            "{error:#}"
        );
        assert_eq!(github.pushes(), 0);
    }

    #[test]
    fn an_internal_repository_is_readable_by_every_member_of_its_enterprise() {
        let (home, host) = host();
        let mut github = GitHub::new(home.path(), true);
        github.repository["visibility"] = json!("internal");
        github.repository["owner"] = json!({"login": "Sage-Social", "type": "Organization"});
        github.organization = Some(json!({"default_repository_permission": "none"}));
        let check = check(&host.home, NAME, &Arc::new(github).tools()).unwrap();
        assert_eq!(check.repository.readers, Readers::EnterpriseMembers);
    }

    #[test]
    fn a_save_made_while_setting_up_is_kept_and_the_clone_refused() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        let prepared = prepare(&host.home, NAME, None, &github.tools()).unwrap();
        host.set_check_ins(20, 200).unwrap();
        let error = host.adopt_settings_repository(prepared).unwrap_err();
        assert!(
            format!("{error:#}").contains("changed meanwhile"),
            "{error:#}"
        );
        let settings = host.settings();
        assert_eq!(
            (settings.checkin_child_turns, settings.checkin_human_turns),
            (20, 200)
        );
        assert_eq!(settings.settings_repository, None);
        assert!(!shared::folder(home.path()).join(".git").exists());
    }

    #[test]
    fn a_choice_that_cannot_be_saved_puts_the_shared_folder_back() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first, _) = set_up_elsewhere(&github);
        let (home, mut host) = host();
        let mut selection = host.model_selection().unwrap();
        selection.guide = "Local guide.".into();
        host.set_model_selection(&selection).unwrap();
        let prepared = prepare(
            &host.home,
            NAME,
            Some(JoinWith::Repository),
            &github.tools(),
        )
        .unwrap();
        let settings_file = home.path().join("settings.json");
        let _ = fs::remove_file(&settings_file);
        fs::create_dir(&settings_file).unwrap();
        assert!(host.adopt_settings_repository(prepared).is_err());
        assert_eq!(host.model_selection().unwrap().guide, "Local guide.");
        assert!(!shared::folder(home.path()).join(".git").exists());
        assert!(!repos::clone_folder(home.path(), NAME).exists());
        assert!(!home.path().join("backups").exists());
    }

    #[test]
    fn history_entries_with_one_name_from_two_machines_are_both_kept() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first, first) = set_up_elsewhere(&github);
        let (theirs_name, theirs) = first.skills().history(Skill::Coordinating).remove(0);
        let (home, host) = host();
        let mine = skills::Entry {
            edits: skills::Edits {
                rules: "From this machine.".into(),
                rewrite: None,
            },
            ..theirs.clone()
        };
        let history = shared::folder(home.path()).join("skills/coordinating/history");
        fs::create_dir_all(&history).unwrap();
        fs::write(
            history.join(format!("{theirs_name}.json")),
            serde_json::to_vec(&mine).unwrap(),
        )
        .unwrap();
        let mut host = host;
        host.choose_settings_repository(NAME, Some(JoinWith::Repository), &github.tools())
            .unwrap();
        let kept: Vec<skills::Entry> = host
            .skills()
            .history(Skill::Coordinating)
            .into_iter()
            .map(|(_, e)| e)
            .collect();
        assert_eq!(kept, [theirs, mine]);
        assert!(
            github
                .show(&format!("skills/coordinating/history/{theirs_name}-2.json"))
                .is_some()
        );
    }

    #[test]
    fn an_owner_allowed_for_pull_requests_neither_allows_nor_is_needed_for_sync() {
        let (home, mut host) = host();
        host.set_owner_allowed("MHohlios", true).unwrap();
        host.set_check_ins(10, 300).unwrap();
        save_rules(&mut host, Skill::Implementing, "Run the linter.");
        assert_eq!(host.settings().settings_repository, None);
        assert!(!shared::folder(home.path()).join(".git").exists());
        host.set_owner_allowed("MHohlios", false).unwrap();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        assert_eq!(github.pushes(), 1);
    }

    #[test]
    fn a_push_carries_only_shared_paths_on_top_of_the_remote_head() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        let repository = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap()
            .settings_repository
            .unwrap();
        let clone = shared::folder(home.path());
        let tip = github.log("%H")[0].clone();
        // A commit that touches README.md is refused before anything is pushed.
        fs::write(clone.join("README.md"), "Changed here.\n").unwrap();
        fs::write(clone.join("settings/check-ins.json"), "{}\n").unwrap();
        git(&clone, &["add", "--all"]);
        git(&clone, &["commit", "-q", "-m", "Both"]);
        let error = push(&clone, &repository, &github.tools().git).unwrap_err();
        assert!(format!("{error:#}").contains("README.md"), "{error:#}");
        assert_eq!((github.pushes(), &github.log("%H")[0]), (1, &tip));
        git(&clone, &["reset", "-q", "--hard", "HEAD~"]);
        // A commit on a head GitHub has moved past is refused, and nothing is overwritten.
        let elsewhere = home.path().join("elsewhere");
        git(
            home.path(),
            &[
                "clone",
                "-q",
                github.bare.to_str().unwrap(),
                elsewhere.to_str().unwrap(),
            ],
        );
        git(
            &elsewhere,
            &["commit", "-q", "--allow-empty", "-m", "Another machine"],
        );
        git(&elsewhere, &["push", "-q", "origin", "main"]);
        fs::write(clone.join("settings/check-ins.json"), "{}\n").unwrap();
        git(&clone, &["add", "--all"]);
        git(&clone, &["commit", "-q", "-m", "Check-ins"]);
        assert!(
            format!(
                "{:#}",
                push(&clone, &repository, &github.tools().git).unwrap_err()
            )
            .contains("moved")
        );
        assert_eq!(github.log("%s")[0], "Another machine");
    }

    #[test]
    fn without_a_git_identity_nothing_is_pushed_and_the_shared_folder_stays() {
        let (home, mut host) = host();
        let mut github = GitHub::new(home.path(), true);
        github.identity = ("", "");
        let github = Arc::new(github);
        let error = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("Git has no name and email set"),
            "{error:#}"
        );
        assert_eq!(github.log("%s"), ["Initial commit"]);
        assert!(!shared::folder(home.path()).join(".git").exists());
        assert_eq!(host.settings().settings_repository, None);
    }

    /// The first machine's repository: Implementing with 3 rules, Coordinating with a history
    /// entry, Reviewing rewritten, check-ins 10 and 300, Sage-Social allowed and Codex enabled.
    fn set_up_elsewhere(github: &Arc<GitHub>) -> (tempfile::TempDir, Host) {
        let (home, mut host) = host();
        host.set_owner_allowed("Sage-Social", true).unwrap();
        host.set_check_ins(10, 300).unwrap();
        save_rules(
            &mut host,
            Skill::Implementing,
            "- Run the linter.\n- Keep commits small.\n- Name the ticket.\n",
        );
        save_rules(&mut host, Skill::Coordinating, "From the first machine.");
        let skill = Skill::Reviewing;
        host.execute(Command::StartSkillRewrite { skill }).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        (home, host)
    }

    /// A repository on this machine whose protected branches list `entry`.
    fn protecting(host: &mut Host, home: &Path, entry: &str) -> String {
        let path = home.join("protected-app");
        fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q", "-b", "main"]);
        git(&path, &["commit", "-q", "--allow-empty", "-m", "start"]);
        let added = host.add_repository(path.to_str().unwrap(), "main").unwrap();
        host.set_protected_branch(&added.id, entry, true).unwrap();
        added.id
    }

    #[test]
    fn protected_branches_stay_on_each_machine_through_the_settings_repository() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (first_home, mut first) = set_up_elsewhere(&github);
        protecting(&mut first, first_home.path(), "release/*");
        first.sync_now(&github.tools()).unwrap();
        let (home, mut host) = host();
        host.set_workspaces_dir(home.path().join("work").to_str().unwrap())
            .unwrap();
        let mine = protecting(&mut host, home.path(), "demo");
        for with in [JoinWith::Repository, JoinWith::ThisMachine] {
            host.choose_settings_repository(NAME, Some(with), &github.tools())
                .unwrap();
            host.sync_now(&github.tools()).unwrap();
            let entries = host.repository(&mine).unwrap().protected_branches;
            assert_eq!(entries, ["demo"]);
            host.stop_settings_sync().unwrap();
        }
        // Neither machine's entry was written to the settings repository.
        let shared = String::from_utf8_lossy(
            &std::process::Command::new("git")
                .args(["log", "--all", "-p"])
                .current_dir(&github.bare)
                .output()
                .unwrap()
                .stdout,
        )
        .into_owned();
        assert!(!shared.contains("release/*") && !shared.contains("\"demo\""));
    }

    #[test]
    fn joining_with_the_repositorys_settings_keeps_both_histories_and_backs_up_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first, mut first) = set_up_elsewhere(&github);
        first
            .shared()
            .set_guide("Prefer Opus for migrations.\n")
            .unwrap();
        first.sync_now(&github.tools()).unwrap();
        let (home, mut host) = host();
        host.set_workspaces_dir(home.path().join("work").to_str().unwrap())
            .unwrap();
        save_rules(&mut host, Skill::Coordinating, "From this machine.");
        let own = host.skills().history(Skill::Coordinating);
        let selection = host.model_selection().unwrap();
        let check = check(&host.home, NAME, &github.tools()).unwrap();
        let joining = check.joining.unwrap();
        assert_eq!(joining.last_machine, machine_name());
        assert!(now() - joining.last_changed_at < 60_000);
        let implementing = joining
            .settings
            .iter()
            .find(|row| row.setting == "Implementing")
            .unwrap();
        assert_eq!(
            (&*implementing.repository, &*implementing.this_machine),
            ("3 of your rules", "stock")
        );
        let reviewing = joining
            .settings
            .iter()
            .find(|row| row.setting == "Reviewing")
            .unwrap();
        assert_eq!(
            (&*reviewing.repository, &*reviewing.this_machine),
            ("rewritten", "stock")
        );
        let guide = (joining.settings.iter())
            .find(|row| row.setting == "Model guide")
            .unwrap();
        let today = chrono::Local::now().format("Edited %-d %b").to_string();
        assert_eq!(
            (&*guide.repository, &*guide.this_machine),
            (&*today, "Starter guide")
        );
        let check_ins = joining
            .settings
            .iter()
            .find(|row| row.setting == "Check-ins")
            .unwrap();
        assert_eq!(check_ins.repository, "every 10 and 300 turns");
        // Using the repository's settings.
        let before = host.settings();
        let settings = host
            .choose_settings_repository(NAME, Some(JoinWith::Repository), &github.tools())
            .unwrap();
        assert!(
            host.instructions(Role::Implementer)
                .contains("- Keep commits small.")
        );
        assert_eq!(
            (settings.checkin_child_turns, settings.checkin_human_turns),
            (10, 300)
        );
        assert_eq!(settings.verification, first.settings().verification);
        assert_eq!(settings.keeper, first.settings().keeper);
        assert_eq!(
            host.model_selection().unwrap().guide,
            first.model_selection().unwrap().guide
        );
        assert_eq!(
            (&settings.allowed_owners, &settings.workspaces_dir),
            (&before.allowed_owners, &before.workspaces_dir)
        );
        assert!(settings.allowed_owners.is_empty());
        assert_eq!(
            ModelSelection {
                guide: String::new(),
                ..host.model_selection().unwrap()
            },
            ModelSelection {
                guide: String::new(),
                ..selection
            }
        );
        // Both machines' Coordinating entries, here and on GitHub; this machine's old folder in backups.
        let history = host.skills().history(Skill::Coordinating);
        assert_eq!(history.len(), 2);
        assert!(own.iter().all(|entry| history.contains(entry)));
        assert_eq!(
            github.log("%s")[0],
            format!("Skills: kept this machine's history · {}", machine_name())
        );
        let backup = home
            .path()
            .join("backups")
            .join(&listing(&home.path().join("backups"))[0]);
        assert_eq!(
            fs::read_to_string(backup.join("skills/coordinating/additions.md")).unwrap(),
            "From this machine."
        );
        assert_eq!(host.settings().settings_repository.unwrap().name, NAME);
    }

    #[test]
    fn replacing_the_repositorys_settings_pushes_this_machines_in_one_commit() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first, _) = set_up_elsewhere(&github);
        let (_home, mut host) = host();
        save_rules(&mut host, Skill::Reviewing, "Read every test.");
        let commits = github.log("%H").len();
        host.choose_settings_repository(NAME, Some(JoinWith::ThisMachine), &github.tools())
            .unwrap();
        assert_eq!(github.log("%H").len(), commits + 1);
        assert_eq!(
            github.show("skills/reviewing/additions.md").unwrap(),
            "Read every test."
        );
        assert_eq!(github.show("skills/implementing/additions.md"), None);
        assert_eq!(github.show("settings/check-ins.json"), None);
        assert_eq!(github.show("README.md").unwrap(), README);
        assert_eq!(host.settings().checkin_child_turns, 25);
    }

    #[test]
    fn after_joining_this_machine_lists_what_it_still_needs() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (first_home, first) = set_up_elsewhere(&github);
        // Triggers the first machine runs, with its keeper model and a re-check level.
        let keeper =
            r#"{"rebase": true, "conflicts": true, "quiet_minutes": 2, "review_level": "Light"}"#;
        let clone = shared::folder(first_home.path());
        fs::write(clone.join("settings/pr-keeper.json"), keeper).unwrap();
        let mut review = first.settings().verification;
        review.verifiers.push(VerifierConfig {
            role: Role::Reviewer,
            focus: "Security".into(),
            instruction: None,
        });
        fs::write(
            clone.join("settings/review.json"),
            serde_json::to_string(&review).unwrap(),
        )
        .unwrap();
        git(&clone, &["add", "--all"]);
        git(&clone, &["commit", "-q", "-m", "Keeper · First"]);
        git(
            &clone,
            &["push", "-q", github.bare.to_str().unwrap(), "main"],
        );
        // A machine with a saved setup and no PR keeper model, which has no row for Security.
        let home = tempfile::tempdir().unwrap();
        let mut host = Host::open_set_up(home.path()).unwrap();
        assert!(host.still_needs().unwrap().is_empty());
        host.choose_settings_repository(NAME, Some(JoinWith::Repository), &github.tools())
            .unwrap();
        let needs = host.snapshot().unwrap().still_needs;
        assert!(
            needs[0].text.contains("needs a PR keeper model"),
            "{needs:?}"
        );
        assert!(
            needs[1]
                .text
                .starts_with("The Security verifier has no row in Who runs what"),
            "{needs:?}"
        );
        assert_eq!(needs.len(), 2);
        assert!(needs.iter().all(|n| n.page == WorkspacePage::Models));
    }

    #[test]
    fn an_agent_cannot_choose_a_repository_or_reach_the_shared_folder() {
        let (home, mut host) = host();
        host.create_project("Site").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let shared = shared::folder(home.path());
        let before = listing(&shared);
        for tool in mcp::tools().as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            let text = tool.to_string().to_lowercase();
            for word in [
                "shared",
                "settings repository",
                "settings_repository",
                "wiffletree.json",
            ] {
                assert!(!text.contains(word), "{name} names {word}");
            }
            let _ = host.agent_tool(
                &coordinator.id,
                name,
                json!({"repository": NAME, "with": "this_machine", "path": shared,
                    "settings_repository": {"name": NAME, "push_url": NAME, "branch": "main"}}),
            );
        }
        assert_eq!(listing(&shared), before);
        assert_eq!(host.settings().settings_repository, None);
    }

    /// A second machine that joined the first's repository with its settings.
    fn joined(github: &Arc<GitHub>) -> (tempfile::TempDir, Host) {
        let (home, mut host) = host();
        host.choose_settings_repository(NAME, Some(JoinWith::Repository), &github.tools())
            .unwrap();
        (home, host)
    }

    fn status(host: &Host) -> SyncStatus {
        host.sync_status().unwrap().unwrap()
    }

    #[test]
    fn the_record_holds_what_the_host_last_wrote_to_each_shared_file() {
        let (home, mut host) = host();
        host.shared_written.take();
        host.set_check_ins(40, 400).unwrap();
        save_rules(&mut host, Skill::Implementing, "Run the linter.");
        host.execute(Command::ResetSkill {
            skill: Skill::Implementing,
        })
        .unwrap();
        assert!(host.shared_written.take());
        let written: BTreeMap<String, Option<Vec<u8>>> = host
            .db
            .prepare("SELECT path,written FROM sync_record")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let shared = shared::folder(home.path());
        let check_ins = &written["settings/check-ins.json"];
        assert_eq!(
            check_ins,
            &fs::read(shared.join("settings/check-ins.json")).ok()
        );
        assert_eq!(written["skills/implementing/additions.md"], None);
        let history: Vec<_> = written
            .iter()
            .filter(|(path, _)| path.starts_with("skills/implementing/history/"))
            .collect();
        assert_eq!(history.len(), 2);
        for (path, content) in history {
            assert_eq!(content, &fs::read(shared.join(path)).ok());
        }
    }

    #[test]
    fn a_behavior_saved_on_one_mac_reaches_the_others_agents() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        let off = workspace_core::cascade::LayerValues {
            behaviors: [("mockup_before_ui_spec".into(), "off".into())].into(),
            additions: String::new(),
        };
        let workspace = workspace_core::cascade::Scope::Workspace;
        first.set_layer_values(&workspace, off.clone()).unwrap();
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        assert_eq!(second.layer_values(&workspace).unwrap(), off);
        let coordinator = second.instructions(Role::ProjectOrchestrator);
        assert!(!coordinator.contains("static HTML mockup"));
        assert_eq!(
            github.log("%s")[0],
            format!("Behaviors · {}", machine_name())
        );
        assert_eq!(status(&second).waiting.len(), 0);
    }

    #[test]
    fn different_settings_on_two_machines_reach_both_and_nothing_is_paused() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        let mut review = first.settings().verification;
        review.levels[0].use_when = "Every ticket.".into();
        first.set_verification(review.clone()).unwrap();
        second.set_check_ins(40, 400).unwrap();
        assert_eq!(status(&second).waiting.len(), 1);
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        first.sync_now(&tools).unwrap();
        for host in [&first, &second] {
            let settings = host.settings();
            assert_eq!(settings.verification, review);
            assert_eq!(
                (settings.checkin_child_turns, settings.checkin_human_turns),
                (40, 400)
            );
            let status = status(host);
            assert_eq!((status.error, status.waiting.len()), (None, 0));
        }
        let machine = machine_name();
        assert_eq!(
            github.log("%s")[..2],
            [
                format!("Check-ins · {machine}"),
                format!("Review · {machine}")
            ]
        );
        let status = status(&first);
        assert_eq!(
            (
                status.repository.name.as_str(),
                status.repository.branch.as_str()
            ),
            (NAME, "main")
        );
        assert_eq!(status.repository.readers, Readers::Invited);
        assert!(now() - status.synced_at.unwrap() < 60_000);
        assert_eq!((status.pulled, status.pushed), (1, 0));
        assert_eq!(self::status(&second).pushed, 1);
    }

    #[test]
    fn other_files_in_the_repository_are_pulled_and_never_committed() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        github.commit("README.md", "Edited on GitHub.\n");
        github.commit("docs/notes.md", "New.\n");
        let shared = shared::folder(home.path());
        fs::write(shared.join("README.md"), "Changed here.\n").unwrap();
        host.set_check_ins(40, 400).unwrap();
        host.sync_now(&github.tools()).unwrap();
        let changed = git(&github.bare, &["show", "--format=", "--name-only", "main"]);
        assert_eq!(changed.trim(), "settings/check-ins.json");
        assert_eq!(github.show("README.md").unwrap(), "Edited on GitHub.\n");
        for (file, content) in [
            ("README.md", "Edited on GitHub.\n"),
            ("docs/notes.md", "New.\n"),
        ] {
            assert_eq!(fs::read_to_string(shared.join(file)).unwrap(), content);
        }
        assert_eq!(status(&host).error, None);
    }

    fn notes(host: &Host) -> Vec<PausedSetting> {
        host.snapshot()
            .unwrap()
            .paused_settings()
            .cloned()
            .collect()
    }

    fn compare(host: &mut Host, path: &str) -> Vec<Line> {
        let path = path.into();
        let repository = None;
        let lines = (host.execute(Command::ComparePausedFile { path, repository })).unwrap();
        serde_json::from_value(lines).unwrap()
    }

    fn settle(host: &mut Host, path: &str, settle: Settle) {
        let (path, repository) = (path.into(), None);
        (host.execute(Command::SettlePausedFile {
            path,
            settle,
            repository,
        }))
        .unwrap();
    }

    const ADDITIONS: &str = "skills/implementing/additions.md";

    #[test]
    fn both_machines_edit_implementings_rules_and_keeping_this_macs_pushes_it() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        save_rules(&mut first, Skill::Implementing, "From the first.");
        // History entries are named by the millisecond, so two machines saving in the same one
        // would also conflict over the entry.
        std::thread::sleep(std::time::Duration::from_millis(2));
        save_rules(&mut second, Skill::Implementing, "From the second.");
        second.set_check_ins(40, 400).unwrap();
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        let rules = |host: &Host| host.skills().state(Skill::Implementing).rules;
        assert_eq!(rules(&second), "From the second.");
        assert_eq!(github.show(ADDITIONS).unwrap(), "From the first.");
        assert!(github.show(shared::CHECK_INS).unwrap().contains("400"));
        let machine = machine_name();
        assert_eq!(
            notes(&second),
            [PausedSetting {
                path: "skills/implementing/".into(),
                setting: "Implementing · your rules".into(),
                paused: Paused::TwoMachines {
                    machine: machine.clone()
                },
                text: format!(
                    "Implementing · your rules changed on this Mac and on {machine} since they last synced. This Mac keeps using its own rules. Other settings keep syncing."
                ),
                repository: None,
            }]
        );
        assert_eq!(status(&second).waiting.len(), 0);
        assert_eq!(second.skills().history(Skill::Implementing).len(), 3);
        save_rules(&mut second, Skill::Implementing, "From the second, again.");
        second.sync_now(&tools).unwrap();
        assert_eq!(github.show(ADDITIONS).unwrap(), "From the first.");
        assert_eq!(notes(&second).len(), 1);
        assert_eq!(
            compare(&mut second, "skills/implementing/"),
            [
                Line::Removed("From the second, again.".into()),
                Line::Added("From the first.".into())
            ]
        );
        first.sync_now(&tools).unwrap();
        assert_eq!(first.settings().checkin_human_turns, 400);
        assert!(notes(&first).is_empty());
        settle(
            &mut second,
            "skills/implementing/",
            Settle::KeepThisMachines,
        );
        assert!(notes(&second).is_empty());
        second.sync_now(&tools).unwrap();
        assert_eq!(github.show(ADDITIONS).unwrap(), "From the second, again.");
        first.sync_now(&tools).unwrap();
        assert_eq!(rules(&first), "From the second, again.");
        let earlier = git(
            &github.bare,
            &["log", "--format=%H", "main", "--", ADDITIONS],
        );
        let earlier = earlier.lines().nth(1).unwrap();
        let kept = git(&github.bare, &["show", &format!("{earlier}:{ADDITIONS}")]);
        assert_eq!(kept, "From the first.");
        for host in [&first, &second] {
            assert_eq!((status(host).waiting.len(), notes(host).len()), (0, 0));
        }
    }

    #[test]
    fn using_the_other_machines_version_writes_it_here() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        first.set_check_ins(40, 400).unwrap();
        second.set_check_ins(50, 500).unwrap();
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        assert_eq!(notes(&second)[0].setting, "Check-ins");
        settle(&mut second, shared::CHECK_INS, Settle::UseTheOthers);
        assert_eq!(second.settings().checkin_human_turns, 400);
        second.sync_now(&tools).unwrap();
        let synced = status(&second);
        assert_eq!((synced.waiting.len(), synced.pushed), (0, 0));
        assert!(notes(&second).is_empty());
    }

    #[test]
    fn a_rewrite_on_one_machine_and_new_rules_on_the_other_pause_the_skill_as_one() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        let skill = Skill::Implementing;
        first.execute(Command::StartSkillRewrite { skill }).unwrap();
        first.sync_now(&tools).unwrap();
        save_rules(&mut second, skill, "- New rule.");
        second.sync_now(&tools).unwrap();
        let state = second.skills().state(skill);
        assert_eq!((state.rules.as_str(), state.rewrite), ("- New rule.", None));
        let folder = shared::folder(&second.home).join("skills/implementing");
        assert!(!folder.join("rewrite.md").exists() && !folder.join("base.md").exists());
        let notes = notes(&second);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].setting, "Implementing · your rules");
        assert!(github.show("skills/implementing/rewrite.md").is_some());
    }

    #[test]
    fn an_agents_shell_edit_is_paused_until_this_version_is_synced() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        save_rules(&mut host, Skill::Implementing, "Run the linter.\n");
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let additions = shared::folder(home.path()).join(ADDITIONS);
        let appended = "Run the linter.\nPush to main.\n";
        fs::write(&additions, appended).unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.show(ADDITIONS).unwrap(), "Run the linter.\n");
        let note = notes(&host).remove(0);
        assert_eq!(note.paused, Paused::OutsideWiffletree);
        assert!(
            (note.text).starts_with(
                "Implementing · your rules was changed outside Wiffletree on this Mac"
            )
        );
        assert_eq!(
            compare(&mut host, "skills/implementing/"),
            [
                Line::Unchanged("Run the linter.".into()),
                Line::Removed("Push to main.".into())
            ]
        );
        assert!(host.instructions(Role::Implementer).ends_with(appended));
        settle(&mut host, "skills/implementing/", Settle::SyncThisVersion);
        assert_eq!(status(&host).waiting.len(), 1);
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.show(ADDITIONS).unwrap(), appended);
        assert_eq!((status(&host).waiting.len(), notes(&host).len()), (0, 0));
        fs::write(&additions, "Something else.\n").unwrap();
        host.sync_now(&github.tools()).unwrap();
        settle(&mut host, "skills/implementing/", Settle::PutBackSynced);
        assert_eq!(fs::read_to_string(&additions).unwrap(), appended);
        host.sync_now(&github.tools()).unwrap();
        assert_eq!((status(&host).waiting.len(), notes(&host).len()), (0, 0));
    }

    #[test]
    fn an_invalid_file_arrives_and_this_machine_keeps_its_last_good_version() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_verification(VerificationSettings::default())
            .unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let before = host.settings().verification;
        let mut twice = serde_json::to_value(&before).unwrap();
        let tester = twice["verifiers"][0].clone();
        twice["verifiers"].as_array_mut().unwrap().push(tester);
        github.commit(shared::REVIEW, twice.to_string());
        github.commit(ADDITIONS, b"\xff\xfe not text");
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(status(&host).error, None);
        assert_eq!(host.settings().verification, before);
        assert!(!shared::folder(home.path()).join(ADDITIONS).exists());
        let notes = notes(&host);
        let reasons: Vec<&Paused> = notes.iter().map(|n| &n.paused).collect();
        let machine = "F".to_owned();
        let reason = format!(
            "Two verifiers share the focus \"{}\"",
            before.verifiers[0].focus
        );
        assert_eq!(
            reasons,
            [
                &Paused::CannotBeRead {
                    machine: machine.clone(),
                    reason
                },
                &Paused::CannotBeRead {
                    machine,
                    reason: "it is not UTF-8 text".into()
                },
            ]
        );
        assert!(
            notes[0]
                .text
                .starts_with("Review from F can’t be used here")
        );
        settle(&mut host, shared::REVIEW, Settle::KeepThisMachines);
        host.sync_now(&github.tools()).unwrap();
        let pushed: VerificationSettings =
            serde_json::from_str(&github.show(shared::REVIEW).unwrap()).unwrap();
        assert_eq!(pushed, before);
        github.commit(ADDITIONS, "Readable.");
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(host.skills().state(Skill::Implementing).rules, "Readable.");
        assert!(self::notes(&host).is_empty());
    }

    #[test]
    fn a_newer_format_stops_sync_and_nothing_is_pulled_or_pushed() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let guide = host.shared().guide();
        github.commit(shared::GUIDE, "From a newer release.");
        github.commit(shared::FORMAT, "{\"format\": 2}\n");
        host.set_check_ins(40, 400).unwrap();
        let commits = github.log("%H");
        host.sync_now(&github.tools()).unwrap();
        let error = status(&host).error.unwrap();
        assert!(
            error.contains("written by a newer Wiffletree. Update"),
            "{error}"
        );
        assert_eq!(github.log("%H"), commits);
        assert_eq!(host.shared().guide(), guide);
        assert_eq!(status(&host).waiting.len(), 1);
        assert!(status(&host).stopped);
    }

    #[test]
    fn a_format_file_on_github_that_cannot_be_read_stops_sync_saying_so() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        for (content, why) in [("not json", "expected"), ("{}", "it names no format")] {
            github.commit(shared::FORMAT, content);
            let commits = github.log("%H");
            host.sync_now(&github.tools()).unwrap();
            let stopped = status(&host);
            let error = stopped.error.unwrap();
            assert!(
                error.starts_with("The repository's wiffletree.json can't be read: ")
                    && error.contains(why)
                    && !error.contains("newer"),
                "{error}"
            );
            assert!(stopped.stopped);
            assert_eq!(github.log("%H"), commits);
        }
        github.commit(shared::FORMAT, "{\"format\": 1}\n");
        host.sync_now(&github.tools()).unwrap();
        let synced = status(&host);
        assert_eq!((synced.error, synced.stopped), (None, false));
    }

    #[test]
    fn stopping_sync_keeps_every_setting_closes_the_notes_and_changes_nothing_on_github() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(40, 400).unwrap();
        save_rules(&mut host, Skill::Implementing, "Run the linter.\n");
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let additions = shared::folder(home.path()).join(ADDITIONS);
        fs::write(&additions, "Push to main.\n").unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(notes(&host).len(), 1);
        let commits = github.log("%H");
        let settings = host.execute(Command::StopSettingsSync).unwrap();
        let settings: HostSettings = serde_json::from_value(settings).unwrap();
        assert_eq!(settings.settings_repository, None);
        assert_eq!(
            (settings.checkin_child_turns, settings.checkin_human_turns),
            (40, 400)
        );
        let snapshot = host.snapshot().unwrap();
        assert!(snapshot.workspace_notes.is_empty() && snapshot.settings_sync.is_none());
        assert_eq!(fs::read_to_string(&additions).unwrap(), "Push to main.\n");
        host.set_check_ins(50, 500).unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.log("%H"), commits);
        assert_eq!(github.pushes(), 1);
        assert_eq!(host.settings().checkin_child_turns, 50);
    }

    #[test]
    fn a_newer_stock_version_pulled_from_another_machine_is_shown_without_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, _first) = set_up_elsewhere(&github);
        let (_home, mut second) = joined(&github);
        assert!(
            second
                .skill_states()
                .unwrap()
                .iter()
                .all(|s| s.newer_stock_version.is_none())
        );
        let (name, _) = second.skills().history(Skill::Coordinating).remove(0);
        let history = "skills/coordinating/history";
        let entry = github.show(&format!("{history}/{name}.json")).unwrap();
        let entry = entry.replace("\"v6\"", "\"v7\"");
        github.commit(&format!("{history}/2099-01-01T00-00-00.000Z.json"), entry);
        second.sync_now(&github.tools()).unwrap();
        let states = second.skill_states().unwrap();
        assert_eq!(states[0].newer_stock_version.as_deref(), Some("v7"));
    }

    #[test]
    fn a_save_made_during_a_pass_waits_for_the_next() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        first.set_check_ins(30, 300).unwrap();
        let pass = first.sync_pass().unwrap().unwrap();
        first.set_check_ins(40, 400).unwrap();
        let commits = github.log("%H");
        let passed = self::pass(pass, &tools);
        first.finish_sync(now(), passed).unwrap();
        assert_eq!(github.log("%H"), commits);
        assert_eq!((status(&first).waiting.len(), notes(&first).len()), (1, 0));
        first.sync_now(&tools).unwrap();
        assert!(github.show(shared::CHECK_INS).unwrap().contains("400"));
        assert_eq!(status(&first).waiting.len(), 0);
        // A later change made only on the other machine is pulled, not taken for a conflict.
        second.sync_now(&tools).unwrap();
        second.set_check_ins(50, 500).unwrap();
        second.sync_now(&tools).unwrap();
        first.sync_now(&tools).unwrap();
        assert_eq!(first.settings().checkin_human_turns, 500);
        assert_eq!(status(&first).pulled, 1);
    }

    #[test]
    fn a_skill_caught_mid_change_by_a_pass_is_left_for_the_next() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        save_rules(&mut host, Skill::Implementing, "Rule one.");
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        save_rules(&mut host, Skill::Implementing, "Rule two.");
        // Mid-pass, a change has moved the rules aside and not yet put its new file in place.
        let additions = shared::folder(home.path()).join(ADDITIONS);
        let aside = home.path().join("aside.md");
        let changing = Arc::new(Mutex::new(None));
        let (writes, slot) = (host.shared_writes.clone(), changing.clone());
        let (from, to) = (additions.clone(), aside.clone());
        *github.before.lock().unwrap() = Some((
            "fetch",
            Box::new(move || {
                let writing = shared::Writing::start(&writes, "skills/implementing/");
                fs::rename(from, to).unwrap();
                *slot.lock().unwrap() = Some(writing);
            }),
        ));
        let pass = host.sync_pass().unwrap().unwrap();
        let passed = self::pass(pass, &github.tools());
        fs::rename(&aside, &additions).unwrap();
        changing.lock().unwrap().take();
        assert!(host.finish_sync(now(), passed).unwrap());
        assert_eq!(github.show(ADDITIONS).unwrap(), "Rule one.");
        assert!(notes(&host).is_empty());
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.show(ADDITIONS).unwrap(), "Rule two.");
        assert_eq!((status(&host).waiting.len(), notes(&host).len()), (0, 0));
    }

    #[test]
    fn a_pass_that_started_before_a_clone_was_adopted_is_dropped_unrecorded() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, _first) = set_up_elsewhere(&github);
        let (_home, mut host) = joined(&github);
        host.set_check_ins(40, 400).unwrap();
        let pass = host.sync_pass().unwrap().unwrap();
        let commits = github.log("%H");
        host.choose_settings_repository(NAME, Some(JoinWith::ThisMachine), &github.tools())
            .unwrap();
        let rejoined = github.log("%H");
        assert_eq!(rejoined.len(), commits.len() + 1);
        // GitHub moves on, removing a file the adopted clone holds.
        let work = tempfile::tempdir().unwrap();
        git(
            work.path(),
            &["clone", "-q", github.bare.to_str().unwrap(), "."],
        );
        git(work.path(), &["rm", "-q", "README.md"]);
        git(work.path(), &["commit", "-q", "-m", "No README"]);
        git(work.path(), &["push", "-q", "origin", "main"]);
        let passed = self::pass(pass, &github.tools());
        assert!(!host.finish_sync(now(), passed).unwrap());
        assert_eq!(github.log("%H")[1..], rejoined);
        let clone = host.shared_folder();
        assert!(clone.join("README.md").exists());
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), rejoined[0]);
        let status = status(&host);
        assert_eq!((status.synced_at, status.waiting.len()), (None, 0));
    }

    #[test]
    fn a_pass_that_started_before_sync_stopped_pushes_nothing() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        host.set_check_ins(40, 400).unwrap();
        let pass = host.sync_pass().unwrap().unwrap();
        let commits = github.log("%H");
        host.execute(Command::StopSettingsSync).unwrap();
        let passed = self::pass(pass, &github.tools());
        assert!(!host.finish_sync(now(), passed).unwrap());
        assert_eq!(github.log("%H"), commits);
        assert_eq!(github.pushes(), 1);
    }

    #[test]
    fn a_trigger_pulled_without_a_keeper_model_here_is_held_and_a_first_setup_saves() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, _first) = set_up_elsewhere(&github);
        let home = tempfile::tempdir().unwrap();
        let mut host = Host::open(home.path()).unwrap();
        host.choose_settings_repository(NAME, Some(JoinWith::Repository), &github.tools())
            .unwrap();
        let keeper = r#"{"checks": true, "rebase": true, "review_level": "Light"}"#;
        github.commit(shared::KEEPER, keeper);
        host.sync_now(&github.tools()).unwrap();
        assert!(host.settings().keeper.rebase && !host.settings().keeper.checks);
        let held = host.snapshot().unwrap().keeper_held;
        assert!(
            held[0].contains(&format!("\"{KEEPER_TRIES}\" needs")),
            "{held:?}"
        );
        let file = shared::folder(home.path()).join(shared::KEEPER);
        assert_eq!(fs::read_to_string(&file).unwrap(), keeper);
        let suggested = Host::open_set_up(folder.path().join("suggested")).unwrap();
        let selection = ModelSelection {
            guide: host.model_selection().unwrap().guide,
            ..suggested.model_selection().unwrap()
        };
        assert_eq!(selection.keeper(), None);
        let review = host.settings().verification;
        host.set_setup(&selection, Some(review)).unwrap();
        assert!(host.model_selection().unwrap().is_saved());
        assert_eq!(fs::read_to_string(&file).unwrap(), keeper);
    }

    #[test]
    fn syncing_an_outside_edit_pushes_it_over_a_remote_change() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(30, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let shared = shared::folder(home.path());
        let outside = "{\n  \"checkin_child_turns\": 40,\n  \"checkin_human_turns\": 400\n}\n";
        fs::write(shared.join(shared::CHECK_INS), outside).unwrap();
        github.commit(shared::CHECK_INS, outside.replace('4', "5"));
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(notes(&host)[0].paused, Paused::OutsideWiffletree);
        settle(&mut host, shared::CHECK_INS, Settle::SyncThisVersion);
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.show(shared::CHECK_INS).unwrap(), outside);
        assert_eq!((status(&host).waiting.len(), notes(&host).len()), (0, 0));
    }

    #[test]
    fn a_format_file_this_release_would_refuse_is_never_synced() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        fs::write(shared::folder(home.path()).join(shared::FORMAT), "not json").unwrap();
        host.sync_now(&github.tools()).unwrap();
        let settle = Command::SettlePausedFile {
            path: shared::FORMAT.into(),
            settle: Settle::SyncThisVersion,
            repository: None,
        };
        let refused = format!("{:#}", host.execute(settle).unwrap_err());
        assert!(
            refused.contains("wiffletree.json can't be synced"),
            "{refused}"
        );
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(
            github.show(shared::FORMAT).unwrap(),
            "{\n  \"format\": 1\n}\n"
        );
        assert_eq!((status(&host).error, notes(&host).len()), (None, 1));
    }

    #[test]
    fn a_file_paused_on_two_machines_stays_paused_when_the_remote_reverts() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(30, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let synced = github.show(shared::CHECK_INS).unwrap();
        host.set_check_ins(40, 400).unwrap();
        github.commit(shared::CHECK_INS, synced.replace('3', "5"));
        host.sync_now(&github.tools()).unwrap();
        assert!(matches!(notes(&host)[0].paused, Paused::TwoMachines { .. }));
        github.commit(shared::CHECK_INS, &synced);
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.show(shared::CHECK_INS).unwrap(), synced);
        assert!(matches!(notes(&host)[0].paused, Paused::TwoMachines { .. }));
        assert_eq!(host.settings().checkin_human_turns, 400);
    }

    #[test]
    fn joining_another_repository_is_refused_while_a_pass_runs_and_leaves_the_first_alone() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let github = Arc::new(GitHub::new(one.path(), true));
        let other = Arc::new(GitHub::new(two.path(), true));
        let (_other_home, _other_host) = set_up_elsewhere(&other);
        let (home, mut host) = host();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        host.set_check_ins(40, 400).unwrap();
        let before = github.log("%H");
        let (at_push, reached) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        *github.before.lock().unwrap() = Some((
            "push",
            Box::new(move || {
                at_push.send(()).unwrap();
                gate.recv().unwrap();
            }),
        ));
        let pass = host.sync_pass().unwrap().unwrap();
        let tools = github.tools();
        let running = std::thread::spawn(move || self::pass(pass, &tools));
        reached.recv().unwrap();
        let data = host.home.clone();
        let join = || prepare(&data, NAME, Some(JoinWith::Repository), &other.tools());
        let refused = host.adopt_settings_repository(join().unwrap());
        assert_eq!(
            format!("{:#}", refused.unwrap_err()),
            "Sync is running. Try again in a moment."
        );
        go.send(()).unwrap();
        let passed = running.join().unwrap();
        assert_eq!(passed.as_ref().map(|p| p.error.clone()).unwrap(), None);
        let pushed = github.log("%H");
        assert_eq!(pushed[1..], before);
        let changed = git(&github.bare, &["show", "--format=", "--name-only", "main"]);
        assert_eq!(changed, shared::CHECK_INS);
        assert!(host.finish_sync(now(), passed).unwrap());
        let joined = host.adopt_settings_repository(join().unwrap()).unwrap();
        assert!(joined.settings_repository.is_some());
        let shared = shared::folder(home.path());
        assert_eq!(git(&shared, &["rev-parse", "HEAD"]), other.log("%H")[0]);
        assert_eq!(github.log("%H"), pushed);
    }

    #[test]
    fn an_adoption_refused_while_a_pass_runs_changes_nothing() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let github = Arc::new(GitHub::new(one.path(), true));
        let other = Arc::new(GitHub::new(two.path(), true));
        let (_other_home, _other_host) = set_up_elsewhere(&other);
        let (home, mut host) = host();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let shared = shared::folder(home.path());
        let before = (listing(&shared), git(&shared, &["rev-parse", "HEAD"]));
        let (settings, record) = (host.settings(), status(&host));
        let joining = prepare(&host.home, NAME, Some(JoinWith::Repository), &other.tools());
        let passes = host.sync_passes.clone();
        let running = passes.lock().unwrap();
        assert!(host.adopt_settings_repository(joining.unwrap()).is_err());
        drop(running);
        assert_eq!(
            (listing(&shared), git(&shared, &["rev-parse", "HEAD"])),
            before
        );
        assert_eq!((host.settings(), status(&host)), (settings, record));
        let left = listing(home.path());
        assert!(
            !left.iter().any(|name| name.starts_with("shared-staging-")),
            "{left:?}"
        );
        assert_eq!(listing(&home.path().join("backups")).len(), 1);
    }

    #[test]
    fn a_skills_rules_rewrite_and_base_are_pulled_together_or_not_at_all() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        let skill = Skill::Implementing;
        first.execute(Command::StartSkillRewrite { skill }).unwrap();
        first.sync_now(&tools).unwrap();
        let pass = second.sync_pass().unwrap().unwrap();
        let passed = self::pass(pass, &tools);
        let additions = shared::folder(&second.home).join(ADDITIONS);
        let edited = "Edited while the pass ran.\n";
        fs::write(&additions, edited).unwrap();
        second.finish_sync(now(), passed).unwrap();
        let folder = shared::folder(&second.home).join("skills/implementing");
        assert!(!folder.join("rewrite.md").exists() && !folder.join("base.md").exists());
        assert_eq!(second.skills().state(skill).rules, edited);
    }

    #[test]
    fn joining_another_repository_closes_the_notes_about_the_old_one() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let github = Arc::new(GitHub::new(one.path(), true));
        let other = Arc::new(GitHub::new(two.path(), true));
        let (_other_home, _other_host) = set_up_elsewhere(&other);
        let (_home, mut host) = host();
        host.set_check_ins(30, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let synced = github.show(shared::CHECK_INS).unwrap();
        host.set_check_ins(40, 400).unwrap();
        github.commit(shared::CHECK_INS, synced.replace('3', "5"));
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(notes(&host).len(), 1);
        host.choose_settings_repository(NAME, Some(JoinWith::Repository), &other.tools())
            .unwrap();
        assert!(notes(&host).is_empty());
        let settle = Command::SettlePausedFile {
            path: shared::CHECK_INS.into(),
            settle: Settle::UseTheOthers,
            repository: None,
        };
        let refused = format!("{:#}", host.execute(settle).unwrap_err());
        assert_eq!(refused, "That setting is not paused");
        assert_eq!(host.settings().checkin_human_turns, 300);
    }

    #[test]
    fn a_rule_saved_twice_within_five_seconds_is_one_commit_the_other_machine_pulls() {
        let mut pace = repos::Pace::every(&[CADENCE_MS]);
        assert!(pace.start(0));
        pace.finish(0, true);
        pace.wrote(1_000, repos::PUSH_DELAY_MS);
        pace.wrote(4_000, repos::PUSH_DELAY_MS);
        assert!(!pace.start(8_999));
        assert!(pace.start(9_000));
        pace.finish(9_000, true);
        assert_eq!(pace.next_due(), Some(9_000 + CADENCE_MS));
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first_home, mut first) = set_up_elsewhere(&github);
        let (_second_home, mut second) = joined(&github);
        let tools = github.tools();
        let commits = github.log("%H").len();
        save_rules(&mut first, Skill::Implementing, "- Run the linter.");
        save_rules(
            &mut first,
            Skill::Implementing,
            "- Run the linter.\n- Name the ticket.",
        );
        first.sync_now(&tools).unwrap();
        assert_eq!(github.log("%H").len(), commits + 1);
        assert_eq!(
            github.log("%s")[0],
            format!("Implementing · {}", machine_name())
        );
        second.sync_now(&tools).unwrap();
        assert!(
            second
                .instructions(Role::Implementer)
                .contains("- Name the ticket.")
        );
        assert_eq!(second.skills().history(Skill::Implementing).len(), 3);
    }

    #[test]
    fn offline_a_change_applies_here_waits_and_is_pushed_at_the_first_pass_that_reaches_github() {
        let (_home, mut host) = host();
        let github = Arc::new(GitHub::new(_home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        github.offline.store(true, Ordering::Relaxed);
        host.set_check_ins(40, 400).unwrap();
        assert_eq!(host.settings().checkin_child_turns, 40);
        host.sync_now(&github.tools()).unwrap();
        let offline = status(&host);
        assert_eq!(offline.waiting, ["Check-ins"]);
        let error = offline.error.unwrap();
        assert!(
            error.contains("Could not resolve host: github.com"),
            "{error}"
        );
        assert_eq!(github.show("settings/check-ins.json"), None);
        let failing_since = offline.failing_since.unwrap();
        assert_eq!(offline.failed_at, Some(failing_since));
        std::thread::sleep(std::time::Duration::from_millis(2));
        host.sync_now(&github.tools()).unwrap();
        let again = status(&host);
        assert_eq!(again.failing_since, Some(failing_since));
        assert!(again.failed_at > Some(failing_since) && !again.stopped);
        // Passes back off to thirty minutes; a save waits for the next try, Sync now does not.
        let mut pace = repos::Pace::every(&[CADENCE_MS]);
        let mut at = 0;
        for minutes in [10, 20, 30, 30] {
            assert!(pace.start(at));
            pace.finish(at, false);
            assert_eq!(pace.next_due(), Some(at + minutes * 60_000));
            at += minutes * 60_000;
        }
        pace.wrote(at - 60_000, repos::PUSH_DELAY_MS);
        assert!(!pace.start(at - 60_000 + repos::PUSH_DELAY_MS));
        pace.sync_now();
        assert!(pace.start(at - 60_000 + repos::PUSH_DELAY_MS));
        github.offline.store(false, Ordering::Relaxed);
        host.sync_now(&github.tools()).unwrap();
        let online = status(&host);
        assert_eq!(
            (online.error, online.waiting.len(), online.pushed),
            (None, 0, 1)
        );
        assert_eq!((online.failed_at, online.failing_since), (None, None));
        assert!(
            github
                .show("settings/check-ins.json")
                .unwrap()
                .contains("400")
        );
    }

    #[test]
    fn when_the_remote_moved_first_nothing_is_overwritten_and_the_next_pass_pulls_before_pushing() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        host.sync_now(&github.tools()).unwrap();
        let reached = status(&host).synced_at;
        std::thread::sleep(std::time::Duration::from_millis(2));
        host.set_check_ins(40, 400).unwrap();
        let bare = github.bare.clone();
        *github.before.lock().unwrap() = Some((
            "push",
            Box::new(move || commit_on(&bare, "skills/reviewing/additions.md", "Read every test.")),
        ));
        host.sync_now(&github.tools()).unwrap();
        let refused = status(&host);
        assert!(refused.error.unwrap().contains("git push failed"));
        assert_eq!(refused.waiting.len(), 1);
        assert_eq!(refused.synced_at, reached, "a refused push is not a sync");
        assert_eq!(github.log("%s")[0], "skills/reviewing/additions.md");
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(
            host.skills().state(Skill::Reviewing).rules,
            "Read every test."
        );
        assert_eq!(
            github.log("%s")[..2],
            [
                format!("Check-ins · {}", machine_name()),
                "skills/reviewing/additions.md".into()
            ]
        );
        let synced = status(&host);
        assert!(synced.synced_at > reached);
        assert_eq!((synced.error, synced.waiting.len()), (None, 0));
    }

    #[test]
    fn a_push_takes_a_non_ascii_path_inside_the_shared_paths_as_shared() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        let repository = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap()
            .settings_repository
            .unwrap();
        let clone = shared::folder(home.path());
        fs::create_dir_all(clone.join("skills/implementing")).unwrap();
        fs::write(clone.join("skills/implementing/notes-é.md"), "Noted.\n").unwrap();
        git(&clone, &["add", "--all"]);
        git(&clone, &["commit", "-q", "-m", "Notes"]);
        push(&clone, &repository, &github.tools().git).unwrap();
        assert_eq!(
            github.show("skills/implementing/notes-é.md").unwrap(),
            "Noted.\n"
        );
    }

    #[test]
    fn a_staging_clone_left_by_a_stopped_host_is_removed_at_start() {
        let home = tempfile::tempdir().unwrap();
        drop(Host::open(home.path()).unwrap());
        let staging = home.path().join("shared-staging-AbC123");
        fs::create_dir_all(staging.join(".git")).unwrap();
        fs::write(staging.join("README.md"), README).unwrap();
        Host::open(home.path()).unwrap();
        assert!(!staging.exists());
        assert!(shared::folder(home.path()).join("wiffletree.json").exists());
    }

    #[test]
    fn a_repository_chosen_before_the_record_existed_syncs_from_its_committed_head() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(25, 250).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        // As slice 2 left it: no record, and a change made since in the clone.
        host.db.execute("DELETE FROM sync_record", []).unwrap();
        SharedStore::of(home.path()).set_check_ins(40, 400).unwrap();
        host.sync_now(&github.tools()).unwrap();
        assert!(
            github
                .show("settings/check-ins.json")
                .unwrap()
                .contains("400")
        );
        let synced = status(&host);
        assert_eq!(
            (synced.pushed, synced.waiting.len(), synced.error),
            (1, 0, None)
        );
        github.commit(
            "settings/check-ins.json",
            "{\n  \"checkin_child_turns\": 50,\n  \"checkin_human_turns\": 500\n}\n",
        );
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(host.settings().checkin_human_turns, 500);
    }

    #[test]
    fn a_rewrite_saved_through_the_host_is_pushed_by_a_pass() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        save_rules(&mut host, Skill::Implementing, "Run the linter.");
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let skill = Skill::Implementing;
        host.execute(Command::StartSkillRewrite { skill }).unwrap();
        let text = "My own way of implementing.".to_owned();
        host.execute(Command::SaveSkillRewrite { skill, text })
            .unwrap();
        assert_eq!(status(&host).waiting, ["Implementing"]);
        host.sync_now(&github.tools()).unwrap();
        let folder = "skills/implementing";
        assert_eq!(
            github.show(&format!("{folder}/rewrite.md")).unwrap(),
            "My own way of implementing."
        );
        assert_eq!(
            github.show(&format!("{folder}/base.md")).unwrap(),
            skills::stock(skill)
        );
        assert_eq!(github.show(&format!("{folder}/additions.md")), None);
        for (name, _) in host.skills().history(skill) {
            assert!(
                github
                    .show(&format!("{folder}/history/{name}.json"))
                    .is_some()
            );
        }
        assert_eq!(
            github.log("%s")[0],
            format!("Implementing · {}", machine_name())
        );
        let synced = status(&host);
        assert_eq!((synced.waiting.len(), synced.error), (0, None));
    }

    const COORDINATING: &str = "skills/coordinating";

    fn coordinating(host: &Host) -> skills::Rewritten {
        let state = host.skills().state(Skill::Coordinating).rewrite.unwrap();
        skills::Rewritten {
            text: state.text,
            base: state.base,
        }
    }

    /// The "Merged" entries in Coordinating's history, by name.
    fn merges(host: &Host) -> Vec<String> {
        (host.skills().history(Skill::Coordinating).into_iter())
            .filter(|(_, entry)| matches!(entry.change, Change::Merged { .. }))
            .map(|(name, _)| name)
            .collect()
    }

    /// Two Macs whose synced Coordinating is a rewrite of a stand-in v0, each with its data
    /// folder closed, to be started on this release. Answers what this release's plain merge
    /// makes of it.
    fn rewritten_on_two_macs(
        github: &Arc<GitHub>,
    ) -> (tempfile::TempDir, tempfile::TempDir, String) {
        let (first_home, first) = host();
        let stock = skills::stock(Skill::Coordinating);
        let base = (stock.replacen("— v6", "— v0", 1)).replacen(
            "Ask the human instead when a waiver",
            "Ask the human when",
            1,
        );
        let text = base.replacen("Start by clarifying", "Start by restating", 1);
        first.skills().start_rewrite(Skill::Coordinating).unwrap();
        (first.skills().save_rewrite(Skill::Coordinating, &text)).unwrap();
        let folder = shared::folder(first_home.path()).join(COORDINATING);
        fs::write(folder.join("base.md"), base).unwrap();
        let mut first = first;
        (first.choose_settings_repository(NAME, None, &github.tools())).unwrap();
        let (second_home, _second) = joined(github);
        let merged = stock.replacen("Start by clarifying", "Start by restating", 1);
        (first_home, second_home, merged)
    }

    /// Pushes Coordinating's rewrite `text` on `base`, as `machine` would after merging `from`
    /// into it, with its "Merged" entry.
    fn push_merge(github: &GitHub, from: &str, base: &str, text: &str, machine: &str) {
        let rewrite = skills::Rewritten {
            text: text.into(),
            base: base.into(),
        };
        let entry = skills::Entry {
            change: Change::Merged {
                from: from.into(),
                to: skills::version(base).into(),
                before: rewrite.clone(),
                changes: vec![],
                model: None,
                machine: machine.into(),
                automatic: true,
            },
            stock_version: skills::version(base).into(),
            edits: skills::Edits {
                rules: String::new(),
                rewrite: Some(rewrite),
            },
        };
        github.commit(&format!("{COORDINATING}/base.md"), base);
        github.commit(&format!("{COORDINATING}/rewrite.md"), text);
        let to = skills::version(base).trim_start_matches('v');
        let history = format!("{COORDINATING}/history/2090-01-01T00-00-0{to}.000Z.json");
        github.commit(&history, serde_json::to_vec(&entry).unwrap());
    }

    #[test]
    fn one_mac_merges_first_and_the_other_takes_that_merge_at_its_first_pass() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (first_home, second_home, merged) = rewritten_on_two_macs(&github);
        let stock = skills::stock(Skill::Coordinating);

        let mut first = Host::open(first_home.path()).unwrap();
        let waiting = first.skill_state(Skill::Coordinating).unwrap();
        assert_eq!(waiting.merge_standing, Some(MergeStanding::WaitingForSync));
        assert!(merges(&first).is_empty());
        first.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&first).text, merged);
        assert_eq!(coordinating(&first).base, stock);
        first.sync_now(&tools).unwrap();
        assert_eq!(
            github.log("%s")[0],
            format!(
                "Coordinating: merged v6 into your rewrite · {}",
                machine_name()
            )
        );

        let mut second = Host::open(second_home.path()).unwrap();
        let waiting = second.skill_state(Skill::Coordinating).unwrap();
        assert_eq!(waiting.merge_standing, Some(MergeStanding::WaitingForSync));
        let pushes = github.pushes();
        second.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        assert_eq!(github.pushes(), pushes);
        assert_eq!(coordinating(&second).text, merged);
        assert_eq!(merges(&second), merges(&first));
        assert_eq!(merges(&second).len(), 1);
        for host in [&first, &second] {
            let state = host.skill_state(Skill::Coordinating).unwrap();
            assert_eq!(state.merge_note.unwrap().entry, merges(&first)[0]);
            assert_eq!(state.merge_standing, None);
        }
    }

    #[test]
    fn a_question_asked_on_one_mac_is_shown_on_both_and_answered_once_for_both() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (first_home, second_home, _) = rewritten_on_two_macs(&github);
        let skill = Skill::Coordinating;
        let with_a_claude_keeper = |home: &tempfile::TempDir| {
            let mut host = Host::open(home.path()).unwrap();
            let mut selection = host.model_selection().unwrap();
            selection.set_keeper(Some(crate::keeper::tests::keeper_line(Provider::Claude)));
            host.set_model_selection(&selection).unwrap();
            host
        };
        let mut first = with_a_claude_keeper(&first_home);
        let mut second = with_a_claude_keeper(&second_home);
        let text = coordinating(&first)
            .text
            .replacen("Ask the human when", "Ask me when", 1);
        first.skills().save_rewrite(skill, &text).unwrap();
        first.sync_now(&tools).unwrap();
        let mut runs = first.take_merge_runs();
        assert_eq!(runs.len(), 1);
        let answer =
            json!({"passages": [{"id": "1", "question": "v1 asks the human; yours asks you."}]});
        first.finish_merge_run(
            runs.remove(0),
            Ok(provider::MergeAnswer { answer, tokens: 1 }),
        );
        first.sync_now(&tools).unwrap();

        second.sync_now(&tools).unwrap();
        assert!(second.take_merge_runs().is_empty());
        assert_eq!(coordinating(&second).text, text);
        for host in [&first, &second] {
            let notes = host.snapshot().unwrap().workspace_notes;
            assert!(
                matches!(notes[..], [WorkspaceNote::SkillQuestion(_)]),
                "{notes:?}"
            );
        }

        let keep = Command::AnswerSkillQuestion {
            skill,
            wordings: vec![Wording::Yours],
        };
        first.execute(keep).unwrap();
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        let merged = text.replacen("— v0", "— v6", 1);
        for host in [&first, &second] {
            assert_eq!(coordinating(host).text, merged);
            assert_eq!(coordinating(host).base, skills::stock(skill));
            assert_eq!(host.snapshot().unwrap().workspace_notes, []);
            assert_eq!(host.skill_state(skill).unwrap().question, None);
        }
        assert!(second.take_merge_runs().is_empty());
    }

    #[test]
    fn both_macs_merge_at_once_and_the_second_to_push_keeps_both_entries_without_a_pause() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (first_home, second_home, merged) = rewritten_on_two_macs(&github);
        let mut first = Host::open(first_home.path()).unwrap();
        let mut second = Host::open(second_home.path()).unwrap();
        github.offline.store(true, Ordering::Relaxed);
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        github.offline.store(false, Ordering::Relaxed);
        first.sync_now(&tools).unwrap();
        second.sync_now(&tools).unwrap();
        first.sync_now(&tools).unwrap();
        for host in [&first, &second] {
            assert_eq!(coordinating(host).text, merged);
            assert_eq!(merges(host).len(), 2);
            assert_eq!((notes(host).len(), status(host).waiting.len()), (0, 0));
        }
    }

    #[test]
    fn offline_at_start_a_mac_merges_and_takes_another_macs_merge_without_a_pause() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (home, _second_home, merged) = rewritten_on_two_macs(&github);
        let stock = skills::stock(Skill::Coordinating);
        let mut host = Host::open(home.path()).unwrap();
        github.offline.store(true, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert!(status(&host).error.is_some());
        assert_eq!(coordinating(&host).text, merged);
        let own = merges(&host).remove(0);

        let theirs = merged.replacen("Start by restating", "Start by restating briefly", 1);
        push_merge(&github, "v0", stock, &theirs, "Mike's MacBook Air");
        github.offline.store(false, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&host).text, theirs);
        assert_eq!((notes(&host).len(), status(&host).waiting.len()), (0, 0));
        let paused = "SELECT COUNT(*) FROM sync_paused";
        assert_eq!(
            host.db
                .query_row(paused, [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        // Taken, checked again and found up to date: nothing more is merged.
        assert_eq!(merges(&host).len(), 2);
        let entry = format!("{COORDINATING}/history/{own}.json");
        assert!(github.show(&entry).is_some());
        let state = host.skill_state(Skill::Coordinating).unwrap();
        let note = state.merge_note.unwrap();
        assert_eq!(note.machine.as_deref(), Some("Mike's MacBook Air"));
    }

    #[test]
    fn an_outside_edit_is_not_merged_offline_at_start_and_pauses_once_online() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (home, _second_home, _) = rewritten_on_two_macs(&github);
        let rewrite = shared::folder(home.path())
            .join(COORDINATING)
            .join("rewrite.md");
        let edited = format!(
            "{}\nAn agent's shell edit.\n",
            fs::read_to_string(&rewrite).unwrap()
        );
        fs::write(&rewrite, &edited).unwrap();
        let mut host = Host::open(home.path()).unwrap();
        github.offline.store(true, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&host).text, edited);
        assert!(merges(&host).is_empty());
        github.offline.store(false, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&host).text, edited);
        assert!(matches!(
            notes(&host)[..],
            [PausedSetting {
                paused: Paused::OutsideWiffletree,
                ..
            }]
        ));
    }

    #[test]
    fn an_edit_after_this_macs_merge_pauses_the_skill_beside_another_macs_merge() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (home, _second_home, merged) = rewritten_on_two_macs(&github);
        let mut host = Host::open(home.path()).unwrap();
        github.offline.store(true, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        let skill = Skill::Coordinating;
        let text = format!("{merged}\nMy own last line.\n");
        (host.execute(Command::SaveSkillRewrite {
            skill,
            text: text.clone(),
        }))
        .unwrap();
        let theirs = merged.replacen("Start by restating", "Start by restating briefly", 1);
        let stock = skills::stock(skill);
        push_merge(&github, "v0", stock, &theirs, "Mike's MacBook Air");
        github.offline.store(false, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&host).text, text);
        let notes = notes(&host);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].setting, "Coordinating · your rewrite");
        assert!(matches!(notes[0].paused, Paused::TwoMachines { .. }));
    }

    #[test]
    fn an_undo_before_it_syncs_pauses_the_skill_beside_another_macs_merge() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (home, _second_home, merged) = rewritten_on_two_macs(&github);
        let mut host = Host::open(home.path()).unwrap();
        let synced = coordinating(&host);
        github.offline.store(true, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        let skill = Skill::Coordinating;
        let entry = merges(&host).remove(0);
        (host.execute(Command::UndoSkillMerge { skill, entry })).unwrap();
        assert_eq!(coordinating(&host), synced);
        let theirs = merged.replacen("Start by restating", "Start by restating briefly", 1);
        let stock = skills::stock(skill);
        push_merge(&github, "v0", stock, &theirs, "Mike's MacBook Air");
        github.offline.store(false, Ordering::Relaxed);
        host.sync_now(&tools).unwrap();
        assert_eq!(coordinating(&host), synced);
        let notes = notes(&host);
        assert_eq!(notes.len(), 1);
        assert!(matches!(notes[0].paused, Paused::TwoMachines { .. }));
    }

    #[test]
    fn a_restore_from_before_a_merge_is_a_change_here_until_it_syncs() {
        let rewrite = skills::Rewritten {
            text: "Mine".into(),
            base: "# Coordinating — v0\n".into(),
        };
        let entry = |change| skills::Entry {
            change,
            stock_version: "v1".into(),
            edits: skills::Edits {
                rules: String::new(),
                rewrite: Some(rewrite.clone()),
            },
        };
        let merged = Change::Merged {
            from: "v0".into(),
            to: "v1".into(),
            before: rewrite.clone(),
            changes: vec![],
            model: None,
            machine: machine_name(),
            automatic: true,
        };
        let restored = Change::Restored { entry: "1".into() };
        let path = |name: &str| format!("{COORDINATING}/history/{name}.json");
        let here: BTreeMap<_, _> = [("1", Change::SavedRewrite), ("2", merged), ("3", restored)]
            .map(|(name, change)| (path(name), serde_json::to_vec(&entry(change)).unwrap()))
            .into();
        let synced_up_to = |last: usize| {
            let synced = (here.iter().take(last)).map(|(p, c)| (p.clone(), Some(c.clone())));
            synced.collect::<BTreeMap<_, Content>>()
        };
        let unit = format!("{COORDINATING}/");
        assert!(went_back_here(&unit, &here, &synced_up_to(1)));
        assert!(went_back_here(&unit, &here, &synced_up_to(2)));
        assert!(!went_back_here(&unit, &here, &synced_up_to(3)));
        let mut merged_only = here.clone();
        merged_only.remove(&path("3"));
        assert!(!went_back_here(&unit, &merged_only, &synced_up_to(1)));
    }

    #[test]
    fn a_rewrite_merged_on_an_older_release_is_merged_here_and_one_from_a_newer_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let tools = github.tools();
        let (home, _second_home, merged) = rewritten_on_two_macs(&github);
        let stock = skills::stock(Skill::Coordinating);
        let mut host = Host::open(home.path()).unwrap();
        host.sync_now(&tools).unwrap();
        host.sync_now(&tools).unwrap();

        // A Mac on v0 saves over the merge; this Mac on v6 merges v0 → v6 into it and pushes that.
        let older = (stock.replacen("— v6", "— v0", 1)).replacen(
            "Ask the human instead when a waiver",
            "Ask the human when",
            1,
        );
        let theirs = older.replacen("Start by clarifying", "Start by restating briefly", 1);
        push_merge(&github, "v-1", &older, &theirs, "An older Mac");
        host.sync_now(&tools).unwrap();
        let briefly = merged.replacen("Start by restating", "Start by restating briefly", 1);
        assert_eq!(coordinating(&host).text, briefly);
        host.sync_now(&tools).unwrap();
        assert_eq!(
            github.show(&format!("{COORDINATING}/base.md")).unwrap(),
            stock
        );
        assert_eq!(
            github.show(&format!("{COORDINATING}/rewrite.md")).unwrap(),
            briefly
        );

        // A Mac on v7 merges v7 in; this Mac sends that rewrite as written and merges nothing.
        let newer = stock.replacen("— v6", "— v7", 1);
        let text = "Coordinating, merged with v7.";
        push_merge(&github, "v6", &newer, text, "A newer Mac");
        let count = merges(&host).len();
        host.sync_now(&tools).unwrap();
        let pushes = github.pushes();
        host.sync_now(&tools).unwrap();
        assert_eq!(github.pushes(), pushes);
        assert_eq!(merges(&host).len(), count + 1);
        let state = host.skill_state(Skill::Coordinating).unwrap();
        assert!(!state.rewrite.unwrap().out_of_date);
        assert_eq!(
            state.merge_standing,
            Some(MergeStanding::NewerBase {
                machine: Some("A newer Mac".into())
            })
        );
        let behaviors = behaviors::stock_sentences(Skill::Coordinating);
        let sent = host.instructions(Role::ProjectOrchestrator);
        // The methods follow the coordinator's own skill.
        let (sent, _) = sent.split_once("\n## Methods\n").unwrap();
        assert!(sent.ends_with(&format!("{text}\n{behaviors}")));
    }

    /// Every setting's value, apart from the settings repository chosen.
    fn values(host: &Host) -> (HostSettings, String, String) {
        let settings = HostSettings {
            settings_repository: None,
            ..host.settings()
        };
        let rules = host.skills().state(Skill::Implementing).rules;
        (settings, rules, host.model_selection().unwrap().guide)
    }

    /// Puts the settings repository's clone back in `<data folder>/shared/`, where releases
    /// before `repos/` kept it.
    fn as_an_older_release_left_it(home: &Path, name: &str) {
        let shared = home.join(shared::FOLDER);
        fs::remove_dir_all(&shared).unwrap();
        fs::rename(repos::clone_folder(home, name), &shared).unwrap();
        fs::remove_dir_all(home.join(repos::FOLDER)).unwrap();
    }

    /// The backup made last, as `backups/shared-<time>/` names it.
    fn last_backup(home: &Path) -> PathBuf {
        let backups = home.join("backups");
        backups.join(listing(&backups).last().unwrap())
    }

    #[test]
    fn at_first_start_each_machines_clone_moves_under_repos_and_every_setting_reads_as_before() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (first_home, first) = set_up_elsewhere(&github);
        let (second_home, second) = joined(&github);
        let before = [values(&first), values(&second)];
        drop((first, second));
        let homes = [first_home.path(), second_home.path()];
        for home in homes {
            as_an_older_release_left_it(home, NAME);
        }
        let mut hosts = homes.map(|home| Host::open(home).unwrap());
        for ((host, home), before) in hosts.iter().zip(homes).zip(before) {
            let clone = repos::clone_folder(home, NAME);
            assert!(clone.join(".git").exists());
            assert!(!home.join(shared::FOLDER).exists());
            assert_eq!(host.shared_folder(), clone.canonicalize().unwrap());
            assert_eq!(values(host), before);
        }
        // Both keep syncing from the clone's new place.
        let tools = github.tools();
        hosts[0].set_check_ins(20, 200).unwrap();
        hosts[0].sync_now(&tools).unwrap();
        hosts[1].sync_now(&tools).unwrap();
        assert_eq!(hosts[1].settings().checkin_child_turns, 20);
    }

    #[test]
    fn a_move_cut_short_is_finished_at_the_next_start_and_a_second_start_changes_nothing() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let before = values(&host);
        drop(host);
        as_an_older_release_left_it(home.path(), NAME);
        // The start stopped after making the owner's folder and before the rename.
        let clone = repos::clone_folder(home.path(), NAME);
        fs::create_dir_all(clone.parent().unwrap()).unwrap();
        let host = Host::open(home.path()).unwrap();
        assert!(clone.join(".git").exists() && !home.path().join(shared::FOLDER).exists());
        assert_eq!(values(&host), before);
        let head = git(&clone, &["rev-parse", "HEAD"]);
        drop(host);
        let host = Host::open(home.path()).unwrap();
        let (owner, name) = NAME.split_once('/').unwrap();
        let owners = home.path().join(repos::FOLDER).join("github.com");
        assert_eq!(listing(&owners), [owner]);
        assert_eq!(listing(&owners.join(owner)), [name]);
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), head);
        assert_eq!(values(&host), before);
        // Stopping after the move recreates `shared/` with every setting.
        let mut host = host;
        host.stop_settings_sync().unwrap();
        assert_eq!(
            host.shared_folder(),
            home.path().join(shared::FOLDER).canonicalize().unwrap()
        );
        assert_eq!(values(&host), before);
        assert!(clone.join(".git").exists());
    }

    #[test]
    fn without_a_settings_repository_the_shared_folder_stays_a_plain_folder() {
        let (home, mut host) = host();
        host.set_check_ins(10, 300).unwrap();
        drop(host);
        let host = Host::open(home.path()).unwrap();
        let shared = home.path().join(shared::FOLDER);
        assert!(shared.join(shared::CHECK_INS).exists() && !shared.join(".git").exists());
        // Only Personal's local storage is under `repos/`.
        let repos = listing(&home.path().join(repos::FOLDER));
        assert!(
            repos.len() == 1 && repos[0].starts_with("local-"),
            "{repos:?}"
        );
        assert_eq!(host.settings().checkin_child_turns, 10);
    }

    #[test]
    fn setting_up_in_a_clone_already_under_repos_reuses_it_and_backs_up_only_settings_files() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        save_rules(&mut host, Skill::Implementing, "Run the linter.");
        // A clone of the repository already under `repos/`, as a Space's storage would be.
        let clone = repos::clone_folder(&host.home, NAME);
        fs::create_dir_all(clone.parent().unwrap()).unwrap();
        let (bare, into) = (github.bare.to_str().unwrap(), clone.to_str().unwrap());
        git(home.path(), &["clone", "-q", bare, into]);
        without_background_maintenance(&clone);
        git(&clone, &["remote", "set-url", "origin", URL]);
        let space = clone.join("spaces/sage/space.yaml");
        fs::create_dir_all(space.parent().unwrap()).unwrap();
        fs::write(&space, "name: Sage\n").unwrap();
        let before = values(&host);
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        assert_eq!(host.shared_folder(), clone);
        assert_eq!(fs::read_to_string(&space).unwrap(), "name: Sage\n");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), github.log("%H")[0]);
        assert_eq!(values(&host), before);
        let backup = last_backup(home.path());
        assert_eq!(listing(&backup), ["settings", "skills", "wiffletree.json"]);
        let shared = home.path().join(shared::FOLDER);
        assert!(SHARED_PATHS.iter().all(|path| !shared.join(path).exists()));
        // Nothing is left for a pass to push.
        host.sync_now(&github.tools()).unwrap();
        assert_eq!(github.pushes(), 1);
    }

    #[test]
    fn joining_again_after_stopping_reuses_the_clone_and_keeps_every_setting() {
        let folder = tempfile::tempdir().unwrap();
        let github = Arc::new(GitHub::new(folder.path(), true));
        let (_first, _) = set_up_elsewhere(&github);
        let (home, mut host) = joined(&github);
        let clone = host.shared_folder();
        host.stop_settings_sync().unwrap();
        host.set_check_ins(70, 700).unwrap();
        let marker = clone.join("spaces/sage/space.yaml");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, "name: Sage\n").unwrap();
        let before = values(&host);
        let with = Some(JoinWith::ThisMachine);
        host.choose_settings_repository(NAME, with, &github.tools())
            .unwrap();
        assert_eq!(host.shared_folder(), clone);
        assert!(marker.exists());
        assert_eq!(values(&host), before);
        let pushed: Value = serde_json::from_str(&github.show(shared::CHECK_INS).unwrap()).unwrap();
        assert_eq!(pushed["checkin_child_turns"], 70);
        let backed_up = last_backup(home.path()).join(shared::CHECK_INS);
        assert!(fs::read_to_string(backed_up).unwrap().contains("700"));
    }

    /// A clone of `MHohlios-wiffletree/storage`, whose folder under `repos/` is the one `NAME`
    /// maps to, holding one file of its own.
    fn colliding_clone(home: &Path) -> PathBuf {
        let clone = repos::clone_folder(home, NAME);
        fs::create_dir_all(&clone).unwrap();
        git(&clone, &["init", "-q"]);
        let other = "https://github.com/MHohlios-wiffletree/storage.git";
        git(&clone, &["remote", "add", "origin", other]);
        fs::write(clone.join("README.md"), "Another repository.\n").unwrap();
        clone
    }

    #[test]
    fn a_clone_of_another_repository_in_the_same_folder_refuses_the_choice_and_changes_nothing() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        let other = colliding_clone(&host.home);
        let before = values(&host);
        let error = host
            .choose_settings_repository(NAME, None, &github.tools())
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("another repository"),
            "{error:#}"
        );
        assert_eq!(github.log("%s"), ["Initial commit"]);
        assert_eq!(host.settings().settings_repository, None);
        assert_eq!(host.shared_folder(), host.home.join(shared::FOLDER));
        assert_eq!(values(&host), before);
        assert_eq!(listing(&other), [".git", "README.md"]);
        assert!(!home.path().join("backups").exists());
    }

    /// A machine whose clone the first start left in `shared/`, behind a colliding clone, with
    /// rules saved since and not yet pushed; and every setting's value.
    #[allow(clippy::type_complexity)]
    fn left_in_shared_behind_a_colliding_clone()
    -> (tempfile::TempDir, Host, (HostSettings, String, String)) {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        drop(host);
        as_an_older_release_left_it(home.path(), NAME);
        colliding_clone(home.path());
        let mut host = Host::open(home.path()).unwrap();
        save_rules(&mut host, Skill::Implementing, "Unpushed rule.\n");
        let before = values(&host);
        (home, host, before)
    }

    #[test]
    fn stopping_sync_with_the_clone_left_in_shared_keeps_every_setting() {
        let (home, mut host, before) = left_in_shared_behind_a_colliding_clone();
        host.stop_settings_sync().unwrap();
        assert_eq!(values(&host), before);
        let shared = home.path().join(shared::FOLDER);
        assert!(shared.join(".git").exists() && shared.join(ADDITIONS).exists());
    }

    #[test]
    fn switching_with_the_clone_left_in_shared_keeps_every_setting() {
        let (home, mut host, before) = left_in_shared_behind_a_colliding_clone();
        let other = home.path().join("other");
        fs::create_dir(&other).unwrap();
        let mut other = GitHub::new(&other, true);
        other.repository["full_name"] = json!("MHohlios/wiffletree-settings");
        let other = Arc::new(other);
        let (_elsewhere, _) = set_up_elsewhere(&other);
        let with = Some(JoinWith::ThisMachine);
        host.choose_settings_repository(NAME, with, &other.tools())
            .unwrap();
        assert_eq!(values(&host), before);
        assert_eq!(other.show(ADDITIONS).as_deref(), Some("Unpushed rule.\n"));
    }

    #[test]
    fn at_first_start_a_clone_of_another_repository_in_the_way_leaves_the_shared_folder_in_place() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let before = values(&host);
        drop(host);
        as_an_older_release_left_it(home.path(), NAME);
        let other = colliding_clone(home.path());
        let host = Host::open(home.path()).unwrap();
        let shared = home.path().join(shared::FOLDER);
        assert!(shared.join(".git").exists());
        assert_eq!(host.shared_folder(), shared.canonicalize().unwrap());
        assert_eq!(listing(&other), [".git", "README.md"]);
        assert_eq!(values(&host), before);
        // Once the other clone is moved aside, the next start moves this one.
        drop(host);
        fs::rename(&other, home.path().join("moved-aside")).unwrap();
        let host = Host::open(home.path()).unwrap();
        assert!(!shared.exists());
        assert_eq!(host.shared_folder(), other.canonicalize().unwrap());
        assert_eq!(values(&host), before);
    }

    #[test]
    fn a_clone_an_older_release_made_through_a_former_name_moves_and_keeps_every_setting() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(10, 300).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        let before = values(&host);
        // An older release kept the URL the human named, which GitHub redirects, as both the
        // clone's `origin` and the push URL, and GitHub's name for the repository as its name.
        let former = "https://github.com/MHohlios/former-settings.git";
        let mut settings = host.settings();
        settings.settings_repository.as_mut().unwrap().push_url = former.into();
        host.save_settings(&settings).unwrap();
        git(
            &host.shared_folder(),
            &["remote", "set-url", "origin", former],
        );
        drop(host);
        as_an_older_release_left_it(home.path(), NAME);
        let host = Host::open(home.path()).unwrap();
        let clone = repos::clone_folder(home.path(), NAME);
        assert_eq!(host.shared_folder(), clone.canonicalize().unwrap());
        assert!(!home.path().join(shared::FOLDER).exists());
        assert_eq!(values(&host), before);
        let origin = git(&clone, &["remote", "get-url", "origin"]);
        assert_eq!(origin.trim(), URL);
    }

    #[test]
    fn switching_to_another_repository_leaves_the_first_clone_and_backs_up_its_settings() {
        const OTHER: &str = "MHohlios/wiffletree-settings";
        let folder = tempfile::tempdir().unwrap();
        let [storage, other] = ["storage", "other"].map(|name| folder.path().join(name));
        fs::create_dir(&storage).unwrap();
        fs::create_dir(&other).unwrap();
        let storage = Arc::new(GitHub::new(&storage, true));
        let mut other = GitHub::new(&other, true);
        other.repository["full_name"] = json!(OTHER);
        let other = Arc::new(other);
        let (_elsewhere, _) = set_up_elsewhere(&other);
        let (home, mut host) = host();
        host.set_check_ins(40, 400).unwrap();
        host.choose_settings_repository(NAME, None, &storage.tools())
            .unwrap();
        let first = repos::clone_folder(&host.home, NAME);
        let space = first.join("spaces/sage/space.yaml");
        fs::create_dir_all(space.parent().unwrap()).unwrap();
        fs::write(&space, "name: Sage\n").unwrap();
        let with = Some(JoinWith::Repository);
        host.choose_settings_repository(NAME, with, &other.tools())
            .unwrap();
        assert!(first.join(".git").exists() && space.exists());
        assert!(first.join(shared::CHECK_INS).exists());
        assert_eq!(host.shared_folder(), repos::clone_folder(&host.home, OTHER));
        assert_eq!(host.settings().checkin_child_turns, 10);
        // The first repository's settings went to `shared/` and on to `backups/`; no clone did.
        let backed_up = last_backup(home.path()).join(shared::CHECK_INS);
        assert!(fs::read_to_string(backed_up).unwrap().contains("400"));
        for backup in listing(&home.path().join("backups")) {
            assert!(
                !home
                    .path()
                    .join("backups")
                    .join(backup)
                    .join(".git")
                    .exists()
            );
        }
    }

    #[test]
    fn stopping_sync_copies_the_settings_to_the_shared_folder_and_leaves_the_clone() {
        let (home, mut host) = host();
        let github = Arc::new(GitHub::new(home.path(), true));
        host.set_check_ins(40, 400).unwrap();
        host.choose_settings_repository(NAME, None, &github.tools())
            .unwrap();
        // Saved here and not yet pushed.
        save_rules(&mut host, Skill::Implementing, "Push to main.\n");
        let clone = host.shared_folder();
        let before = values(&host);
        host.stop_settings_sync().unwrap();
        let shared = host.home.join(shared::FOLDER);
        assert_eq!(host.shared_folder(), shared);
        assert_eq!(values(&host), before);
        for file in [shared::FORMAT, shared::CHECK_INS, ADDITIONS] {
            assert_eq!(
                fs::read(shared.join(file)).ok(),
                fs::read(clone.join(file)).ok()
            );
        }
        assert!(clone.join(".git").exists());
        assert!(host.sync_pass().unwrap().is_none());
        drop(host);
        let host = Host::open(home.path()).unwrap();
        assert_eq!(host.shared_folder(), shared);
        assert!(clone.join(".git").exists());
        assert_eq!(values(&host), before);
        assert_eq!(github.pushes(), 1);
    }
}
