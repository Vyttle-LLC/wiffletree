//! Which of a window's dialogs is the topmost. The component library keeps the list to itself, but
//! it holds each dialog's builder from its opening to its closing and no longer. So each builder is
//! given a token, and the tokens that live are the library's list, in its order.
use gpui::{App, Global, Window, WindowId};
use gpui_component::{
    WindowExt as _,
    dialog::{AlertDialog, Dialog},
};
use std::{
    collections::HashMap,
    rc::{Rc, Weak},
};

#[derive(Default)]
struct Opened(HashMap<WindowId, Vec<Weak<()>>>);
impl Global for Opened {}

/// Opens a dialog so that `topmost` knows it. Every dialog of the app is opened by one of these.
pub(crate) trait Dialogs {
    fn show_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static;
    fn show_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static;
}
impl Dialogs for Window {
    fn show_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
    {
        let token = token(self, cx);
        self.open_dialog(cx, move |dialog, window, cx| {
            let _held = &token;
            build(dialog, window, cx)
        });
    }
    fn show_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static,
    {
        let token = token(self, cx);
        self.open_alert_dialog(cx, move |dialog, window, cx| {
            let _held = &token;
            build(dialog, window, cx)
        });
    }
}

fn token(window: &Window, cx: &mut App) -> Rc<()> {
    let token = Rc::new(());
    let opened = cx.default_global::<Opened>();
    let of_window = (opened.0).entry(window.window_handle().window_id());
    let of_window = of_window.or_default();
    of_window.retain(|token| token.strong_count() > 0);
    of_window.push(Rc::downgrade(&token));
    token
}

/// The dialog that is over the others in the window, if one is open.
pub(crate) fn topmost(window: &Window, cx: &App) -> Option<Weak<()>> {
    let opened = cx.try_global::<Opened>()?;
    let of_window = opened.0.get(&window.window_handle().window_id())?;
    let mut open = of_window.iter().rev();
    open.find(|token| token.strong_count() > 0).cloned()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn sources(folder: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    /// One that is opened past it is not known to be over Settings.
    #[test]
    fn every_dialog_of_the_app_is_opened_here() {
        let mut found = vec![];
        sources(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let mut opens = 0;
        for path in found {
            let name = path.to_string_lossy().into_owned();
            if name.ends_with("tests.rs")
                || name.contains("/tests/")
                || name.ends_with("dialogs.rs")
            {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for past in [".open_dialog(", ".open_alert_dialog("] {
                assert!(!source.contains(past), "{name}: {past}");
            }
            opens += source.matches(".show_dialog(").count();
            opens += source.matches(".show_alert_dialog(").count();
        }
        assert!(opens > 20, "{opens}");
    }
}
