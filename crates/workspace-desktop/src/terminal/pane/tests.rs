//! The pane in a window, with shells and engines of the tests' own.
use super::{FULL, Pane, Place, Shown, Starts, State, folders::Kind};
use crate::{
    brain_search,
    hosts::{HostChoice, Hosts},
    terminal::{
        self, Ending,
        engine::{Engine, Ghostty, Link, Request},
        limits,
        session::tests::{Fake, FakeShell, theme},
    },
};
use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler as _, FocusHandle,
    InteractiveElement as _, IntoElement, Modifiers, MouseButton, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div, px,
};
use gpui_component::{Root, WindowExt as _};
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use workspace_core::{Archive, WorkspaceIndex};

/// A window with the pane and, beside it, something else that can have the focus.
struct Beside {
    pane: Entity<Pane>,
    elsewhere: FocusHandle,
    searches: usize,
}

impl Render for Beside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("Workspace")
            .size_full()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|this, _: &brain_search::OpenBrainSearch, _, _| {
                    this.searches += 1;
                }),
            )
            .child(div().track_focus(&self.elsewhere).h(px(20.)))
            .child(div().flex_1().child(terminal::view(self.pane.clone())))
    }
}

/// What the tests' shells and engines have in common.
#[derive(Clone, Default)]
struct World {
    shells: Arc<Mutex<Vec<Arc<FakeShell>>>>,
    fake: Fake,
    real_engine: bool,
}

impl World {
    fn starts(&self) -> Starts {
        let (world, engines) = (self.clone(), self.clone());
        Starts {
            shell: Arc::new(move |_, _| {
                let shell = Arc::new(FakeShell::default());
                world.shells.lock().unwrap().push(shell.clone());
                Ok(shell)
            }),
            engine: Arc::new(move |size| {
                let engine: Box<dyn Engine> = if engines.real_engine {
                    Box::new(Ghostty::new(size, &theme())?)
                } else {
                    Box::new(engines.fake.clone())
                };
                Ok(engine)
            }),
        }
    }

    fn shell(&self, index: usize) -> Arc<FakeShell> {
        self.shells.lock().unwrap()[index].clone()
    }

    fn requests(&self) -> Vec<Request> {
        self.fake.seen.lock().unwrap().requests.clone()
    }
}

fn real() -> World {
    World {
        real_engine: true,
        ..World::default()
    }
}

fn open<'a>(
    world: &World,
    cx: &'a mut TestAppContext,
) -> (Entity<Beside>, Entity<Pane>, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let (_directory, host, root, _) = crate::test_support::ticket_store();
    let snapshot = host.snapshot().unwrap();
    let index = WorkspaceIndex::new(snapshot, Rc::new(Archive::default()));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.bind_keys(brain_search::bindings());
        cx.bind_keys(terminal::bindings());
    });
    let starts = world.starts();
    let pane = cx.new(|cx| Pane::with(starts, "/".into(), cx));
    pane.update(cx, |pane, _| {
        pane.shown = Shown {
            index: Some(Rc::new(index)),
            session: Some(root.id.clone()),
            project: Some(root.project_id.clone()),
            conversation: true,
        };
    });
    let made = pane.clone();
    // Inside the component root, as in the app: it draws dialogs and takes Tab for itself.
    let beside = cx.new(|cx| Beside {
        pane: made,
        elsewhere: cx.focus_handle(),
        searches: 0,
    });
    let inside = beside.clone();
    let (_, cx) = cx.add_window_view(|window, cx| Root::new(inside, window, cx));
    cx.update(|window, _| window.activate_window());
    pane.update_in(cx, |pane, window, cx| pane.toggle(window, cx));
    until(cx, "the shell runs", |cx| {
        pane.read_with(cx, |pane, _| {
            matches!(
                pane.tabs.first().map(|tab| &tab.state),
                Some(State::Running(_))
            )
        })
    });
    draw(cx);
    (beside, pane, cx)
}

