//! The models a provider's CLI offers on this machine, and the lineup this app knows without
//! asking it: the catalog shown until a CLI lists its own, each provider's usual efforts and the
//! short names reasons use.
use crate::{Provider, ProviderStatus};
use serde::{Deserialize, Serialize};

/// A model a provider offers, with the efforts it reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub provider: Provider,
    pub model: String,
    pub label: String,
    pub efforts: Vec<String>,
    /// What a choice that follows the newest model of its family runs today, such as
    /// "Opus 5.5"; none for a pinned model or when the CLI has not said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
}

/// What a provider's CLI says about itself: whether it is installed and signed in, and the
/// models it lists, none when it could not list them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderReport {
    pub status: ProviderStatus,
    pub models: Vec<ModelOption>,
}

/// A model this app knows without asking its CLI.
struct Known {
    provider: Provider,
    model: &'static str,
    label: &'static str,
    /// What reasons call it.
    name: &'static str,
}
const LINEUP: [Known; 8] = [
    Known {
        provider: Provider::Claude,
        model: "opus",
        label: "Opus · latest",
        name: "Opus",
    },
    Known {
        provider: Provider::Claude,
        model: "fable",
        label: "Fable · latest",
        name: "Fable",
    },
    Known {
        provider: Provider::Claude,
        model: "sonnet",
        label: "Sonnet · latest",
        name: "Sonnet",
    },
    Known {
        provider: Provider::Claude,
        model: "haiku",
        label: "Haiku · latest",
        name: "Haiku",
    },
    Known {
        provider: Provider::Codex,
        model: "gpt-latest-astra",
        label: "Astra · latest",
        name: "Astra · latest",
    },
    Known {
        provider: Provider::Codex,
        model: "gpt-latest-sol",
        label: "Sol · latest",
        name: "Sol · latest",
    },
    Known {
        provider: Provider::Codex,
        model: "gpt-latest-terra",
        label: "Terra · latest",
        name: "Terra · latest",
    },
    Known {
        provider: Provider::Codex,
        model: "gpt-latest-luna",
        label: "Luna · latest",
        name: "Luna · latest",
    },
];

/// The catalog shown until a provider's CLI lists its own models. It reports no efforts, so
/// each model offers its provider's usual ones.
pub fn fallback_catalog() -> Vec<ModelOption> {
    (LINEUP.iter())
        .map(|known| ModelOption {
            provider: known.provider,
            model: known.model.into(),
            label: known.label.into(),
            efforts: vec![],
            now: None,
        })
        .collect()
}

/// The efforts a provider's models usually offer, for a model whose own are not known.
pub fn usual_efforts(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude => &["low", "medium", "high", "xhigh", "max"],
        Provider::Codex => &["minimal", "low", "medium", "high", "xhigh", "max", "ultra"],
    }
}

/// "Opus" for `opus`, "Sol · latest" for `gpt-latest-sol` and "GPT 6.2 Sol" for `gpt-6.2-sol`,
/// as reasons name a model; any other model this app does not know by its ID.
pub fn model_name(provider: Provider, model: &str) -> String {
    let known = LINEUP
        .iter()
        .find(|known| known.provider == provider && known.model == model);
    match known {
        Some(known) => known.name.to_owned(),
        None if provider == Provider::Codex && codex_family(model).is_some() => (model.split('-'))
            .map(|part| match part {
                "gpt" => "GPT".to_owned(),
                part => crate::capitalized(part),
            })
            .collect::<Vec<_>>()
            .join(" "),
        None => model.to_owned(),
    }
}

/// How a Codex model that follows the newest of its family is stored: `gpt-latest-sol`.
const CODEX_LATEST: &str = "gpt-latest-";

/// The stored Codex model that follows the newest ID of `family`.
pub fn codex_latest(family: &str) -> String {
    format!("{CODEX_LATEST}{family}")
}

/// The family a Codex model follows, `sol` for `gpt-latest-sol`; none for an exact ID.
pub fn followed_family(model: &str) -> Option<&str> {
    model.strip_prefix(CODEX_LATEST)
}

/// A versioned Codex ID's family, its last segment: `sol` for `gpt-6.2-sol`; none for an ID
/// without a version.
pub fn codex_family(model: &str) -> Option<&str> {
    codex_version(model)?;
    let (_version, rest) = model.strip_prefix("gpt-")?.split_once('-')?;
    rest.rsplit('-').next()
}

/// Whether a choice moves to the newest model of its family: a Claude alias or a Codex
/// family-latest value, never an exact version.
pub fn follows_newest(provider: Provider, model: &str) -> bool {
    match provider {
        Provider::Claude => !model.starts_with("claude-"),
        Provider::Codex => followed_family(model).is_some(),
    }
}

/// A Codex ID's version as numbers, `[6, 2]` for `gpt-6.2-sol`, so 6.2 > 6.1 > 6 > 5.6.
fn codex_version(model: &str) -> Option<Vec<u32>> {
    let version = model.strip_prefix("gpt-")?.split('-').next()?;
    version.split('.').map(|part| part.parse().ok()).collect()
}

