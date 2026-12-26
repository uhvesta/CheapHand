//! A pasted text that is looked at before it is sent.

use cheaphand_text::{Paste, plural};
use cheaphand_view::{Painted, Token, clean, guess};
use unicode_segmentation::UnicodeSegmentation;

use crate::line::{FAINT, Ink, Line, Look, PILL, QUIET, TEXT, width_of};
use crate::select::{Hit, Target};

/// Most rows of it.
const ROWS: usize = 14;

/// Its rows at the width it was drawn at last, and which are in view.
#[derive(Debug, Default)]
pub(crate) struct Peek {
    word: String,
    width: usize,
    rows: Vec<(usize, usize)>,
    colors: Painted,
    from: usize,
    pub room: usize,
}

/// Where each row begins and ends that is at most `width` columns wide.
fn rows(text: &str, width: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for l in text.split('\n') {
        let line = l.strip_suffix('\r').unwrap_or(l);
        let (mut from, mut col) = (0, 0);
        if width_of(line) > width {
            for (i, g) in line.grapheme_indices(true) {
                let w = width_of(g);
                if col + w > width && i > from {
                    out.push((at + from, at + i));
                    (from, col) = (i, 0);
                }
                col += w;
            }
        }
        out.push((at + from, at + line.len()));
        at += l.len() + 1;
    }
    // The end of the last line begins none.
    if out.len() > 1 && text.ends_with('\n') {
        out.pop();
    }
    out
}

impl Peek {
    pub fn scroll(&mut self, by: usize, back: bool) {
        let last = self.rows.len().saturating_sub(self.room);
        self.from = if back {
            self.from.saturating_sub(by)
        } else {
            self.from.saturating_add(by).min(last)
        };
    }

    /// What is from `a` to `b`, in its colors.
    fn row(&self, text: &str, a: usize, b: usize) -> Line {
        let mut l = Line::default();
        for (token, at) in self.colors.within(a..b) {
            let look = match token {
                Token::Plain => QUIET,
                t => Look::of(Ink::Code(t)),
            };
            l.add(clean(&text[at]), look);
        }
        l
    }

    pub fn draw(&mut self, p: &Paste, width: usize, room: usize) -> (Vec<Line>, Vec<Hit>) {
        let inner = width.saturating_sub(4).max(1);
        if self.word != p.word || self.width != inner {
            if self.word != p.word {
                self.from = 0;
                self.colors = Painted::new(guess(&p.text), &p.text);
            }
            self.rows = rows(&p.text, inner);
            self.width = inner;
            p.word.clone_into(&mut self.word);
        }
        self.room = room.saturating_sub(2).clamp(1, ROWS).min(self.rows.len());
        self.scroll(0, false);
        let mut head = Line::of(format!("[{}]", p.label()), PILL);
        if self.rows.len() > self.room {
            let (from, to) = (self.from + 1, self.from + self.room);
            let all = plural(self.rows.len(), "row");
            head.add(
                format!("  {from} to {to} of {all}, Up and Down scroll"),
                FAINT,
            );
        }
        let mut out = vec![head.after("  ", TEXT)];
        for (a, b) in &self.rows[self.from..self.from + self.room] {
            out.push(self.row(&p.text, *a, *b).after("  │ ", FAINT));
        }
        let mut keys = Line::default().after("  ", TEXT);
        let mut hits = Vec::new();
        for (key, does, what) in [
            (
                "Enter",
                if p.is_picture() {
                    "writes its path"
                } else {
                    "puts it in the message"
                },
                Target::PutIn,
            ),
            ("Delete", "takes it out", Target::TakeOut),
            ("Esc", "closes it", Target::Close),
        ] {
            let from = keys.width();
            if from + key.len() + does.len() + 1 > width {
                break;
            }
            keys.add(key, Look::of(Ink::Accent));
            keys.add(format!(" {does}"), FAINT);
            hits.push(Hit::new(out.len(), from..keys.width(), what));
            keys.add("   ", FAINT);
        }
        out.push(keys);
        (out, hits)
    }
}