fn draw(cx: &mut VisualTestContext) {
    // Whatever waits for its turn to be drawn is drawn now.
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

/// Waits for what threads of their own do.
fn until(
    cx: &mut VisualTestContext,
    what: &str,
    mut holds: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        if holds(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn typed(world: &World) -> String {
    let bytes = world.shell(0).input.lock().unwrap().clone();
    String::from_utf8(bytes).unwrap()
}

fn place(name: &str) -> Place {
    Place {
        kind: Kind::Folder,
        label: name.into(),
        detail: String::new(),
        name: name.into(),
        path: "/".into(),
    }
}

fn add_tab(pane: &Entity<Pane>, name: &str, cx: &mut VisualTestContext) {
    pane.update_in(cx, |pane, window, cx| {
        let project = pane.shown.project.clone().unwrap();
        pane.new_tab(project, place(name), window, cx);
    });
    until(cx, "it starts", |cx| {
        pane.read_with(cx, |pane, _| {
            !matches!(pane.tabs.last().unwrap().state, State::Starting)
        })
    });
}

#[gpui::test]
fn control_k_and_slash_reach_the_shell_and_still_search_elsewhere(cx: &mut TestAppContext) {
    let world = real();
    let (beside, _, cx) = open(&world, cx);
    cx.simulate_keystrokes("ctrl-k");
    // What a key only types, the system's text input gives the window.
    cx.simulate_input("/");
    until(cx, "both are typed", |_| typed(&world) == "\u{b}/");
    assert_eq!(beside.read_with(cx, |beside, _| beside.searches), 0);
    cx.simulate_keystrokes("cmd-k");
    assert_eq!(beside.read_with(cx, |beside, _| beside.searches), 1);

    let elsewhere = beside.read_with(cx, |beside, _| beside.elsewhere.clone());
    cx.update(|window, cx| window.focus(&elsewhere, cx));
    draw(cx);
    cx.simulate_keystrokes("ctrl-k");
    cx.simulate_keystrokes("/");
    assert_eq!(beside.read_with(cx, |beside, _| beside.searches), 3);
    assert_eq!(typed(&world), "\u{b}/");
}

#[gpui::test]
fn keys_the_window_uses_elsewhere_reach_the_shell(cx: &mut TestAppContext) {
    let world = real();
    let (_, _, cx) = open(&world, cx);
    let mut expected = String::new();
    for (keys, bytes) in [
        ("tab", "\t"),
        ("shift-tab", "\x1b[Z"),
        ("enter", "\r"),
        ("escape", "\x1b"),
        ("up", "\x1b[A"),
        ("ctrl-c", "\x03"),
        ("ctrl-[", "\x1b"),
        ("ctrl-a", "\x01"),
        ("backspace", "\x7f"),
    ] {
        cx.simulate_keystrokes(keys);
        expected += bytes;
        until(cx, keys, |_| typed(&world) == expected);
    }
}

#[gpui::test]
fn text_an_input_method_composes_is_typed_only_once_it_settles(cx: &mut TestAppContext) {
    let world = real();
    let (_, pane, cx) = open(&world, cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.replace_and_mark_text_in_range(None, "に", None, window, cx);
        assert_eq!(pane.marked_text_range(window, cx), Some(0..1));
    });
    draw(cx);
    // Keys belong to the input method meanwhile.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(typed(&world), "");
    pane.update_in(cx, |pane, window, cx| {
        pane.replace_text_in_range(None, "日本", window, cx);
        assert_eq!(pane.marked_text_range(window, cx), None);
    });
    until(cx, "it is typed", |_| typed(&world) == "日本");
}

#[gpui::test]
fn a_stuck_tab_says_so_and_restarts_while_its_engine_still_counts(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    world.fake.gate.set(true);
    world.shell(0).print(b"output");
    let id = pane.read_with(cx, |pane, _| pane.tabs[0].id);
    until(cx, "it is unresponsive", |cx| {
        pane.update(cx, |pane, cx| {
            pane.look(cx);
            pane.tabs[0].unresponsive
        })
    });
    draw(cx);
    // The window answers meanwhile.
    let began = Instant::now();
    cx.simulate_keystrokes("ctrl-c");
    draw(cx);
    assert!(began.elapsed() < Duration::from_secs(1));

    pane.update(cx, |pane, cx| pane.restart(id, cx));
    until(cx, "another shell starts", |_| {
        world.shells.lock().unwrap().len() == 2
    });
    until(cx, "the old one is hung up", |_| {
        world.shell(0).is_hung_up()
    });
    assert!(!world.shell(1).is_hung_up());
    assert_eq!(pane.read_with(cx, |pane, _| pane.slots.used()), 2);
    world.fake.gate.set(false);
    until(cx, "its place is free", |cx| {
        pane.read_with(cx, |pane, _| pane.slots.used()) == 1
    });
    pane.read_with(cx, |pane, _| {
        assert!(!pane.tabs[0].unresponsive && pane.tabs[0].id == id);
    });
}

#[gpui::test]
fn no_more_shells_start_than_the_limit_and_restart_waits_for_a_place(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    for n in 1..limits::SHELLS {
        assert_eq!(pane.read_with(cx, |pane, _| pane.full()), None);
        add_tab(&pane, &n.to_string(), cx);
    }
    assert_eq!(pane.read_with(cx, |pane, _| pane.full()), Some(FULL));
    cx.simulate_keystrokes("cmd-t");
    cx.run_until_parked();
    pane.read_with(cx, |pane, _| assert_eq!(pane.tabs.len(), limits::SHELLS));
    assert_eq!(world.shells.lock().unwrap().len(), limits::SHELLS);
    // Full, a stuck tab's restart has no place, and says so instead of starting a ninth.
    world.fake.gate.set(true);
    world.shell(0).print(b"output");
    let id = pane.read_with(cx, |pane, _| pane.tabs[0].id);
    until(cx, "the engine stalls", |cx| {
        pane.update(cx, |pane, cx| {
            pane.look(cx);
            pane.tabs[0].unresponsive
        })
    });
    pane.update(cx, |pane, cx| pane.restart(id, cx));
    pane.read_with(cx, |pane, _| {
        assert!(matches!(&pane.tabs[0].state, State::Ended(why) if why == FULL));
    });
    assert_eq!(world.shells.lock().unwrap().len(), limits::SHELLS);
    world.fake.gate.set(false);
    until(cx, "a place is free", |cx| {
        pane.read_with(cx, |pane, _| pane.full().is_none())
    });
}

#[gpui::test]
fn the_limit_in_words_is_the_limit(_: &mut TestAppContext) {
    assert!(FULL.starts_with(&format!("{} terminals", limits::SHELLS)));
}

#[gpui::test]
fn each_project_has_its_own_tabs_and_the_others_keep_running(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let first = pane.read_with(cx, |pane, _| pane.shown.project.clone().unwrap());
    let shown = |cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| {
            pane.active_tab().map(|tab| tab.place.name.clone())
        })
    };
    assert_eq!(shown(cx).as_deref(), Some("Project folder"));
    pane.update(cx, |pane, _| pane.shown.project = Some("another".into()));
    assert_eq!(shown(cx), None);
    add_tab(&pane, "another's", cx);
    assert_eq!(shown(cx).as_deref(), Some("another's"));
    let listed = pane.read_with(cx, |pane, _| pane.project_tabs().count());
    assert_eq!((listed, world.shells.lock().unwrap().len()), (1, 2));
    pane.update(cx, |pane, _| pane.shown.project = Some(first));
    assert_eq!(shown(cx).as_deref(), Some("Project folder"));
    assert!(!world.shell(0).is_hung_up() && !world.shell(1).is_hung_up());
}

