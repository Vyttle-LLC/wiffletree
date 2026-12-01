//! Council skills in the shared folder's `skills/councils`, one folder per council, through the
//! skill store's atomic writes and history. Code council and Second opinion ship with
//! Wiffletree and take the human's rules or a rewrite; a council of the human's own is all
//! their text, kept as its folder's `rewrite.md`. Only the human's commands write here.
use crate::skills::{Place, SkillStore, check_text, history_entries, read_edits, readable_edits};
use crate::*;
use workspace_core::council::{CouncilSkill, CouncilText, Seat};
use workspace_core::skills::{Change, Edits, History, Rewritten};

/// The councils' folder in the skills folder.
pub(crate) const FOLDER: &str = "councils";

/// The longest folder name a Mac's disk takes, in bytes.
const MAX_FOLDER_NAME: usize = 255;

/// The stock councils, by slug.
const STOCK: [(&str, &str); 2] = [
    (
        "code-council",
        include_str!("../skills/councils/code-council.md"),
    ),
    (
        "second-opinion",
        include_str!("../skills/councils/second-opinion.md"),
    ),
];

fn stock(slug: &str) -> Option<&'static str> {
    STOCK
        .iter()
        .find(|(s, _)| *s == slug)
        .map(|(_, text)| *text)
}
/// A stock council's version, from its body's heading, as "v1" in "# Code council — v1".
fn stock_version(text: &str) -> String {
    let body = CouncilText::parse(text).map(|c| c.body).unwrap_or_default();
    workspace_core::skills::version(&body).to_owned()
}
/// A folder name for a council called `name`: lowercase words joined by dashes.
fn slug_of(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    match words.is_empty() {
        true => "council".into(),
        false => words.join("-"),
    }
}
/// Whether `slug` is a plain folder name: lowercase ASCII letters, digits and dashes, no longer
/// than a Mac's disk takes.
fn is_folder_name(slug: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=MAX_FOLDER_NAME).contains(&slug.len()) && slug.bytes().all(allowed)
}

