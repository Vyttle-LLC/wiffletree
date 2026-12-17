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

const ANOTHER: &str = "another";
const ANOTHER_ROOT: &str = "another-root";

/// Something of the app's own, such as the search, is open over the window.
struct Covering;
impl gpui::Global for Covering {}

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
    cx.update(|cx| {
        if cx.has_global::<Hosts>() {
            cx.global_mut::<Hosts>().selected = HostChoice::ThisMac;
        }
    });
    let (_directory, host, root, _) = crate::test_support::ticket_store();
    let mut snapshot = host.snapshot().unwrap();
    // A second project, which some of the tests open terminals in.
    let mut other = root.clone();
    (other.id, other.project_id) = (ANOTHER_ROOT.into(), ANOTHER.into());
    snapshot.sessions.push(other);
    let index = WorkspaceIndex::new(snapshot, Rc::new(Archive::default()));
    cx.update(|cx| {
        if !cx.has_global::<terminal::Terminals>() {
            terminal::listen(|cx| cx.has_global::<Covering>(), cx);
        }
        gpui_component::init(cx);
        cx.bind_keys(brain_search::bindings());
        cx.bind_keys(terminal::bindings());
    });
    let starts = world.starts();
    let pane = cx.new(|cx| Pane::with(starts, "/".into(), cx));
    pane.update(cx, |pane, _| {
        pane.in_sight = [root.project_id.clone(), ANOTHER.into()].into();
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
    cx.update(|window, cx| {
        window.activate_window();
        // As the main window is set up.
        cx.set_global(terminal::Terminals(pane.clone()));
        let workspace = gpui::WeakEntity::new_invalid();
        cx.set_global(crate::MainWindow(Some((window.window_handle(), workspace))));
        terminal::watch_focus(window, cx);
    });
    beside.update_in(cx, |_, window, cx| {
        // As the window opens its page: it tells the pane what it shows then.
        terminal::follow_summons(&pane.clone(), window, cx, |beside: &mut Beside, _, cx| {
            let shown = beside.pane.read(cx).shown.clone();
            let shared = crate::shared::Shared {
                index: shown.index,
                selected: shown.session,
                page: crate::Page::Conversation,
                ..Default::default()
            };
            beside.pane.update(cx, |pane, cx| pane.share(&shared, cx));
        });
    });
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
    cx.update(|_, cx| {
        let bridge = crate::bridge::Bridge::unavailable(String::new());
        cx.set_global(Hosts::new(bridge, &[], crate::browse::hosts()));
    });
    let toggled = |choice: HostChoice, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            cx.global_mut::<Hosts>().selected = choice;
            terminal::with_pane(|_| false, cx, Pane::toggle);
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
    let pastes = || {
        let mut requests = world.requests();
        requests.retain(|request| matches!(request, Request::Paste { .. }));
        requests
    };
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
        pastes() == [pasted]
    });
    const { assert!(limits::PASTE_ASKS < limits::PASTE_MOST) };
    copied(limits::PASTE_ASKS + 1, cx);
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(pastes().len(), 1, "nothing is pasted unasked");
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

/// Sets the app's pane up as `install` does, for tests elsewhere that draw the main window, with
/// shells that only keep what is typed. What it gives says what the first was sent, once it runs.
pub(crate) fn install_with_fake_shells(
    cx: &mut gpui::App,
) -> impl Fn(&gpui::App) -> Option<String> + use<> {
    let world = real();
    cx.bind_keys(terminal::bindings());
    let starts = world.starts();
    let pane = cx.new(|cx| Pane::with(starts, "/".into(), cx));
    cx.set_global(terminal::Terminals(pane.clone()));
    terminal::listen(crate::is_searching, cx);
    move |cx| {
        let tab = pane.read(cx).tabs.first()?;
        matches!(tab.state, State::Running(_)).then(|| typed(&world))
    }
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
        pane.read_with(cx, |pane, _| pane.projects_of(session))
    };
    assert_eq!(of(&root, cx), std::slice::from_ref(&project));
    assert!(of("nobody", cx).is_empty());
    let mut snapshot = index.snapshot().clone();
    let mut agent = snapshot.sessions[0].clone();
    (agent.id, agent.role) = ("agent".into(), super::Role::Implementer);
    agent.project_id = project.clone();
    snapshot.sessions.push(agent);
    pane.update(cx, |pane, _| {
        pane.shown.index = Some(Rc::new(WorkspaceIndex::new(snapshot, Rc::default())));
    });
    assert!(
        of("agent", cx).is_empty(),
        "archiving an agent ends no terminal"
    );
    let done = Rc::new(std::cell::Cell::new(0));
    let ask = |project: &str, cx: &mut VisualTestContext| {
        let (done, ending) = (done.clone(), Ending::Archive(vec![project.into()]));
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
        assert_eq!(pane.projects_of(&root), std::slice::from_ref(&project));
        // An open child with tabs is archived with its parent, so its tabs are asked about too.
        let mut filed = index.snapshot().clone();
        let mut child = filed.projects[0].clone();
        (child.id, child.parent_id) = (ANOTHER.into(), Some(project.clone()));
        filed.projects.push(child);
        pane.shown.index = Some(Rc::new(WorkspaceIndex::new(filed, Rc::default())));
        assert_eq!(pane.projects_of(&root), [project.clone(), ANOTHER.into()]);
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
        let event = gpui::ScrollWheelEvent {
            delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
            ..Default::default()
        };
        pane.update(cx, |pane, cx| pane.scrolled(&event, cx));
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
        if gained {
            cx.update(|window, _| window.activate_window());
            cx.run_until_parked();
        } else {
            cx.deactivate_window();
        }
        draw(cx);
        until(cx, "the engine hears", |_| {
            world.requests().last() == Some(&Request::Focus(gained))
        });
        assert!(
            pane.read_with(cx, |pane, _| pane.held.is_some()),
            "a window that is not the active one keeps its terminal's keyboard"
        );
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
        pane.hurried = false;
        drawn(pane, false, Duration::from_millis(20), cx);
        pane.draw_soon(cx);
        let waits = waits(pane).expect("a costly draw puts the next one off");
        assert!(waits > Duration::from_millis(100), "{waits:?}");
        drawn(pane, false, Duration::ZERO, cx);
        pane.draw_soon(cx);
        assert!(pane.draw_waits.is_none(), "a cheap one does not");
        drawn(pane, true, Duration::from_secs(60), cx);
        assert!(
            pane.draw_waits.is_some(),
            "one that left rows is followed by another"
        );
    });
}