#[gpui::test]
fn control_backtick_shows_focuses_and_hides_the_pane(cx: &mut TestAppContext) {
    let world = World::default();
    let (beside, pane, cx) = open(&world, cx);
    let state = |cx: &mut VisualTestContext| {
        pane.update_in(cx, |pane, window, _| {
            (pane.is_open(), pane.focus.is_focused(window))
        })
    };
    let summon = |cx: &mut VisualTestContext| {
        pane.update_in(cx, |pane, window, cx| pane.summon(window, cx));
    };
    assert_eq!(state(cx), (true, true));
    let elsewhere = beside.read_with(cx, |beside, _| beside.elsewhere.clone());
    cx.update(|window, cx| window.focus(&elsewhere, cx));
    summon(cx);
    assert_eq!(
        state(cx),
        (true, true),
        "open but not focused, it is focused"
    );
    summon(cx);
    assert_eq!(state(cx), (false, false));
    summon(cx);
    assert_eq!(state(cx), (true, true));
    assert_eq!(
        pane.read_with(cx, |pane, _| pane.tabs.len()),
        1,
        "its tab is kept"
    );
}

#[gpui::test]
fn from_another_page_it_asks_for_the_conversation_and_without_one_stays_shut(
    cx: &mut TestAppContext,
) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let asked = Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    let _watch = cx.update(|_, cx| {
        cx.subscribe(&pane, move |_, _: &terminal::Summoned, _| {
            count.set(count.get() + 1)
        })
    });
    let summon = |cx: &mut VisualTestContext| {
        pane.update_in(cx, |pane, window, cx| pane.summon(window, cx));
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| pane.is_open())
    };
    // Off the page it may still have the focus, yet it is shown and not hidden.
    pane.update(cx, |pane, _| pane.shown.conversation = false);
    assert!(summon(cx));
    assert_eq!(asked.get(), 1);
    pane.update(cx, |pane, _| pane.shown.conversation = true);
    assert!(!summon(cx));
    pane.update(cx, |pane, _| pane.shown.session = None);
    assert!(!summon(cx));
    assert_eq!(asked.get(), 1);
}

#[gpui::test]
fn another_macs_window_opens_no_terminal(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    pane.update_in(cx, |pane, window, cx| pane.toggle(window, cx));
    cx.update(|window, cx| {
        let bridge = crate::bridge::Bridge::unavailable(String::new());
        cx.set_global(Hosts::new(bridge, &[], crate::browse::hosts()));
        cx.set_global(terminal::Terminals(pane.clone()));
        let workspace = gpui::WeakEntity::new_invalid();
        cx.set_global(crate::MainWindow(Some((window.window_handle(), workspace))));
    });
    let toggled = |choice: HostChoice, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            cx.global_mut::<Hosts>().selected = choice;
            terminal::with_pane(cx, Pane::toggle);
        });
        cx.run_until_parked();
        pane.read_with(cx, |pane, _| pane.is_open())
    };
    assert!(!toggled(HostChoice::Remote("studio".into()), cx));
    assert!(toggled(HostChoice::ThisMac, cx));
}

#[gpui::test]
fn it_leaves_the_conversation_room_however_high_it_was_set(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let mut height = |window: f32| {
        cx.simulate_resize(gpui::size(px(1000.), px(window)));
        pane.update_in(cx, |pane, window, _| {
            pane.height = 700.;
            pane.height(window).as_f32()
        })
    };
    assert_eq!(height(2000.), 700.);
    assert_eq!(height(800.), 800. - super::CONVERSATION);
    assert_eq!(height(200.), super::LOWEST);
}

#[gpui::test]
fn closing_a_tab_hangs_its_shell_up_and_an_exit_closes_its_tab(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    add_tab(&pane, "second", cx);
    cx.simulate_keystrokes("cmd-w");
    until(cx, "it closes", |cx| {
        pane.read_with(cx, |pane, _| pane.tabs.len()) == 1
    });
    until(cx, "it is hung up", |_| world.shell(1).is_hung_up());
    assert!(!world.shell(0).is_hung_up());
    let next = pane.read_with(cx, |pane, _| pane.active_tab().map(|tab| tab.id));
    assert_eq!(next, Some(1), "the tab that is left is on show");
    // The other exits by itself, and the pane closes with its last tab.
    crate::terminal::session::Shell::hang_up(&*world.shell(0));
    until(cx, "it closes", |cx| {
        pane.read_with(cx, |pane, _| pane.tabs.is_empty() && !pane.is_open())
    });
}

#[gpui::test]
fn ending_every_shell_does_not_wait_for_a_stalled_engine(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    world.fake.gate.set(true);
    world.shell(0).print(b"output");
    until(cx, "the engine stalls", |_| {
        !world.fake.seen.lock().unwrap().pieces.is_empty()
    });
    let began = Instant::now();
    let hang_ups = pane.update(cx, |pane, cx| pane.end_all(cx));
    assert!(hang_ups.wait(limits::QUIT_WAIT));
    assert!(began.elapsed() < Duration::from_secs(1));
    assert!(world.shell(0).is_hung_up());
    world.fake.gate.set(false);
}

