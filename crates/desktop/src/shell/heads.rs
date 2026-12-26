//! The first line of what is open, which stays at the top while the rest of it is scrolled, so that
//! it can be closed from anywhere in it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use cheaphand_text::first_line;
use cheaphand_view::{Body, Chat, Entry, Shown, clean};
use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, ListOffset, MouseButton, MouseDownEvent, Pixels, SharedString,
    Window, canvas, div, px,
};

use super::copying::talk_area;
use super::entries::picture_of;
use super::talk::{Pane, WIDE};
use super::{Shell, icon};
use crate::desk::{Action, Do};
use crate::look::MONO;

/// How high the line is.
const HIGH: f32 = 30.;

/// From where to where what is open went when it was drawn last, by its key. Only the distance
/// between two of one entry says something, since they are scrolled together.
pub(super) type Spans = Rc<RefCell<HashMap<u64, (Pixels, Pixels)>>>;

/// Something open that begins above the window and goes on in it.
struct Stuck {
    key: u64,
    /// The entry that it is in, or is.
    at: usize,
    /// Its row in the list, and how far down in that it begins.
    row: usize,
    top: Pixels,
}

/// What a click in it folded, and where the conversation was scrolled to. A second click, which
/// picks a word there, opens it again.
pub(super) struct Folded {
    pane: u64,
    key: u64,
    beside: bool,
    top: ListOffset,
}

/// What stands on the line.
struct Head {
    picture: &'static str,
    code: bool,
    text: String,
}

fn head_of(e: &Entry) -> Option<Head> {
    let line = |picture, text: &str| Head {
        picture,
        code: false,
        text: first_line(&clean(text), 200),
    };
    Some(match &e.body {
        // These lead somewhere, and open nothing here.
        Body::Call(c) if c.is_agent() || c.session.is_some() || c.sent().is_some() => return None,
        Body::Call(c) => {
            let b = c.brief();
            Head {
                picture: picture_of(&c.tool),
                code: b.verb.is_empty() && c.tool != "ask",
                text: format!("{} {}", b.verb, b.what).trim().to_owned(),
            }
        }
        Body::Thinking(_) => line("chevron-right", "Thinking"),
        Body::Summary { head, .. } => line("note", head),
        Body::Compacted(s) => line("note", s.lines().0),
        Body::Pill(p) => line("pill", &p.head()),
        Body::User(_) => line("note", e.said().next().map_or("", |p| p.0.trim())),
        _ => return None,
    })
}

/// The entry `key` in this one, which may be the same.
fn inner(e: &Entry, key: u64) -> Option<&Entry> {
    if e.key == key {
        return Some(e);
    }
    let Body::Pill(p) = &e.body else { return None };
    let all = p.inner.as_deref().unwrap_or_default();
    all.iter().find_map(|e| inner(e, key))
}

fn stuck(pane: &Pane, c: &Chat) -> Option<Stuck> {
    let top = pane.list.logical_scroll_top();
    let (at, _) = pane.item(top.item_ix)?;
    let e = c.entries.get(at)?;
    let whole = e.folds() && !c.is_shared(at, false) && c.shown(at, false) == Shown::All;
    if !whole || head_of(e).is_none() {
        return None;
    }
    let view = pane.list.viewport_bounds();
    let below = pane.list.bounds_for_item(top.item_ix)?.bottom() - view.top();
    let y = top.offset_in_item;
    // Its own first line is out of view, and there is more left than would be covered.
    if y < px(HIGH) || below < px(HIGH * 2.) {
        return None;
    }
    let mut out = Stuck {
        key: e.key,
        at,
        row: top.item_ix,
        top: px(0.),
    };
    let spans = pane.spans.borrow();
    let Some((from, _)) = spans.get(&e.key).copied() else {
        return Some(out);
    };
    // What is open within it is nearer, and the innermost begins last.
    for (key, (a, b)) in spans.iter() {
        let (a, b) = (*a - from, *b - from);
        if a > out.top && a + px(HIGH) < y && b > y + px(HIGH * 2.) && inner(e, *key).is_some() {
            (out.key, out.top) = (*key, a);
        }
    }
    Some(out)
}

impl Shell {
    /// Which entry's line stands at the top of the conversation, and how many are open that its
    /// owner opened, for a test.
    #[doc(hidden)]
    pub fn head_of(&self) -> (Option<u64>, usize) {
        self.store.with_state(|d| {
            let t = d.in_view();
            let pane = self.panes.get(&t.id);
            let key = pane.and_then(|p| stuck(p, &t.chat)).map(|s| s.key);
            let open = (0..t.chat.entries.len()).filter(|at| t.chat.user_opened(*at));
            (key, open.count())
        })
    }

    /// Notes where what is drawn here goes from and to, where it is something open.
    pub(super) fn span(&self, pane: u64, key: u64) -> Option<AnyElement> {
        let spans = self.panes.get(&pane)?.spans.clone();
        let room = canvas(
            move |at, _, _| {
                spans.borrow_mut().insert(key, (at.top(), at.bottom()));
            },
            |_, (), _, _| {},
        );
        Some(room.absolute().inset_0().into_any_element())
    }

