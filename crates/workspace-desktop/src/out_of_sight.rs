//! A long scrolled list drawn in proportion to what shows. A row more than a view's height out of
//! sight is drawn as a blank of the height it last took, so laying out and painting the list costs
//! the same however many rows it has. Every row is drawn whole when the rows' count changes, or
//! when a blank comes into sight, which then redraws as soon as the current draw ends.
use gpui::{AnyElement, App, Bounds, IntoElement, Pixels, ScrollHandle, Styled, Window, div};
use std::{cell::RefCell, rc::Rc};

/// A column's rows as they are made, added to like a `Div`'s children.
#[derive(Default)]
pub(crate) struct Rows(pub(crate) Vec<AnyElement>);
impl Rows {
    pub(crate) fn child(mut self, row: impl IntoElement) -> Self {
        self.0.push(row.into_any_element());
        self
    }
    pub(crate) fn children(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        (self.0).extend(rows.into_iter().map(IntoElement::into_any_element));
        self
    }
}

/// Where the rows of the list `K` names were last laid out; shared with the listener that
/// records it.
#[derive(Clone)]
pub(crate) struct LaidOut<K>(Rc<RefCell<Layout<K>>>);
struct Layout<K> {
    list: Option<K>,
    /// Each row's bounds, and the list's scroll offset when they were taken.
    rows: Vec<Bounds<Pixels>>,
    offset: Pixels,
    /// Which rows the last render drew as blanks.
    blank: Vec<bool>,
}
impl<K> Default for LaidOut<K> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(Layout {
            list: None,
            rows: vec![],
            offset: Pixels::ZERO,
            blank: vec![],
        })))
    }
}

impl<K: Copy + PartialEq + 'static> LaidOut<K> {
    /// `rows` of `list`, which `scroll` scrolls, with those far out of sight as blanks.
    pub(crate) fn draw(
        &self,
        list: K,
        rows: Vec<AnyElement>,
        scroll: &ScrollHandle,
    ) -> Vec<AnyElement> {
        let mut layout = self.0.borrow_mut();
        let known = layout.list == Some(list) && layout.rows.len() == rows.len();
        let shift = scroll.offset().y - layout.offset;
        layout.blank = match known {
            true => (layout.rows.iter())
                .map(|row| far_out_of_sight(*row, shift, scroll.bounds()))
                .collect(),
            false => vec![false; rows.len()],
        };
        layout.list = Some(list);
        (rows.into_iter().enumerate())
            .map(|(at, row)| match layout.blank[at] {
                true => div().h(layout.rows[at].size.height).into_any_element(),
                false => row,
            })
            .collect()
    }

    /// Records where the rows were laid out, for a parent's `on_children_prepainted`, and calls
    /// `redraw` once the draw ends when a blank is in sight: a view notified while it is drawn
    /// isn't drawn again.
    pub(crate) fn record(
        &self,
        scroll: &ScrollHandle,
        redraw: impl Fn(&mut App) + Clone + 'static,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let (layout, scroll) = (self.0.clone(), scroll.clone());
        move |rows, window, cx| {
            let mut layout = layout.borrow_mut();
            let view = scroll.bounds();
            let blank_in_sight = (rows.iter().zip(&layout.blank))
                .any(|(row, blank)| *blank && row.intersects(&view));
            (layout.rows, layout.offset) = (rows, scroll.offset().y);
            drop(layout);
            if blank_in_sight {
                let redraw = redraw.clone();
                window.defer(cx, move |_, cx| redraw(cx));
            }
        }
    }
}

/// A row last laid out at `row`, moved by `shift` since, lies more than `view`'s height above
/// or below it.
fn far_out_of_sight(row: Bounds<Pixels>, shift: Pixels, view: Bounds<Pixels>) -> bool {
    let (top, margin) = (row.top() + shift, view.size.height);
    top + row.size.height < view.top() - margin || top > view.bottom() + margin
}

#[cfg(test)]
mod tests {
    use super::far_out_of_sight;
    use gpui::{Bounds, point, px, size};

    fn at(top: f32, height: f32) -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(0.), px(top)), size(px(200.), px(height)))
    }

    #[test]
    fn a_row_within_a_view_s_height_of_the_view_is_drawn_and_one_further_is_not() {
        let view = at(100., 300.);
        assert!(!far_out_of_sight(at(150., 40.), px(0.), view));
        assert!(
            !far_out_of_sight(at(650., 40.), px(0.), view),
            "within one view below"
        );
        assert!(far_out_of_sight(at(750., 40.), px(0.), view));
        assert!(
            !far_out_of_sight(at(-180., 40.), px(0.), view),
            "within one view above"
        );
        assert!(far_out_of_sight(at(-260., 40.), px(0.), view));
        // Scrolled 400 points down since, the row from below comes into sight.
        assert!(!far_out_of_sight(at(750., 40.), px(-400.), view));
    }
}