/// The active tab's newest frame was drawn, at a cost.
fn drawn(pane: &mut Pane, behind: bool, cost: Duration, cx: &mut Context<Pane>) {
    let mut shapes = terminal::glyphs::Shapes::default();
    shapes.behind = behind;
    let (id, frame) = pane
        .active_tab()
        .map(|tab| (tab.id, tab.frame.clone()))
        .unwrap();
    pane.drawn(id, shapes, Default::default(), frame, cost, cx);
}

fn waits(pane: &Pane) -> Option<Duration> {
    let (at, _) = pane.draw_waits.as_ref()?;
    Some(at.saturating_duration_since(Instant::now()))
}

/// The output that a frame just came for.
fn newer(pane: &mut Pane, cx: &mut Context<Pane>) {
    let frame = pane.active_tab().unwrap().frame.as_deref().cloned();
    let index = pane.active_index().unwrap();
    pane.tabs[index].frame = frame.map(Arc::new);
    pane.draw_soon(cx);
}

/// A pane that is drawn and has nothing on its way.
fn open_quiet<'a>(
    world: &World,
    cx: &'a mut TestAppContext,
) -> (Entity<Pane>, &'a mut VisualTestContext) {
    let (_, pane, cx) = open(world, cx);
    with_frame(&pane, cx);
    std::thread::sleep(limits::FRAME * 4);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    draw(cx);
    pane.update(cx, |pane, _| pane.hurried = false);
    (pane, cx)
}

#[gpui::test]
fn no_draw_however_costly_puts_the_next_off_for_longer_than_the_most(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_quiet(&world, cx);
    for seconds in [1, 4, 60] {
        let before = pane.update(cx, |pane, cx| {
            drawn(pane, false, Duration::from_secs(seconds), cx);
            newer(pane, cx);
            assert!(pane.next_draw <= Instant::now() + limits::MOST_REST);
            assert!(waits(pane).unwrap() <= limits::MOST_REST);
            pane.draws
        });
        let draws = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.draws);
        cx.run_until_parked();
        assert_eq!(draws(cx), before, "it rests");
        cx.executor().advance_clock(limits::MOST_REST);
        cx.run_until_parked();
        assert_eq!(draws(cx), before + 1, "and then draws");
    }
    assert!(limits::MOST_REST <= Duration::from_millis(300));
}

#[gpui::test]
fn a_draw_for_another_reason_ends_a_long_wait(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_quiet(&world, cx);
    pane.update(cx, |pane, cx| {
        drawn(pane, false, Duration::from_secs(60), cx);
        newer(pane, cx);
        assert!(waits(pane).unwrap() > Duration::from_millis(200));
        // A cheap draw meanwhile: what comes next waits for its rest, not for the long one.
        drawn(pane, false, Duration::from_millis(3), cx);
        assert!(pane.draw_waits.is_none(), "nothing is left to draw");
        newer(pane, cx);
        assert!(waits(pane).unwrap() <= Duration::from_millis(27));
        // And a draw that a newer frame came during is followed by another.
        let old = pane.active_tab().unwrap().shown_frame.clone();
        pane.draw_waits = None;
        let (shapes, glyphs) = Default::default();
        pane.drawn(1, shapes, glyphs, old, Duration::from_millis(3), cx);
        assert!(waits(pane).unwrap() <= Duration::from_millis(27));
    });
}

#[gpui::test]
fn a_shorter_wait_takes_the_place_of_a_longer_one_and_not_the_other_way(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_quiet(&world, cx);
    pane.update(cx, |pane, cx| {
        pane.draw_in(Duration::from_millis(300), cx);
        pane.draw_in(Duration::from_millis(30), cx);
        assert!(waits(pane).unwrap() <= Duration::from_millis(30));
        pane.draw_in(Duration::from_millis(300), cx);
        assert!(waits(pane).unwrap() <= Duration::from_millis(30));
    });
}

#[gpui::test]
fn a_key_the_focus_and_a_new_size_are_drawn_without_a_rest(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_quiet(&world, cx);
    let draws = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.draws);
    let rest = |cx: &mut VisualTestContext| {
        pane.update(cx, |pane, cx| {
            pane.hurried = false;
            drawn(pane, false, Duration::from_secs(60), cx);
            newer(pane, cx);
            pane.draws
        })
    };
    // No clock is moved here: what is drawn did not wait.
    let before = rest(cx);
    cx.run_until_parked();
    assert_eq!(draws(cx), before, "it rests");
    pane.update(cx, |pane, cx| pane.hurry(cx));
    cx.run_until_parked();
    assert_eq!(draws(cx), before + 1, "what waited is drawn now");
    let press = gpui::KeyDownEvent {
        keystroke: gpui::Keystroke::parse("ctrl-x").unwrap(),
        is_held: false,
        prefer_character_input: false,
    };
    rest(cx);
    pane.update_in(cx, |pane, window, cx| {
        pane.key_down(&press, window, cx);
        assert!(pane.hurried && pane.draw_waits.is_none(), "for a key");
    });
    // The frame of that key's own, if it is still to come, is drawn now.
    std::thread::sleep(limits::FRAME * 4);
    cx.run_until_parked();
    pane.update(cx, |pane, cx| {
        pane.hurry(cx);
        drawn(pane, false, Duration::from_secs(60), cx);
        assert!(pane.hurried, "and what comes of it");
        newer(pane, cx);
        assert!(pane.draw_waits.is_none() && !pane.hurried);
    });
    cx.run_until_parked();
    let before = rest(cx);
    pane.update_in(cx, |pane, window, cx| pane.focus_changed(false, window, cx));
    cx.run_until_parked();
    assert!(draws(cx) > before, "the focus");
    rest(cx);
    pane.update(cx, |pane, _| {
        pane.tabs[0].sent_size = None;
        let layout = pane.layout.unwrap();
        pane.laid_out(1, layout);
        assert!(pane.hurried, "a new size");
    });
}

