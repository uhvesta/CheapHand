//! The conversation.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

use crate::look::px;
use cheaphand_view::{Body, Chat, Entry, Shown};
use gpui::base::Scrollbar;
use gpui::base::TestSupportExt as _;
use gpui::base::text::{RangeHighlight, RenderedText, TextViewState};
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, FollowMode, FontWeight, Hsla, ListAlignment,
    ListOffset, ListState, Pixels, ScrollEvent, Window, canvas, div, list,
};

use super::breaks::kept;
use super::copying::talk_area;
use super::cut::{LONG, Part, parts_of};
use super::opened::Opens;
use super::reach::{At, Reach as _};
use super::side::trouble;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::{Action, Do};
use crate::marks::{Row, Scroll};

/// How wide the text gets, with the room beside it.
pub(super) const WIDE: f32 = 780.;
/// So many rows above the first in view, what was said before a summary comes in its place.
const NEAR: usize = 24;
/// With fewer rows above the first in view, more of what was said before is asked for.
const FAR: usize = 80;
/// How many entries keep their laid out text when they are out of view.
const KEPT: usize = 160;
/// How long the answer to a command is waited for, in milliseconds.
const PATIENCE: u64 = 10_000;

/// Formatted text, kept until its entry changes.
pub(super) struct Kept {
    pub rev: u64,
    pub state: Entity<TextViewState>,
    /// What of it shows as marked, and in which text that is.
    marked: Option<(RenderedText, Range<usize>)>,
    /// When it was last drawn, counted in drawings.
    used: u64,
}

impl Kept {
    /// Shows this part of it as marked.
    pub fn mark(&mut self, r: Option<Range<usize>>, color: Hsla, cx: &mut Context<Shell>) {
        if r.is_none() && self.marked.is_none() {
            return;
        }
        let now = r.map(|r| (self.state.read(cx).rendered_text(), r));
        if self.marked == now {
            return;
        }
        let looks = now
            .iter()
            .map(|(_, r)| RangeHighlight::new(r.clone(), color));
        let looks: Vec<_> = looks.collect();
        // It says no to what isn't in its text, and none is.
        let _ = self
            .state
            .update(cx, |s, cx| s.set_range_highlights(looks, cx));
        self.marked = now;
    }
}

/// One row of the list: an entry, or a part of one with a long answer, so that only the parts in
/// view are laid out and only the last one grows.
#[derive(Clone, Copy, PartialEq)]
struct Item {
    key: u64,
    part: usize,
    /// Changes whenever what it shows does.
    rev: u64,
    shown: Shown,
    /// How many entries share its line, with 0 for one that is on another's.
    n: usize,
    at: usize,
    /// It is a block that opens, or leads somewhere.
    folds: bool,
    /// It stands for what was said before, which comes in its place.
    aside: bool,
}

/// What the window keeps for one session.
pub(super) struct Pane {
    pub list: ListState,
    items: Vec<Item>,
    /// The parts of long answers, and the revision that they are of.
    parts: HashMap<u64, (u64, Vec<Part>)>,
    pub texts: HashMap<(u64, usize), Kept>,
    drawn: u64,
    /// The entry that was looked for last, and the part of it.
    pub sought: Option<(u64, usize)>,
    /// The one with the line over it that says what is new.
    news: Option<u64>,
    /// What has the keys when they are at a block, by the key of its entry, and when it was last
    /// drawn.
    pub blocks: HashMap<u64, (u64, FocusHandle)>,
    /// It goes to the begin of the session, as that comes.
    pub begins: bool,
    /// Something was opened or folded at the end, which the list was at until then.
    held: bool,
    /// Where what is open goes from and to.
    pub spans: super::heads::Spans,
    /// A command was given: the last entry there was then, and when.
    given: Option<(u64, u64)>,
    /// What was opened.
    pub opens: Opens,
}

impl Default for Pane {
    fn default() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(AHEAD));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            items: Vec::new(),
            parts: HashMap::new(),
            texts: HashMap::new(),
            drawn: 0,
            sought: None,
            news: None,
            blocks: HashMap::new(),
            begins: false,
            held: false,
            spans: super::heads::Spans::default(),
            given: None,
            opens: Opens::default(),
        }
    }
}