#[gpui::test]
fn a_paste_too_long_is_refused_in_words_and_a_long_one_asks(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let copied = |length: usize, cx: &mut VisualTestContext| {
        let text = "x".repeat(length);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
    };
    let notice = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.tabs[0].notice);
    copied(limits::PASTE_MOST + 1, cx);
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(notice(cx), Some(super::TOO_LONG));
    copied(10, cx);
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(notice(cx), None);
    until(cx, "it is pasted", |_| {
        let pasted = Request::Paste {
            text: "x".repeat(10),
            confirmed: false,
        };
        world.requests() == [Request::Focus(true), pasted.clone()] || world.requests() == [pasted]
    });
    let before = world.requests().len();
    const { assert!(limits::PASTE_ASKS < limits::PASTE_MOST) };
    copied(limits::PASTE_ASKS + 1, cx);
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    assert_eq!(world.requests().len(), before, "nothing is pasted unasked");
}

#[gpui::test]
fn closing_a_tab_asks_first_while_a_program_runs_in_it(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    *world.shell(0).program.lock().unwrap() = Some(std::process::id() as i32);
    cx.simulate_keystrokes("cmd-w");
    until(cx, "it asks", |cx| {
        cx.update(|window, cx| window.has_active_dialog(cx))
    });
    assert_eq!(pane.read_with(cx, |pane, _| pane.tabs.len()), 1);
    assert!(!world.shell(0).is_hung_up());
    // Once looked at, the tab shows it, and quitting would name it.
    let shows = |cx: &mut VisualTestContext| {
        let shells = pane.update(cx, |pane, cx| pane.look(cx));
        let found = super::running_programs(shells);
        pane.update(cx, |pane, cx| pane.found(found, cx));
        pane.read_with(cx, |pane, _| pane.tabs[0].program.is_some())
    };
    assert!(shows(cx));
    let programs = super::programs_of(pane.read_with(cx, |pane, _| pane.shells_of(None)));
    assert_eq!(programs.len(), 1);
    assert_eq!(programs[0].1, "Project folder");
    *world.shell(0).program.lock().unwrap() = None;
    assert!(!shows(cx));
}

/// A pane whose shell runs a program, in a window that stands in for the main one.
fn open_running<'a>(
    world: &World,
    cx: &'a mut TestAppContext,
) -> (Entity<Pane>, &'a mut VisualTestContext) {
    let (_, pane, cx) = open(world, cx);
    cx.update(|window, cx| {
        cx.set_global(terminal::Terminals(pane.clone()));
        let workspace = gpui::WeakEntity::new_invalid();
        cx.set_global(crate::MainWindow(Some((window.window_handle(), workspace))));
    });
    // Nothing has looked at what runs yet, as right after a program started.
    *world.shell(0).program.lock().unwrap() = Some(std::process::id() as i32);
    (pane, cx)
}

/// The same for tests elsewhere. What it gives says whether the shell was hung up.
pub(crate) fn open_running_shell(cx: &mut TestAppContext) -> impl Fn() -> bool + use<> {
    let world = World::default();
    open_running(&world, cx);
    move || world.shell(0).is_hung_up()
}

/// Waits until the human is asked.
fn asked(cx: &mut VisualTestContext) {
    until(cx, "it asks", |cx| cx.has_pending_prompt());
}

#[gpui::test]
fn quitting_by_key_asks_first_while_a_program_runs(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, cx) = open_running(&world, cx);
    let answers = Rc::new(std::cell::RefCell::new(Vec::new()));
    let heard = answers.clone();
    cx.update(|_, cx| {
        cx.bind_keys([gpui::KeyBinding::new("cmd-q", crate::Quit, None)]);
        // As `background::install` does: a key's action runs while its window is mid-update.
        cx.on_action(move |_: &crate::Quit, cx| {
            let (cancelled, then) = (heard.clone(), heard.clone());
            terminal::ask_before(
                Ending::Quit,
                cx,
                move |_| cancelled.borrow_mut().push("cancelled"),
                move |_| then.borrow_mut().push("quits"),
            );
        });
    });
    cx.simulate_keystrokes("cmd-q");
    asked(cx);
    assert!(answers.borrow().is_empty());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), ["cancelled"]);
    cx.simulate_keystrokes("cmd-q");
    asked(cx);
    cx.simulate_prompt_answer("Quit");
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), ["cancelled", "quits"]);
    *world.shell(0).program.lock().unwrap() = None;
    cx.simulate_keystrokes("cmd-q");
    until(cx, "it quits", |_| answers.borrow().len() == 3);
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn closing_the_window_asks_first_while_a_program_runs(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, cx) = open_running(&world, cx);
    cx.update(|window, cx| window.on_window_should_close(cx, terminal::window_may_close));
    assert!(!cx.simulate_close());
    asked(cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!world.shell(0).is_hung_up());
    assert!(!cx.simulate_close());
    asked(cx);
    cx.simulate_prompt_answer("Close");
    until(cx, "the shell ends", |_| world.shell(0).is_hung_up());
    assert!(cx.windows().is_empty(), "the window closes");
}