#[gpui::test]
fn a_focus_that_changes_while_the_window_draws_is_drawn(cx: &mut TestAppContext) {
    let world = World::default();
    let (beside, pane, cx) = open(&world, cx);
    with_frame(&pane, cx);
    // With no shell there is no frame of its own to draw it for.
    let id = pane.read_with(cx, |pane, _| pane.tabs[0].id);
    pane.update(cx, |pane, cx| pane.end_tab(id, String::new(), cx));
    std::thread::sleep(limits::FRAME * 4);
    cx.run_until_parked();
    draw(cx);
    pane.update(cx, |pane, _| pane.hurried = false);
    let draws = |cx: &mut VisualTestContext| pane.read_with(cx, |pane, _| pane.draws);
    let before = draws(cx);
    // The window tells of it during this one draw, which the pane was drawn in before.
    let elsewhere = beside.read_with(cx, |beside, _| beside.elsewhere.clone());
    cx.update(|window, cx| {
        window.focus(&elsewhere, cx);
        window.draw(cx).clear(cx);
    });
    cx.run_until_parked();
    assert_eq!(draws(cx), before + 2);
    let hurried = pane.read_with(cx, |pane, _| pane.hurried);
    assert!(hurried, "and what the program makes of it does not wait");
}

#[gpui::test]
fn a_screen_that_is_drawn_is_not_overdue(cx: &mut TestAppContext) {
    let world = World::default();
    let (pane, cx) = open_quiet(&world, cx);
    pane.update(cx, |pane, cx| {
        assert!(!pane.has_undrawn());
        newer(pane, cx);
        assert!(pane.has_undrawn());
        pane.overdue.is_due(true, Instant::now());
        drawn(pane, false, Duration::ZERO, cx);
        assert!(!pane.has_undrawn() && pane.overdue.since.is_none());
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
    // Archiving ends one project's shells, and says no more than that.
    assert_eq!(
        Ending::Archive(vec![ANOTHER.into()])
            .question(&one)
            .as_deref(),
        Some(
            "cargo-watch is still running in Project folder. Archiving ends it and the shells of \
             its terminals."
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
    let (_, _, cx) = open(&world, cx);
    let clicks = Rc::new(std::cell::Cell::new(0));
    let heard = clicks.clone();
    cx.update(|_, cx| {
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

/// Two projects in a window, for what the human types while the pane shows one or the other. The
/// first has the tabs of shells 0 and 2, with 2's on show; the second may have shell 1's.
struct Typing {
    world: World,
    pane: Entity<Pane>,
    index: Rc<WorkspaceIndex>,
    sessions: [String; 2],
    before: Vec<Vec<u8>>,
}

impl Typing {
    fn new(second_has_tab: bool, cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let world = real();
        let (_, pane, cx) = open(&world, cx);
        let (index, root) = pane.read_with(cx, |pane, _| {
            let shown = pane.shown.clone();
            (shown.index.unwrap(), shown.session.unwrap())
        });
        let sessions = [root, ANOTHER_ROOT.to_owned()];
        let mut typing = Self {
            world,
            pane,
            index,
            sessions,
            before: Vec::new(),
        };
        if second_has_tab {
            typing.pane.update_in(cx, |pane, window, cx| {
                pane.new_tab(ANOTHER.into(), place("another's"), window, cx);
            });
        } else {
            // Keeps the numbers of the shells the same.
            let unused = Arc::new(FakeShell::default());
            typing.world.shells.lock().unwrap().push(unused);
        }
        until(cx, "it starts", |_| typing.shells() == 2);
        typing.share(0, crate::Page::Conversation, cx);
        add_tab(&typing.pane, "second", cx);
        until(cx, "it starts", |_| typing.shells() == 3);
        for shell in [0, 1, 2] {
            typing.world.shell(shell).print(b"secret");
        }
        cx.run_until_parked();
        draw(cx);
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("a");
        until(cx, "the tab on show is typed in", |_| {
            typing.input(2) == b"a"
        });
        typing.settle(cx);
        (typing, cx)
    }

    fn shells(&self) -> usize {
        self.world.shells.lock().unwrap().len()
    }

    fn input(&self, shell: usize) -> Vec<u8> {
        self.world.shell(shell).input.lock().unwrap().clone()
    }

    /// What has been typed in each shell by now is what has to stay.
    fn settle(&mut self, cx: &mut VisualTestContext) {
        std::thread::sleep(Duration::from_millis(60));
        cx.run_until_parked();
        self.before = (0..self.shells()).map(|shell| self.input(shell)).collect();
    }

    /// As the window tells the pane what it shows.
    fn share(&self, session: usize, page: crate::Page, cx: &mut VisualTestContext) {
        self.share_index(self.index.clone(), session, page, cx);
    }

    fn share_index(
        &self,
        index: Rc<WorkspaceIndex>,
        session: usize,
        page: crate::Page,
        cx: &mut VisualTestContext,
    ) {
        let shared = crate::shared::Shared {
            index: Some(index),
            selected: Some(self.sessions[session].clone()),
            page,
            ..Default::default()
        };
        self.pane.update(cx, |pane, cx| pane.share(&shared, cx));
    }

    /// Everything the human may type, by real keystrokes, and what the window's focus may do.
    fn type_all(&self, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes("ctrl-c");
        cx.simulate_keystrokes("cmd-a cmd-c");
        cx.simulate_keystrokes("cmd-v");
        cx.simulate_input("rm -rf x");
        cx.simulate_keystrokes("tab up");
        // Closing is a key of the pane's too, and a long paste is asked about before it goes in.
        cx.simulate_keystrokes("cmd-w");
        let short = cx.read_from_clipboard().unwrap();
        let long = "x".repeat(limits::PASTE_ASKS + 1);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(long));
        cx.simulate_keystrokes("cmd-v");
        cx.write_to_clipboard(short);
    }

    /// Nothing typed now reaches any shell: at once, once it is drawn, and even if something
    /// gives the pane the focus back.
    fn assert_typed_nowhere(&self, what: &str, cx: &mut VisualTestContext) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted\nrun".into()));
        let tabs = self.pane.read_with(cx, |pane, _| pane.tabs.len());
        self.type_all(cx);
        cx.run_until_parked();
        self.type_all(cx);
        draw(cx);
        self.type_all(cx);
        let focus = self.pane.read_with(cx, |pane, _| pane.focus.clone());
        let focused = |cx: &mut VisualTestContext| cx.update(|window, _| focus.is_focused(window));
        assert!(!focused(cx), "{what}: the pane gave up the focus");
        cx.update(|window, cx| window.focus(&focus, cx));
        self.type_all(cx);
        draw(cx);
        cx.run_until_parked();
        let shows = (self.pane).read_with(cx, |pane, cx| pane.shown_id(cx).is_some());
        assert!(!(shows && focused(cx)), "{what}: it gives it up again");
        self.type_all(cx);
        // What had begun to be composed before settles now.
        self.pane.update_in(cx, |pane, window, cx| {
            pane.replace_text_in_range(None, "日本", window, cx);
            pane.replace_text_in_range(None, "direct", window, cx);
        });
        std::thread::sleep(Duration::from_millis(60));
        cx.run_until_parked();
        let after: Vec<_> = (0..self.before.len())
            .map(|shell| self.input(shell))
            .collect();
        assert_eq!(after, self.before, "{what}");
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(
            clipboard.as_deref(),
            Some("pasted\nrun"),
            "{what}: nothing is copied"
        );
        let dialog = cx.update(|window, cx| window.has_active_dialog(cx));
        assert!(!dialog, "{what}: no paste is asked about");
        let left = self.pane.read_with(cx, |pane, _| pane.tabs.len());
        assert_eq!(left, tabs, "{what}: no tab is closed");
        // No tab is left as the one that was drawn, or that has the keyboard, when none is on show.
        self.pane.read_with(cx, |pane, cx| {
            assert_eq!((pane.held, pane.drawn), (None, pane.shown_id(cx)), "{what}");
        });
    }

    /// The human's click in the pane gives the tab on show the keyboard, and no other.
    fn assert_click_types_in(&self, shell: usize, what: &str, cx: &mut VisualTestContext) {
        cx.run_until_parked();
        draw(cx);
        let layout = self.pane.read_with(cx, |pane, _| pane.layout.unwrap());
        cx.simulate_click(layout.middle(0, 1), Modifiers::default());
        cx.simulate_input("z");
        let mut expected = self.before.clone();
        expected[shell].push(b'z');
        until(cx, what, |_| self.input(shell) == expected[shell]);
        let after: Vec<_> = (0..self.before.len()).map(|n| self.input(n)).collect();
        assert_eq!(after, expected, "{what}");
    }

    /// An input method is in the middle of something.
    fn compose(&self, cx: &mut VisualTestContext) {
        self.pane.update_in(cx, |pane, window, cx| {
            pane.replace_and_mark_text_in_range(None, "に", None, window, cx);
            assert_eq!(pane.marked.as_deref(), Some("に"));
        });
    }

    /// Makes a change with and without something being composed, and types everything after it.
    fn after(
        what: &str,
        second_has_tab: bool,
        then_click: Option<usize>,
        cx: &mut TestAppContext,
        change: impl Fn(&Typing, &mut VisualTestContext),
    ) {
        for composes in [false, true] {
            let (mut typing, cx) = Self::new(second_has_tab, cx);
            if composes {
                typing.compose(cx);
            }
            change(&typing, cx);
            typing.before.resize(typing.shells(), Vec::new());
            let what = format!("{what}, composing: {composes}");
            typing.assert_typed_nowhere(&what, cx);
            if let Some(shell) = then_click {
                typing.assert_click_types_in(shell, &what, cx);
            }
        }
    }
}

#[gpui::test]
fn selecting_a_project_without_tabs_types_nowhere(cx: &mut TestAppContext) {
    Typing::after("A to B without tabs", false, None, cx, |typing, cx| {
        typing.share(1, crate::Page::Conversation, cx);
    });
}

#[gpui::test]
fn selecting_a_project_with_a_tab_types_nowhere_until_a_click(cx: &mut TestAppContext) {
    Typing::after("A to B with a tab", true, Some(1), cx, |typing, cx| {
        typing.share(1, crate::Page::Conversation, cx);
    });
}

#[gpui::test]
fn a_selection_that_comes_back_types_nowhere_until_a_click(cx: &mut TestAppContext) {
    Typing::after("A to B to A", true, Some(2), cx, |typing, cx| {
        typing.share(1, crate::Page::Conversation, cx);
        typing.share(0, crate::Page::Conversation, cx);
    });
}

#[gpui::test]
fn a_selection_the_app_changes_between_two_keys_splits_nothing(cx: &mut TestAppContext) {
    for drawn in [false, true] {
        let (mut typing, cx) = Typing::new(true, cx);
        cx.simulate_input("ec");
        until(cx, "they are typed", |_| typing.input(2) == b"aec");
        typing.settle(cx);
        typing.share(1, crate::Page::Conversation, cx);
        if drawn {
            draw(cx);
        }
        cx.simulate_input("ho");
        cx.simulate_keystrokes("enter");
        typing.assert_typed_nowhere("between two keys", cx);
    }
}

#[gpui::test]
fn a_tab_that_exits_leaves_the_next_one_untyped(cx: &mut TestAppContext) {
    Typing::after("the active tab exits", true, Some(0), cx, |typing, cx| {
        crate::terminal::session::Shell::hang_up(&*typing.world.shell(2));
        until(cx, "it closes", |cx| {
            typing.pane.read_with(cx, |pane, _| pane.tabs.len() == 2)
        });
    });
}

#[gpui::test]
fn a_tab_that_closes_leaves_the_next_one_untyped(cx: &mut TestAppContext) {
    Typing::after("the active tab closes", true, Some(0), cx, |typing, cx| {
        typing.pane.update(cx, |pane, cx| {
            let id = pane.active_tab().unwrap().id;
            pane.remove(id, cx);
        });
    });
    // By its own key, too.
    let (typing, cx) = Typing::new(true, cx);
    cx.simulate_keystrokes("cmd-w");
    until(cx, "it closes", |cx| {
        typing.pane.read_with(cx, |pane, _| pane.tabs.len() == 2)
    });
    typing.assert_typed_nowhere("⌘W", cx);
}

#[gpui::test]
fn the_last_tab_that_exits_leaves_no_shell_to_type_in(cx: &mut TestAppContext) {
    Typing::after("every tab exits", true, None, cx, |typing, cx| {
        for shell in [0, 2] {
            crate::terminal::session::Shell::hang_up(&*typing.world.shell(shell));
        }
        until(cx, "the pane closes", |cx| {
            typing.pane.read_with(cx, |pane, _| !pane.is_open())
        });
    });
}

#[gpui::test]
fn archiving_the_project_types_nowhere(cx: &mut TestAppContext) {
    Typing::after("A is archived", true, None, cx, |typing, cx| {
        let mut snapshot = typing.index.snapshot().clone();
        for session in &mut snapshot.sessions {
            session.archived |= session.id == typing.sessions[0];
        }
        let index = Rc::new(WorkspaceIndex::new(snapshot, Rc::default()));
        typing.share_index(index, 0, crate::Page::Conversation, cx);
    });
}

#[gpui::test]
fn another_page_types_nowhere_and_neither_does_coming_back(cx: &mut TestAppContext) {
    Typing::after("another page", true, None, cx, |typing, cx| {
        typing.share(0, crate::Page::Spaces, cx);
    });
    Typing::after("and back", true, Some(2), cx, |typing, cx| {
        typing.share(0, crate::Page::Spaces, cx);
        typing.share(0, crate::Page::Conversation, cx);
    });
}

#[gpui::test]
fn another_mac_types_nowhere_and_neither_does_coming_back(cx: &mut TestAppContext) {
    let select = |choice: HostChoice, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            if !cx.has_global::<Hosts>() {
                let bridge = crate::bridge::Bridge::unavailable(String::new());
                cx.set_global(Hosts::new(bridge, &[], crate::browse::hosts()));
            }
            // As `show_host` does.
            cx.global_mut::<Hosts>().selected = choice;
            terminal::host_changed(cx);
        });
    };
    let studio = || HostChoice::Remote("studio".into());
    Typing::after("another Mac", true, None, cx, |_, cx| select(studio(), cx));
    Typing::after("and back", true, Some(2), cx, |_, cx| {
        select(studio(), cx);
        select(HostChoice::ThisMac, cx);
    });
}

#[gpui::test]
fn a_hidden_pane_types_nowhere_and_asking_for_it_types_in_the_tab_on_show(cx: &mut TestAppContext) {
    Typing::after("hidden", true, None, cx, |typing, cx| {
        (typing.pane).update_in(cx, |pane, window, cx| pane.toggle(window, cx));
    });
    for summons in [Pane::toggle, Pane::summon] {
        let (mut typing, cx) = Typing::new(true, cx);
        typing.compose(cx);
        (typing.pane).update_in(cx, |pane, window, cx| pane.toggle(window, cx));
        cx.run_until_parked();
        typing.share(1, crate::Page::Conversation, cx);
        (typing.pane).update_in(cx, summons);
        cx.run_until_parked();
        draw(cx);
        // What was composed for the other tab goes nowhere, and what is typed now here.
        typing.pane.update_in(cx, |pane, window, cx| {
            pane.replace_text_in_range(None, "日本", window, cx);
        });
        cx.simulate_input("z");
        until(cx, "it is typed", |_| typing.input(1) == b"z");
        typing.before[1] = b"z".to_vec();
        let after: Vec<_> = (0..3).map(|shell| typing.input(shell)).collect();
        assert_eq!(after, typing.before);
        // And asking for it where it is hidden again types nowhere before it is drawn.
        typing.settle(cx);
        typing.share(0, crate::Page::Conversation, cx);
        typing.assert_typed_nowhere("the selection changes once more", cx);
    }
}

#[gpui::test]
fn the_humans_own_click_on_a_tab_types_there_and_what_was_composed_is_dropped(
    cx: &mut TestAppContext,
) {
    let (mut typing, cx) = Typing::new(true, cx);
    typing.compose(cx);
    let first = typing.pane.read_with(cx, |pane, _| pane.tabs[0].id);
    let bar = typing
        .pane
        .read_with(cx, |pane, _| pane.layout.unwrap().bounds.origin);
    // The first tab's label, above the screen's left end.
    let label = gpui::point(bar.x + px(60.), bar.y - px(16.));
    cx.simulate_click(label, Modifiers::default());
    draw(cx);
    let shown = typing
        .pane
        .read_with(cx, |pane, _| pane.active_tab().map(|tab| tab.id));
    assert_eq!(shown, Some(first));
    typing.pane.update_in(cx, |pane, window, cx| {
        // The input method goes on composing, for a tab that is no longer on show.
        pane.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
        assert_eq!(pane.marked, None);
        pane.replace_text_in_range(None, "日本", window, cx);
    });
    cx.simulate_input("z");
    until(cx, "it is typed", |_| typing.input(0) == b"z");
    typing.before[0] = b"z".to_vec();
    let after: Vec<_> = (0..3).map(|shell| typing.input(shell)).collect();
    assert_eq!(after, typing.before);
}

#[gpui::test]
fn a_click_on_what_is_no_longer_on_show_gives_no_tab_the_keyboard(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(true, cx);
    let layout = typing.pane.read_with(cx, |pane, _| pane.layout.unwrap());
    let press = gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: layout.middle(0, 1),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    // Within one update, so that the other tab is on show and not drawn yet.
    let shared = crate::shared::Shared {
        index: Some(typing.index.clone()),
        selected: Some(typing.sessions[1].clone()),
        ..Default::default()
    };
    cx.update(|window, cx| {
        typing.pane.update(cx, |pane, cx| pane.share(&shared, cx));
        window.dispatch_event(gpui::PlatformInput::MouseDown(press), cx);
    });
    typing.assert_typed_nowhere("a click on what was", cx);
}

#[gpui::test]
fn a_tab_is_typed_in_only_once_it_is_drawn(cx: &mut TestAppContext) {
    let (mut typing, cx) = Typing::new(true, cx);
    // Within one update, so that nothing is drawn between.
    typing.pane.update_in(cx, |pane, window, cx| {
        let project = pane.shown.project.clone().unwrap();
        pane.active.insert(project, 1);
        // Not the one that has the keyboard and was drawn, either: it is not on show.
        assert!(pane.held.is_some() && pane.held == pane.drawn);
        assert_eq!(pane.keyed_id(cx), None);
        pane.replace_text_in_range(None, "w", window, cx);
        pane.take_focus(window, cx);
        assert_eq!(pane.keyed_id(cx), None);
        assert!(pane.pointed_session(cx).is_none(), "nor is it clicked");
        pane.replace_text_in_range(None, "x", window, cx);
    });
    typing.settle(cx);
    assert_eq!(typing.input(2), b"a");
    draw(cx);
    let keyed = typing.pane.update(cx, |pane, cx| pane.keyed_id(cx));
    assert_eq!(keyed, Some(1));
    assert_eq!(typing.input(0), b"");
}

#[gpui::test]
fn a_paste_that_was_asked_about_goes_in_only_while_its_tab_is_on_show(cx: &mut TestAppContext) {
    for stays in [true, false] {
        let (typing, cx) = Typing::new(true, cx);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
        cx.simulate_keystrokes("cmd-v");
        until(cx, "it asks", |cx| {
            cx.update(|window, cx| window.has_active_dialog(cx))
        });
        if !stays {
            typing.share(1, crate::Page::Conversation, cx);
        }
        draw(cx);
        cx.simulate_keystrokes("enter");
        std::thread::sleep(Duration::from_millis(60));
        cx.run_until_parked();
        let pasted = typing.input(2).len() > 1;
        assert_eq!(pasted, stays);
        assert_eq!((typing.input(0), typing.input(1)), (vec![], vec![]));
    }
}

#[gpui::test]
fn a_menu_opened_for_a_project_opens_its_tab_there(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(false, cx);
    let places = typing
        .pane
        .read_with(cx, |pane, _| pane.places().unwrap().0);
    typing.share(1, crate::Page::Conversation, cx);
    cx.run_until_parked();
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.new_tab(places.clone(), place("late"), window, cx);
        assert!(!pane.focus.is_focused(window), "it takes no focus");
    });
    typing.pane.read_with(cx, |pane, _| {
        assert_eq!(pane.tabs.last().unwrap().project, places);
        assert!(pane.active_tab().is_none() && pane.held.is_none());
    });
}

