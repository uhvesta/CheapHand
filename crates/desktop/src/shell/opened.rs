//! Where a conversation stands once something in it is opened, and once that is closed again.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, FollowMode, ListOffset, Pixels, Window, canvas, size};

use super::Shell;
use super::talk::Pane;
use crate::look::px;

/// The first row in view, by what it shows, and how far down in it the view begins.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    key: u64,
    part: usize,
    down: Pixels,
}

/// Something that was opened, for which the conversation moves so that as much of it shows as can.
struct Opened {
    key: u64,
    /// How many rows it is, where one came apart into several.
    rows: usize,
    /// It has to be looked at when it is drawn next.
    anew: Rc<Cell<bool>>,
    /// It began in view when that was drawn last.
    seen: bool,
    /// Where the view was before, and whether it followed the end.
    before: Option<Place>,
    followed: bool,
}

/// What was opened since the conversation was scrolled last, the latest at the end.
#[derive(Default)]
pub(super) struct Opens {
    all: Vec<Opened>,
    /// Where the view was when it was drawn last.
    stood: Rc<Cell<Option<Place>>>,
    /// This was closed, and the end is followed again if it shows there too.
    closed: Option<u64>,
}

impl Opens {
    /// What was opened last.
    pub fn last(&self) -> Option<u64> {
        self.all.last().map(|o| o.key)
    }
}

impl Pane {
    /// Goes to the end, and follows it whatever is open.
    pub fn go_to_end(&mut self) {
        self.opens = Opens::default();
        self.list.set_follow_mode(FollowMode::Tail);
    }

    fn place(&self) -> Option<Place> {
        let top = self.list.logical_scroll_top();
        let row = self.row(top.item_ix)?;
        Some(Place {
            key: row.key,
            part: row.part,
            down: top.offset_in_item,
        })
    }

    fn row_of(&self, key: u64, part: usize) -> Option<usize> {
        (0..self.len()).find(|at| {
            self.row(*at)
                .is_some_and(|r| (r.key, r.part) == (key, part))
        })
    }

    /// Something is about to open or fold by its own line.
    pub fn turns(&mut self, key: u64) {
        self.mind_scrolled();
        let (opens, rows) = self.opens_as(key);
        if !opens {
            return self.folds_back(key);
        }
        let new = Opened {
            key,
            rows,
            anew: Rc::new(Cell::new(true)),
            seen: true,
            before: self.place(),
            followed: self.list.is_following_tail(),
        };
        self.hold();
        self.opens.all.push(new);
        self.opens.stood.set(None);
    }

    /// Something is about to fold: the view goes back to where it was before that was opened, or
    /// stays where it is.
    pub fn folds_back(&mut self, key: u64) {
        self.mind_scrolled();
        self.hold();
        let all = &mut self.opens.all;
        let last = all.pop_if(|o| o.key == key);
        all.retain(|o| o.key != key);
        self.opens.stood.set(None);
        let Some(o) = last else { return };
        let row = o
            .before
            .and_then(|b| Some((self.row_of(b.key, b.part)?, b)));
        if let Some((item_ix, b)) = row {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: b.down,
            });
            self.opens.closed = o.followed.then_some(key);
        }
    }

    /// Whether what was opened last is `key`, and nothing was scrolled since.
    pub fn stands_for(&mut self, key: u64) -> bool {
        self.mind_scrolled();
        self.opens.last() == Some(key)
    }

    /// What was opened moves nothing any more once the user has scrolled.
    pub fn mind_scrolled(&mut self) {
        let moved = self.opens.stood.get().zip(self.place());
        if moved.is_some_and(|(was, is)| was != is) {
            self.opens = Opens::default();
        }
    }

    /// The rows are others now, or in other places, which is no scrolling. What was opened last may
    /// have more to show.
    pub fn mind_rows(&mut self, last_changed: bool) {
        if let Some(o) = self.opens.all.last().filter(|_| last_changed) {
            o.anew.set(true);
        }
        self.opens.stood.set(self.place());
    }

    /// Has the list show as much as it can of what was opened, while that is laid out: its last line
    /// if all of it fits, and else its first line at the top.
    pub fn shows_opened(&self, key: u64, above: Pixels, under: Pixels) -> Option<AnyElement> {
        let o = self.opens.all.last().filter(|o| o.key == key)?;
        let (anew, rows) = (o.anew.clone(), o.rows);
        let stood = self.opens.stood.clone();
        let room = canvas(
            move |at, window, _| {
                if !anew.replace(false) {
                    return;
                }
                stood.set(None);
                // The others are lines as high as this one, close under each other.
                let more = (rows - 1) as f32 * (at.size.height - above + px(2.));
                let more = if rows > 1 { more + under } else { more };
                // All that is seen of the list, of which nothing can be asked now.
                let view = window.content_mask().bounds.size.height;
                let high = (at.size.height + more).min(view);
                window.request_autoscroll(Bounds::new(at.origin, size(at.size.width, high)));
            },
            |_, (), _, _| {},
        );
        Some(room.absolute().inset_0().into_any_element())
    }

    /// Once everything has its place: text that comes in at the end leaves what was opened in view.
    /// Whether anything has to be drawn again.
    fn settle(&mut self) -> bool {
        let view = self.list.viewport_bounds();
        if let Some(row) = self.opens.closed.take().and_then(|key| self.row_of(key, 0)) {
            let last = self.len().checked_sub(1);
            let last = last.and_then(|at| self.list.bounds_for_item(at));
            let shows = self.list.bounds_for_item(row).zip(last);
            let shows = shows
                .is_some_and(|(row, last)| last.bottom() - view.bottom() <= row.top() - view.top());
            if shows && !self.list.is_following_tail() {
                self.list.set_follow_mode(FollowMode::Tail);
                self.opens.stood.set(None);
                return true;
            }
        }
        if self.opens.all.is_empty() {
            return false;
        }
        let top = self.list.logical_scroll_top().item_ix;
        let first = |key| {
            let row = self.row_of(key, 0)?;
            let out = row < top || self.list.bounds_for_item(row)?.top() < view.top() - px(1.);
            Some((row, out))
        };
        let all: Vec<_> = self.opens.all.iter().map(|o| first(o.key)).collect();
        if self.list.is_following_tail() {
            let seen = self.opens.all.iter().zip(&all).filter(|(o, _)| o.seen);
            let gone = seen
                .filter_map(|(_, r)| r.filter(|r| r.1))
                .map(|r| r.0)
                .min();
            if let Some(item_ix) = gone {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
                self.opens.stood.set(None);
                return true;
            }
        }
        for (o, r) in self.opens.all.iter_mut().zip(all) {
            o.seen = r.is_some_and(|r| !r.1);
        }
        self.opens.stood.set(self.place());
        false
    }
}

impl Shell {
    /// Looks where what was opened is, once the conversation is laid out.
    pub(super) fn mind_opened(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(&id) else {
            return;
        };
        p.mind_scrolled();
        if p.opens.all.is_empty() && p.opens.closed.is_none() {
            return;
        }
        cx.defer_in(window, move |this, _, cx| {
            if this.panes.get_mut(&id).is_some_and(Pane::settle) {
                cx.notify();
            }
        });
    }
}