impl Pane {
    /// The parts of the entry's answer, if it is a long one.
    fn split(&mut self, e: &Entry) -> &[Part] {
        let Body::Answer(t) = &e.body else {
            return &[];
        };
        if t.len() < LONG {
            return &[];
        }
        let p = self.parts.entry(e.key).or_default();
        if p.0 != e.rev || p.1.is_empty() {
            *p = (e.rev, parts_of(t));
        }
        &p.1
    }

    /// Tells the list what is new, gone or changed.
    pub fn keep_step(&mut self, c: &Chat) {
        self.mind_scrolled();
        let mut now: Vec<Item> = Vec::with_capacity(c.entries.len() + self.parts.len() * 8);
        for (at, shown, n) in c.lines(false) {
            let e = &c.entries[at];
            let one = Item {
                key: e.key,
                part: 0,
                rev: e.rev,
                shown,
                n,
                at,
                folds: e.folds(),
                aside: matches!(e.body, Body::Pill(_)),
            };
            let parts = self.split(e);
            if parts.len() < 2 {
                now.push(one);
            } else {
                now.extend(parts.iter().enumerate().map(|(part, p)| Item {
                    part,
                    // The last has a button under it once the answer is whole.
                    rev: p.is.wrapping_add(u64::from(e.live)),
                    ..one
                }));
            }
            let others = c.entries[at + 1..at + n].iter().enumerate();
            now.extend(others.map(|(i, e)| Item {
                key: e.key,
                rev: e.rev,
                shown: Shown::Line,
                n: 0,
                at: at + 1 + i,
                ..one
            }));
        }
        let same = self
            .items
            .iter()
            .zip(&now)
            .take_while(|(a, b)| (a.key, a.part) == (b.key, b.part))
            .count();
        let (had, count) = (self.items.len(), now.len());
        // What comes before something, such as what was put aside, leaves the rest where it is.
        let ends = self.items[same..]
            .iter()
            .rev()
            .zip(now[same..].iter().rev());
        let after = ends
            .take_while(|(a, b)| (Item { at: b.at, ..**a }) == **b)
            .count();
        if same < had || same < count {
            let stays = self.first_kept(same..had - after);
            self.list.splice(same..had - after, count - after - same);
            if let Some(px) = stays.filter(|_| after > 0) {
                self.list.scroll_to(ListOffset {
                    item_ix: count - after,
                    offset_in_item: px,
                });
            }
            if same == 0 && after == 0 {
                self.texts.clear();
                self.parts.clear();
                self.opens = Opens::default();
                self.list.set_follow_mode(FollowMode::Tail);
            }
        }
        for (i, (was, is)) in self.items.iter().zip(&now).take(same).enumerate() {
            if was != is {
                self.list.remeasure_items(i..i + 1);
            }
        }
        let was = std::mem::replace(&mut self.items, now);
        let of = |all: &[Item], key| all.iter().find(|i| i.key == key).map(|i| (i.rev, i.shown));
        let last = self.opens.last();
        self.mind_rows(last.is_some_and(|key| of(&was, key) != of(&self.items, key)));
    }

    /// Whether a press on the line of the entry `key` opens something, and into how many rows.
    pub fn opens_as(&self, key: u64) -> (bool, usize) {
        let i = self.items.iter().find(|i| i.key == key);
        i.map_or((false, 1), |i| {
            let opens = i.folds && !i.aside && (i.shown != Shown::All || i.n > 1);
            (opens, i.n.max(1))
        })
    }

    /// How far above the top of the window the rows after `gone` begin, if they are what has to stay
    /// where it is: the first row in view is one of those that go, or what comes in place of these
    /// was said before. The list knows by itself how to stay otherwise.
    fn first_kept(&self, gone: Range<usize>) -> Option<gpui::Pixels> {
        let last = gone.end.checked_sub(1).filter(|_| !gone.is_empty())?;
        let top = self.list.logical_scroll_top().item_ix;
        let goes = gone.contains(&top) || self.items[gone].iter().any(|i| i.aside);
        let row = self.list.bounds_for_item(last);
        let row = row.filter(|_| goes && !self.list.is_following_tail())?;
        Some(self.list.viewport_bounds().top() - row.bottom())
    }