/// Beside the pane: a press there is the human's using something else.
const BESIDE: gpui::Point<gpui::Pixels> = gpui::point(px(5.), px(5.));

impl Typing {
    /// Types by real keys in the shell of the tab on show, and in no other.
    fn assert_types_in(&mut self, shell: usize, cx: &mut VisualTestContext) {
        self.settle(cx);
        draw(cx);
        cx.simulate_input("z");
        let mut expected = self.before.clone();
        expected[shell].push(b'z');
        until(cx, "it is typed", |_| self.input(shell) == expected[shell]);
        self.settle(cx);
        assert_eq!(self.before, expected);
    }

    fn types(&self, cx: &mut VisualTestContext) -> bool {
        self.pane
            .read_with(cx, |pane, cx| pane.keyed_id(cx).is_some())
    }

    /// A paste that is asked about, and Return in its dialog, which gives the focus back late.
    fn confirm_a_paste(&mut self, cx: &mut VisualTestContext) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
        cx.simulate_keystrokes("cmd-v");
        until(cx, "it asks", |cx| {
            cx.update(|window, cx| window.has_active_dialog(cx))
        });
        draw(cx);
        // Keys and presses in the dialog are no use of anything else.
        cx.simulate_keystrokes("shift");
        cx.simulate_mouse_down(BESIDE, MouseButton::Right, Modifiers::default());
        cx.simulate_keystrokes("enter");
        until(cx, "it is pasted", |_| self.input(2).len() > 1);
        assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
        self.settle(cx);
    }
}

