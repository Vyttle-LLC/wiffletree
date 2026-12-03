//! The skills the Claude and Codex CLIs find on this Mac, and which of them a text names.
//!
//! A text names a skill only when a backticked span is exactly its name, or when its namespaced
//! `plugin:skill` name appears as a word. Many skill names are ordinary words, such as `nix`, so a
//! plain "nix develop" names nothing.
use crate::Provider;
use serde::{Deserialize, Serialize};

/// What the CLIs' skill folders held when the host last read them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledSkills {
    /// By name.
    pub skills: Vec<InstalledSkill>,
    /// When the folders were read, in milliseconds; `None` before the first read.
    #[serde(default)]
    pub read_at: Option<i64>,
    /// What could not be read, as "some of Claude's skills"; the host's log has the cause.
    #[serde(default)]
    pub unreadable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledSkill {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The CLIs that have it, Claude before Codex.
    pub providers: Vec<Provider>,
    /// Where Wiffletree's texts name it.
    #[serde(default)]
    pub uses: Vec<SkillUse>,
}

/// A text of Wiffletree's that names an installed skill, and the provider it runs on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUse {
    /// Such as "Style verifier".
    pub by: String,
    /// `None` when its row has no choice that can run on this Mac.
    pub provider: Option<Provider>,
}

impl InstalledSkill {
    /// The provider of a use that does not have this skill.
    pub fn missing_on(&self) -> impl Iterator<Item = Provider> + '_ {
        (self.uses.iter())
            .filter_map(|used| used.provider)
            .filter(|provider| !self.providers.contains(provider))
    }
}

impl InstalledSkills {
    /// The installed skills `text` names.
    pub fn named_in<'a>(&'a self, text: &str) -> impl Iterator<Item = &'a InstalledSkill> {
        let spans = backticked(text);
        (self.skills.iter()).filter(move |skill| {
            spans.contains(&skill.name.as_str())
                || (skill.name.contains(':') && names_as_word(text, &skill.name))
        })
    }
    /// Why an agent on `provider` given `text` may not start: each skill it names that
    /// `provider` does not have, with the providers that do.
    pub fn refusal(&self, text: &str, provider: Provider) -> Option<String> {
        let lacking: Vec<String> = (self.named_in(text))
            .filter(|skill| !skill.providers.contains(&provider))
            .map(|skill| {
                let others: Vec<&str> = skill.providers.iter().map(|p| p.label()).collect();
                format!(
                    "{} does not have `{}` on this Mac, and {} does",
                    provider.label(),
                    skill.name,
                    others.join(" and ")
                )
            })
            .collect();
        (!lacking.is_empty()).then(|| lacking.join("; "))
    }
}

/// The contents of each `code span` in `text`.
fn backticked(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

/// `name` appears in `text` with no name character on either side.
fn names_as_word(text: &str, name: &str) -> bool {
    let part_of_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':');
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(part_of_name) && !after.is_some_and(part_of_name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, providers: &[Provider]) -> InstalledSkill {
        InstalledSkill {
            name: name.into(),
            description: String::new(),
            providers: providers.to_vec(),
            uses: vec![],
        }
    }
    fn installed() -> InstalledSkills {
        InstalledSkills {
            skills: vec![
                skill("nix", &[Provider::Claude]),
                skill(
                    "openspec-apply-change",
                    &[Provider::Claude, Provider::Codex],
                ),
                skill("reviso:style", &[Provider::Claude]),
                skill("reviso:reviso", &[Provider::Claude, Provider::Codex]),
            ],
            read_at: Some(1),
            unreadable: vec![],
        }
    }
    fn named(text: &str) -> Vec<String> {
        let installed = installed();
        installed.named_in(text).map(|s| s.name.clone()).collect()
    }

    #[test]
    fn a_backticked_name_or_a_namespaced_one_names_a_skill() {
        assert_eq!(named("Use `nix` for the checks"), ["nix"]);
        assert_eq!(named("Run reviso:style with Codex"), ["reviso:style"]);
        assert_eq!(named("Run `reviso:style`."), ["reviso:style"]);
    }

    #[test]
    fn a_skills_name_as_an_ordinary_word_names_nothing() {
        assert!(named("run the checks in nix develop").is_empty());
        // The span must be exactly the name, not a command that starts with it.
        assert!(named("Run `nix develop --command cargo test`").is_empty());
        // Nor part of a longer namespaced name.
        assert!(named("Run reviso:style-guide and xreviso:style").is_empty());
    }

    #[test]
    fn a_name_no_cli_has_is_not_recognised() {
        assert!(named("Use `claudex-review` and termic:review").is_empty());
    }

    #[test]
    fn a_codex_start_naming_a_claude_only_skill_is_refused_naming_who_has_it() {
        let installed = installed();
        assert_eq!(
            installed.refusal("Run reviso:style with Codex", Provider::Codex),
            Some("Codex does not have `reviso:style` on this Mac, and Claude does".into())
        );
        assert_eq!(
            installed.refusal("Run reviso:style", Provider::Claude),
            None
        );
    }

    #[test]
    fn a_skill_both_providers_have_starts_on_either() {
        let installed = installed();
        for provider in [Provider::Claude, Provider::Codex] {
            assert_eq!(
                installed.refusal("Use `openspec-apply-change`", provider),
                None
            );
        }
    }
}
