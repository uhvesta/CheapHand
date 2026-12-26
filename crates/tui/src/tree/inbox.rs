//! What waits for the user, from the tree and from any session.

use cheaphand_protocol::{Waiting, WhyKind};
use cheaphand_view::intents::{path_of, why_line};
use cheaphand_view::{clean, plain_command};
use crossterm::event::KeyCode;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};

use super::Planner;
use super::foot::{choices, is_asked};
use super::intent::named;
use super::page::{ACCENT, OK, Page, WARN, What, begin, listed};
use crate::both::put;
use crate::line::{FAINT, Ink, Line, Look, QUIET, RULE, TEXT, fit, width_of, wrap};
use crate::markdown::markdown;
use crate::theme::Theme;

const BAD: Look = Look::of(Ink::Danger);

/// The sign of what waits, and what it is.
fn kind(w: &Waiting) -> (&'static str, &'static str, Look) {
    match w.why.kind {
        _ if w.review.is_some() => ("±", "review", ACCENT),
        WhyKind::Review => ("±", "review", ACCENT),
        WhyKind::Question => ("?", "question", WARN),
        WhyKind::Permission => ("?", "permission", WARN),
        WhyKind::SaysDone => ("✓", "says it's done", OK),
        WhyKind::AllDone => ("✓", "all under it is done", OK),
        WhyKind::Stopped => ("!", "stopped", WARN),
        WhyKind::Failed => ("!", "failed", BAD),
    }
}

fn title(w: &Waiting) -> String {
    match w.why.kind {
        _ if !is_asked(w.why.kind) && !w.title.is_empty() => clean(&w.title).into_owned(),
        _ if !is_asked(w.why.kind) && !w.chat.is_empty() => clean(&w.chat).into_owned(),
        _ => why_line(&w.why),
    }
}

fn row(w: &Waiting, on: bool, width: usize) -> Line {
    let (sign, word, look) = kind(w);
    let mut l = Line::of(format!("{sign} "), look);
    // What it is stands behind the title, which has the most of the line.
    let left = width.saturating_sub(6);
    let title = fit(
        &title(w),
        left.saturating_sub(width_of(word).min(left / 3) + 2),
    );
    let room = left.saturating_sub(width_of(&title) + 2);
    l.add(title, if on { ACCENT.bold() } else { TEXT });
    l.add(format!("  {}", fit(word, room)), look);
    listed(l, on)
}

/// A line such as `What: a coupon comes off once`, as its name and its text.
fn labelled(l: &str) -> Option<(&str, &str)> {
    let l = l.trim_start_matches(['-', '*', '#', ' ']);
    let (name, text) = l.split_once(':')?;
    let text = text.trim_start_matches('*').trim();
    let first = name.starts_with(|c: char| c.is_uppercase());
    let short = name.len() < 11 && name.chars().all(|c| c.is_alphabetic() || c == ' ');
    (first && short && !text.is_empty()).then_some((name, text))
}

/// The description of a review, with the names of its parts beside them.
fn body(text: &str, width: usize) -> Page {
    let mut out = Page::default();
    let mut rest = String::new();
    let mut code = false;
    let flush = |rest: &mut String, out: &mut Page| {
        if !rest.trim().is_empty() {
            out.lines.extend(markdown(rest, width));
        }
        rest.clear();
    };
    for l in text.lines() {
        code ^= l.trim_start().starts_with("```");
        match labelled(l).filter(|_| !code) {
            Some((name, text)) => {
                flush(&mut rest, &mut out);
                named(&mut out, name, width, |w| Page {
                    lines: markdown(text, w),
                    ..Page::default()
                });
            }
            None => {
                rest.push_str(l);
                rest.push('\n');
            }
        }
    }
    flush(&mut rest, &mut out);
    out
}