impl SkillStore<'_> {
    /// Where the council in folder `slug` is kept: the one check every caller goes through, as
    /// a command names the slug. Refuses a name that is no plain folder name, and a link
    /// on the way to the folder or its files.
    fn council_place(&self, slug: &str) -> Result<Place> {
        ensure!(is_folder_name(slug), "That is not a council's folder name");
        self.refuse_links(&format!("{FOLDER}/{slug}"))?;
        Ok(Place {
            folder: self.root.join(FOLDER).join(slug),
            key: format!("skills/{FOLDER}/{slug}/"),
            stock_version: stock(slug).map(stock_version).unwrap_or_default(),
        })
    }
    /// Every council: the stock ones first, then the human's own by folder name. A folder whose
    /// council was deleted, or whose name is not one a council is saved under, is left out.
    pub fn councils(&self) -> Vec<CouncilSkill> {
        let mut slugs: Vec<String> = STOCK.iter().map(|(slug, _)| (*slug).into()).collect();
        let mut own: Vec<String> = (self.refuse_links(FOLDER))
            .and_then(|()| Ok(fs::read_dir(self.root.join(FOLDER))?))
            .map(|entries| {
                (entries.flatten())
                    .filter(|entry| entry.path().is_dir())
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|slug| is_folder_name(slug) && stock(slug).is_none())
                    .collect()
            })
            .unwrap_or_default();
        own.sort();
        slugs.extend(own);
        (slugs.iter())
            .map(|slug| self.council(slug))
            .filter(|council| {
                council.is_stock() || council.rewrite.is_some() || council.unreadable.is_some()
            })
            .collect()
    }
    /// The council in folder `slug`, as its files hold it.
    pub fn council(&self, slug: &str) -> CouncilSkill {
        let (edits, unreadable, newest) = match self.council_place(slug) {
            Ok(place) => {
                let (edits, unreadable) = read_edits(&place.folder);
                let newest = history_entries(&place.folder).pop().map(|entry| entry.name);
                (edits, unreadable, newest)
            }
            Err(refused) => (Edits::default(), Some(refused.to_string()), None),
        };
        let Edits { rules, rewrite } = edits;
        let stock = stock(slug);
        let version = match (stock, newest) {
            (Some(stock), None) => stock_version(stock),
            (_, Some(newest)) => newest,
            (None, None) => String::new(),
        };
        CouncilSkill {
            slug: slug.into(),
            stock: stock.map(Into::into),
            rewrite: rewrite.map(|rewrite| rewrite.text),
            rules: match stock {
                Some(_) => rules,
                None => String::new(),
            },
            version,
            unreadable,
            warnings: vec![],
        }
    }
    /// The council named `name`, ignoring case and surrounding spaces, or in folder `name`.
    pub fn council_named(&self, name: &str) -> Option<CouncilSkill> {
        let wanted = name.trim();
        (self.councils().into_iter()).find(|council| {
            council.slug.eq_ignore_ascii_case(wanted) || same_name(&council.name(), wanted)
        })
    }
    /// Saves a council's whole text: a new council of the human's own when `slug` is `None`, or
    /// that council's new text, a rewrite for a stock one. Refuses a text that cannot be read as
    /// a council, one over the limit, and a name another council has. Answers with the slug.
    pub fn save_council(&self, slug: Option<&str>, text: &str) -> Result<String> {
        check_text("The council", text)?;
        let name = CouncilText::parse(text)?.header.name;
        let others = self.councils();
        if let Some(other) = (others.iter())
            .filter(|other| Some(other.slug.as_str()) != slug)
            .find(|other| same_name(&other.name(), &name))
        {
            bail!("Another council is named {}", other.name());
        }
        let mut text = text.to_owned();
        let slug = match slug {
            Some(slug) => {
                self.council_place(slug)?;
                let council = self.council(slug);
                ensure!(
                    council.is_stock() || council.rewrite.is_some(),
                    "There is no council {slug}"
                );
                // A stock council's rules move into its rewrite's end, as for any skill.
                if !council.rules.trim().is_empty() {
                    text = format!(
                        "{}\n\n## Your own rules for {}\n{}",
                        text.trim_end(),
                        council.name(),
                        council.rules.trim_end()
                    );
                    check_text("The council", &text)?;
                }
                slug.to_owned()
            }
            None => {
                let slug = self.new_slug(&name);
                ensure!(
                    slug.len() <= MAX_FOLDER_NAME,
                    "The council's name is too long for a folder's name; use a shorter one"
                );
                slug
            }
        };
        let place = self.council_place(&slug)?;
        let rewrite = Rewritten {
            text,
            base: stock(&slug).unwrap_or_default().into(),
        };
        let edits = Edits {
            rules: String::new(),
            rewrite: Some(rewrite),
        };
        readable_edits(&place.folder)?;
        self.change_council_or_method(&place, Change::SavedRewrite, edits)?;
        Ok(slug)
    }
    /// A folder name for a new council called `name` that no folder has, history included.
    fn new_slug(&self, name: &str) -> String {
        let base = slug_of(name);
        let taken =
            |slug: &str| stock(slug).is_some() || self.root.join(FOLDER).join(slug).exists();
        (1..)
            .map(|n| match n {
                1 => base.clone(),
                n => format!("{base}-{n}"),
            })
            .find(|slug| !taken(slug))
            .expect("a free name")
    }
    /// Saves the human's rules for a stock council, which every member gets after its stock
    /// text; an empty text removes them.
    pub fn save_council_rules(&self, slug: &str, rules: &str) -> Result<()> {
        ensure!(
            stock(slug).is_some(),
            "Only a stock council takes rules; edit your own council's text instead"
        );
        check_text("Your rules", rules)?;
        let place = self.council_place(slug)?;
        // A rewrite holds the rules at its end; saving rules here would drop it.
        ensure!(
            readable_edits(&place.folder)?.rewrite.is_none(),
            "This council is rewritten, so its rules are part of its text. Edit them there, or reset it to stock first."
        );
        let edits = Edits {
            rules: rules.into(),
            rewrite: None,
        };
        self.change_council_or_method(&place, Change::SavedRules, edits)
    }
    /// Returns a stock council to its stock text with no rules.
    pub fn reset_council(&self, slug: &str) -> Result<()> {
        ensure!(
            stock(slug).is_some(),
            "Only a stock council can be reset; delete your own instead"
        );
        let place = self.council_place(slug)?;
        self.change_council_or_method(&place, Change::ResetToStock, Edits::default())
    }
    /// Deletes a council of the human's own, keeping its history.
    pub fn delete_council(&self, slug: &str) -> Result<()> {
        ensure!(
            stock(slug).is_none(),
            "A stock council cannot be deleted; reset it instead"
        );
        let place = self.council_place(slug)?;
        ensure!(
            readable_edits(&place.folder)?.rewrite.is_some(),
            "There is no council {slug}"
        );
        self.change_council_or_method(&place, Change::Deleted, Edits::default())
    }
    /// Makes the state a history entry holds current, as a new entry.
    pub fn restore_council(&self, slug: &str, entry: &str) -> Result<()> {
        let place = self.council_place(slug)?;
        let recorded = (history_entries(&place.folder).into_iter())
            .find(|recorded| recorded.name == entry)
            .with_context(|| format!("The council has no history entry {entry}"))?;
        let restored = recorded.entry.map_err(anyhow::Error::msg)?;
        if let Some(rewrite) = &restored.edits.rewrite {
            let name = CouncilText::parse(&rewrite.text)?.header.name;
            let taken = (self.councils().iter())
                .any(|other| other.slug != slug && same_name(&other.name(), &name));
            ensure!(!taken, "Another council is named {name}");
        }
        let change = Change::Restored {
            entry: entry.into(),
        };
        self.change_council_or_method(&place, change, restored.edits)
    }
    /// Newest first, as the council's page lists them.
    pub fn council_history(&self, slug: &str) -> Result<History> {
        let mut entries = history_entries(&self.council_place(slug)?.folder);
        entries.reverse();
        Ok(History {
            entries,
            machine: sync::machine_name(),
        })
    }
}

