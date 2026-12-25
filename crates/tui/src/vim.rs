//! Vim's keys in the message box, for those who have them in their fingers: insert and normal
//! mode, the usual motions, and `d`, `c` and `y` with them.

use crossterm::event::{KeyCode, KeyEvent};

use crate::editor::Editor;

#[derive(Debug, Default)]
pub(crate) struct Vim {
    /// Keys are commands and not text.
    pub normal: bool,
    count: Option<usize>,
    /// `d`, `c`, `y`, `g` or `r`, which wait for another key.
    pending: Option<char>,
}

/// What became of a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Went {
    /// It is for whoever comes next.
    Past,
    Done,
    /// `j` or `k` at the edge of the message: its neighbour in the history is meant.
    History {
        up: bool,
    },
}

impl Vim {
    pub fn key(&mut self, k: KeyEvent, e: &mut Editor, width: usize) -> Went {
        let commands = self.normal;
        let went = self.act(k, e, width);
        if commands && self.normal && went == Went::Done {
            // There the caret is on a character and never behind the last.
            e.on_a_letter();
        }
        went
    }

    fn act(&mut self, k: KeyEvent, e: &mut Editor, width: usize) -> Went {
        if !self.normal {
            if k.code == KeyCode::Esc {
                self.normal = true;
                e.back_in_line();
                return Went::Done;
            }
            return Went::Past;
        }
        let KeyCode::Char(c) = k.code else {
            let waits = self.pending.take().is_some() | self.count.take().is_some();
            // Escape first gives up what was begun.
            return if waits && k.code == KeyCode::Esc {
                Went::Done
            } else {
                Went::Past
            };
        };
        if let Some(digit) = c.to_digit(10).filter(|d| *d > 0 || self.count.is_some())
            && self.pending != Some('r')
        {
            let so_far = self.count.unwrap_or(0).saturating_mul(10);
            self.count = Some(so_far.saturating_add(digit as usize).min(9999));
            return Went::Done;
        }
        let pending = self.pending.take();
        let n = self.count.take().unwrap_or(1);
        if let Some(p) = pending {
            self.after(p, c, n, e);
            return Went::Done;
        }
        match c {
            'd' | 'c' | 'y' | 'g' | 'r' => {
                self.pending = Some(c);
                self.count = Some(n).filter(|n| *n > 1);
            }
            'i' => self.normal = false,
            'I' => {
                e.first_letter();
                self.normal = false;
            }
            'a' => {
                e.on_in_line();
                self.normal = false;
            }
            'A' => {
                e.end();
                self.normal = false;
            }
            'o' | 'O' => {
                if c == 'o' {
                    e.end();
                    e.insert("\n");
                } else {
                    e.home();
                    e.insert("\n");
                    e.left();
                }
                self.normal = false;
            }
            'x' => (0..n).for_each(|_| e.cut_letter()),
            'X' => (0..n).for_each(|_| e.backspace()),
            'D' => e.cut_line_end(),
            'C' => {
                e.cut_line_end();
                self.normal = false;
            }
            's' => {
                (0..n).for_each(|_| e.cut_letter());
                self.normal = false;
            }
            'S' => self.after('c', 'c', 1, e),
            'p' => {
                if !e.is_whole_lines() {
                    e.on_in_line();
                }
                self.put(true, n, e);
            }
            'P' => self.put(false, n, e),
            'u' => (0..n).for_each(|_| e.undo()),
            'G' => e.go_to_end(),
            'j' | 'k' => {
                for i in 0..n {
                    if !e.vertical(c == 'k', width) {
                        return if i == 0 {
                            Went::History { up: c == 'k' }
                        } else {
                            Went::Done
                        };
                    }
                }
            }
            _ => {
                if let Some(to) = e.motion(c, n) {
                    e.go(to);
                } else {
                    return if c == '/' && e.is_empty() {
                        // Slash commands are typed as ever.
                        self.normal = false;
                        Went::Past
                    } else {
                        Went::Done
                    };
                }
            }
        }
        Went::Done
    }

    fn put(&self, below: bool, n: usize, e: &mut Editor) {
        (0..n).for_each(|_| e.put(below));
        if !e.is_whole_lines() {
            e.back_in_line();
        }
    }

    /// The second key of a command.
    fn after(&mut self, first: char, c: char, n: usize, e: &mut Editor) {
        match first {
            'g' if c == 'g' => e.go(0),
            'g' => {}
            'r' => e.replace(c, n),
            _ if first == c => {
                e.take_lines(n, first != 'y');
                if first == 'c' {
                    e.open_line();
                    self.normal = false;
                }
            }
            _ => {
                // `cw` leaves the blank after the word, as `ce` does.
                let m = if first == 'c' && c == 'w' { 'e' } else { c };
                let Some(to) = e.motion(m, n) else { return };
                let to = if m == 'e' { e.past(to) } else { to };
                e.take(to, first != 'y');
                if first == 'c' {
                    self.normal = false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    /// Types `keys` with `|` as Escape into `text`, whose caret is at its end, and gives the text
    /// with a `|` where the caret is.
    fn after(text: &str, keys: &str) -> String {
        let (mut e, mut v) = (Editor::default(), Vim::default());
        e.insert(text);
        for c in keys.chars() {
            let code = if c == '|' {
                KeyCode::Esc
            } else {
                KeyCode::Char(c)
            };
            let k = KeyEvent::new(code, KeyModifiers::NONE);
            if v.key(k, &mut e, 40) == Went::Past && c != '|' {
                e.insert(&c.to_string());
            }
        }
        let (a, b) = e.text().split_at(e.caret());
        format!("{a}|{b}")
    }

    #[test]
    fn it_does_what_vim_does() {
        for (text, keys, want) in [
            ("one two", "|bix", "one x|two"),
            ("one two", "|0dwx", "|wo"),
            ("one two three", "|02dw", "|three"),
            ("one two", "|0cwsix", "six| two"),
            ("one two", "|0dex", "|two"),
            ("one two", "|0wD", "one| "),
            ("one two", "|dd", "|"),
            ("a\nb\nc", "|kddp", "a\nc\n|b"),
            ("a\nb\nc", "|ggyyGp", "a\nb\nc\n|a"),
            ("a\nb", "|ccx", "a\nx|"),
            ("a\nb", "|ggOx", "x|\na\nb"),
            ("a\nb", "|ggox", "a\nx|\nb"),
            ("one", "|0rx", "|xne"),
            ("one", "|03rx", "|xxx"),
            ("one", "|04rx", "|one"),
            ("one two", "|0xxu", "|ne two"),
            ("one two", "|0ywP", "one| one two"),
            ("one", "|0xp", "n|oe"),
            ("  one", "|Ix", "  x|one"),
            ("one", "|0ax", "ox|ne"),
            ("one", "|0Ax", "onex|"),
            ("", "|x3dwdduP", "|\n"),
            ("one", "|0d|x", "|ne"),
            ("ab", "|$x", "|a"),
        ] {
            assert_eq!(after(text, keys), want, "{text:?} {keys}");
        }
        // Any keys at all leave the caret in the text.
        let keys: Vec<char> = "|xXdcygrwbe$0^hljkGpPuDCSsiaIAoO3é\n".chars().collect();
        let mut seed = 7usize;
        for _ in 0..300 {
            let s: String = (0..40)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    keys[(seed >> 33) % keys.len()]
                })
                .collect();
            after("fn  é👩‍💻 main()\n\n  x.y", &s);
        }
    }
}