impl Planner {
    /// What there is to know of the chosen one before it is opened.
    fn about_waiting(&self, w: &Waiting, width: usize) -> Page {
        let mut p = Page::default();
        let review = w.review.as_ref().and_then(|a| a.review.as_deref());
        let mut lines = wrap(&head(w), width, TEXT.bold());
        if let (Some(r), Some(l)) = (review, lines.last_mut()) {
            l.add(format!("  +{}", r.add), OK);
            l.add(format!(" −{}", r.del), BAD);
        }
        p.lines.extend(lines);
        let mut path = path_of(&self.tree.all, w);
        path.retain(|p| !p.is_empty());
        let path = clean(&path.join(" › ")).into_owned();
        p.lines.push(Line::of(fit(&path, width), QUIET));
        let text = match review {
            Some(r) if !r.body.is_empty() => r.body.as_str(),
            _ if is_asked(w.why.kind) => "",
            _ => w.why.text.as_str(),
        };
        if !text.trim().is_empty() {
            p.lines.push(Line::default());
            if w.why.kind == WhyKind::Failed {
                // Nobody wrote it as Markdown, and its lines are apart for a reason.
                p.lines.extend(wrap(text.trim(), width, TEXT));
            } else {
                p.take(body(text, width), 0);
            }
        }
        if w.why.kind == WhyKind::Permission {
            p.lines.push(Line::default());
            let text = plain_command(w.why.text.trim());
            let lines = wrap(&text, width.saturating_sub(2), TEXT);
            let lines = lines.into_iter().map(|l| l.after("│ ", FAINT));
            p.lines.extend(lines);
        }
        if is_asked(w.why.kind) {
            p.lines.push(Line::default());
            p.take(choices(&w.why, width), 0);
        }
        p
    }

    pub(super) fn draw_inbox(
        &mut self,
        buf: &mut Buffer,
        area: Rect,
        theme: &Theme,
    ) -> Option<Position> {
        let width = area.width as usize;
        let inner = |r: Rect| Rect::new(r.x + 2, r.y, r.width - 4, r.height);
        let mut head = Line::of("Inbox", TEXT.bold());
        let count = self.waiting();
        if count > 0 {
            head.add(format!("  {}", wait_line(count)), QUIET);
        }
        let (mid, caret) = self.frame(buf, area, theme, &head);
        let Some(w) = self.waits().cloned() else {
            let text = if self.tree.known {
                "Nothing waits for you."
            } else {
                "Asking for it…"
            };
            put(buf, inner(mid), &Line::of(text, QUIET), theme);
            return caret;
        };
        let mut list = Page::default();
        for (n, w) in self.tree.all.inbox.iter().enumerate() {
            list.add(row(w, n == self.at, width), What::Waits(n));
        }
        // What is chosen is told of below, in at least half of what there is.
        let most = if mid.height < 6 {
            mid.height
        } else {
            mid.height / 2
        };
        let shown = (count as u16).min(most);
        self.from = begin(self.from, Some(self.at), count, shown as usize);
        let top = Rect::new(mid.x, mid.y, mid.width, shown);
        self.hits.extend(list.draw(buf, top, self.from, theme));
        self.cut = mid.height < shown + 4;
        if self.cut {
            return caret;
        }
        let y = mid.y + shown + 1;
        let rule = Line::of("─".repeat(width), RULE);
        put(buf, Rect::new(mid.x, y, mid.width, 1), &rule, theme);
        let rest = Rect::new(mid.x, y + 2, mid.width, mid.bottom().saturating_sub(y + 2));
        let rest = inner(rest);
        let page = self.about_waiting(&w, rest.width as usize);
        let mut shown = rest;
        // What is to be allowed is never cut without a word on it.
        let more = self.down.saturating_add(rest.height as usize) < page.len();
        if more && is_asked(w.why.kind) {
            shown.height -= 1;
            let mut l = Line::of("PgDn", ACCENT.bold());
            l.add(" shows the rest", QUIET);
            let mut more = Page::default();
            more.add(l, What::Key(KeyCode::PageDown));
            let last = Rect::new(rest.x, shown.bottom(), rest.width, 1);
            self.hits.extend(more.draw(buf, last, 0, theme));
        }
        self.room = shown.height as usize;
        self.down = begin(self.down, None, page.len(), self.room);
        self.cut = self.down + self.room < page.len();
        self.hits.extend(page.draw(buf, shown, self.down, theme));
        caret
    }
}

/// What it is about: the title, or all of a question.
fn head(w: &Waiting) -> String {
    match w.why.kind {
        WhyKind::Question if !w.why.text.trim().is_empty() => w.why.text.trim().to_owned(),
        WhyKind::Permission => "May it run this?".to_owned(),
        _ => title(w),
    }
}

/// `3 wait for you`.
pub(crate) fn wait_line(n: usize) -> String {
    let word = if n == 1 { "waits" } else { "wait" };
    format!("{n} {word} for you")
}
