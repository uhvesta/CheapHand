//! What can be done with what is chosen: the keys at the foot, and the question above them.

use cheaphand_protocol::{Item, Stage, Why, WhyKind};
use cheaphand_view::todo::title_of;
use crossterm::event::KeyCode;

use super::entry::{Entry, Of};
use super::page::{ACCENT, OK, Page, WARN, What, framed};
use super::{Planner, View, is_planned};
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit, width_of, wrap};

/// Most lines of what an agent says in the box above the keys.
const SAID: usize = 4;

/// A key, what it is called there and what it does. Those that are seldom wanted show with `?`.
struct Key {
    code: KeyCode,
    name: &'static str,
    does: String,
    seldom: bool,
}

fn key(code: KeyCode, name: &'static str, does: impl Into<String>) -> Key {
    Key {
        code,
        name,
        does: does.into(),
        seldom: false,
    }
}

fn seldom(code: KeyCode, name: &'static str, does: &str) -> Key {
    Key {
        seldom: true,
        ..key(code, name, does)
    }
}

const fn c(c: char) -> KeyCode {
    KeyCode::Char(c)
}

impl Planner {
    fn keys(&self) -> Vec<Key> {
        let mut out = match self.view {
            View::Shut | View::Chat => Vec::new(),
            View::Inbox => self.inbox_keys(),
            View::Item(_) if self.picks.is_some() => self.proposal_keys(),
            View::Tree | View::Item(_) => {
                let mut out = Vec::new();
                match self.chosen() {
                    Some(i) => self.item_keys(i, &mut out),
                    None if self.view == View::Tree => out.push(key(c('a'), "a", "add")),
                    None => {}
                }
                if self.view == View::Tree && self.tree.is_used() {
                    let run = if self.tree.todo.run { "pause" } else { "run" };
                    out.push(key(c('p'), "p", run));
                    out.push(seldom(c('+'), "+", "more at once"));
                    if self.tree.todo.at_once > 1 {
                        out.push(seldom(c('-'), "-", "fewer at once"));
                    }
                }
                out
            }
        };
        if out.iter().any(|k| k.seldom) {
            let does = if self.all_keys { "fewer" } else { "more" };
            out.push(key(c('?'), "?", does));
        }
        out.push(key(KeyCode::Esc, "esc", "back"));
        out
    }

    fn item_keys(&self, i: &Item, out: &mut Vec<Key>) {
        let t = &self.tree.todo;
        let (over, in_tree) = (i.stage.is_over(), self.view == View::Tree);
        out.push(key(KeyCode::Enter, "enter", "chat"));
        if let Some(why) = i.why.as_ref().filter(|_| i.stage == Stage::NeedsYou) {
            judging_keys(why.kind, out);
        }
        if in_tree {
            out.push(key(c('a'), "a", "add"));
        }
        if over {
            out.push(key(c('r'), "r", "open again"));
        } else if i.draft {
            out.push(key(c('r'), "r", "ready"));
        } else {
            out.push(key(c('d'), "d", "draft"));
        }
        let draft = |i: &u64| t.item(*i).is_some_and(|i| i.draft);
        if !over && t.family(i.id)[1..].iter().any(draft) {
            out.push(seldom(c('R'), "R", "ready with all in it"));
        }
        if !over && in_tree && !is_planned(i) {
            out.push(key(c('i'), "i", "plan"));
        }
        if i.stage == Stage::Working {
            out.push(key(c('s'), "s", "stop"));
        } else if t.may_start(i.id) {
            out.push(seldom(c('s'), "s", "start now"));
        }
        if !over {
            out.push(seldom(c('e'), "e", "done when"));
            out.push(seldom(c('t'), "t", "title"));
        }
        out.push(seldom(c('x'), "x", if over { "delete" } else { "drop" }));
        if in_tree {
            out.push(seldom(KeyCode::Null, "shift-arrows", "move"));
        }
    }

    fn proposal_keys(&self) -> Vec<Key> {
        let Some(p) = &self.picks else {
            return Vec::new();
        };
        let mut out = match p.count() {
            0 => vec![key(KeyCode::Enter, "enter", "take it")],
            n => vec![
                key(KeyCode::Enter, "enter", format!("add {n} as ready")),
                key(c('d'), "d", "add as drafts"),
            ],
        };
        out.push(key(c(' '), "space", "tick"));
        out.push(key(c('e'), "e", "change"));
        out.push(key(c('n'), "n", "not now"));
        out.push(key(KeyCode::Tab, "tab", "chat"));
        out
    }

    fn inbox_keys(&self) -> Vec<Key> {
        let Some(w) = self.waits() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if w.review.is_some() {
            out.push(key(KeyCode::Enter, "enter", "review"));
            out.push(key(c('c'), "c", "chat"));
        } else {
            out.push(key(KeyCode::Enter, "enter", "chat"));
        }
        if w.item != 0 {
            judging_keys(w.why.kind, &mut out);
        } else if !is_asked(w.why.kind) {
            out.push(key(c('y'), "y", "done with it"));
        }
        out
    }

    /// Whether a key at the foot, or a number of the question in view, stands for something.
    pub(super) fn does(&self, code: KeyCode) -> bool {
        if let KeyCode::Char('1'..='9') = code {
            return self.why().is_some_and(|w| is_asked(w.0.kind));
        }
        let same = |k: &Key| {
            k.code == code
                || k.code == c('+') && code == c('=')
                || k.code == KeyCode::Enter && code == c('r') && self.picks.is_some()
        };
        self.keys().iter().any(same)
    }