/// The newest exact Codex model of `family` among `models`, by numeric version.
pub fn newest_in_family<'a>(family: &str, models: &'a [ModelOption]) -> Option<&'a ModelOption> {
    (models.iter())
        .filter(|m| m.provider == Provider::Codex && codex_family(&m.model) == Some(family))
        .filter_map(|m| Some((codex_version(&m.model)?, m)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, m)| m)
}

/// The ID a family-latest Codex model starts on when neither the CLI's list nor an earlier
/// start says: the newest every supported Codex CLI lists, Sol's for a family it did not know.
pub fn built_in_newest(family: &str) -> &'static str {
    match family {
        "astra" => "gpt-6-astra",
        "terra" => "gpt-6.1-terra",
        "luna" => "gpt-6-luna",
        _ => "gpt-6.1-sol",
    }
}

/// The Codex CLI's `listed` models with a "Sol · latest" choice for each family first, newest
/// family first, each saying what it runs now; the exact IDs follow, pinned.
pub fn with_codex_latest(listed: Vec<ModelOption>) -> Vec<ModelOption> {
    let mut newest: Vec<&ModelOption> = vec![];
    for model in &listed {
        let Some(family) = codex_family(&model.model) else {
            continue;
        };
        if !newest
            .iter()
            .any(|m| codex_family(&m.model) == Some(family))
            && let Some(top) = newest_in_family(family, &listed)
        {
            newest.push(top);
        }
    }
    newest.sort_by_key(|m| std::cmp::Reverse(codex_version(&m.model)));
    let mut catalog: Vec<ModelOption> = (newest.into_iter())
        .map(|top| {
            let family = codex_family(&top.model).unwrap_or_default();
            ModelOption {
                provider: Provider::Codex,
                model: codex_latest(family),
                label: format!("{} · latest", crate::capitalized(family)),
                efforts: top.efforts.clone(),
                now: Some(top.label.clone()),
            }
        })
        .collect();
    catalog.extend(listed);
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codex(model: &str) -> ModelOption {
        ModelOption {
            provider: Provider::Codex,
            model: model.into(),
            label: model.to_uppercase(),
            efforts: vec![],
            now: None,
        }
    }

    #[test]
    fn a_family_resolves_to_its_newest_id_by_numeric_version() {
        let listed: Vec<ModelOption> = [
            "gpt-5.6-luna",
            "gpt-6-luna",
            "gpt-6.1-sol",
            "gpt-6.2-sol",
            "gpt-6.10-sol",
            "gpt-6.3-astra",
        ]
        .map(codex)
        .into();
        let newest = |family| newest_in_family(family, &listed).map(|m| m.model.as_str());
        assert_eq!(newest("luna"), Some("gpt-6-luna"));
        assert_eq!(newest("sol"), Some("gpt-6.10-sol"));
        assert_eq!(newest("terra"), None);
        assert_eq!(codex_family("gpt-6.2-sol"), Some("sol"));
        assert_eq!(codex_family("gpt-6.2"), None);
        assert_eq!(codex_family("codex-mini-latest"), None);
        assert_eq!(followed_family("gpt-latest-sol"), Some("sol"));
        assert_eq!(followed_family("gpt-6.2-sol"), None);
    }

    #[test]
    fn the_codex_catalog_offers_each_family_latest_above_its_pinned_ids() {
        let listed: Vec<ModelOption> =
            ["gpt-6.2-sol", "gpt-6-luna", "gpt-6.1-sol", "gpt-6.3-astra"]
                .map(codex)
                .into();
        let catalog = with_codex_latest(listed.clone());
        let models: Vec<&str> = catalog.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(
            models[..3],
            ["gpt-latest-astra", "gpt-latest-sol", "gpt-latest-luna"]
        );
        assert_eq!(catalog[3..], listed[..]);
        assert_eq!(catalog[1].label, "Sol · latest");
        assert_eq!(catalog[1].now.as_deref(), Some("GPT-6.2-SOL"));
        assert!(follows_newest(Provider::Codex, &catalog[1].model));
        assert!(!follows_newest(Provider::Codex, "gpt-6.2-sol"));
        assert!(follows_newest(Provider::Claude, "opus"));
        assert!(!follows_newest(Provider::Claude, "claude-opus-5-5"));
    }

    #[test]
    fn the_fallback_catalog_names_no_codex_version_and_lists_fable() {
        let catalog = fallback_catalog();
        assert!(catalog.iter().any(|m| m.model == "fable"));
        let codex = catalog.iter().filter(|m| m.provider == Provider::Codex);
        assert!(
            codex
                .clone()
                .all(|m| follows_newest(Provider::Codex, &m.model))
        );
        assert_eq!(
            model_name(Provider::Codex, "gpt-latest-sol"),
            "Sol · latest"
        );
        assert_eq!(model_name(Provider::Codex, "gpt-6.2-sol"), "GPT 6.2 Sol");
    }
}
