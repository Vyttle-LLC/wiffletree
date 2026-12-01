//! The skills the Claude and Codex CLIs find on this Mac, read from the folders each CLI reads,
//! without inference, and the check that an agent's provider has every skill its text names.
//!
//! Claude reads `~/.claude/skills/<name>/SKILL.md`, commands in `~/.claude/commands`, where a
//! subfolder namespaces them as `folder:name`, and each enabled plugin's `skills` and `commands`
//! as `plugin:name`. Codex reads `~/.agents/skills` and `~/.codex/skills`, at any depth and with
//! its bundled `.system` skills, and each enabled plugin's `skills` as `plugin:name`.
//! `CLAUDE_CONFIG_DIR` and `CODEX_HOME` move the CLIs' own folders, as they move the CLIs'.
use crate::Host;
use anyhow::{Context, Result, bail};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use workspace_core::{
    Job, Provider,
    skills::installed::{InstalledSkill, InstalledSkills, SkillUse},
};

/// How deep Codex's skill folders are searched for a `SKILL.md`.
const MAX_DEPTH: usize = 4;

/// Where each CLI keeps its skills.
#[derive(Clone, Debug)]
pub struct Folders {
    pub home: PathBuf,
    pub claude: PathBuf,
    pub codex: PathBuf,
}
impl Folders {
    /// From `HOME`, `CLAUDE_CONFIG_DIR` and `CODEX_HOME`.
    pub fn from_env() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        Self {
            claude: var("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            codex: var("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            home,
        }
    }
}

/// What the folders hold now; `read_at` is `now`.
pub fn read(folders: &Folders, now: i64) -> InstalledSkills {
    let mut found = Found {
        provider: Provider::Claude,
        skills: BTreeMap::new(),
        unreadable: vec![],
    };
    found.skill_folders(&folders.claude.join("skills"), "", 1);
    found.commands(&folders.claude.join("commands"), "");
    for (plugin, root) in found.claude_plugins(&folders.claude) {
        found.skill_folders(&root.join("skills"), &format!("{plugin}:"), 1);
        found.commands(&root.join("commands"), &format!("{plugin}:"));
    }
    found.provider = Provider::Codex;
    found.skill_folders(&folders.home.join(".agents/skills"), "", MAX_DEPTH);
    found.skill_folders(&folders.codex.join("skills"), "", MAX_DEPTH);
    for (plugin, root) in found.codex_plugins(&folders.codex) {
        found.skill_folders(&root.join("skills"), &format!("{plugin}:"), 1);
    }
    InstalledSkills {
        skills: found.skills.into_values().collect(),
        read_at: Some(now),
        unreadable: found.unreadable,
    }
}