/// How long a dialog takes to give the focus back.
const CLOSING: Duration = Duration::from_millis(250);

fn after(wait: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(wait);
    cx.run_until_parked();
    draw(cx);
    cx.run_until_parked();
}

#[gpui::test]
fn a_dialog_gives_the_tab_its_keyboard_back(cx: &mut TestAppContext) {
    let (mut typing, cx) = Typing::new(true, cx);
    typing.confirm_a_paste(cx);
    after(CLOSING, cx);
    typing.assert_types_in(2, cx);
}

#[gpui::test]
fn a_press_or_key_before_a_dialog_gives_the_focus_back_types_nowhere(cx: &mut TestAppContext) {
    for uses in ["press", "key", "press on nothing"] {
        let (mut typing, cx) = Typing::new(true, cx);
        typing.confirm_a_paste(cx);
        after(Duration::from_millis(100), cx);
        match uses {
            "press" => cx.simulate_click(BESIDE, Modifiers::default()),
            "key" => cx.simulate_keystrokes("x"),
            _ => cx.simulate_mouse_down(BESIDE, MouseButton::Right, Modifiers::default()),
        }
        after(CLOSING + Duration::from_millis(50), cx);
        assert!(!typing.types(cx), "{uses}");
        cx.simulate_input("rm");
        cx.simulate_keystrokes("enter");
        let before = typing.before.clone();
        typing.settle(cx);
        assert_eq!(typing.before, before, "{uses}");
    }
}