#[gpui::test]
fn closing_the_window_with_nothing_running_ends_the_shells(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_running(&world, cx);
    *world.shell(0).program.lock().unwrap() = None;
    cx.update(|window, cx| window.on_window_should_close(cx, terminal::window_may_close));
    assert!(!cx.simulate_close(), "it looks at what runs first");
    until(cx, "the shell ends", |_| world.shell(0).is_hung_up());
    assert!(cx.windows().is_empty(), "the window closes");
    assert!(pane.read_with(cx, |pane, _| pane.tabs.is_empty()));
}

#[gpui::test]
fn archiving_a_project_asks_about_its_shells_alone_and_then_ends_them(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_running(&world, cx);
    let (index, root, project) = pane.read_with(cx, |pane, _| {
        let shown = pane.shown.clone();
        (
            shown.index.unwrap(),
            shown.session.unwrap(),
            shown.project.unwrap(),
        )
    });
    let of = |session: &str, cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| pane.project_of(session))
    };
    assert_eq!(of(&root, cx).as_deref(), Some(project.as_str()));
    assert_eq!(of("nobody", cx), None);
    let mut snapshot = index.snapshot().clone();
    let mut agent = snapshot.sessions[0].clone();
    (agent.id, agent.role) = ("agent".into(), super::Role::Implementer);
    agent.project_id = project.clone();
    snapshot.sessions.push(agent);
    pane.update(cx, |pane, _| {
        pane.shown.index = Some(Rc::new(WorkspaceIndex::new(snapshot, Rc::default())));
    });
    assert_eq!(of("agent", cx), None, "archiving an agent ends no terminal");
    let done = Rc::new(std::cell::Cell::new(0));
    let ask = |project: &str, cx: &mut VisualTestContext| {
        let (done, ending) = (done.clone(), Ending::Archive(project.into()));
        cx.update(|_, cx| {
            terminal::ask_before(ending, cx, |_| {}, move |_| done.set(done.get() + 1));
        });
    };
    ask("another", cx);
    until(cx, "nothing to ask", |_| done.get() == 1);
    ask(&project, cx);
    asked(cx);
    cx.simulate_prompt_answer("Archive");
    until(cx, "it archives", |_| done.get() == 2);
    // The snapshot that says it is archived ends its tabs, and no other project's.
    pane.update_in(cx, |pane, window, cx| {
        pane.end_out_of_sight(cx);
        assert_eq!(pane.tabs.len(), 1);
        pane.new_tab("another".into(), place("another's"), window, cx);
        let mut snapshot = index.snapshot().clone();
        for session in &mut snapshot.sessions {
            session.archived |= session.id == root;
        }
        pane.shown.index = Some(Rc::new(WorkspaceIndex::new(snapshot, Rc::default())));
        pane.end_out_of_sight(cx);
        let left: Vec<_> = pane.tabs.iter().map(|tab| tab.project.as_str()).collect();
        assert_eq!(left, ["another"]);
    });
    until(cx, "the shell ends", |_| world.shell(0).is_hung_up());
}

#[gpui::test]
fn once_a_quit_begins_no_shell_starts_and_one_that_is_starting_is_waited_for(
    cx: &mut TestAppContext,
) {
    let world = World::default();
    let (pane, cx) = open_running(&world, cx);
    let starting = crate::terminal::session::tests::Gate::default();
    starting.set(true);
    let (gate, shell) = (starting.clone(), Arc::new(FakeShell::default()));
    let given = shell.clone();
    let starts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = starts.clone();
    let hang_ups = pane.update_in(cx, |pane, window, cx| {
        pane.starts.shell = Arc::new(move |_, _| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            gate.pass();
            Ok(given.clone())
        });
        let project = pane.shown.project.clone().unwrap();
        pane.new_tab(project, place("second"), window, cx);
        pane.hang_ups.clone()
    });
    // The shell is started on a thread of its own, as in the app, where tests have one.
    let start = std::thread::spawn({
        let starting = starting.clone();
        move || {
            std::thread::sleep(Duration::from_millis(300));
            starting.set(false);
        }
    });
    cx.update(|_, cx| terminal::quit(cx));
    assert!(!hang_ups.wait(Duration::from_millis(50)), "it is counted");
    cx.run_until_parked();
    start.join().unwrap();
    until(cx, "it is hung up", |_| shell.is_hung_up());
    assert!(hang_ups.wait(Duration::from_secs(20)));
    pane.update_in(cx, |pane, window, cx| pane.summon(window, cx));
    cx.run_until_parked();
    assert_eq!(starts.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[gpui::test]
fn a_place_that_comes_free_is_shown_without_anything_else_happening(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let mut left_behind = pane.read_with(cx, |pane, _| {
        std::iter::from_fn(|| pane.slots.take()).collect::<Vec<_>>()
    });
    pane.update(cx, |pane, cx| drop(pane.look(cx)));
    let looked = |cx: &mut VisualTestContext| pane.update(cx, |pane, _| pane.has_changed());
    assert!(!looked(cx), "still full");
    left_behind.pop();
    assert!(looked(cx), "a place is free");
    assert!(!looked(cx));
}

#[gpui::test]
fn copying_gives_the_selection_and_hostile_output_never_reaches_the_clipboard(
    cx: &mut TestAppContext,
) {
    let world = real();
    let (_, pane, cx) = open(&world, cx);
    let shows = |text: &str, cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| {
            let frame = pane.tabs[0].frame.clone();
            frame.is_some_and(|f| f.rows.iter().any(|row| row.text.contains(text)))
        })
    };
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    let hostile = "\x1b]52;c;ZXZpbA==\x07\x1b]1337;Copy=:ZXZpbA==\x07\x1b]52;c;?\x07";
    world.shell(0).print(format!("{hostile}printed").as_bytes());
    until(cx, "it is drawn", |cx| shows("printed", cx));
    let clipboard =
        |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(clipboard(cx).as_deref(), Some("before"));
    assert_eq!(typed(&world), "", "and nothing is answered");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_keystrokes("cmd-c");
    until(cx, "it is copied", |cx| {
        clipboard(cx).as_deref() == Some("printed")
    });
}