/// The skills found so far for `provider`'s folders and those before, by name, and which
/// providers' skills could not all be read.
struct Found {
    provider: Provider,
    skills: BTreeMap<String, InstalledSkill>,
    unreadable: Vec<String>,
}
impl Found {
    fn add(&mut self, name: String, description: String) {
        let provider = self.provider;
        let skill = self.skills.entry(name.clone()).or_insert(InstalledSkill {
            name,
            description,
            providers: vec![],
            uses: vec![],
        });
        if !skill.providers.contains(&provider) {
            skill.providers.push(provider);
        }
    }
    /// Notes that some of the provider's skills could not be read. The cause can name this Mac's
    /// folders or quote a file, so it stays in the host's log.
    fn note(&mut self, path: &Path, cause: &str) {
        crate::skills::log_once(path, cause);
        let noted = format!("some of {}'s skills", self.provider.label());
        if !self.unreadable.contains(&noted) {
            self.unreadable.push(noted);
        }
    }
    /// The entries of `folder`, or none when it is missing; one that cannot be read is noted.
    fn entries(&mut self, folder: &Path) -> Vec<PathBuf> {
        match fs::read_dir(folder) {
            Ok(entries) => {
                let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                paths.sort();
                paths
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(e) => {
                self.note(folder, &e.to_string());
                vec![]
            }
        }
    }
    /// Each folder under `root` holding a `SKILL.md`, down to `depth` levels, through links.
    /// Its name is the `name` its front matter gives, else the folder's own. Codex names a
    /// skill whose real folder is in a plugin's checkout as that plugin's, through a link too.
    fn skill_folders(&mut self, root: &Path, namespace: &str, depth: usize) {
        for path in self.entries(root) {
            if !path.is_dir() {
                continue;
            }
            let skill = path.join("SKILL.md");
            match fs::metadata(&skill) {
                Ok(file) if file.is_file() => {
                    let (name, description) = front_matter(&skill);
                    let folder = path.file_name().unwrap_or_default().to_string_lossy();
                    let plugin = (self.provider == Provider::Codex && namespace.is_empty())
                        .then(|| codex_plugin(&path))
                        .flatten()
                        .map_or_else(|| namespace.to_owned(), |plugin| format!("{plugin}:"));
                    self.add(
                        format!("{plugin}{}", name.unwrap_or_else(|| folder.into_owned())),
                        description,
                    );
                }
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    self.note(&path, &e.to_string());
                }
                _ if depth > 1 => self.skill_folders(&path, namespace, depth - 1),
                _ => {}
            }
        }
    }
    /// Each `.md` command under `root`, a subfolder adding `folder:` to its name.
    fn commands(&mut self, root: &Path, namespace: &str) {
        for path in self.entries(root) {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            if path.is_dir() {
                self.commands(&path, &format!("{namespace}{stem}:"));
            } else if path.extension().is_some_and(|e| e == "md") {
                self.add(format!("{namespace}{stem}"), front_matter(&path).1);
            }
        }
    }
    /// Claude's enabled plugins, by name, with the folder each is installed in.
    fn claude_plugins(&mut self, claude: &Path) -> Vec<(String, PathBuf)> {
        let read = || -> Result<Vec<(String, PathBuf)>> {
            let Some(settings) = json(&claude.join("settings.json"))? else {
                return Ok(vec![]);
            };
            let installed =
                json(&claude.join("plugins/installed_plugins.json"))?.unwrap_or_default();
            let enabled = settings["enabledPlugins"].as_object().cloned();
            Ok((enabled.unwrap_or_default().into_iter())
                .filter(|(_, on)| on.as_bool() == Some(true))
                .filter_map(|(key, _)| {
                    let path = installed["plugins"][&key][0]["installPath"].as_str()?;
                    Some((plugin_name(&key), PathBuf::from(path)))
                })
                .collect())
        };
        read().unwrap_or_else(|e| {
            self.note(claude, &format!("{e:#}"));
            vec![]
        })
    }
    /// Codex's enabled plugins, by name, each with its newest version in the plugin cache.
    fn codex_plugins(&mut self, codex: &Path) -> Vec<(String, PathBuf)> {
        let config = codex.join("config.toml");
        let text = match fs::read_to_string(&config) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return vec![],
            Err(e) => {
                self.note(&config, &e.to_string());
                return vec![];
            }
        };
        let table: toml::Table = match toml::from_str(&text) {
            Ok(table) => table,
            Err(e) => {
                self.note(&config, e.message());
                return vec![];
            }
        };
        let plugins = table.get("plugins").and_then(|p| p.as_table());
        let enabled = (plugins.into_iter().flatten())
            .filter(|(_, plugin)| plugin.get("enabled").and_then(|e| e.as_bool()) == Some(true));
        let keys: Vec<String> = enabled.map(|(key, _)| key.clone()).collect();
        keys.into_iter()
            .filter_map(|key| {
                let (name, marketplace) = key.split_once('@')?;
                let versions = codex.join("plugins/cache").join(marketplace).join(name);
                let newest = (self.entries(&versions).into_iter())
                    .filter(|path| path.is_dir())
                    .max_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok())?;
                Some((name.to_owned(), newest))
            })
            .collect()
    }
}

/// A JSON file's contents, or `None` when it is missing.
fn json(path: &Path) -> Result<Option<serde_json::Value>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).with_context(|| path.display().to_string())?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => bail!("{}: {e}", path.display()),
    }
}

/// The plugin whose checkout holds the skill folder `path` resolves to, as
/// `<checkout>/skills/<skill>` with a `.codex-plugin/plugin.json` naming it.
fn codex_plugin(path: &Path) -> Option<String> {
    let checkout = fs::canonicalize(path).ok()?.parent()?.parent()?.to_owned();
    let manifest = json(&checkout.join(".codex-plugin/plugin.json")).ok()??;
    manifest["name"].as_str().map(Into::into)
}

/// "reviso" of "reviso@reviso".
fn plugin_name(key: &str) -> String {
    key.split_once('@').map_or(key, |(name, _)| name).to_owned()
}