    /// The line that stands for what was said before, if it is in view or a little above.
    pub fn aside_near(&self) -> Option<u64> {
        let view = self.list.viewport_bounds();
        let first = self.first_in_view();
        let seen = |i: usize| {
            let row = self.list.bounds_for_item(i);
            row.is_some_and(|r| r.bottom() > view.top() && r.top() < view.bottom())
        };
        let all = self.items.iter().enumerate();
        all.filter(|(_, i)| i.aside)
            .find(|(i, _)| *i < first && *i + NEAR >= first || seen(*i))
            .map(|(_, i)| i.key)
    }

    fn first_in_view(&self) -> usize {
        self.list.logical_scroll_top().item_ix.min(self.items.len())
    }

    /// Whether the user may soon come to the first row, or wants to.
    pub fn is_near_begin(&self) -> bool {
        self.begins || self.first_in_view() < FAR
    }

    /// Stays at the first row while what was said before that comes, until `whole`.
    pub fn mind_begin(&mut self, whole: bool) {
        if self.begins {
            self.list.scroll_to(ListOffset::default());
            self.begins = !whole;
        }
    }

    /// The rows of the list, for what is marked in them.
    pub fn row(&self, at: usize) -> Option<Row> {
        let i = self.items.get(at)?;
        Some(Row {
            at,
            key: i.key,
            part: i.part,
        })
    }

