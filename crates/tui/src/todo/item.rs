//! One item: what done means, its steps and links and what is proposed, beside its chat.

use cheaphand_protocol::{Item, StepState};
use cheaphand_view::clean;
use cheaphand_view::todo::{Picks, title_of};
use crossterm::event::KeyEvent;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use super::page::{ACCENT, OK, Page, What, begin, chosen, ends};
use super::{Planner, View, Wanted, Wish};
use crate::both::{WIDE, put, within};
use crate::line::{FAINT, Ink, Line, Look, QUIET, RULE, TEXT, fit, wrap};
use crate::theme::Theme;

/// How wide the names before what they stand for are.
const NAMES: usize = 11;

/// How many lines of a proposal can be chosen.
pub(super) fn parts(p: &Picks) -> usize {
    p.now.items.len() + usize::from(p.has_own())
}

/// A name with its text beside it, or below it where there is little room.
pub(super) fn named(out: &mut Page, name: &str, width: usize, text: impl Fn(usize) -> Page) {
    if width < 40 {
        out.lines.push(Line::of(name, ACCENT));
        return out.take(text(width.saturating_sub(2)), 2);
    }
    let at = out.len();
    out.take(text(width - NAMES), NAMES);
    if let Some(s) = out.lines.get_mut(at).and_then(|l| l.spans.first_mut()) {
        s.text = s.text.split_off(NAMES);
        let l = std::mem::take(&mut out.lines[at]);
        out.lines[at] = l.after(&format!("{name:<NAMES$}"), ACCENT);
    }
}

fn plain(text: &str, width: usize, look: Look) -> Page {
    Page {
        lines: wrap(text, width, look),
        ..Page::default()
    }
}

fn steps(i: &Item, width: usize) -> Page {
    let mut p = Page::default();
    for s in &i.steps {
        let (sign, look, text) = match s.state {
            StepState::Done => ("✓ ", OK, QUIET),
            StepState::Doing => ("● ", ACCENT, TEXT),
            StepState::Open => ("○ ", FAINT, TEXT),
        };
        let lines = wrap(&s.text, width.saturating_sub(2), text);
        p.lines.extend(crate::line::marked(sign, look, lines));
    }
    p
}

fn links(i: &Item, width: usize) -> Page {
    let mut p = Page::default();
    for a in &i.links {
        let mut end = Line::default();
        if let Some(r) = &a.review {
            end.add(format!("  +{}", r.add), OK);
            end.add(format!(" -{}", r.del), Look::of(Ink::Danger));
        } else if !a.about.is_empty() {
            end.add(format!("  {}", fit(&clean(&a.about), width / 2)), QUIET);
        }
        let room = width.saturating_sub(end.width());
        let mut l = Line::of(fit(&clean(&a.name), room), TEXT);
        l.spans.extend(end.spans);
        p.add(l, What::Link(a.id));
    }
    p
}

impl Planner {
    /// What is known of the item, and the row of the proposal's chosen line.
    fn about(&self, i: &Item, width: usize) -> (Page, Option<usize>) {
        let mut p = plain(title_of(i), width, TEXT.bold());
        p.lines.push(Line::default());
        named(&mut p, "Done when", width, |w| {
            if i.outcome.is_empty() {
                plain("Not said yet", w, FAINT)
            } else {
                plain(&i.outcome, w, TEXT)
            }
        });
        if !i.steps.is_empty() {
            p.lines.push(Line::default());
            named(&mut p, "Steps", width, |w| steps(i, w));
        }
        if !i.links.is_empty() {
            p.lines.push(Line::default());
            named(&mut p, "Links", width, |w| links(i, w));
        }
        if let Some(from) = self.tree.todo.item(i.from) {
            p.lines.push(Line::default());
            named(&mut p, "Noted in", width, |w| {
                plain(title_of(from), w, QUIET)
            });
        }
        let mut at = None;
        if let Some(picks) = &self.picks {
            p.lines.push(Line::default());
            p.lines.push(Line::of("Proposed", TEXT.bold()));
            at = self.proposed(picks, width, &mut p);
        }
        (p, at)
    }