/// A skill file's `name` and `description`, from its YAML front matter.
fn front_matter(path: &Path) -> (Option<String>, String) {
    let text = fs::read_to_string(path).unwrap_or_default();
    let header = (text.strip_prefix("---\n"))
        .and_then(|rest| rest.split_once("\n---").map(|(header, _)| header));
    let fields: serde_yaml::Value = header
        .and_then(|header| serde_yaml::from_str(header).ok())
        .unwrap_or_default();
    let field = |key| fields[key].as_str().map(|s| s.trim().to_owned());
    (field("name"), field("description").unwrap_or_default())
}

impl Host {
    /// Takes a fresh read of the CLIs' skill folders.
    pub fn record_installed_skills(&mut self, installed: InstalledSkills) {
        self.installed_skills = installed;
    }
    /// The installed skills, each with the configured verifiers whose instruction names it and
    /// the provider each one's row resolves to now, for the Workspace.
    pub(crate) fn installed_skills(&self) -> InstalledSkills {
        let mut listing = self.installed_skills.clone();
        let verifiers = self.settings().verification.verifiers;
        for verifier in verifiers {
            let Some(instruction) = verifier.instruction.as_deref() else {
                continue;
            };
            let named: Vec<String> = (listing.named_in(instruction))
                .map(|skill| skill.name.clone())
                .collect();
            if named.is_empty() {
                continue;
            }
            let job = Job::Verifier {
                focus: verifier.focus.clone(),
            };
            let provider =
                (self.resolve_job(None, &job, false, false).ok()).map(|pick| pick.profile.provider);
            for skill in (listing.skills.iter_mut()).filter(|s| named.contains(&s.name)) {
                skill.uses.push(SkillUse {
                    by: format!("{} verifier", verifier.focus),
                    provider,
                });
            }
        }
        // A member on `other` has no provider until its council is convened on a ticket.
        for council in self.skills().councils() {
            let Ok(text) = council.parsed() else {
                continue;
            };
            for (at, member) in text.header.members.iter().enumerate() {
                let checked = crate::councils::member_text(&council, &text, &member.duty);
                let named: Vec<String> = (listing.named_in(&checked))
                    .map(|skill| skill.name.clone())
                    .collect();
                for skill in (listing.skills.iter_mut()).filter(|s| named.contains(&s.name)) {
                    skill.uses.push(SkillUse {
                        by: format!("{}'s member {}", text.header.name, at + 1),
                        provider: member.provider.provider(),
                    });
                }
            }
        }
        listing
    }
    /// Refuses to start an agent on `provider` whose `text` names an installed skill that
    /// `provider` does not have.
    pub(crate) fn check_named_skills(&self, text: &str, provider: Provider) -> Result<()> {
        match self.installed_skills.refusal(text, provider) {
            Some(refusal) => bail!(
                "{refusal}. Install it for {}, or name a skill it has.",
                provider.label()
            ),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn skill(folder: &Path, description: &str) {
        let name = folder.file_name().unwrap().to_string_lossy();
        let text = format!("---\nname: {name}\ndescription: {description}\n---\n\n# {name}\n");
        write(&folder.join("SKILL.md"), &text);
    }
    fn folders(home: &Path) -> Folders {
        Folders {
            home: home.into(),
            claude: home.join(".claude"),
            codex: home.join(".codex"),
        }
    }
    fn providers(installed: &InstalledSkills) -> Vec<(String, Vec<Provider>)> {
        (installed.skills.iter())
            .map(|s| (s.name.clone(), s.providers.clone()))
            .collect()
    }

    #[test]
    fn each_cli_lists_the_skills_in_the_folders_it_reads() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let sources = home.join("sources");
        // Claude's own skills, one through a link as agent-deps installs them.
        skill(&sources.join("nix"), "Nix flakes");
        fs::create_dir_all(home.join(".claude/skills")).unwrap();
        symlink(sources.join("nix"), home.join(".claude/skills/nix")).unwrap();
        skill(&home.join(".claude/skills/both"), "Both have it");
        write(
            &home.join(".claude/commands/opsx/apply.md"),
            "---\ndescription: Apply\n---\n",
        );
        // A Claude plugin, enabled, with a skill and a command; and one not enabled.
        let reviso = home.join("cache/reviso/0.14.0");
        skill(&reviso.join("skills/reviso"), "Review");
        write(
            &reviso.join("commands/style.md"),
            "---\ndescription: Style review\n---\n",
        );
        skill(&home.join("cache/off/1.0/skills/off"), "Disabled");
        write(
            &home.join(".claude/settings.json"),
            r#"{"enabledPlugins": {"reviso@reviso": true, "off@off": false}}"#,
        );
        let installed = serde_json::json!({"version": 2, "plugins": {
            "reviso@reviso": [{"installPath": reviso}],
            "off@off": [{"installPath": home.join("cache/off/1.0")}],
        }});
        write(
            &home.join(".claude/plugins/installed_plugins.json"),
            &installed.to_string(),
        );
        // Codex: ~/.agents/skills, its own skills with the bundled .system ones, and a plugin.
        skill(&home.join(".agents/skills/both"), "Both have it");
        skill(&home.join(".codex/skills/.system/imagegen"), "Images");
        skill(
            &home.join(".codex/plugins/cache/openai/pdf/26.1/skills/pdf"),
            "PDFs",
        );
        write(
            &home.join(".codex/config.toml"),
            "[plugins.\"pdf@openai\"]\nenabled = true\n",
        );

        let installed = read(&folders(home), 7);

        use Provider::{Claude, Codex};
        assert_eq!(
            providers(&installed),
            [
                ("both".into(), vec![Claude, Codex]),
                ("imagegen".into(), vec![Codex]),
                ("nix".into(), vec![Claude]),
                ("opsx:apply".into(), vec![Claude]),
                ("pdf:pdf".into(), vec![Codex]),
                ("reviso:reviso".into(), vec![Claude]),
                ("reviso:style".into(), vec![Claude]),
            ]
        );
        assert_eq!(installed.skills[2].description, "Nix flakes");
        assert_eq!(installed.read_at, Some(7));
        assert!(installed.unreadable.is_empty());
    }

    #[test]
    fn a_folder_that_cannot_be_read_is_noted_and_the_rest_still_listed() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        skill(&home.join(".claude/skills/nix"), "Nix");
        let locked = home.join(".agents/skills");
        skill(&locked.join("hidden"), "Hidden");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let installed = read(&folders(home), 1);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            providers(&installed),
            [("nix".into(), vec![Provider::Claude])]
        );
        assert_eq!(installed.unreadable, ["some of Codex's skills"]);
    }

    #[test]
    fn a_settings_file_that_cannot_be_read_is_noted_without_its_text_or_path() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let config = home.join(".codex/config.toml");
        let text = "key = planted text\n";
        write(&config, text);
        write(&home.join(".claude/settings.json"), "planted text");
        let installed = read(&folders(home), 1);
        assert_eq!(
            installed.unreadable,
            ["some of Claude's skills", "some of Codex's skills"]
        );
        // The log has the cause, without the line of the file it is about.
        let error = toml::from_str::<toml::Table>(text).unwrap_err();
        assert!(!crate::skills::log_once(&config, error.message()));
        assert!(!error.message().contains("planted"));
    }

    #[test]
    fn an_unreadable_skill_folder_inside_a_readable_one_is_noted() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        skill(&home.join(".claude/skills/nix"), "Nix");
        let locked = home.join(".claude/skills/locked");
        skill(&locked, "Hidden");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let installed = read(&folders(home), 1);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            providers(&installed),
            [("nix".into(), vec![Provider::Claude])]
        );
        assert_eq!(installed.unreadable, ["some of Claude's skills"]);
    }

    #[test]
    fn codex_names_a_linked_skill_from_a_plugins_checkout_as_the_plugins() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let checkout = home.join("deps/claudex-loop/checkout");
        skill(&checkout.join("skills/codex-review"), "Review a plan");
        write(
            &checkout.join(".codex-plugin/plugin.json"),
            r#"{"name": "claudex-loop"}"#,
        );
        for linked in [".claude/skills", ".agents/skills"] {
            fs::create_dir_all(home.join(linked)).unwrap();
            let link = home.join(linked).join("codex-review");
            symlink(checkout.join("skills/codex-review"), link).unwrap();
        }

        let installed = read(&folders(home), 1);

        assert_eq!(
            providers(&installed),
            [
                ("claudex-loop:codex-review".into(), vec![Provider::Codex]),
                ("codex-review".into(), vec![Provider::Claude]),
            ]
        );
    }

    #[test]
    fn missing_folders_list_nothing_and_note_nothing() {
        let home = tempfile::tempdir().unwrap();
        let installed = read(&folders(home.path()), 1);
        assert!(installed.skills.is_empty() && installed.unreadable.is_empty());
    }
}