    /// Where a row is now, which was at another place before.
    pub fn find(&self, r: Row) -> Option<usize> {
        let is = |at: usize| {
            self.row(at)
                .is_some_and(|n| (n.key, n.part) == (r.key, r.part))
        };
        // It seldom moves.
        if is(r.at) {
            return Some(r.at);
        }
        (0..self.items.len()).find(|at| is(*at))
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Which entry, and which part of it, the list has at `at`.
    pub fn item(&self, at: usize) -> Option<(usize, usize)> {
        self.items.get(at).map(|i| (i.at, i.part))
    }

    /// A part of the entry `key`, and how many it has, if that is more than one.
    pub fn part(&self, key: u64, part: usize) -> Option<(Part, usize)> {
        let all = &self.parts.get(&key)?.1;
        if all.len() < 2 {
            return None;
        }
        Some((all.get(part)?.clone(), all.len()))
    }

    /// What takes the keys for the block of the entry `key`. This is asked for while the list is
    /// drawn, so nothing can be asked of the list here.
    pub fn handle(&mut self, key: u64, window: &Window, cx: &mut Context<Shell>) -> FocusHandle {
        self.drawn += 1;
        let used = self.drawn;
        if let Some(b) = self.blocks.get_mut(&key) {
            b.0 = used;
            return b.1.clone();
        }
        if self.blocks.len() >= KEPT {
            let mut old: Vec<_> = self.blocks.iter().map(|(k, b)| (b.0, *k)).collect();
            old.sort_unstable();
            let old: HashSet<_> = old.into_iter().take(KEPT / 2).map(|o| o.1).collect();
            self.blocks
                .retain(|k, b| !old.contains(k) || b.1.is_focused(window));
        }
        let new = cx.focus_handle().tab_stop(true);
        self.blocks.insert(key, (used, new.clone()));
        new
    }

    /// The block before or after that of the entry `key`.
    pub fn block_after(&self, key: u64, back: bool) -> Option<u64> {
        let at = self.items.iter().position(|i| i.key == key)?;
        let is = |i: &&Item| i.folds && i.n > 0 && i.part == 0;
        let to = if back {
            self.items[..at].iter().rev().find(is)
        } else {
            self.items[at + 1..].iter().find(is)
        };
        to.map(|i| i.key)
    }

    /// How far down in the window an entry begins, if it is laid out.
    pub fn top_of(&self, key: u64) -> Option<gpui::Pixels> {
        let at = self.items.iter().position(|i| i.key == key)?;
        self.list.bounds_for_item(at).map(|b| b.top())
    }

    /// Scrolls to a block, if it is out of view.
    pub fn reveal(&self, key: u64) {
        let Some(at) = self.items.iter().position(|i| i.key == key) else {
            return;
        };
        let view = self.list.viewport_bounds();
        let there = self.top_of(key);
        if there.is_some_and(|top| top >= view.top() && top + px(44.) <= view.bottom()) {
            return;
        }
        self.list.scroll_to(ListOffset {
            item_ix: at,
            offset_in_item: -view.size.height / 3.,
        });
    }

    /// Something is about to open or fold: what was pressed stays where it is, also at the end.
    pub fn hold(&mut self) {
        if self.list.is_following_tail() {
            self.list.scroll_to(self.list.logical_scroll_top());
            self.held = true;
        }
    }

    /// Follows the end again once that shows after all.
    pub fn let_go(&mut self, shows: bool) {
        if shows && std::mem::take(&mut self.held) {
            self.list.set_follow_mode(FollowMode::Tail);
        }
    }

    /// The line over what is new came, or went, which changes how high its entry is.
    pub fn mind_news(&mut self, c: &Chat) {
        let now = c.news();
        if self.news != now {
            for key in [self.news, now].into_iter().flatten() {
                if let Some(at) = self.items.iter().position(|i| i.key == key) {
                    self.list.remeasure_items(at..at + 1);
                }
            }
            self.news = now;
        }
    }

    /// A command was given in `c`. Whoever gave it wants to see what it says, wherever they were
    /// reading.
    pub fn listen(&mut self, c: &Chat) {
        self.given = Some((c.entries.iter().map(|e| e.key).max().unwrap_or(0), c.now));
    }

    /// Brings the answer to a command into view once it is there: its end, or where it begins if
    /// it is longer than what shows.
    pub fn mind_answer(&mut self, c: &Chat) {
        let Some((was, since)) = self.given else {
            return;
        };
        let says = |e: &Entry| {
            e.key > was
                && !matches!(
                    e.body,
                    Body::Hello
                        | Body::User(_)
                        | Body::Answer(_)
                        | Body::Thinking(_)
                        | Body::Call(_)
                )
        };
        let Some(at) = c.entries.iter().position(says) else {
            if c.now > since + PATIENCE && !c.compacting {
                self.given = None;
            }
            return;
        };
        self.given = None;
        let lines = |t: &str| t.lines().map(|l| 1 + l.len() / 110).sum::<usize>();
        let high = px(22.) * lines(&c.entries[at].source().0) as f32;
        let Some(item_ix) = self.items.iter().position(|i| i.at == at) else {
            return;
        };
        if at + 1 == c.entries.len() && high < self.list.viewport_bounds().size.height * 0.8 {
            self.go_to_end();
        } else {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(-12.),
            });
        }
    }

    /// Which part of an entry has the words for the `nth` time, counted from 0.
    fn part_with(&self, e: &Entry, words: &str, nth: usize) -> usize {
        let (Body::Answer(t), Some((_, parts))) = (&e.body, self.parts.get(&e.key)) else {
            return 0;
        };
        let mut before = 0;
        let has = |p: &Part| {
            before += t[p.range.clone()].to_lowercase().matches(words).count();
            before > nth
        };
        parts.iter().position(has).unwrap_or(0)
    }

    /// Brings what was found, or is to be shown, into view.
    pub fn show_place(&mut self, c: &Chat) {
        let at = c.found.map(|f| f.entry).or(c.reveal);
        let Some(at) = at.filter(|at| *at < c.entries.len()) else {
            return;
        };
        let part = c.found.map_or(0, |f| {
            self.part_with(&c.entries[at], c.words_sought(), f.nth)
        });
        self.sought = c.found.map(|f| (c.entries[f.entry].key, part));
        let news = c.news() == Some(c.entries[at].key);
        let Some(item_ix) = self.items.iter().position(|i| (i.at, i.part) == (at, part)) else {
            return;
        };
        self.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(if news { -8. } else { -40. }),
        });
    }

    /// The formatted text of an entry, or of a part of one, made or changed if it has to be.
    pub fn text(
        &mut self,
        key: (u64, usize),
        rev: u64,
        text: &str,
        cx: &mut Context<Shell>,
    ) -> Entity<TextViewState> {
        self.drawn += 1;
        let used = self.drawn;
        if let Some(k) = self.texts.get_mut(&key) {
            k.used = used;
            if k.rev != rev {
                k.rev = rev;
                k.state.update(cx, |s, cx| s.set_text(&kept(text), cx));
            }
            return k.state.clone();
        }
        if self.texts.len() >= KEPT {
            // Half of them go at once, so that this is seldom.
            let mut old: Vec<_> = self.texts.iter().map(|(k, t)| (t.used, *k)).collect();
            old.sort_unstable();
            for (_, k) in old.iter().take(KEPT / 2) {
                self.texts.remove(k);
            }
        }
        let state = cx.new(|cx| TextViewState::markdown(&kept(text), cx).hit_testable(true));
        let new = Kept {
            rev,
            state: state.clone(),
            marked: None,
            used,
        };
        self.texts.insert(key, new);
        state
    }
}

