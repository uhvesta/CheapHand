//! A session with an intent: its chat, and beside it what is to be done, how far it is, what stands
//! under it and what can be done with it.

use cheaphand_protocol::{Attachment, Intent, OwnPrompt, StepState, parts_of};
use cheaphand_view::clean;
use cheaphand_view::intents::{IntentAsk, is_through, title_of};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use super::entry::Of;
use super::page::{ACCENT, OK, Page, What, begin, ends, keys};
use super::rows::sign;
use super::{Planner, View, Want};
use crate::both::{WIDE, put, within};
use crate::line::{FAINT, Ink, Line, Look, QUIET, RULE, TEXT, fit, marked, wrap};
use crate::theme::Theme;

/// How wide the names before what they stand for are.
const NAMES: usize = 13;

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

fn steps(i: &Intent, width: usize) -> Page {
    let mut p = Page::default();
    for s in &i.steps {
        let (sign, look, text) = match s.state {
            StepState::Done => ("✓ ", OK, QUIET),
            StepState::Doing => ("● ", ACCENT, TEXT),
            StepState::Open => ("○ ", FAINT, TEXT),
        };
        let lines = wrap(&s.text, width.saturating_sub(2), text);
        p.lines.extend(marked(sign, look, lines));
    }
    p
}

fn links(all: &[Attachment], width: usize) -> Page {
    let mut p = Page::default();
    for a in all {
        let mut end = Line::default();
        if let Some(r) = &a.review {
            end.add(format!("  +{}", r.add), OK);
            end.add(format!(" −{}", r.del), Look::of(Ink::Danger));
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
    /// What is kept about the session in view, as links and reviews.
    fn attachments(&self) -> &[Attachment] {
        let s = self.tree.session(&self.of);
        s.map_or(&[], |s| s.about.attachments.as_slice())
    }

    /// The instructions that a session has of its own, if it has any.
    pub(super) fn own_prompt(&self, id: &str) -> Option<&OwnPrompt> {
        let own = self.tree.session(id).map(|s| &s.about.prompt);
        own.filter(|p| !p.text.is_empty())
    }

    pub(super) fn keep_prompt(&mut self, id: &str, text: String) {
        // They may be gone since they were taken up.
        let own = self.own_prompt(id).cloned().unwrap_or_default();
        if own.text == text {
            return;
        }
        let (session, alone) = (id.to_owned(), own.alone);
        let ask = IntentAsk::Prompt {
            session,
            text,
            alone,
        };
        self.ask(ask);
    }

    /// The sessions right under it, but for what was only handed off and is done.
    fn under_it(&self, i: &Intent, width: usize) -> Page {
        let mut p = Page::default();
        for o in self.tree.all.under(&i.id).filter(|o| !o.archived) {
            if o.plain && self.tree.session(&o.id).is_some_and(is_through) {
                continue;
            }
            let (sign, look) = sign(self.mark_of(o));
            let mut l = Line::of(sign, look);
            l.add(" ", TEXT);
            l.add(fit(title_of(o), width.saturating_sub(2)), TEXT);
            p.add(l, What::Under(o.id.clone()));
        }
        p
    }

    /// What is known of the intent.
    fn about(&self, i: &Intent, width: usize) -> Page {
        let mut p = plain(title_of(i), width, TEXT.bold());
        let gap = |p: &mut Page| p.lines.push(Line::default());
        for (name, text) in parts_of(&i.text) {
            gap(&mut p);
            named(&mut p, name, width, |w| plain(&text, w, TEXT));
        }
        if i.text.is_empty() {
            gap(&mut p);
            if i.open.is_empty() {
                p.take(plain("What done means isn't said yet.", width, QUIET), 0);
            } else {
                named(&mut p, "Open", width, |w| plain(&i.open, w, TEXT));
            }
            gap(&mut p);
            let how = "Find it out in the chat, and /intent there writes it down.";
            p.take(plain(how, width, FAINT), 0);
        }
        if !i.steps.is_empty() {
            gap(&mut p);
            named(&mut p, "Steps", width, |w| steps(i, w));
        }
        if let Some(own) = self.own_prompt(&i.id) {
            gap(&mut p);
            named(&mut p, "Instructions", width, |w| {
                let mut p = plain(&clean(&own.text), w, TEXT);
                let whose = match own.theirs {
                    true => "Yours, for this session alone.",
                    false => "From the agent above, for this session alone.",
                };
                let place = match own.alone {
                    true => " They stand in place of cheaphand's own prompt.",
                    false => "",
                };
                let says = format!("{whose}{place} A change counts from the next message.");
                p.take(plain(&says, w, FAINT), 0);
                p
            });
        }
        let kept = self.attachments();
        if !kept.is_empty() {
            gap(&mut p);
            named(&mut p, "Links", width, |w| links(kept, w));
        }
        if let Some(from) = self.tree.all.get(&i.from) {
            gap(&mut p);
            named(&mut p, "Noted in", width, |w| {
                plain(title_of(from), w, QUIET)
            });
        }
        let under = self.under_it(i, width);
        if under.len() > 0 {
            gap(&mut p);
            named(&mut p, "Under it", width, |w| self.under_it(i, w));
        }
        if i.draft && !i.text.is_empty() {
            gap(&mut p);
            let when = "Its agent begins once this is ready, in a folder of its own, and goes on in this chat.";
            p.take(plain(when, width, FAINT), 0);
        }
        p
    }

    /// The sessions above it, how far it is, and what is most likely done with it next.
    fn intent_head(&self, i: &Intent, width: usize) -> Page {
        let above = self.tree.all.above(&i.id);
        let path: Vec<_> = above.iter().rev().map(|i| title_of(i)).collect();
        let path = if path.is_empty() {
            "Intent".to_owned()
        } else {
            path.join(" › ")
        };
        let row = self.rows.iter().find(|r| r.id == i.id && r.through == 0);
        let (state, look) = row.map_or((String::new(), TEXT), |r| self.state(r));
        let first = self.first_key();
        let press = first.map_or(String::new(), |f| format!("  [{}]", f.1));
        let mut end = Line::of(fit(&state, width / 2), look);
        let from = end.width() + 2;
        end.add(&press, ACCENT.bold());
        let start = width.saturating_sub(end.width());
        let room = start.saturating_sub(2);
        let mut p = Page::default();
        if let Some((key, _)) = first {
            p.hits
                .push((0, start + from..start + end.width(), What::Key(key)));
        }
        p.lines
            .push(ends(Line::of(fit(&path, room), QUIET), end, width));
        p
    }

    pub(super) fn draw_intent(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
    ) -> Option<Position> {
        let i = self.chosen_intent().cloned();
        let Some(i) = i.filter(|_| self.view == View::Intent) else {
            return self.draw_chat(buf, area, theme);
        };
        if area.width >= WIDE {
            let left = area.width * 3 / 5;
            let line = theme.style(RULE);
            for y in area.top()..area.bottom() {
                buf.set_stringn(area.x + left, y, "│", 1, line);
            }
            let chat = Rect::new(area.x, area.y, left, area.height);
            let a = self.draw_chat(buf, chat, theme);
            let own = area.width - left - 1;
            let own = Rect::new(area.x + left + 1, area.y, own, area.height);
            let b = self.draw_about(buf, own, theme, &i);
            return b.or(a.filter(|_| self.at_chat && self.entry.is_none()));
        }
        if !self.at_chat || self.entry.is_some() {
            self.hide_question();
            return self.draw_about(buf, area, theme, &i);
        }
        // In a narrow window the chat has the most of it, and in a low one all of it.
        let width = area.width.saturating_sub(4) as usize;
        let lines = self.about(&i, width).len() as u16 + 3;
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
        i: &Intent,
    ) -> Option<Position> {
        let width = area.width.saturating_sub(4) as usize;
        let head = self.intent_head(i, width);
        let page = self.about(i, width);
        let small = area.width == buf.area.width && self.at_chat && self.entry.is_none();
        let (mid, caret) = if small {
            let mut mid = area;
            mid.y += 2;
            mid.height = mid.height.saturating_sub(3);
            (mid, None)
        } else {
            self.frame(buf, area, theme, &Line::default())
        };
        let inner = |r: Rect| Rect::new(r.x + 2, r.y, r.width - 4, r.height);
        let top = Rect { height: 1, ..area };
        self.hits.extend(head.draw(buf, inner(top), 0, theme));
        self.down = begin(self.down, None, page.len(), mid.height as usize);
        self.hits
            .extend(page.draw(buf, inner(mid), self.down, theme));
        caret
    }

    fn draw_chat(&mut self, buf: &mut Buffer, mut area: Rect, theme: &Theme) -> Option<Position> {
        let (view, at_chat, fresh) = (self.view, self.at_chat, self.fresh);
        let i = self.chosen_intent();
        let draft = i.is_none_or(|i| i.draft);
        let needs = i.is_some_and(Intent::needs_intent);
        let t = self.talk.as_mut()?;
        let about = match view {
            View::Chat => t.screen.chat.title.as_str(),
            _ if needs && t.screen.chat.has_talk() => {
                "/intent writes the intent once you know enough"
            }
            _ if draft => "Nothing starts while it is a draft",
            _ => "",
        };
        t.screen.hint = match view {
            View::Chat => "Say something to it",
            _ if draft || fresh => "Ask, or say what you're after",
            _ => "Say what to change",
        };
        let mut l = Line::of("  Chat", if at_chat { ACCENT.bold() } else { QUIET.bold() });
        let press = match view {
            View::Chat => vec![(KeyCode::Esc, "Esc", "back")],
            _ if at_chat => vec![
                (KeyCode::Null, "Ctrl-X O", "to the intent"),
                (KeyCode::Esc, "Esc", "back"),
            ],
            _ => vec![(KeyCode::Tab, "Tab", "to the chat")],
        };
        let end = keys(press, usize::MAX);
        let width = area.width.saturating_sub(2) as usize;
        let room = width.saturating_sub(l.width() + end.lines[0].width() + 4);
        if room > 12 && !about.is_empty() {
            l.add(format!("  {}", fit(&clean(about), room)), QUIET);
        }
        let from = width.saturating_sub(end.lines[0].width());
        put(buf, area, &ends(l, end.lines[0].clone(), width), theme);
        let mut keys = Page::default();
        keys.lines.push(Line::default());
        keys.hits = { end.hits.into_iter() }
            .map(|(r, c, w)| (r, c.start + from..c.end + from, w))
            .collect();
        let row = Rect { height: 1, ..area };
        self.hits.extend(keys.draw(buf, row, 0, theme));
        area.y += 1;
        area.height -= 1;
        self.chat_area = area;
        within(&mut t.screen, buf, area)
    }

    // ------------------------------------------------------------ what a click does

    /// Opens a link of the session in view: a review in its chat. The terminal opens nothing else, so
    /// others are copied.
    fn follow_link(&mut self, id: u64) {
        let a = self.attachments().iter().find(|a| a.id == id).cloned();
        let Some(a) = a else { return };
        if a.review.is_none() {
            self.say(format!("Copied {}", a.name));
            return self.out.push(Want::Copy(a.target));
        }
        if let Some(t) = &mut self.talk {
            t.screen.chat.read_sent(a);
        }
        self.at_chat = true;
    }

    pub(super) fn click(&mut self, what: What) {
        if let What::Key(k) = what {
            return self.press(k);
        }
        match &self.entry {
            // It chooses among what was found.
            Some(e) if e.of == Of::Find => {}
            Some(e) if e.editor.is_empty() => self.entry = None,
            _ => {}
        }
        self.sure = None;
        match what {
            What::Key(_) => {}
            What::Row(n) if self.chosen_row() == Some(n) => {
                let of = self.rows[n].id.clone();
                if self.through {
                    self.turn_through();
                } else {
                    self.entry = None;
                    self.open_session(&of);
                }
            }
            What::Row(n) => self.choose_row(n),
            What::Fold(n) => {
                self.choose_row(n);
                if self.through {
                    self.turn_through();
                } else {
                    let folded = self.tree.is_folded(&self.tree.at);
                    self.fold(!folded);
                }
            }
            What::Under(id) => self.open_session(&id),
            What::Waits(n) if self.at == n => self.open_waiting(true),
            What::Waits(n) => self.choose_waiting(n),
            What::Link(id) => self.follow_link(id),
        }
    }

    /// A click on what a key does, which leaves the keys where they went before unless something is to
    /// be typed.
    fn press(&mut self, k: KeyCode) {
        let (view, at_chat) = (self.view, std::mem::take(&mut self.at_chat));
        self.key(KeyEvent::from(k));
        if at_chat && self.view == view && self.entry.is_none() && k != KeyCode::Tab {
            self.at_chat = true;
        }
    }
}
