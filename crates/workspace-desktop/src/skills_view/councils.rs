//! The Skills page's Councils: each council with its file, "Use it" line, members' providers and
//! whether it is stock or yours, and New council; and a council's page, which edits its header
//! and instructions, a stock council's rules, and shows its history. The reply format is
//! Wiffletree's and has no editor.
use super::*;
use workspace_core::IfSpent;
use workspace_core::council::{
    CouncilSkill, CouncilText, Header, MAX_MEMBERS, Member, Seat, Working,
};

const RETURN_FORMAT: &str = "For each criterion of the coordinator's rubric: better, same or worse, or a ranking of the commits, with one line of reasoning, plus what to improve next. Wiffletree combines members by majority and keeps dissent.";
const WORKING_HINT: &str =
    "Independent members can't anchor on each other. Rounds cost more and converge faster.";
const RESOLVE: &str = "Members resolve on the Council row of Who runs what: claude uses its Claude choice, codex its Codex choice, and other the provider the work's author didn't use. A member never moves to the other provider.";
const REWRITTEN: &str = "sent in place of the stock text; your rules are part of it now. Reset to stock to go back to the stock text and add rules after it.";
const NO_BUTTON: &str = "There's no Convene button: ask the coordinator in chat, and it convenes the council with a rubric it writes for the ticket.";

/// The open council as the human edits it.
pub(super) struct CouncilDraft {
    /// `None` for a new council of the human's own.
    slug: Option<String>,
    name: Entity<InputState>,
    use_it: Entity<InputState>,
    members: Vec<(Seat, Entity<InputState>)>,
    working: Working,
    if_spent: IfSpent,
    body: Entity<TextareaState>,
    rules: Entity<TextareaState>,
}
impl CouncilDraft {
    fn new(council: Option<&CouncilSkill>, window: &mut Window, cx: &mut App) -> Self {
        let parsed = council.and_then(|c| c.parsed().ok());
        let header = parsed.as_ref().map(|c| c.header.clone());
        let input =
            |value: String, placeholder: &'static str, window: &mut Window, cx: &mut App| {
                cx.new(|cx| {
                    let mut state = InputState::new(window, cx).placeholder(placeholder);
                    state.set_value(value, window, cx);
                    state
                })
            };
        let members = match &header {
            Some(header) => header.members.clone(),
            None => vec![Member {
                provider: Seat::Claude,
                duty: String::new(),
            }],
        };
        let members = (members.into_iter())
            .map(|member| {
                (
                    member.provider,
                    input(member.duty, "What this member does", window, cx),
                )
            })
            .collect();
        let textarea =
            |value: String, placeholder: &'static str, window: &mut Window, cx: &mut App| {
                cx.new(|cx| {
                    let mut state = TextareaState::new(window, cx)
                        .auto_grow(4, 18)
                        .placeholder(placeholder);
                    state.set_value(value, window, cx);
                    state
                })
            };
        Self {
            slug: council.map(|c| c.slug.clone()),
            name: input(
                header.as_ref().map_or(String::new(), |h| h.name.clone()),
                "UX council",
                window,
                cx,
            ),
            use_it: input(
                header.as_ref().map_or(String::new(), |h| h.use_it.clone()),
                "when the change is something a person sees",
                window,
                cx,
            ),
            members,
            working: header.as_ref().map_or_else(Default::default, |h| h.mode),
            if_spent: header
                .as_ref()
                .map_or_else(Default::default, |h| h.if_spent),
            body: textarea(
                parsed.map_or(String::new(), |c| c.body),
                "What every member gets, then the rubric and the subject.",
                window,
                cx,
            ),
            rules: textarea(
                council.map_or(String::new(), |c| c.rules.clone()),
                "One rule per line, e.g. Prefer the version with fewer files.",
                window,
                cx,
            ),
        }
    }
    /// The council's whole text as it would be saved.
    fn text(&self, cx: &App) -> String {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let header = Header {
            name: value(&self.name),
            use_it: value(&self.use_it),
            members: (self.members.iter())
                .map(|(seat, duty)| Member {
                    provider: *seat,
                    duty: value(duty),
                })
                .collect(),
            mode: self.working,
            if_spent: self.if_spent,
        };
        let body = self.body.read(cx).value().to_string();
        CouncilText { header, body }.render()
    }
}