/// How far beyond what shows a conversation is laid out.
const AHEAD: f32 = 400.;

/// Where a key scrolls to.
#[derive(Clone, Copy)]
pub(super) enum Far {
    Up,
    Down,
    Begin,
    End,
}

/// The file that keeps the server from starting, where that is what is wrong.
fn broken_file(why: &str) -> Option<String> {
    let at = why.find("config.json:")?;
    let from = why[..at].rfind(": ").map_or(0, |i| i + 2);
    Some(why[from..at].to_owned() + "config.json")
}

/// Whether nothing was said yet, so that how to begin stands there. A short word about the folder
/// goes over that where there is `room`.
fn is_bare(c: &Chat, room: bool) -> bool {
    let notes = c.entries.iter().filter(|e| !matches!(e.body, Body::Hello));
    let mut long = 0;
    for e in notes {
        let Body::Note(t) = &e.body else {
            return false;
        };
        long += t.chars().count() + 80 * t.matches('\n').count();
    }
    long == 0 || (long < 300 && room)
}

impl Shell {
    /// Scrolling up to the line that stands for what was said before a summary brings that.
    pub(super) fn reads_on(
        &self,
        pane: u64,
        cx: &Context<Self>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
        let beside = self.at_beside;
        cx.listener(move |this, e: &ScrollEvent, window, cx| {
            let up = e.delta.pixel_delta(px(20.)).y > px(0.);
            if !up && let Some(p) = this.panes.get_mut(&pane) {
                p.begins = false;
            }
            let pane = this.panes.get(&pane).filter(|_| up);
            if let Some(key) = pane.and_then(Pane::aside_near) {
                let it = Do::Fold(key);
                let a = if beside {
                    Action::DoBeside(it)
                } else {
                    Action::Do(it)
                };
                this.send(a, window, cx);
            }
        })
    }

    pub(super) fn talk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        let (front, place, own, bare, wrong, away, intent) = store.with_state(|d| {
            let c = &d.in_view().chat;
            let own = c.own_folder();
            let place = own.clone().unwrap_or_else(|| c.place());
            let away = self.out_of_reach(d, cx);
            let wrong = trouble(&d.linked, &l);
            let intent = d.intent_in_view().cloned();
            let begins = c.ready || c.session.is_empty();
            let room = begins && intent.is_none() && self.high >= 640.;
            let bare = is_bare(c, room);
            (d.front, place, own.is_some(), bare, wrong, away, intent)
        });
        let pane = self.panes.entry(front).or_default();
        let state = pane.list.clone();
        let following = state.is_following_tail();
        // Before anything that it tells the others changes the rows.
        self.mind_opened(front, window, cx);
        self.mind_end(&state, window, cx);
        let entries = list(state.clone(), cx.processor(Self::entry)).size_full();
        let head = store.with_state(|d| self.head(front, &d.in_view().chat, false, cx));
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(wrong.map(|(why, color)| {
                div()
                    .mx_4()
                    .my_2()
                    .px_3()
                    .py_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(l.removed)
                    .text_size(px(13.))
                    .child(icon("warning", 16.).text_color(color))
                    .child(div().flex_1().min_w_0().map(|e| {
                        let file = broken_file(&why);
                        let more = if file.is_some() {
                            "cheaphand goes on by itself once that is put right. What you send meanwhile waits."
                        } else {
                            "It is tried again by itself. What you send meanwhile waits."
                        };
                        e.child(why).child(div().text_color(l.quiet).child(more)).children(
                            file.map(|f| {
                                div()
                                    .id("open-broken")
                                    .mt_1()
                                    .text_color(l.accent)
                                    .cursor_pointer()
                                    .on_click(move |_, _, cx| cx.open_with_system(Path::new(&f)))
                                    .child("Open the file")
                            }),
                        )
                    }))
            }))
            .children(away)
            .children(self.over(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .on_scroll(self.reads_on(front, cx))
                    .child(self.markable(
                        talk_area(front),
                        Scroll::List(state.clone()),
                        entries,
                        cx,
                    ))
                    .children(head)
                    .child(Scrollbar::vertical(&state).id("talk-bar"))
                    .when(bare, |e| match &intent {
                        None => e.child(self.hello(&place, own, cx)),
                        Some(i) => e.child(self.aim_hello(i, cx)),
                    })
                    .when(!following && !bare, |e| {
                        e.child(self.to_the_end(cx, front))
                    }),
            )
            .children(self.make_intent(cx))
            .child(self.below(window, cx))
            .into_any_element()
    }