    /// The lines of a proposal with their ticks.
    fn proposed(&self, p: &Picks, width: usize, out: &mut Page) -> Option<usize> {
        let mut at = None;
        let mut part = |n: usize, deep: usize, on: bool, title: &str, outcome: &str| {
            let from = deep * 2;
            let row = out.len();
            let mut l = Line::of(" ".repeat(from), TEXT);
            l.add(
                if on { "[x] " } else { "[ ] " },
                if on { ACCENT } else { FAINT },
            );
            let look = if on { TEXT } else { FAINT };
            l.add(fit(&clean(title), width.saturating_sub(from + 4)), look);
            if self.pick_at == n && !self.at_chat {
                l = chosen(&l, width);
            }
            if self.pick_at == n {
                at = Some(row);
            }
            out.hits.push((row, from..from + 3, What::Tick(n)));
            out.add(l, What::Part(n));
            let look = if on { QUIET } else { FAINT };
            for l in wrap(outcome, width.saturating_sub(from + 4), look) {
                if !l.text().is_empty() {
                    out.add(l.after(&" ".repeat(from + 4), TEXT), What::Part(n));
                }
            }
        };
        let own = usize::from(p.has_own());
        if own == 1 {
            let title = if p.now.title.is_empty() {
                "Done when"
            } else {
                &p.now.title
            };
            part(0, 0, p.own, title, &p.now.outcome);
        }
        for (n, i) in p.now.items.iter().enumerate() {
            part(n + own, p.deep(n), p.on[n], &i.title, &i.outcome);
        }
        at
    }

    /// The items above it, and how far it is.
    fn head(&self, i: &Item, width: usize) -> Line {
        let above = self.tree.todo.above(i.id);
        let above = above.iter().rev().map(|i| title_of(i));
        let path: Vec<_> = std::iter::once("Todo").chain(above).collect();
        let row = self.tree.rows().into_iter().find(|r| r.id == i.id);
        let (state, look) = row.map_or((String::new(), TEXT), |r| self.state(&r));
        let state = Line::of(fit(&state, width / 2), look);
        let room = width.saturating_sub(state.width() + 2);
        ends(Line::of(fit(&path.join(" › "), room), QUIET), state, width)
    }

    pub(super) fn draw_item(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
    ) -> Option<Position> {
        let i = self.chosen().cloned();
        let Some(i) = i.filter(|_| self.view != View::Chat) else {
            return self.draw_chat(buf, area, theme);
        };
        if area.width >= WIDE {
            let left = area.width * 2 / 5;
            let line = theme.style(RULE);
            for y in area.top()..area.bottom() {
                buf.set_stringn(area.x + left, y, "│", 1, line);
            }
            let own = Rect::new(area.x, area.y, left, area.height);
            let a = self.draw_about(buf, own, theme, &i);
            let chat = area.width - left - 1;
            let chat = Rect::new(area.x + left + 1, area.y, chat, area.height);
            let b = self.draw_chat(buf, chat, theme);
            return a.or(b).filter(|_| a.is_some() || self.at_chat);
        }
        if !self.at_chat {
            return self.draw_about(buf, area, theme, &i);
        }
        // In a narrow window the chat has the most of it, and in a low one all of it.
        let width = area.width.saturating_sub(2) as usize;
        let lines = self.about(&i, width).0.len() as u16 + 3;
        let above = lines.min(area.height * 2 / 5);
        let above = if area.height < 20 { 0 } else { above };
        let own = Rect::new(area.x, area.y, area.width, above);
        if above > 0 {
            self.draw_about(buf, own, theme, &i);
        }
        let chat = Rect::new(area.x, area.y + above, area.width, area.height - above);
        self.draw_chat(buf, chat, theme)
    }

