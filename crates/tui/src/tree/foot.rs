//! What can be done with what is chosen: the keys at the foot, and the question above them.

use cheaphand_protocol::{Intent, Stage, Why, WhyKind};
use cheaphand_text::one_line;
use cheaphand_view::intents::title_of;
use cheaphand_view::{clean, plain_command};
use crossterm::event::KeyCode;

use super::entry::{Entry, Of};
use super::page::{ACCENT, OK, Page, WARN, What, barred, keys};
use super::{Planner, View};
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
            View::Tree => self.tree_keys(),
            View::Intent => {
                let mut out = Vec::new();
                if let Some(i) = self.chosen_intent() {
                    out.push(key(KeyCode::Tab, "Tab", "chat"));
                    self.intent_keys(i, &mut out);
                    out.push(key(c('a'), "a", "new one under it"));
                    if self.own_prompt(&self.of).is_some() {
                        out.push(key(c('o'), "o", "its instructions"));
                    }
                    out.push(seldom(c('x'), "x", "archive"));
                }
                out
            }
        };
        if out.iter().any(|k| k.seldom) {
            let does = if self.all_keys { "fewer" } else { "more" };
            out.push(key(c('?'), "?", does));
        }
        let back = if self.behind() == View::Shut {
            "closes"
        } else {
            "back"
        };
        out.push(key(KeyCode::Esc, "Esc", back));
        out
    }

    fn tree_keys(&self) -> Vec<Key> {
        let mut out = Vec::new();
        if self.through {
            out.push(key(KeyCode::Enter, "Enter", "shows them"));
        } else if let Some(i) = self.chosen() {
            out.push(key(KeyCode::Enter, "Enter", "opens it"));
            if !i.plain {
                self.intent_keys(i, &mut out);
            } else if self.helps() {
                out.push(key(c('x'), "x", "stops it"));
            }
            if self.own_prompt(&i.id).is_some() {
                out.push(key(c('o'), "o", "its instructions"));
            }
        }
        out.push(key(c('a'), "a", "new"));
        if self.tree.is_used() {
            let run = if self.tree.all.run { "pause" } else { "run" };
            out.push(key(c('p'), "p", run));
        }
        if self.tree.all.can_undo(&self.tree.at) && !self.through {
            out.push(key(c('u'), "u", "take back the drafts"));
        }
        if !self.rows.is_empty() {
            out.push(key(c('/'), "/", "find"));
        }
        if self.waiting() > 0 {
            out.push(key(c('i'), "i", "inbox"));
        }
        if self.tree.is_used() {
            out.push(seldom(c('+'), "+", "more at once"));
            if self.tree.all.at_once > 1 {
                out.push(seldom(c('-'), "-", "fewer at once"));
            }
        }
        if let Some(i) = self.chosen() {
            if !i.plain {
                out.push(seldom(KeyCode::Null, "Shift-arrows", "move it"));
            }
            if !self.helps() {
                out.push(seldom(c('x'), "x", "archive"));
            }
        }
        out
    }

    /// What can be done with an intent.
    fn intent_keys(&self, i: &Intent, out: &mut Vec<Key>) {
        let t = &self.tree.all;
        let done = i.stage == Stage::Done;
        if let Some(why) = i.why.as_ref().filter(|_| i.stage == Stage::NeedsYou) {
            judging_keys(why.kind, out);
        }
        if done {
            out.push(key(c('r'), "r", "open again"));
        } else if i.draft {
            out.push(key(c('r'), "r", "ready"));
        } else {
            out.push(key(c('d'), "d", "draft"));
        }
        if i.stage == Stage::Working {
            out.push(key(c('s'), "s", "stop"));
        } else if t.may_start(&i.id) {
            out.push(key(c('s'), "s", "start now"));
        }
        if !done {
            out.push(key(c('e'), "e", "edit"));
            let draft = |i: &String| t.of(i).is_some_and(|i| i.draft && !i.text.is_empty());
            if t.family(&i.id)[1..].iter().any(draft) {
                out.push(seldom(c('R'), "R", "ready with all under it"));
            }
            out.push(seldom(c('t'), "t", "title"));
        }
    }

    fn inbox_keys(&self) -> Vec<Key> {
        let Some(w) = self.waits() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if w.review.is_some() {
            out.push(key(KeyCode::Enter, "Enter", "review"));
            out.push(key(c('c'), "c", "chat"));
        } else {
            out.push(key(KeyCode::Enter, "Enter", "chat"));
        }
        if self.chosen_intent().is_some() {
            judging_keys(w.why.kind, &mut out);
        } else if !is_asked(w.why.kind) {
            out.push(key(c('y'), "y", "done with it"));
        }
        out
    }

    /// The one thing that is most likely done next with an intent, which stands at its head.
    pub(super) fn first_key(&self) -> Option<(KeyCode, &'static str)> {
        let i = self.chosen_intent()?;
        let why = i.why.as_ref().map(|w| w.kind);
        match i.stage {
            Stage::Open if i.draft && !i.text.is_empty() => Some((c('r'), "Ready")),
            Stage::Open if self.tree.all.may_start(&i.id) => Some((c('s'), "Start")),
            Stage::Working => Some((c('s'), "Stop")),
            Stage::NeedsYou if why.is_some_and(broke_off) => Some((c('s'), "Go on")),
            Stage::NeedsYou if why.is_some_and(|w| !is_asked(w)) => {
                Some((c('y'), "Yes, it's done"))
            }
            _ => None,
        }
    }

    /// Whether a key at the foot, or a number of the question in view, stands for something.
    pub(super) fn does(&self, code: KeyCode) -> bool {
        if let KeyCode::Char('1'..='9') = code {
            return self.why().is_some_and(|w| is_asked(w.0.kind));
        }
        let same = |k: &Key| {
            k.code == code
                || k.code == c('+') && code == c('=')
                || self.view == View::Intent && k.code == KeyCode::Tab && code == KeyCode::Enter
        };
        self.keys().iter().any(same)
    }

    /// The keys, in as many lines as they take.
    pub(super) fn foot(&self, width: usize) -> Page {
        if self.at_chat && self.entry.is_none() {
            // They would go to the chat.
            return Page::default();
        }
        let all = self.entry.as_ref().map_or_else(|| self.keys(), entry_keys);
        let shown = all.iter().filter(|k| self.all_keys || !k.seldom);
        keys(shown.map(|k| (k.code, k.name, k.does.as_str())), width)
    }

    /// The box with what the chosen intent waits for, in the tree and beside its chat.
    pub(super) fn asks(&mut self, width: usize) -> Option<Page> {
        let mut cut = false;
        let page = self.asked_page(width, &mut cut);
        self.cut = cut;
        page
    }

    fn asked_page(&self, width: usize, cut: &mut bool) -> Option<Page> {
        let i = self.chosen()?;
        let (why, _) = self.why()?;
        let look = if matches!(why.kind, WhyKind::SaysDone | WhyKind::AllDone) {
            OK
        } else {
            WARN
        };
        let inner = width.saturating_sub(3).max(1);
        let does = match why.kind {
            WhyKind::Question => " asks",
            WhyKind::Permission => " wants to run",
            WhyKind::SaysDone | WhyKind::Review => " says it's done",
            WhyKind::AllDone => ": all under it is done. Is it?",
            WhyKind::Stopped => " stopped before it was done",
            WhyKind::Failed => " failed",
        };
        let mut p = Page::default();
        let name = fit(title_of(i), inner.saturating_sub(does.len()));
        let head = format!("{name}{does}");
        let mut l = Line::of(&head, look.bold());
        let text = match why.kind {
            WhyKind::Permission => plain_command(why.text.trim()),
            // A block of code is for the chat.
            _ => clean(why.text.split("```").next().unwrap_or_default().trim()),
        };
        let text = &*text;
        // A short one stands beside it.
        if !text.contains('\n') && width_of(&head) + width_of(text) < inner {
            l.add(format!("  {text}"), TEXT);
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
            *cut = said.len() > most;
            if *cut {
                said.truncate(most);
                let last = fit(&said[most - 1].text(), inner - 1);
                said[most - 1] = Line::of(last.trim_end_matches('…').to_owned() + "…", TEXT);
            }
            p.lines.extend(said);
        }
        if *cut && why.kind == WhyKind::Permission {
            let mut l = Line::of("Enter", ACCENT.bold());
            l.add(" shows all of it", QUIET);
            p.add(l, What::Key(KeyCode::Enter));
        } else {
            p.take(choices(why, inner), 0);
        }
        Some(barred(p, look))
    }
}