    /// What an empty session shows.
    fn hello(&self, place: &str, own: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        let hint = |keys: &'static str, about: &'static str| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .w(px(20.))
                        .flex_none()
                        .text_color(l.accent)
                        .font_family(crate::look::MONO)
                        .child(keys),
                )
                .child(about)
        };
        let way = |sign: &'static str, does: &'static str, line: &'static str| {
            div()
                .id(line)
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .text_color(l.quiet)
                .cursor_pointer()
                .hover(move |s| s.text_color(l.accent))
                .on_click(self.sends(move || Action::Do(Do::Slash(line.to_owned())), cx))
                .reach(&l)
                .child(icon(sign, 14.).text_color(l.faint))
                .child(does)
        };
        let inner = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(22.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What should we work on?"),
            )
            .when(!place.is_empty(), |e| {
                e.child(
                    div()
                        .id("hello-folder")
                        .test_support()
                        .group("hello-folder")
                        .max_w_full()
                        .px_4()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_color(l.quiet)
                        .cursor_pointer()
                        .on_click(self.sends(|| Action::Palette(Some(Purpose::Folder)), cx))
                        .child(icon("folder", 15.).text_color(l.faint))
                        .when(own, |e| {
                            e.child(div().flex_none().child("A new folder of its own"))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .when(own, |e| e.text_size(px(12.5)).text_color(l.faint))
                                .child(place.to_owned()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.5))
                                .text_color(l.accent)
                                .group_hover("hello-folder", gpui::Styled::underline)
                                .child("Change"),
                        ),
                )
            })
            .child(
                div()
                    .mt_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(13.))
                    .text_color(l.faint)
                    .child(hint("/", "for commands"))
                    .child(hint("@", "to name a file"))
                    .child(hint("!", "to run a command yourself")),
            )
            .child(
                div()
                    .mt_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(way("pull", "Open a pull request", "pr"))
                    .child(way("session", "Go on with an earlier session", "resume")),
            );
        self.over_talk(inner, cx)
    }

    /// What stands in the middle of an empty conversation, but under the notes that are there. In a
    /// low window it begins at the top, and not over the bar there.
    pub(super) fn over_talk(&self, inner: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        let me = cx.entity().downgrade();
        // How far down they go is known once they are laid out.
        let mind = move |_, _: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |this, cx| {
                let noted = this.notes_end();
                if std::mem::replace(&mut this.noted, noted) != noted {
                    cx.notify();
                }
            });
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(canvas(mind, |_, (), _, _| {}).absolute().size_0())
            .child(div().flex_1().min_h(self.noted))
            .child(inner.flex_none())
            .child(div().flex_1())
    }

    /// How much of the room of an empty conversation its notes take.
    fn notes_end(&self) -> Pixels {
        let noted = self.store.with_state(|d| {
            let all = &d.in_view().chat.entries;
            let last = all.iter().rfind(|e| matches!(e.body, Body::Note(_)));
            last.map(|e| (d.front, e.key))
        });
        let end = noted.and_then(|(front, key)| {
            let pane = self.panes.get(&front)?;
            let at = pane.items.iter().rposition(|i| i.key == key)?;
            Some(pane.list.bounds_for_item(at)?.bottom() - pane.list.viewport_bounds().top())
        });
        end.unwrap_or_default().max(px(0.))
    }

    /// PageUp and PageDown scroll the conversation that the keys are in, as in the terminal, and with
    /// Ctrl Home goes to its first line and End to its last.
    pub(super) fn on_page(&mut self, to: Far, window: &mut Window, cx: &mut Context<Self>) {
        let (at, block) = (self.at(window, cx), self.block(window));
        let pane = self.store.with_state(|d| {
            let t = d.in_view();
            let beside = t.beside.as_ref().filter(|_| at == At::Beside);
            let c = beside.map_or(&t.chat, |b| &b.chat);
            // Where something is written these go through that.
            let writes = matches!(to, Far::Begin | Far::End) && !c.draft().is_empty();
            let table = c.menu.as_ref().is_some_and(|m| m.table.is_some());
            let covered = d.settings.is_some() || d.archive.is_some() || d.plan.inbox;
            if writes || table || covered || self.asked.is_some() {
                return None;
            }
            let here = matches!(at, At::Message | At::Nowhere) && !self.hidden;
            let own = block.map(|b| b.0).or(beside.map(|b| b.id));
            own.or(here.then_some(d.front))
        });
        let Some((id, list)) = pane.and_then(|id| Some((id, self.panes.get(&id)?.list.clone())))
        else {
            return cx.propagate();
        };
        if !matches!(to, Far::Up) {
            self.panes.values_mut().for_each(|p| p.begins = false);
        }
        if matches!(to, Far::Begin | Far::End) {
            self.paging = None;
        }
        match to {
            Far::Begin => {
                list.scroll_to(ListOffset::default());
                let front = self.store.with_state(|d| d.front);
                if let Some(p) = self.panes.get_mut(&front).filter(|_| pane == Some(front)) {
                    p.begins = true;
                    self.act(Do::Begin, window, cx);
                }
            }
            Far::End => {
                if let Some(p) = self.panes.get_mut(&id) {
                    p.go_to_end();
                }
            }
            Far::Up | Far::Down => {
                let page = list.viewport_bounds().size.height * 0.85;
                let far = if matches!(to, Far::Up) { -page } else { page };
                // A key that is held comes faster than it can be drawn on some machines.
                let most = page * 3.;
                match &mut self.paging {
                    Some((of, _, left)) if *of == id => {
                        *left = (*left + far).clamp(-most, most);
                    }
                    // What was under way in another one takes the rest of this one along.
                    Some(other) => *other = (id, list, far),
                    None => {
                        self.paging = Some((id, list, far));
                        self.go_on(window, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Scrolls a part of what is left. How high the rows are is only known a little beyond what
    /// shows, and what lies beyond that would be passed as if there were nothing. So what is left
    /// waits for the next drawing.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, list, left)) = &mut self.paging else {
            return;
        };
        if *left == px(0.) {
            self.paging = None;
            return;
        }
        let most = px(AHEAD - 50.);
        let step = (*left).clamp(-most, most);
        *left -= step;
        // One that follows its end counts from there, and not from the top of what shows.
        let ends = list.logical_scroll_top().item_ix >= list.item_count();
        if step < px(0.) {
            let from = if ends {
                list.viewport_bounds().size.height
            } else {
                px(0.)
            };
            list.scroll_by(step - from);
        } else if !ends {
            list.scroll_by(step);
        }
        cx.notify();
        // The next frame begins with this, and is drawn after it.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |this, window, cx| this.go_on(window, cx));
        });
    }

    /// Goes to the end of the conversation, and stays there.
    fn to_the_end(&self, cx: &Context<Self>, pane: u64) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .absolute()
            .bottom(px(10.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("to-the-end")
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(l.raised)
                    .border_1()
                    .border_color(l.line)
                    .shadow_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.panes.get_mut(&pane) {
                            p.go_to_end();
                        }
                        cx.notify();
                    }))
                    .child(icon("chevron-down", 16.).text_color(l.quiet)),
            )
    }
}