#[gpui::test]
fn a_focus_that_went_elsewhere_does_not_come_back_by_itself(cx: &mut TestAppContext) {
    for uses in ["press", "focus"] {
        let (mut typing, cx) = Typing::new(true, cx);
        let pane = typing.pane.read_with(cx, |pane, _| pane.focus.clone());
        if uses == "press" {
            cx.simulate_click(BESIDE, Modifiers::default());
        } else {
            let other = cx.update(|_, cx| cx.focus_handle());
            cx.update(|window, cx| window.focus(&other, cx));
        }
        draw(cx);
        cx.run_until_parked();
        assert!(
            typing.pane.read_with(cx, |pane, _| pane.held.is_none()),
            "{uses}"
        );
        cx.update(|window, cx| window.focus(&pane, cx));
        draw(cx);
        cx.run_until_parked();
        cx.simulate_input("rm");
        cx.simulate_keystrokes("enter");
        let before = typing.before.clone();
        typing.settle(cx);
        assert_eq!(typing.before, before, "{uses}");
    }
}

#[gpui::test]
fn another_window_leaves_the_tab_its_keyboard(cx: &mut TestAppContext) {
    let (mut typing, cx) = Typing::new(true, cx);
    cx.deactivate_window();
    draw(cx);
    cx.run_until_parked();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    typing.assert_types_in(2, cx);
}