/// What a member's provider would start on now, from the Council row: "Opus · high right now".
fn right_now(selection: Option<&ModelSelection>, seat: Seat) -> String {
    let Some(provider) = seat.provider() else {
        return "the other provider from the work's author".into();
    };
    let row = selection.and_then(|s| s.row(&Job::Council));
    match row.and_then(|row| row.main.on(provider)) {
        Some(choice) => format!("{} right now", choice.short()),
        None if row.is_some() => format!("No {} choice in the Council row", provider.label()),
        None => "No Council row in Models".into(),
    }
}
/// The providers a council's members name, for its row in the list.
fn seats(council: &CouncilSkill) -> Vec<Seat> {
    (council.parsed().ok())
        .map(|c| c.header.members.iter().map(|m| m.provider).collect())
        .unwrap_or_default()
}

impl BehaviorsPage {
    fn councils(&self) -> &[CouncilSkill] {
        self.shared
            .snapshot()
            .map_or(&[], |s| s.councils.as_slice())
    }
    fn council(&self, slug: &str) -> Option<&CouncilSkill> {
        self.councils().iter().find(|c| c.slug == slug)
    }
    /// The Councils section of the Skills page.
    pub(super) fn councils_list(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let new = ui::gated(
            button("new-council")
                .ghost()
                .small()
                .label("＋ New council"),
            &self.shared.host,
        )
        .on_click(cx.listener(|v, _, w, c| v.open_council(None, w, c)));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                ui::section("Councils · convened by the coordinator, with its rubric", p)
                    .pt_2()
                    .child(new),
            )
            .children(
                self.councils()
                    .iter()
                    .map(|council| self.council_row(council, p, cx)),
            )
            .child(hint(NO_BUTTON, p).pt_1())
    }
    fn council_row(
        &self,
        council: &CouncilSkill,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let slug = council.slug.clone();
        let use_it = (council.parsed().ok()).map_or(String::new(), |c| c.header.use_it);
        let owner = match council.is_stock() {
            true => pill("stock", p.subtle),
            false => pill("yours", p.blue),
        };
        div()
            .id(SharedString::from(format!("council-row-{slug}")))
            .p_3()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(p.edge.opacity(edge::CARD))
            .cursor_pointer()
            .hover(move |d| d.bg(p.overlay.opacity(0.6)))
            .on_click(cx.listener(move |v, _, w, c| v.open_council(Some(slug.clone()), w, c)))
            .child(
                (div().w(px(170.)).flex_none().flex().flex_col())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(council.name()),
                    )
                    .child(ui::mono(format!("{}.md", council.slug), p)),
            )
            .child(hint(use_it, p).flex_1().min_w_0())
            .children(
                seats(council)
                    .into_iter()
                    .map(|seat| pill(seat.id(), p.subtle)),
            )
            .children(
                council
                    .unreadable
                    .as_ref()
                    .map(|_| pill("couldn't read", p.red)),
            )
            .children((!council.warnings.is_empty()).then(|| pill("skill missing", p.yellow)))
            .child(owner)
    }
    /// Opens a council's page, or a new council's with `None`.
    pub(super) fn open_council(
        &mut self,
        slug: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let council = slug.as_deref().and_then(|slug| self.council(slug)).cloned();
        self.council_draft = Some(CouncilDraft::new(council.as_ref(), window, cx));
        self.skill_view = SkillView::Council;
        cx.notify();
    }
    /// A council's page: its header as a form, the fixed reply format, its instructions and, for
    /// a stock council, the human's rules.
    pub(super) fn council_page(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let Some(draft) = &self.council_draft else {
            return self.skills_list(p, cx);
        };
        let saved = draft.slug.as_deref().and_then(|slug| self.council(slug));
        let title = saved.map_or("New council".into(), CouncilSkill::name);
        let selection = self.shared.snapshot().map(|s| &s.model_selection);
        let label = |text: &'static str| {
            div()
                .w(px(120.))
                .flex_none()
                .pt_1()
                .text_size(px(font::SMALL))
                .text_color(p.subtle)
                .child(text)
        };
        let field = |name: &'static str, control: AnyElement| {
            div()
                .flex()
                .gap_3()
                .child(label(name))
                .child(div().flex_1().min_w_0().child(control))
        };
        let members: Vec<Div> = (draft.members.iter().enumerate())
            .map(|(at, (seat, duty))| {
                self.member_row(at, *seat, duty, right_now(selection, *seat), p, cx)
            })
            .collect();
        let add = ui::gated(
            button("add-council-member")
                .ghost()
                .small()
                .label("＋ Member")
                .disabled(draft.members.len() >= MAX_MEMBERS),
            &self.shared.host,
        )
        .on_click(cx.listener(|v, _, w, c| {
            if let Some(draft) = &mut v.council_draft {
                let duty = c.new(|c| InputState::new(w, c).placeholder("What this member does"));
                draft.members.push((Seat::Claude, duty));
                c.notify();
            }
        }));
        let working = (div().flex().gap_1())
            .child(self.choice(
                "council-independent",
                "Independently",
                draft.working == Working::Independent,
                |d| d.working = Working::Independent,
                cx,
            ))
            .child(self.choice(
                "council-rounds",
                "In rounds, seeing each other's replies",
                draft.working == Working::Rounds,
                |d| d.working = Working::Rounds,
                cx,
            ));
        let spent = (div().flex().gap_1())
            .child(self.choice(
                "council-wait",
                "Wait",
                draft.if_spent == IfSpent::Wait,
                |d| d.if_spent = IfSpent::Wait,
                cx,
            ))
            .child(self.choice(
                "council-skip",
                "Go ahead without that member",
                draft.if_spent == IfSpent::Skip,
                |d| d.if_spent = IfSpent::Skip,
                cx,
            ));
        let warnings = (saved.into_iter())
            .flat_map(|c| c.warnings.iter())
            .map(|warning| ui::banner(p.yellow).child(warning.clone()));
        let unreadable = (saved.and_then(|c| c.unreadable.clone()))
            .map(|why| ui::banner(p.red).child(format!("It couldn't be read: {why}. It is left out of the coordinator's list until it can be.")));
        let owner = match saved {
            Some(council) if council.is_stock() => pill("stock", p.subtle),
            _ => pill("yours", p.blue),
        };
        let form = card(p)
            .gap_3()
            .child(field("Name", Input::new(&draft.name).into_any_element()))
            .child(field(
                "Use it",
                Input::new(&draft.use_it).into_any_element(),
            ))
            .child(field(
                "Members",
                (div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(members)
                    .child(div().flex().child(add)))
                .into_any_element(),
            ))
            .child(field(
                "How they work",
                (div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(working)
                    .child(hint(WORKING_HINT, p)))
                .into_any_element(),
            ))
            .child(field(
                "They return",
                (div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().flex().child(pill("Fixed by Wiffletree", p.subtle)))
                    .child(hint(RETURN_FORMAT, p)))
                .into_any_element(),
            ))
            .child(field("If spent", spent.into_any_element()))
            .child(field(
                "Instructions",
                Textarea::new(&draft.body).w_full().into_any_element(),
            ));
        let save = ui::gated(
            button("save-council").primary().label("Save"),
            &self.shared.host,
        )
        .on_click(cx.listener(|v, _, w, c| v.save_council(w, c)));
        let cancel = button("cancel-council")
            .ghost()
            .label("Cancel")
            .on_click(cx.listener(|v, _, w, c| v.open_skill(SkillView::List, w, c)));
        let slug = draft.slug.clone();
        let extra = match (saved, slug) {
            (Some(council), Some(slug)) if council.is_stock() => {
                Some(self.council_rules(draft, slug, council.rewrite.is_some(), p, cx))
            }
            (Some(_), Some(slug)) => Some(
                (div().flex().gap_2()).child(
                    ui::gated(
                        button("delete-council").ghost().label("Delete"),
                        &self.shared.host,
                    )
                    .on_click(cx.listener(move |v, _, w, c| {
                        v.request(Command::DeleteCouncil { slug: slug.clone() }, w, c)
                    })),
                ),
            ),
            _ => None,
        };
        let history = (draft.slug.clone()).map(|slug| {
            button("council-history")
                .ghost()
                .small()
                .label("History")
                .on_click(cx.listener(move |v, _, w, c| v.open_council_history(slug.clone(), w, c)))
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                (div()
                    .flex()
                    .gap_1()
                    .text_size(px(font::CAPTION))
                    .text_color(p.subtle))
                .child(
                    div()
                        .id("council-crumb")
                        .text_color(p.focus)
                        .cursor_pointer()
                        .on_click(cx.listener(|v, _, w, c| v.open_skill(SkillView::List, w, c)))
                        .child("Skills"),
                )
                .child(format!("· {title}")),
            )
            .child(
                (div().flex().items_center().gap_2())
                    .child(icon("people"))
                    .child(
                        div()
                            .text_size(px(font::HEADING))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(owner)
                    .child(hint("Workspace · saved in your shared settings", p).flex_1())
                    .children(history),
            )
            .children(unreadable)
            .children(warnings)
            .child(form)
            .child(hint(RESOLVE, p))
            .child(
                (div().flex().justify_end().gap_2())
                    .child(cancel)
                    .child(save),
            )
            .children(extra)
    }
    /// One option of the form's either/or controls, setting the draft with `set`.
    fn choice(
        &self,
        id: &'static str,
        text: &'static str,
        on: bool,
        set: fn(&mut CouncilDraft),
        cx: &mut Context<Self>,
    ) -> Button {
        ui::segment(id, text, on).on_click(cx.listener(move |v, _, _, c| {
            if let Some(draft) = &mut v.council_draft {
                set(draft);
                c.notify();
            }
        }))
    }
    fn member_row(
        &self,
        at: usize,
        seat: Seat,
        duty: &Entity<InputState>,
        now: String,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let seat_button = |choice: Seat, cx: &mut Context<Self>| {
            ui::segment(
                SharedString::from(format!("member-{at}-{}", choice.id())),
                choice.id(),
                seat == choice,
            )
            .on_click(cx.listener(move |v, _, _, c| {
                if let Some(member) = v.council_draft.as_mut().and_then(|d| d.members.get_mut(at)) {
                    member.0 = choice;
                    c.notify();
                }
            }))
        };
        let remove = button(SharedString::from(format!("remove-member-{at}")))
            .ghost()
            .xsmall()
            .label("✕")
            .on_click(cx.listener(move |v, _, _, c| {
                if let Some(draft) = &mut v.council_draft
                    && draft.members.len() > 1
                {
                    draft.members.remove(at);
                    c.notify();
                }
            }));
        div()
            .p_1()
            .flex()
            .items_center()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(p.edge.opacity(edge::CARD))
            .bg(p.base)
            .child(ui::mono(format!("{}", at + 1), p).w(px(16.)).flex_none())
            .child(
                (div().flex().gap_1().flex_none())
                    .children(Seat::ALL.map(|choice| seat_button(choice, cx))),
            )
            .child(div().flex_1().min_w_0().child(Input::new(duty).small()))
            .child(
                hint(now, p)
                    .w(px(160.))
                    .flex_none()
                    .text_size(px(font::CAPTION)),
            )
            .child(remove)
    }
    /// A stock council's rules, which every member gets after its text, and Reset to stock; a
    /// rewritten one has no rules of its own, only Reset.
    fn council_rules(
        &self,
        draft: &CouncilDraft,
        slug: String,
        rewritten: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let save_slug = slug.clone();
        let save = ui::gated(
            button("save-council-rules").ghost().label("Save rules"),
            &self.shared.host,
        )
        .on_click(cx.listener(move |v, _, w, c| {
            let Some(draft) = &v.council_draft else {
                return;
            };
            let rules = draft.rules.read(c).value().to_string();
            v.request(
                Command::SaveCouncilRules {
                    slug: save_slug.clone(),
                    rules,
                },
                w,
                c,
            );
        }));
        let reset = ui::gated(
            button("reset-council").ghost().label("Reset to stock"),
            &self.shared.host,
        )
        .on_click(cx.listener(move |v, _, w, c| {
            v.request(Command::ResetCouncil { slug: slug.clone() }, w, c)
        }));
        // A rewrite holds the rules in its own text, as a role skill's does.
        if rewritten {
            return card(p)
                .gap_2()
                .child(models_view::card_title("Your rewrite", REWRITTEN, p))
                .child((div().flex().justify_end()).child(reset));
        }
        card(p)
            .gap_2()
            .child(models_view::card_title(
                "Your rules",
                "sent to every member after the stock text; where the two disagree, yours win",
                p,
            ))
            .child(Textarea::new(&draft.rules).w_full())
            .child(
                (div().flex().justify_end().gap_2())
                    .child(reset)
                    .child(save),
            )
    }
    fn save_council(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &self.council_draft else {
            return;
        };
        let command = Command::SaveCouncil {
            slug: draft.slug.clone(),
            text: draft.text(cx),
        };
        self.request(command, window, cx);
    }
    /// The host's answer to a council's save, rules, reset or restore: the page follows it, and
    /// says so, naming any skill a member's provider lacks.
    pub(super) fn council_saved(
        &mut self,
        saved: CouncilSkill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let warned = !saved.warnings.is_empty();
        let name = saved.name();
        if self.skill_view == SkillView::Council {
            self.council_draft = Some(CouncilDraft::new(Some(&saved), window, cx));
        }
        let done = match warned {
            true => format!("Saved {name}. A member names a skill its provider doesn't have."),
            false => format!("Saved {name}"),
        };
        toast(done, window, cx);
        cx.notify();
    }
    fn open_council_history(&mut self, slug: String, window: &mut Window, cx: &mut Context<Self>) {
        self.skill_history = History::default();
        self.skill_view = SkillView::CouncilHistory;
        self.ask(
            ask::council_history(slug),
            window,
            cx,
            |view, history, window, cx| match history {
                Ok(history) => {
                    view.skill_history = history;
                    cx.notify();
                }
                Err(error) => toast_error(error, window, cx),
            },
        );
        cx.notify();
    }
    /// A council's history, newest first, each entry with Restore.
    pub(super) fn council_history_page(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let slug = (self.council_draft.as_ref())
            .and_then(|d| d.slug.clone())
            .unwrap_or_default();
        let name = self.council(&slug).map_or(slug.clone(), CouncilSkill::name);
        let back_slug = slug.clone();
        let entries = (self.skill_history.entries.iter()).map(|recorded| {
            let restore_slug = slug.clone();
            let entry = recorded.name.clone();
            let title = match &recorded.entry {
                Ok(entry) => entry_title(entry),
                Err(error) => format!("Couldn't be read: {error}"),
            };
            card(p).child(
                (div().flex().items_center().gap_2())
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(hint(entry_time(&recorded.name), p))
                    .when(recorded.entry.is_ok(), |d| {
                        d.child(
                            ui::gated(
                                button(SharedString::from(format!("restore-council-{entry}")))
                                    .ghost()
                                    .small()
                                    .label("Restore"),
                                &self.shared.host,
                            )
                            .on_click(cx.listener(
                                move |v, _, w, c| {
                                    let command = Command::RestoreCouncil {
                                        slug: restore_slug.clone(),
                                        entry: entry.clone(),
                                    };
                                    v.request(command, w, c)
                                },
                            )),
                        )
                    }),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                (div()
                    .flex()
                    .gap_1()
                    .text_size(px(font::CAPTION))
                    .text_color(p.subtle))
                .child(
                    div()
                        .id("council-history-crumb")
                        .text_color(p.focus)
                        .cursor_pointer()
                        .on_click(cx.listener(move |v, _, w, c| {
                            v.open_council(Some(back_slug.clone()), w, c)
                        }))
                        .child(name),
                )
                .child("· History"),
            )
            .when(self.skill_history.entries.is_empty(), |d| {
                d.child(hint("No changes yet: it is as Wiffletree ships it.", p))
            })
            .children(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::{right_now, seats};
    use workspace_core::council::{CouncilSkill, Seat};
    use workspace_core::{Line, ModelProfile, ModelSelection, Provider, Then};

    #[test]
    fn a_member_shows_what_its_providers_council_choice_would_start_on() {
        let mut selection = ModelSelection::default();
        assert_eq!(
            right_now(Some(&selection), Seat::Claude),
            "No Council row in Models"
        );
        selection.set_council_row(Some(Line {
            first: ModelProfile {
                provider: Provider::Claude,
                model: "opus".into(),
                effort: "high".into(),
            },
            then: Then::Wait,
        }));
        assert_eq!(
            right_now(Some(&selection), Seat::Claude),
            "Opus · high right now"
        );
        assert_eq!(
            right_now(Some(&selection), Seat::Codex),
            "No Codex choice in the Council row"
        );
        assert_eq!(
            right_now(Some(&selection), Seat::Other),
            "the other provider from the work's author"
        );
    }

    #[test]
    fn a_councils_row_lists_its_members_providers() {
        let council = CouncilSkill {
            slug: "pair".into(),
            stock: None,
            rewrite: Some("---\nname: Pair\nuse_it: u\nmembers:\n  - provider: claude\n    duty: a\n  - provider: other\n    duty: b\n---\n".into()),
            rules: String::new(),
            version: String::new(),
            unreadable: None,
            warnings: vec![],
        };
        assert_eq!(seats(&council), [Seat::Claude, Seat::Other]);
    }
}