#[gpui::test]
fn only_a_command_click_opens_a_link_and_only_the_one_on_show(cx: &mut TestAppContext) {
    let world = real();
    let (_, pane, cx) = open(&world, cx);
    let link = "https://example.com/a";
    world
        .shell(0)
        .print(format!("\x1b[H{link} file:///etc/hosts ").as_bytes());
    until(cx, "it is drawn", |cx| {
        pane.read_with(cx, |pane, _| pane.tabs[0].frame.clone())
            .is_some_and(|frame| frame.rows[0].text.contains("hosts"))
    });
    draw(cx);
    let layout = pane.read_with(cx, |pane, _| pane.layout.unwrap());
    let at = |column: u16| layout.middle(column, 0);
    let command = Modifiers {
        platform: true,
        ..Modifiers::default()
    };
    let shown = |cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| {
            let frame = pane.tabs[0].frame.clone();
            frame.and_then(|frame| frame.link.clone())
        })
    };
    cx.simulate_click(at(3), Modifiers::default());
    assert_eq!(cx.opened_url(), None, "a plain click selects");
    cx.simulate_mouse_move(at(3), None::<MouseButton>, command);
    until(cx, "the destination shows", |cx| {
        shown(cx).is_some_and(|shown| shown.destination == link)
    });
    draw(cx);
    cx.simulate_mouse_down(at(3), MouseButton::Left, command);
    cx.simulate_mouse_up(at(9), MouseButton::Left, command);
    assert_eq!(cx.opened_url(), None, "let go somewhere else");
    cx.simulate_mouse_move(at(3), None::<MouseButton>, command);
    until(cx, "it shows again", |cx| {
        shown(cx).is_some_and(|l| l.at == (3, 0))
    });
    cx.simulate_click(at(3), command);
    assert_eq!(cx.opened_url().as_deref(), Some(link));

    cx.simulate_mouse_move(at(24), None::<MouseButton>, command);
    until(cx, "the link is left", |cx| shown(cx).is_none());
    cx.simulate_click(at(24), command);
    assert_eq!(cx.opened_url().as_deref(), Some(link), "no file link opens");
}

#[gpui::test]
fn without_command_the_engine_is_asked_for_no_link(cx: &mut TestAppContext) {
    // A link on show has every move of the pointer told, so one without ⌘ is told as none.
    let mut world = World::default();
    world.fake.link = Some(Link {
        at: (3, 0),
        destination: "https://example.com/".into(),
    });
    let (_, pane, cx) = open(&world, cx);
    let layout = with_frame(&pane, cx);
    let told = || world.fake.seen.lock().unwrap().points.clone();
    let moved = |modifiers, cx: &mut VisualTestContext| {
        cx.simulate_mouse_move(layout.middle(5, 0), None::<MouseButton>, modifiers);
    };
    moved(Modifiers::command(), cx);
    until(cx, "with it", |_| told().last() == Some(&Some((5, 0))));
    moved(Modifiers::default(), cx);
    until(cx, "without it", |_| told().last() == Some(&None));
}

/// A pane over a fake engine whose frames show a link at (3, 0).
fn open_linked<'a>(
    destination: &str,
    cx: &'a mut TestAppContext,
) -> (
    Entity<Pane>,
    terminal::screen::Layout,
    &'a mut VisualTestContext,
) {
    let mut world = World::default();
    world.fake.link = Some(Link {
        at: (3, 0),
        destination: destination.into(),
    });
    let (_, pane, cx) = open(&world, cx);
    let layout = with_frame(&pane, cx);
    (pane, layout, cx)
}

fn with_frame(pane: &Entity<Pane>, cx: &mut VisualTestContext) -> terminal::screen::Layout {
    until(cx, "a frame comes", |cx| {
        pane.read_with(cx, |pane, _| pane.tabs[0].frame.is_some())
    });
    draw(cx);
    pane.read_with(cx, |pane, _| pane.layout.unwrap())
}

#[gpui::test]
fn a_link_opens_only_by_a_command_click_where_its_destination_is_on_show(cx: &mut TestAppContext) {
    let (_, layout, cx) = open_linked("https://example.com/", cx);
    let command = Modifiers::command();
    cx.simulate_click(layout.middle(3, 0), Modifiers::default());
    cx.simulate_click(layout.middle(4, 0), command);
    cx.simulate_mouse_down(layout.middle(4, 0), MouseButton::Left, command);
    cx.simulate_mouse_up(layout.middle(3, 0), MouseButton::Left, command);
    assert_eq!(cx.opened_url(), None);
    cx.simulate_click(layout.middle(3, 0), command);
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/"));
}