#[gpui::test]
fn control_backtick_from_another_page_gives_the_tab_the_keyboard(cx: &mut TestAppContext) {
    for hidden in [false, true] {
        let (mut typing, cx) = Typing::new(true, cx);
        if hidden {
            cx.simulate_keystrokes("ctrl-`");
            assert!(!typing.pane.read_with(cx, |pane, _| pane.is_open()));
        }
        typing.share(0, crate::Page::Spaces, cx);
        draw(cx);
        cx.run_until_parked();
        assert!(!typing.types(cx));
        cx.simulate_keystrokes("ctrl-`");
        cx.run_until_parked();
        typing.assert_types_in(2, cx);
        // And once more hides it, as it has the keyboard.
        cx.simulate_keystrokes("ctrl-`");
        assert!(!typing.pane.read_with(cx, |pane, _| pane.is_open()));
    }
    // The press that opens the project's first tab, too.
    let (mut typing, cx) = Typing::new(false, cx);
    typing.share(1, crate::Page::Spaces, cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-`");
    until(cx, "it starts", |_| typing.shells() == 4);
    cx.run_until_parked();
    until(cx, "it runs", |cx| {
        draw(cx);
        typing.pane.read_with(cx, |pane, _| {
            pane.active_tab().is_some_and(|tab| tab.session().is_some())
        })
    });
    typing.assert_types_in(3, cx);
}

#[gpui::test]
fn only_the_act_that_asked_for_the_page_gives_the_keyboard(cx: &mut TestAppContext) {
    let (mut typing, cx) = Typing::new(true, cx);
    typing.share(0, crate::Page::Spaces, cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-`");
    cx.run_until_parked();
    assert!(typing.types(cx));
    // The page is left and shown again by something else, and the window tells of it again.
    typing.share(0, crate::Page::Spaces, cx);
    typing.share(0, crate::Page::Conversation, cx);
    typing
        .pane
        .update_in(cx, |pane, window, cx| pane.arrive(window, cx));
    typing.settle(cx);
    typing.assert_typed_nowhere("the page came back by itself", cx);
}

#[gpui::test]
fn control_backtick_gives_a_pane_without_the_keyboard_one_and_does_not_hide_it(
    cx: &mut TestAppContext,
) {
    let (mut typing, cx) = Typing::new(true, cx);
    // It has the focus and no keyboard, as in a window that is not the active one.
    typing.pane.update(cx, |pane, _| pane.held = None);
    typing
        .pane
        .update_in(cx, |pane, window, cx| pane.summon(window, cx));
    assert!(typing.pane.read_with(cx, |pane, _| pane.is_open()));
    typing.assert_types_in(2, cx);
}

#[gpui::test]
fn control_backtick_does_nothing_under_what_is_open_over_the_window(cx: &mut TestAppContext) {
    for over in ["dialog", "sheet", "search"] {
        let (mut typing, cx) = Typing::new(true, cx);
        cx.simulate_click(BESIDE, Modifiers::default());
        draw(cx);
        cx.run_until_parked();
        match over {
            "dialog" => cx.update(|window, cx| {
                window.open_alert_dialog(cx, |dialog, _, _| dialog.title("Something else"));
            }),
            "sheet" => cx.update(|window, cx| window.open_sheet(cx, |sheet, _, _| sheet)),
            _ => cx.update(|_, cx| cx.set_global(Covering)),
        }
        draw(cx);
        cx.simulate_keystrokes("ctrl-`");
        cx.run_until_parked();
        draw(cx);
        cx.simulate_input("under");
        assert!(!typing.types(cx), "{over}");
        // Nor does it hide it.
        assert!(
            typing.pane.read_with(cx, |pane, _| pane.is_open()),
            "{over}"
        );
        let before = typing.before.clone();
        typing.settle(cx);
        assert_eq!(typing.before, before, "{over}");
        cx.update(|_, cx| {
            if cx.has_global::<Covering>() {
                cx.remove_global::<Covering>();
            }
        });
    }
}

#[gpui::test]
fn what_is_composed_elsewhere_drops_nothing_typed_later(cx: &mut TestAppContext) {
    for through in ["press", "key"] {
        let (mut typing, cx) = Typing::new(true, cx);
        typing.compose(cx);
        if through == "press" {
            // The focus goes to what is pressed, and the input method with it.
            cx.simulate_click(BESIDE, Modifiers::default());
            draw(cx);
            cx.run_until_parked();
            typing.share(1, crate::Page::Conversation, cx);
        } else {
            // The selection takes the focus from the pane, and a key is typed where it is next.
            typing.share(1, crate::Page::Conversation, cx);
            cx.run_until_parked();
            draw(cx);
            let other = cx.update(|_, cx| cx.focus_handle());
            cx.update(|window, cx| window.focus(&other, cx));
            cx.simulate_keystrokes("k");
        }
        cx.run_until_parked();
        draw(cx);
        let layout = typing.pane.read_with(cx, |pane, _| pane.layout.unwrap());
        cx.simulate_click(layout.middle(0, 1), Modifiers::default());
        draw(cx);
        cx.simulate_input("xyz");
        until(cx, through, |_| typing.input(1) == b"xyz");
        // And a new composition is this tab's, whose Return settles it and reaches no shell.
        typing.settle(cx);
        typing.compose(cx);
        cx.simulate_keystrokes("enter");
        let before = typing.before.clone();
        typing.settle(cx);
        assert_eq!(typing.before, before, "{through}");
    }
}

#[gpui::test]
fn the_return_that_settles_a_composition_for_another_tab_reaches_no_shell(cx: &mut TestAppContext) {
    let (mut typing, cx) = Typing::new(true, cx);
    typing.compose(cx);
    // Within the pane, so that no other text input takes the composition over.
    let project = typing
        .pane
        .read_with(cx, |pane, _| pane.shown.project.clone());
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.active.insert(project.unwrap(), 1);
        pane.take_focus(window, cx);
    });
    cx.run_until_parked();
    draw(cx);
    assert!(typing.types(cx));
    // Keys that type nothing, for the input method would take the character of one that does.
    cx.simulate_keystrokes("escape up");
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.replace_text_in_range(None, "日本", window, cx);
    });
    let before = typing.before.clone();
    typing.settle(cx);
    assert_eq!(typing.before, before);
    typing.assert_types_in(0, cx);
}