/// What a member is checked for installed skills: its duty, the council's body and the human's
/// rules for it.
pub(crate) fn member_text(council: &CouncilSkill, text: &CouncilText, duty: &str) -> String {
    format!("{duty}\n{}\n{}", text.body, council.rules)
}

impl Host {
    /// Every council, each with what a member's text names that its provider lacks.
    pub(crate) fn councils(&self) -> Vec<CouncilSkill> {
        let mut councils = self.skills().councils();
        for council in &mut councils {
            council.warnings = self.council_warnings(council);
        }
        councils
    }
    /// For each member whose text names an installed skill its provider does not have, a
    /// warning; `other` is checked on both providers.
    fn council_warnings(&self, council: &CouncilSkill) -> Vec<String> {
        let Ok(text) = council.parsed() else {
            return vec![];
        };
        let mut warnings = vec![];
        for (at, member) in text.header.members.iter().enumerate() {
            let checked = member_text(council, &text, &member.duty);
            let providers = match member.provider.provider() {
                Some(provider) => vec![provider],
                None => PROVIDERS.to_vec(),
            };
            for provider in providers {
                if let Some(refusal) = self.installed_skills.refusal(&checked, provider) {
                    let on = match member.provider {
                        Seat::Other => format!(" when it runs on {}", provider.label()),
                        _ => String::new(),
                    };
                    warnings.push(format!(
                        "Member {}{on}: {refusal}. Convening is refused until the skill is installed for {} or the member moves to the other provider.",
                        at + 1,
                        provider.label()
                    ));
                }
            }
        }
        warnings
    }
    /// The councils a coordinator may convene, each with its "Use it" line, its members'
    /// providers and how they work. One that cannot be read is left out.
    pub(crate) fn councils_context(&self) -> Value {
        let listed: Vec<Value> = (self.skills().councils().iter())
            .filter(|council| council.unreadable.is_none())
            .filter_map(|council| {
                let text = council.parsed().ok()?;
                let members: Vec<&str> = (text.header.members.iter())
                    .map(|m| m.provider.id())
                    .collect();
                Some(json!({
                    "name": text.header.name,
                    "use_it": text.header.use_it,
                    "members": members,
                    "mode": text.header.mode,
                    "if_spent": text.header.if_spent,
                }))
            })
            .collect();
        Value::Array(listed)
    }
    /// The council in `slug` as it is now, with its warnings.
    pub(crate) fn council_state(&self, slug: &str) -> CouncilSkill {
        let mut council = self.skills().council(slug);
        council.warnings = self.council_warnings(&council);
        council
    }
}