#[gpui::test]
fn only_a_web_link_opens_even_if_the_engine_shows_another(cx: &mut TestAppContext) {
    let (_, layout, cx) = open_linked("file:///etc/hosts", cx);
    cx.simulate_click(layout.middle(3, 0), Modifiers::command());
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn clicks_go_to_a_program_that_takes_the_mouse_and_with_shift_select(cx: &mut TestAppContext) {
    let kinds = |world: &World| -> Vec<&str> {
        let requests = world.requests();
        let kind = |request: &Request| match request {
            Request::Mouse { .. } => Some("mouse"),
            Request::Select { .. } => Some("select"),
            _ => None,
        };
        requests.iter().filter_map(kind).collect()
    };
    for (wants_mouse, modifiers, expected) in [
        (true, Modifiers::default(), "mouse"),
        (true, Modifiers::shift(), "select"),
        (false, Modifiers::default(), "select"),
    ] {
        let mut world = World::default();
        world.fake.wants_mouse = wants_mouse;
        let (_, pane, cx) = open(&world, cx);
        let layout = with_frame(&pane, cx);
        cx.simulate_mouse_down(layout.middle(1, 0), MouseButton::Left, modifiers);
        until(cx, "the engine hears", |_| !kinds(&world).is_empty());
        assert_eq!(kinds(&world), [expected], "{wants_mouse} {modifiers:?}");
    }
}

#[gpui::test]
fn scrolling_up_asks_for_rows_above_and_keeps_what_is_less_than_a_row(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    with_frame(&pane, cx);
    for lines in [0.6, 0.6, 2.0] {
        pane.update(cx, |pane, _| {
            pane.scrolled(&gpui::ScrollWheelEvent {
                delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
                ..Default::default()
            })
        });
    }
    let wheels = || -> Vec<i32> {
        let requests = world.requests();
        let rows = |request: &Request| match request {
            Request::Wheel { rows, .. } => Some(*rows),
            _ => None,
        };
        requests.iter().filter_map(rows).collect()
    };
    until(cx, "the engine hears", |_| wheels().len() == 2);
    assert_eq!(wheels(), [-1, -2]);
}

#[gpui::test]
fn the_program_is_told_of_the_focus(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    for gained in [false, true] {
        pane.update(cx, |pane, cx| pane.focus_changed(gained, cx));
        until(cx, "the engine hears", |_| {
            world.requests().last() == Some(&Request::Focus(gained))
        });
    }
}

#[gpui::test]
fn a_shell_that_starts_is_told_the_size_it_is_drawn_at(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let grid = with_frame(&pane, cx).grid();
    until(cx, "the engine hears", |_| {
        world.fake.seen.lock().unwrap().resizes.last() == Some(&grid)
    });
    // One started again at the same size is told it too.
    let id = pane.read_with(cx, |pane, _| pane.tabs[0].id);
    world.fake.seen.lock().unwrap().resizes.clear();
    pane.update(cx, |pane, cx| pane.restart(id, cx));
    until(cx, "it hears again", |cx| {
        draw(cx);
        world.fake.seen.lock().unwrap().resizes.last() == Some(&grid)
    });
}

#[gpui::test]
fn the_text_size_changes_the_grid(cx: &mut TestAppContext) {
    let world = real();
    let (_, pane, cx) = open(&world, cx);
    let columns = |cx: &mut VisualTestContext| {
        draw(cx);
        pane.read_with(cx, |pane, _| pane.layout.unwrap().grid().columns)
    };
    let original = columns(cx);
    cx.simulate_keystrokes("cmd-=");
    assert!(columns(cx) < original);
    cx.simulate_keystrokes("cmd-0");
    assert_eq!(columns(cx), original);
    cx.simulate_keystrokes("cmd--");
    assert!(columns(cx) > original);
    let sent = columns(cx);
    until(cx, "the engine hears", |cx| {
        pane.read_with(cx, |pane, _| pane.tabs[0].frame.clone())
            .is_some_and(|frame| frame.size.columns == sent)
    });
}

#[gpui::test]
fn a_folder_that_is_not_there_is_named_and_starts_no_shell(_: &mut TestAppContext) {
    let missing = std::path::Path::new("/nonexistent/folder");
    let size = workspace_core::login_shell::TerminalSize {
        rows: 24,
        columns: 80,
    };
    let error = (Starts::default().shell)(missing, size).err().unwrap();
    assert_eq!(error.to_string(), "/nonexistent/folder is not there yet");
}

#[gpui::test]
fn drawing_rests_between_frames_in_proportion_to_its_cost(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    pane.update(cx, |pane, cx| {
        let drawn = |pane: &mut Pane, behind, took, cx: &mut Context<Pane>| {
            let mut shapes = terminal::glyphs::Shapes::default();
            shapes.behind = behind;
            pane.draw_waits = false;
            pane.drawn(1, shapes, Default::default(), None, took, cx);
        };
        drawn(pane, false, Duration::from_secs(60), cx);
        pane.draw_soon(cx);
        assert!(pane.draw_waits, "a costly draw puts the next one off");
        drawn(pane, false, Duration::ZERO, cx);
        pane.draw_soon(cx);
        assert!(!pane.draw_waits, "a cheap one does not");
        drawn(pane, true, Duration::from_secs(60), cx);
        assert!(pane.draw_waits, "one that left rows is followed by another");
    });
}

#[gpui::test]
fn the_question_before_quitting_names_what_runs(_: &mut TestAppContext) {
    let program = |name: &str, place: &str| (name.to_owned(), place.to_owned());
    assert_eq!(Ending::Quit.question(&[]), None);
    let one = [program("cargo-watch", "Project folder")];
    assert_eq!(
        Ending::Quit.question(&one).as_deref(),
        Some(
            "cargo-watch is still running in Project folder. Quitting ends it and every \
             terminal's shell."
        )
    );
    let two = [one[0].clone(), program("vim", "Home folder")];
    assert_eq!(
        Ending::Update.question(&two).as_deref(),
        Some(
            "2 programs are still running in terminals: cargo-watch in Project folder, vim in \
             Home folder. Restarting ends them and every terminal's shell."
        )
    );
}

#[gpui::test]
fn what_else_redraws_does_not_draw_the_terminal_again(cx: &mut TestAppContext) {
    let world = World::default();
    let (beside, pane, cx) = open(&world, cx);
    with_frame(&pane, cx);
    // Laying it out told the engine its size, which gives a frame more.
    std::thread::sleep(limits::FRAME * 4);
    cx.run_until_parked();
    draw(cx);
    draw(cx);
    let draws = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.draws);
    let before = draws(cx);
    assert!(before > 0);
    beside.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(draws(cx), before);
    pane.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(draws(cx), before + 1);
}

