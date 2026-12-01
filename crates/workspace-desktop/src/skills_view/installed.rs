//! The Skills page's Installed list: the skills the Claude and Codex CLIs find on this Mac,
//! read-only, each with the providers that have it and the verifiers whose instruction names it.
use super::*;
use workspace_core::skills::installed::{InstalledSkill, InstalledSkills};

/// How many skills show until the human asks for all.
const FOLDED: usize = 8;
const CHECK_COVERS: &str = "Before an agent starts, Wiffletree checks that its provider has each skill its instructions name, in backticks such as `nix` or as plugin:skill such as reviso:style. A plain word is never a skill's name, and a name no CLI has here isn't checked.";
const WORKSPACE_ROWS: &str = "The marks show the providers the Workspace's rows in Who runs what use. A Space that overrides a verifier's row is checked against its own row when its review starts.";

/// Skills named on a provider that lacks them first, then those in use, then the rest, each by
/// name.
fn ordered(installed: &InstalledSkills) -> Vec<&InstalledSkill> {
    let mut skills: Vec<&InstalledSkill> = installed.skills.iter().collect();
    skills.sort_by_key(|skill| {
        let missing = skill.missing_on().next().is_some();
        (!missing, skill.uses.is_empty())
    });
    skills
}

/// "Used by the Style verifier.", naming each verifier.
fn used_by(skill: &InstalledSkill) -> Option<String> {
    let by: Vec<&str> = skill.uses.iter().map(|used| used.by.as_str()).collect();
    (!by.is_empty()).then(|| format!("Used by the {}.", by.join(", the ")))
}

/// The yellow mark on a skill named for a provider that does not have it: "used on Codex".
fn missing_mark(skill: &InstalledSkill) -> Option<String> {
    let mut missing: Vec<&str> = skill.missing_on().map(Provider::label).collect();
    missing.dedup();
    (!missing.is_empty()).then(|| format!("used on {}", missing.join(" and ")))
}

impl BehaviorsPage {
    pub(super) fn installed_list(
        &self,
        installed: &InstalledSkills,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let read = installed.read_at.map_or("Not read yet".into(), |at| {
            format!("Read {}", wording::age(at))
        });
        let refresh = button("refresh-installed-skills")
            .ghost()
            .small()
            .label("Refresh")
            .on_click(cx.listener(|v, _, w, c| v.refresh_installed(w, c)));
        let header = ui::section(
            "Installed on this Mac · read-only, found in each CLI's skills",
            p,
        )
        .child(
            (div().flex().items_center().gap_2())
                .child(hint(read, p).text_size(px(font::CAPTION)))
                .child(refresh),
        );
        let skills = ordered(installed);
        let hidden = match self.installed_unfolded {
            true => 0,
            false => skills.len().saturating_sub(FOLDED),
        };
        let rows = skills.iter().take(skills.len() - hidden);
        let more = (hidden > 0).then(|| {
            (div().px_3().flex().items_center().gap_2())
                .child(hint(format!("{hidden} more"), p).flex_1())
                .child(
                    button("show-all-installed-skills")
                        .ghost()
                        .small()
                        .label("Show all")
                        .on_click(cx.listener(|v, _, _, c| {
                            v.installed_unfolded = true;
                            c.notify();
                        })),
                )
        });
        let unreadable = (installed.unreadable.iter())
            .map(|why| hint(format!("Couldn't read {why}"), p).text_color(p.yellow));
        (div().flex().flex_col().gap_2())
            .child(header.pt_2())
            .children(unreadable)
            .when(installed.skills.is_empty(), |d| {
                d.child(hint("Neither CLI has skills installed on this Mac.", p))
            })
            .children(rows.map(|skill| Self::installed_row(skill, p)))
            .children(more)
            .child(hint(CHECK_COVERS, p).pt_1())
            .child(hint(WORKSPACE_ROWS, p))
    }

    fn installed_row(skill: &InstalledSkill, p: Palette) -> Div {
        let mark = |provider: Provider| {
            let has = skill.providers.contains(&provider);
            ui::pill(provider.id(), if has { p.text } else { p.subtle })
                .when(!has, |d| d.opacity(0.45))
        };
        let what = [Some(skill.description.clone()), used_by(skill)];
        let what: Vec<String> = what
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        ui::card(p).child(
            (div().flex().items_center().gap_3())
                .child(
                    (div().w(px(200.)).flex_none().min_w_0())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_ellipsis()
                        .child(skill.name.clone()),
                )
                .child(hint(what.join(" "), p).flex_1().min_w_0())
                .child(mark(Provider::Claude))
                .child(mark(Provider::Codex))
                .children(missing_mark(skill).map(|mark| pill(mark, p.yellow))),
        )
    }

    /// Reads the CLIs' skill folders again; the next snapshot lists what was found.
    fn refresh_installed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ask(
            ask::refresh_installed_skills(),
            window,
            cx,
            |_, read, window, cx| {
                if let Err(error) = read {
                    toast_error(error, window, cx)
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{missing_mark, ordered, used_by};
    use workspace_core::Provider;
    use workspace_core::skills::installed::{InstalledSkill, InstalledSkills, SkillUse};

    fn skill(name: &str, providers: &[Provider], used_on: Option<Provider>) -> InstalledSkill {
        InstalledSkill {
            name: name.into(),
            description: String::new(),
            providers: providers.to_vec(),
            uses: (used_on.into_iter())
                .map(|provider| SkillUse {
                    by: "Style verifier".into(),
                    provider: Some(provider),
                })
                .collect(),
        }
    }

    #[test]
    fn a_skill_used_on_a_provider_without_it_is_marked_and_listed_first() {
        use Provider::{Claude, Codex};
        let installed = InstalledSkills {
            skills: vec![
                skill("claudex-review", &[Claude], None),
                skill("openspec-apply-change", &[Claude, Codex], Some(Codex)),
                skill("reviso:style", &[Claude], Some(Codex)),
            ],
            read_at: Some(1),
            unreadable: vec![],
        };

        let names: Vec<&str> = ordered(&installed)
            .iter()
            .map(|s| s.name.as_str())
            .collect();

        assert_eq!(
            names,
            ["reviso:style", "openspec-apply-change", "claudex-review"]
        );
        let style = &installed.skills[2];
        assert_eq!(missing_mark(style).as_deref(), Some("used on Codex"));
        assert_eq!(
            used_by(style).as_deref(),
            Some("Used by the Style verifier.")
        );
        assert_eq!(missing_mark(&installed.skills[1]), None);
        assert_eq!(used_by(&installed.skills[0]), None);
    }
}