    /// The keys, in as many lines as they take.
    pub(super) fn foot(&self, width: usize) -> Page {
        let keys = self.entry.as_ref().map_or_else(|| self.keys(), entry_keys);
        let mut out = Page::default();
        let mut l = Line::default();
        for k in keys.iter().filter(|k| self.all_keys || !k.seldom) {
            let wide = width_of(k.name) + 1 + width_of(&k.does);
            if l.width() > 0 && l.width() + 3 + wide > width {
                out.lines.push(std::mem::take(&mut l));
            }
            if l.width() > 0 {
                l.add("   ", TEXT);
            }
            let from = l.width();
            l.add(k.name, ACCENT);
            l.add(format!(" {}", k.does), QUIET);
            out.hits
                .push((out.lines.len(), from..l.width(), What::Key(k.code)));
        }
        out.lines.push(l);
        out
    }

    /// The box with what the chosen item waits for, in the tree and beside its chat.
    pub(super) fn asks(&self, width: usize) -> Option<Page> {
        let i = self.chosen().filter(|i| i.stage == Stage::NeedsYou)?;
        let why = i.why.as_ref()?;
        let look = if matches!(why.kind, WhyKind::SaysDone | WhyKind::AllDone) {
            OK
        } else {
            WARN
        };
        let inner = width.saturating_sub(4).max(1);
        let does = match why.kind {
            WhyKind::Question => " asks",
            WhyKind::Permission => " wants to run",
            WhyKind::SaysDone | WhyKind::Review => " says it's done",
            WhyKind::AllDone => ": all in it is done",
            WhyKind::Stopped => " stopped before it was done",
            WhyKind::Failed => " failed",
        };
        let mut p = Page::default();
        let name = fit(title_of(i), inner.saturating_sub(does.len()));
        let head = format!("{name}{does}");
        let mut l = Line::of(&head, look);
        let text = why.text.trim();
        // A short one stands beside it.
        if !text.contains('\n') && width_of(&head) + width_of(text) < inner {
            l.add(format!(" {text}"), TEXT);
            p.lines.push(l);
        } else {
            p.lines.push(l);
            let mut said = wrap(text, inner, TEXT);
            // What is to be allowed has to be seen.
            let most = if why.kind == WhyKind::Permission {
                2 * SAID
            } else {
                SAID
            };
            if said.len() > most {
                said.truncate(most);
                let last = fit(&said[most - 1].text(), inner - 1);
                said[most - 1] = Line::of(last.trim_end_matches('…').to_owned() + "…", TEXT);
            }
            p.lines.extend(said);
        }
        p.take(choices(why, inner), 0);
        Some(framed(p, width, look))
    }
}

/// The keys while something is typed.
fn entry_keys(e: &Entry) -> Vec<Key> {
    let mut out = Vec::new();
    match e.of {
        Of::Add { by, under } => {
            out.push(key(KeyCode::Enter, "enter", "add"));
            if under {
                out.push(key(KeyCode::BackTab, "shift-tab", "beside it"));
            } else if by != 0 {
                out.push(key(KeyCode::Tab, "tab", "under it"));
            }
        }
        Of::NotYet(_) | Of::Answer { .. } => out.push(key(KeyCode::Enter, "enter", "send")),
        _ => out.push(key(KeyCode::Enter, "enter", "keep")),
    }
    if !e.is_title() {
        out.push(key(KeyCode::Null, "shift-enter", "new line"));
    }
    out.push(key(KeyCode::Esc, "esc", "back"));
    out
}

/// Whether something is waited for that is answered by its number.
pub(super) const fn is_asked(k: WhyKind) -> bool {
    matches!(k, WhyKind::Question | WhyKind::Permission)
}

/// The keys that say whether an item is done.
fn judging_keys(k: WhyKind, out: &mut Vec<Key>) {
    if !is_asked(k) {
        out.push(key(c('y'), "y", "it's done"));
        if k != WhyKind::AllDone {
            out.push(key(c('n'), "n", "not yet"));
        }
    }
}

/// What there is to choose, by number. Those that don't fit on one line have one each.
pub(super) fn choices(why: &Why, width: usize) -> Page {
    let mut all: Vec<(String, &str)> = match why.kind {
        WhyKind::Question => { why.choices.iter() }
            .map(|c| (c.label.clone(), c.about.as_str()))
            .collect(),
        WhyKind::Permission => vec![("allow it once".to_owned(), ""), ("no".to_owned(), "")],
        _ => return Page::default(),
    };
    if why.kind == WhyKind::Question {
        let own = if all.is_empty() {
            "write an answer"
        } else {
            "write something else"
        };
        all.push((own.to_owned(), ""));
    }
    let wide: usize = all.iter().map(|a| width_of(&a.0) + 5).sum();
    let apart = wide > width + 3 || all.iter().any(|a| !a.1.is_empty());
    let mut p = Page::default();
    let mut l = Line::default();
    for (n, (label, about)) in all.iter().take(9).enumerate() {
        let from = l.width();
        l.add((n + 1).to_string(), ACCENT);
        l.add(
            format!(" {}", fit(label, width.saturating_sub(2))),
            Look::of(Ink::Text),
        );
        if !about.is_empty() {
            let room = width.saturating_sub(l.width() + 2);
            l.add(format!("  {}", fit(about, room)), FAINT);
        }
        let press = What::Key(c(char::from(b'1' + n as u8)));
        p.hits.push((p.lines.len(), from..l.width(), press));
        if apart {
            p.lines.push(std::mem::take(&mut l));
        } else {
            l.add("   ", TEXT);
        }
    }
    if !apart {
        p.lines.push(l);
    }
    p
}