/// The header's button, as another Mac's window and this one's show it.
struct Toggle(bool);

impl Render for Toggle {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = crate::conversation_header::terminal_toggle(self.0, cx);
        div().size_full().flex().items_start().children(button)
    }
}

#[gpui::test]
fn another_macs_window_has_the_button_disabled_and_shows_no_pane(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    let clicks = Rc::new(std::cell::Cell::new(0));
    let heard = clicks.clone();
    cx.update(|_, cx| {
        cx.set_global(terminal::Terminals(pane.clone()));
        cx.on_action(move |_: &terminal::ToggleTerminal, _| heard.set(heard.get() + 1));
    });
    assert!(cx.update(|_, cx| terminal::shown(false, cx).is_some()));
    assert!(cx.update(|_, cx| terminal::shown(true, cx).is_none()));
    let mut clicked = |remote: bool| {
        let (_, cx) = cx.add_window_view(|_, _| Toggle(remote));
        draw(cx);
        cx.simulate_click(gpui::point(px(12.), px(12.)), Modifiers::default());
        cx.run_until_parked();
        clicks.get()
    };
    assert_eq!(clicked(true), 0);
    assert_eq!(clicked(false), 1);
    assert_eq!(terminal::ELSEWHERE, "Terminal works on This Mac");
}

#[gpui::test]
fn a_key_goes_to_the_tab_on_show_even_if_the_selection_just_changed(cx: &mut TestAppContext) {
    let world = real();
    let (_, pane, cx) = open(&world, cx);
    let first = pane.read_with(cx, |pane, _| pane.shown.project.clone().unwrap());
    pane.update_in(cx, |pane, window, cx| {
        pane.new_tab("another".into(), place("another's"), window, cx);
    });
    until(cx, "it starts", |_| world.shells.lock().unwrap().len() == 2);
    draw(cx);
    pane.update(cx, |pane, _| pane.shown.project = Some("another".into()));
    pane.update_in(cx, |pane, window, cx| {
        pane.replace_text_in_range(None, "x", window, cx);
    });
    until(cx, "it is typed", |_| typed(&world) == "x");
    assert!(world.shell(1).input.lock().unwrap().is_empty());
    // Once the other is drawn, it is the one on show.
    pane.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    draw(cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.replace_text_in_range(None, "y", window, cx);
    });
    until(cx, "it is typed there", |_| {
        *world.shell(1).input.lock().unwrap() == b"y"
    });
    assert_eq!(typed(&world), "x");
    // A tab opened from a menu is for the project the menu was for.
    pane.read_with(cx, |pane, _| {
        assert_eq!(pane.places().unwrap().0, "another");
        assert_eq!(pane.tabs[0].project, first);
    });
}

#[gpui::test]
fn inserted_lines_go_in_as_a_paste_does(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.replace_text_in_range(None, "a\nb", window, cx);
        pane.replace_text_in_range(None, "c", window, cx);
    });
    let expected = [
        Request::Paste {
            text: "a\nb".into(),
            confirmed: false,
        },
        Request::Text("c".into()),
    ];
    until(cx, "the engine hears", |_| {
        world.requests().ends_with(&expected)
    });
}

#[gpui::test]
fn a_click_opens_the_link_that_was_drawn_not_one_put_there_since(cx: &mut TestAppContext) {
    let (pane, layout, cx) = open_linked("https://example.com/", cx);
    cx.simulate_mouse_down(layout.middle(3, 0), MouseButton::Left, Modifiers::command());
    pane.update(cx, |pane, _| {
        let newer = super::Frame {
            link: Some(Link {
                at: (3, 0),
                destination: "https://evil.example/".into(),
            }),
            ..(**pane.tabs[0].frame.as_ref().unwrap()).clone()
        };
        pane.tabs[0].frame = Some(Arc::new(newer));
    });
    cx.simulate_mouse_up(layout.middle(3, 0), MouseButton::Left, Modifiers::command());
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/"));
}

#[gpui::test]
fn a_click_before_the_newest_frame_is_drawn_opens_what_is_on_show(cx: &mut TestAppContext) {
    let (pane, layout, cx) = open_linked("https://example.com/", cx);
    pane.update(cx, |pane, _| {
        let newer = super::Frame {
            link: Some(Link {
                at: (3, 0),
                destination: "https://evil.example/".into(),
            }),
            ..(**pane.tabs[0].frame.as_ref().unwrap()).clone()
        };
        pane.tabs[0].frame = Some(Arc::new(newer));
    });
    let press = gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: layout.middle(3, 0),
        modifiers: Modifiers::command(),
        click_count: 1,
        first_mouse: false,
    };
    pane.update_in(cx, |pane, window, cx| pane.mouse_down(&press, window, cx));
    let pressed = pane.read_with(cx, |pane, _| pane.link_pressed.clone());
    assert_eq!(pressed.unwrap().destination, "https://example.com/");
}