/// The keys while something is typed.
fn entry_keys(e: &Entry) -> Vec<Key> {
    let mut out = Vec::new();
    match &e.of {
        Of::Add { by, under } => {
            out.push(key(KeyCode::Enter, "Enter", "adds it"));
            if *under {
                out.push(key(KeyCode::BackTab, "Shift-Tab", "beside it"));
            } else if !by.is_empty() {
                out.push(key(KeyCode::Tab, "Tab", "under it"));
            }
        }
        Of::Find => {
            out.push(key(KeyCode::Enter, "Enter", "opens it"));
            out.push(key(KeyCode::Esc, "Esc", "shows all again"));
            return out;
        }
        Of::NotYet(_) | Of::Answer { .. } => out.push(key(KeyCode::Enter, "Enter", "sends it")),
        _ => out.push(key(KeyCode::Enter, "Enter", "keeps it")),
    }
    if !e.is_title() {
        out.push(key(KeyCode::Null, "Shift-Enter", "new line"));
    }
    out.push(key(KeyCode::Esc, "Esc", "leaves it"));
    out
}

/// Whether something is waited for that is answered by its number.
pub(super) const fn is_asked(k: WhyKind) -> bool {
    matches!(k, WhyKind::Question | WhyKind::Permission)
}

/// Whether its agent ended before the work did.
const fn broke_off(k: WhyKind) -> bool {
    matches!(k, WhyKind::Stopped | WhyKind::Failed)
}

/// The keys that say whether an intent is done.
fn judging_keys(k: WhyKind, out: &mut Vec<Key>) {
    if broke_off(k) {
        out.push(key(c('s'), "s", "go on"));
    }
    if !is_asked(k) {
        out.push(key(c('y'), "y", "yes, it's done"));
        if k != WhyKind::AllDone && !broke_off(k) {
            out.push(key(c('n'), "n", "not yet"));
        }
    }
}

/// What there is to choose, by number. Those that don't fit on one line have one each.
pub(super) fn choices(why: &Why, width: usize) -> Page {
    let mut all: Vec<(String, &str)> = match why.kind {
        WhyKind::Question => { why.choices.iter() }
            .map(|c| (plain_command(&c.label).replace('\n', "↵"), c.about.as_str()))
            .collect(),
        WhyKind::Permission => vec![("Allow it once".to_owned(), ""), ("No".to_owned(), "")],
        _ => return Page::default(),
    };
    if why.kind == WhyKind::Question {
        let own = if all.is_empty() {
            "Write an answer"
        } else {
            "Something else"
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
            l.add(format!("  {}", fit(&one_line(&clean(about)), room)), FAINT);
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
