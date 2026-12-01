//! A button that takes a press only once it has stood at one place for a while with nothing over
//! it. What was pressed before is meant for what was there before: another button came there, or
//! what covered it went. Its place is measured where it is drawn, whatever moved it.
use crate::dialogs;
use gpui::{
    App, Bounds, Context, Hitbox, HitboxBehavior, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Stateful, Styled as _, WeakEntity, Window, canvas, div, point, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Weak,
    time::{Duration, Instant},
};

struct Stood {
    place: Bounds<Pixels>,
    /// Since when it has been there with nothing over it, if nothing is.
    since: Option<Instant>,
    /// Which stand this is. A press belongs to the stand in which it began.
    stand: u64,
    /// It is of the frame being drawn, or of the last.
    drawn: bool,
}

/// The buttons of one page that stand, by what each is for.
#[derive(Default)]
pub(crate) struct Standing {
    buttons: RefCell<HashMap<String, Stood>>,
    stands: Cell<u64>,
}
impl Standing {
    /// A new frame is drawn: what was not in the last has gone, and stands anew if it comes back.
    pub(crate) fn next_frame(&self) {
        let mut buttons = self.buttons.borrow_mut();
        buttons.retain(|_, stood| std::mem::take(&mut stood.drawn));
    }
    /// What has stood until now counts no more: all that is drawn next stands anew.
    pub(crate) fn begin_anew(&self) {
        self.buttons.borrow_mut().clear();
    }
    /// The number of this stand, once it has lasted for `long`.
    pub(crate) fn stood(&self, key: &str, long: Duration, now: Instant) -> Option<u64> {
        let buttons = self.buttons.borrow();
        let stood = buttons.get(key)?;
        (now.duration_since(stood.since?) >= long).then_some(stood.stand)
    }
    /// Takes where the button is, and says whether a stand began or ended by that.
    fn seen(&self, key: &str, place: Bounds<Pixels>, free: bool, now: Instant) -> bool {
        let mut buttons = self.buttons.borrow_mut();
        if let Some(stood) = buttons.get_mut(key)
            && stood.place == place
            && stood.since.is_some() == free
        {
            stood.drawn = true;
            return false;
        }
        self.stands.set(self.stands.get() + 1);
        let stood = Stood {
            place,
            since: free.then_some(now),
            stand: self.stands.get(),
            drawn: true,
        };
        buttons.insert(key.into(), stood);
        true
    }
}

/// Whether another dialog is open over `within`: it takes the presses on all that is under it.
fn is_under_a_dialog(within: &Weak<()>, window: &Window, cx: &App) -> bool {
    let topmost = dialogs::topmost(window, cx);
    !topmost.is_some_and(|topmost| topmost.ptr_eq(within))
}

/// Whether all of the button is in view with nothing over it that takes a press. A dialog's
/// dimming is not seen here, as it lets a press come to it and stops it there.
fn is_free(hitbox: &Hitbox, window: &Window) -> bool {
    let (from, to) = (hitbox.bounds.origin, hitbox.bounds.bottom_right());
    let (inset, middle) = (px(1.), hitbox.bounds.center());
    let corners = [
        point(from.x + inset, from.y + inset),
        point(to.x - inset, from.y + inset),
        point(from.x + inset, to.y - inset),
        point(to.x - inset, to.y - inset),
        middle,
    ];
    (corners.into_iter()).all(|at| hitbox.is_hovered_at(at, window))
}

/// Draws `button`, and measures it for the view's `standing` each time it is drawn. The view is
/// drawn again when a stand begins or ends, and when it has lasted for `long`. `within`: the
/// dialog that it is in, if it is in one.
pub(crate) fn measured<V: 'static>(
    key: String,
    long: Duration,
    within: Option<Weak<()>>,
    button: impl gpui::IntoElement,
    standing: fn(&V) -> &Standing,
    cx: &Context<V>,
) -> Stateful<gpui::Div> {
    let view = cx.weak_entity();
    let name = key.clone();
    let measure = canvas(
        move |bounds, window, cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            // What is over it is known once the frame is complete.
            window.defer(cx, move |window, cx| {
                let under =
                    (within.as_ref()).is_some_and(|within| is_under_a_dialog(within, window, cx));
                let free = !under && is_free(&hitbox, window);
                take(&view, &name, hitbox.bounds, free, long, standing, cx);
            });
        },
        |_, _, _, _| {},
    );
    div()
        .id(gpui::SharedString::from(format!("standing-{key}")))
        .relative()
        .child(button)
        .child(measure.absolute().inset_0().into_any_element())
}

fn take<V: 'static>(
    view: &WeakEntity<V>,
    key: &str,
    place: Bounds<Pixels>,
    free: bool,
    long: Duration,
    standing: fn(&V) -> &Standing,
    cx: &mut App,
) {
    let now = cx.background_executor().now();
    let _ = view.update(cx, |view, cx| {
        if !standing(view).seen(key, place, free, now) {
            return;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(long).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    });
}