    fn draw_about(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
        i: &Item,
    ) -> Option<Position> {
        let area = Rect::new(area.x + 1, area.y, area.width - 2, area.height);
        let width = area.width as usize;
        let head = self.head(i, width);
        let (page, at) = self.about(i, width);
        let (mid, caret) = if self.at_chat && self.entry.is_none() {
            put(buf, area, &head, theme);
            let mut mid = area;
            mid.y += 2;
            mid.height = mid.height.saturating_sub(3);
            (mid, None)
        } else {
            self.frame(buf, area, theme, &head)
        };
        let at = at.filter(|_| self.follow);
        self.down = begin(self.down, at, page.len(), mid.height as usize);
        self.hits.extend(page.draw(buf, mid, self.down, theme));
        caret
    }

    fn draw_chat(&mut self, buf: &mut Buffer, mut area: Rect, theme: &Theme) -> Option<Position> {
        let draft = self.chosen().is_some_and(|i| i.draft);
        let shown = self.picks.is_some();
        let t = self.talk.as_mut()?;
        let (name, about) = match (self.view, t.planned) {
            (View::Chat, _) => ("Chat", t.screen.chat.title.as_str()),
            (_, true) if t.screen.chat.has_talk() && !shown => (
                "Planning chat",
                "/intent fills in the item once you know enough",
            ),
            (_, true) if draft => ("Planning chat", "Nothing starts while it is a draft"),
            (_, true) => ("Planning chat", ""),
            (_, false) => ("Its agent", ""),
        };
        let keys = match self.view {
            View::Chat => "  Esc",
            _ => "  Ctrl-X O, Esc",
        };
        let mut l = Line::of(format!(" {name}"), ACCENT.bold());
        let room = (area.width as usize).saturating_sub(name.len() + keys.len() + 4);
        if !about.is_empty() {
            l.add(format!("  {}", fit(about, room)), QUIET);
        }
        l.add(keys, FAINT);
        put(buf, area, &l, theme);
        area.y += 1;
        area.height -= 1;
        self.chat_area = area;
        within(&mut t.screen, buf, area)
    }

    /// Ticks the chosen line of the proposal, or takes the tick away.
    pub(super) fn tick(&mut self) {
        let Some(p) = &mut self.picks else { return };
        match self.pick_at.checked_sub(usize::from(p.has_own())) {
            None => p.own = !p.own,
            Some(i) => p.turn(i),
        }
    }

    /// Opens a link of the item in view: a review in the chat of its agent. The terminal opens
    /// nothing else, so others are copied.
    pub(super) fn follow_link(&mut self, id: u64) {
        let Some(i) = self.chosen() else { return };
        let Some(a) = i.links.iter().find(|a| a.id == id).cloned() else {
            return;
        };
        if a.review.is_none() {
            self.say(format!("Copied {}", a.name));
            return self.out.push(Wish::Copy(a.target));
        }
        let session = i.session.clone();
        match &mut self.talk {
            Some(t) if !t.planned && t.screen.chat.session == session => {
                t.screen.chat.read_sent(a);
            }
            _ => {
                self.drop_talk();
                self.wanted = Some(Wanted::Session(session, Some(a)));
            }
        }
        self.at_chat = true;
    }

    pub(super) fn click(&mut self, what: What) {
        if self.entry.as_ref().is_some_and(|e| e.editor.is_empty()) && !matches!(what, What::Key(_))
        {
            self.entry = None;
        }
        if let What::Key(k) = what {
            self.key(KeyEvent::from(k));
            return;
        }
        self.sure = None;
        match what {
            What::Key(_) => {}
            What::Row(id) if self.tree.at == id => self.open_item(id, false),
            What::Row(id) => self.tree.at = id,
            What::Fold(id) => {
                let folded = self.tree.is_folded(id);
                self.tree.fold(id, !folded);
                self.tree.at = id;
            }
            What::Waits(n) if self.at == n => self.open_waiting(true),
            What::Waits(n) => self.choose_waiting(n),
            What::Part(n) => self.pick_at = n,
            What::Tick(n) => {
                self.pick_at = n;
                self.tick();
            }
            What::Link(id) => self.follow_link(id),
        }
    }
}