    /// The line at the top of a conversation, while what it opened goes on under it.
    pub(super) fn head(
        &self,
        pane: u64,
        c: &Chat,
        beside: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let s = stuck(self.panes.get(&pane)?, c)?;
        let h = head_of(inner(&c.entries[s.at], s.key)?)?;
        let how = match c.to_fold(s.at..s.at + 1, Some(s.at)) {
            Some((key, _)) if key == s.key => "Esc closes",
            _ => "Click to close",
        };
        let key = s.key;
        let line = div()
            .id("head")
            .h(px(HIGH))
            .w_full()
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_b(px(7.))
            .bg(l.raised)
            .border_1()
            .border_t_0()
            .border_color(l.line)
            .shadow_md()
            .text_size(px(13.))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.fold_from(pane, key, beside, window, cx);
            }))
            .child(icon(h.picture, 16.).text_color(l.faint).ml(px(4.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(h.code, |e| e.font_family(MONO).text_size(px(12.5)))
                    .child(h.text),
            )
            .child(
                div()
                    .flex_none()
                    .pr_2()
                    .text_size(px(12.))
                    .text_color(l.faint)
                    .child(how),
            );
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(WIDE)).px(px(24.)).child(line))
                .into_any_element(),
        )
    }

    /// What shows of something open under its first line: a click anywhere in it folds that, when
    /// the button is up again. Not one that marks something, or takes away what is marked.
    pub(super) fn closes(
        &self,
        (key, part): (u64, u64),
        body: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let beside = self.at_beside;
        div()
            .id(SharedString::from(format!("opened-{key}-{part}")))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if e.click_count() != 1 || this.marks.took_away() {
                    return;
                }
                let pane = this.store.with_state(|d| {
                    let t = d.in_view();
                    let b = t.beside.as_ref().filter(|_| beside);
                    b.map_or(t.id, |b| b.id)
                });
                let top = this.panes.get(&pane).map(|p| p.list.logical_scroll_top());
                this.fold_from(pane, key, beside, window, cx);
                this.folded = top.map(|top| Folded {
                    pane,
                    key,
                    beside,
                    top,
                });
            }))
            .child(body)
            .into_any_element()
    }

    /// A second click where the first one folded something means a word of that. Whether it was one.
    pub(super) fn open_again(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let second = e.click_count == 2 && e.button == MouseButton::Left;
        let Some(f) = self.folded.take().filter(|_| second) else {
            return false;
        };
        let it = Do::Fold(f.key);
        let a = if f.beside {
            Action::DoBeside(it)
        } else {
            Action::Do(it)
        };
        self.send(a, window, cx);
        if let Some(p) = self.panes.get(&f.pane) {
            p.list.scroll_to(f.top);
        }
        self.marks.press_later(talk_area(f.pane), e);
        true
    }

    /// Folds something open. Where it begins above the window, its line comes to the top.
    fn fold_from(
        &mut self,
        pane: u64,
        key: u64,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.store.with_state(|d| {
            let t = d.in_view();
            let c = match &t.beside {
                Some(b) if beside => &b.chat,
                _ => &t.chat,
            };
            let s = stuck(self.panes.get(&pane)?, c)?;
            // It is what the line stands for, or something around that.
            let own = s.key == key;
            (own || c.entries[s.at].key == key).then_some(ListOffset {
                item_ix: s.row,
                offset_in_item: if own { s.top } else { px(0.) },
            })
        });
        if let Some(p) = self.panes.get_mut(&pane) {
            p.hold();
            p.spans.borrow_mut().remove(&key);
            if let Some(at) = at {
                p.list.scroll_to(at);
            }
        }
        let it = Do::Fold(key);
        let a = if beside {
            Action::DoBeside(it)
        } else {
            Action::Do(it)
        };
        self.send(a, window, cx);
    }

    /// Folds what Escape closes, if there is something of that in view.
    pub(super) fn close_opened(
        &mut self,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let found = self.store.with_state(|d| {
            let t = d.in_view();
            let (id, c) = match &t.beside {
                Some(b) if beside => (b.id, &b.chat),
                None if beside => return None,
                _ => (t.id, &t.chat),
            };
            let p = self.panes.get(&id)?;
            let end = p.list.viewport_bounds().bottom();
            let mut seen = None;
            for row in p.list.logical_scroll_top().item_ix..p.len() {
                let shows = p.list.bounds_for_item(row).is_some_and(|b| b.top() < end);
                let Some((at, _)) = p.item(row).filter(|_| shows) else {
                    break;
                };
                seen = Some(seen.map_or(at..at + 1, |s: std::ops::Range<usize>| s.start..at + 1));
            }
            let (key, _) = c.to_fold(seen?, stuck(p, c).map(|s| s.at))?;
            Some((id, key))
        });
        let Some((pane, key)) = found else {
            return false;
        };
        self.fold_from(pane, key, beside, window, cx);
        true
    }
}