#[gpui::test]
fn no_shell_starts_in_an_archived_project(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(false, cx);
    let mut snapshot = typing.index.snapshot().clone();
    for session in &mut snapshot.sessions {
        session.archived |= session.id == ANOTHER_ROOT;
    }
    let index = Rc::new(WorkspaceIndex::new(snapshot, Rc::default()));
    // Shown, as with archived projects listed.
    typing.share_index(index, 1, crate::Page::Conversation, cx);
    let shells = typing.shells();
    for opens in [Pane::new_tab_here, Pane::show] {
        typing.pane.update_in(cx, opens);
        cx.run_until_parked();
    }
    cx.simulate_keystrokes("cmd-t");
    cx.run_until_parked();
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(typing.shells(), shells);
    typing.pane.read_with(cx, |pane, _| {
        assert!(pane.tabs.iter().all(|tab| tab.project != ANOTHER));
    });
    let said = cx.update(|window, cx| window.notifications(cx).len());
    assert!(said > 0, "it says why");
    assert!(super::ARCHIVED.contains("archived"));
}

#[gpui::test]
fn the_cursor_is_active_only_where_what_is_typed_goes(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(true, cx);
    let active = |cx: &mut VisualTestContext| {
        draw(cx);
        typing.pane.read_with(cx, |pane, _| pane.drew_active_cursor)
    };
    assert!(active(cx));
    // It keeps the focus, as in a window that is not the active one, and has no keyboard.
    typing.pane.update(cx, |pane, _| pane.held = None);
    assert!(!active(cx));
    typing
        .pane
        .update_in(cx, |pane, window, cx| pane.take_focus(window, cx));
    cx.run_until_parked();
    assert!(
        typing.pane.read_with(cx, |pane, _| pane.drew_active_cursor),
        "at once"
    );
    // Under a dialog the tab is still to get the keyboard back, and does not have it now.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("one\ntwo".into()));
    cx.simulate_keystrokes("cmd-v");
    until(cx, "it asks", |cx| {
        cx.update(|window, cx| window.has_active_dialog(cx))
    });
    assert!(!active(cx));
    cx.simulate_keystrokes("escape");
    after(CLOSING, cx);
    assert!(active(cx));
    cx.deactivate_window();
    assert!(!active(cx));
}

#[gpui::test]
fn a_key_in_another_window_leaves_the_tab_its_keyboard(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(true, cx);
    let held = |cx: &mut VisualTestContext| typing.pane.read_with(cx, |pane, _| pane.held);
    let before = held(cx);
    assert!(before.is_some());
    let empty = cx.update(|_, cx| cx.new(|_| gpui::Empty));
    let (_, other) = cx.add_window_view(|window, cx| Root::new(empty, window, cx));
    other.simulate_keystrokes("x");
    assert_eq!(held(other), before);
}

#[gpui::test]
fn only_a_local_build_says_more_about_itself(_: &mut TestAppContext) {
    assert_eq!(terminal::IS_DEVELOPMENT, crate::update::VERSION.is_none());
}

#[gpui::test]
fn hiding_and_ending_leave_no_tab_the_keyboard(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(true, cx);
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.hide(window, cx);
        assert_eq!((pane.held, pane.drawn), (None, None));
        pane.show(window, cx);
        assert!(pane.held.is_some());
        drop(pane.end_all(cx));
        assert_eq!((pane.held, pane.drawn), (None, None));
    });
}

#[gpui::test]
fn without_the_keyboard_a_long_paste_asks_nothing_and_the_close_key_closes_nothing(
    cx: &mut TestAppContext,
) {
    let (typing, cx) = Typing::new(true, cx);
    let long = "x".repeat(limits::PASTE_ASKS + 1);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(long));
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.held = None;
        pane.paste(&gpui_component::input::Paste, window, cx);
        pane.close_keyed(&terminal::CloseTab, window, cx);
    });
    std::thread::sleep(Duration::from_millis(60));
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
    assert_eq!(typing.pane.read_with(cx, |pane, _| pane.tabs.len()), 3);
}

#[gpui::test]
fn a_focus_taken_again_at_once_is_kept(cx: &mut TestAppContext) {
    let (typing, cx) = Typing::new(true, cx);
    let shared = crate::shared::Shared {
        index: Some(typing.index.clone()),
        selected: Some(typing.sessions[1].clone()),
        page: crate::Page::Conversation,
        ..Default::default()
    };
    // The selection changes and the human asks for the pane before the focus was given up.
    typing.pane.update_in(cx, |pane, window, cx| {
        pane.share(&shared, cx);
        pane.show(window, cx);
    });
    cx.run_until_parked();
    typing.pane.update_in(cx, |pane, window, _| {
        assert!(pane.focus.is_focused(window) && pane.held == pane.drawn);
    });
}

#[gpui::test]
fn a_shell_started_again_is_told_of_the_focus(cx: &mut TestAppContext) {
    let world = World::default();
    let (_, pane, cx) = open(&world, cx);
    draw(cx);
    let told = || {
        let requests = world.requests();
        (requests.iter())
            .filter(|request| **request == Request::Focus(true))
            .count()
    };
    until(cx, "the first is", |_| told() == 1);
    let id = pane.read_with(cx, |pane, _| pane.tabs[0].id);
    pane.update(cx, |pane, cx| pane.restart(id, cx));
    until(cx, "the second is", |_| told() == 2);
}

#[gpui::test]
fn a_long_wait_to_be_drawn_is_said_once_and_only_in_a_visible_window(_: &mut TestAppContext) {
    let mut overdue = super::Overdue::default();
    let began = Instant::now();
    let after = |seconds| began + Duration::from_secs(seconds);
    assert!(!overdue.is_due(true, began) && !overdue.is_due(true, after(1)));
    assert!(overdue.is_due(true, after(2)));
    assert!(!overdue.is_due(true, after(9)), "once");
    assert!(!overdue.is_due(false, after(10)), "nothing is drawn unseen");
    assert!(
        !overdue.is_due(true, after(11)),
        "and the wait begins again"
    );
    assert!(overdue.is_due(true, after(13)));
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
