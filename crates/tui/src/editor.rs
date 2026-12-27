//! The message box: a text with a caret, and the keys that change it.

use std::ops::Range;

use cheaphand_view::Shell;
use unicode_segmentation::UnicodeSegmentation;

use crate::line::{Join, Line, PILL, TEXT, width_of};

/// Most states that can be taken back, and most bytes that these take.
const MOST_UNDO: usize = 200;
const MOST_KEPT: usize = 32 << 20;
/// The rows around the caret that are laid out: more than any window shows of the box.
const NEAR: usize = 200;

#[derive(Debug, Default, Clone)]
pub(crate) struct Editor {
    text: String,
    /// A `!` or `!!` in front of the text is the mode of the box: it isn't shown, and the caret
    /// stays behind it.
    pub has_modes: bool,
    /// The byte before which typing goes.
    caret: usize,
    /// What Ctrl-K, Ctrl-U or Ctrl-W took away last.
    cut: String,
    undo: Vec<(String, usize)>,
    /// The last change was a letter, so the next one belongs to it.
    typing: bool,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The byte where the text begins that shows.
    fn begin(&self) -> usize {
        let shell = Shell::of(&self.text).filter(|_| self.has_modes);
        shell.map_or(0, |s| s.begins)
    }

    /// Whether nothing shows.
    pub fn is_blank(&self) -> bool {
        self.begin() == self.text.len()
    }

    /// Whether marks in front of the text are the mode of the box.
    pub fn take_modes(&mut self, has: bool) {
        self.has_modes = has;
        self.caret = self.caret.max(self.begin());
    }

    pub fn set(&mut self, text: &str) {
        self.remember();
        text.clone_into(&mut self.text);
        self.caret = text.len();
    }

    /// What the box holds in place of what a change left there, which broke something that goes as
    /// one. It is taken back together with that change.
    pub fn mend(&mut self, text: String, caret: usize) {
        // What was cut is all that is gone.
        if let Some((old, _)) = self.undo.last()
            && !self.cut.is_empty()
            && text != self.text
        {
            let behind = text.len() - caret;
            let gone = old.get(caret..old.len().saturating_sub(behind));
            if let Some(gone) = gone.filter(|g| g.contains(&self.cut)) {
                gone.clone_into(&mut self.cut);
            }
        }
        self.hold(text, caret);
    }

    fn hold(&mut self, text: String, caret: usize) {
        self.text = text;
        self.caret = caret.max(self.begin());
    }

    /// Puts `text` in the place of a part.
    pub fn put_at(&mut self, at: Range<usize>, text: &str) {
        self.remember();
        let caret = at.start + text.len();
        self.text.replace_range(at, text);
        self.caret = caret.max(self.begin());
    }

    fn remember(&mut self) {
        self.typing = false;
        if self.undo.last().is_none_or(|(t, _)| *t != self.text) {
            self.undo.push((self.text.clone(), self.caret));
            let mut kept = 0;
            let fits = self.undo.iter().rev().take(MOST_UNDO).take_while(|(t, _)| {
                kept += t.len();
                kept <= MOST_KEPT
            });
            let fits = fits.count().max(1);
            self.undo.drain(..self.undo.len() - fits);
        }
    }

    pub fn undo(&mut self) {
        self.typing = false;
        while let Some((text, caret)) = self.undo.pop() {
            if text != self.text {
                return self.hold(text, caret);
            }
        }
    }

    pub fn insert(&mut self, s: &str) {
        // Letters are taken back a word at a time.
        let letter = s.chars().count() == 1 && !s.starts_with(char::is_whitespace);
        if !(letter && self.typing) {
            self.remember();
        }
        let begin = self.begin();
        self.text.insert_str(self.caret, s);
        self.caret = (self.caret + s.len()).max(self.begin());
        // The mode is taken back by itself.
        self.typing = letter && self.begin() == begin;
    }

    fn remove(&mut self, from: usize, to: usize) -> String {
        if from >= to {
            return String::new();
        }
        self.remember();
        let gone = self.text.drain(from..to).collect();
        self.caret = from.max(self.begin());
        gone
    }

    fn before(&self) -> usize {
        let last = self.text[self.begin()..self.caret]
            .graphemes(true)
            .next_back();
        self.caret - last.map_or(0, str::len)
    }

    /// At the begin of a command it takes a `!` away, and so leaves the mode.
    fn leaves_mode(&mut self) -> bool {
        let begin = self.begin();
        let leaves = begin > 0 && self.caret == begin;
        if leaves {
            self.remove(begin - 1, begin);
        }
        leaves
    }

    fn after(&self) -> usize {
        let next = self.text[self.caret..].graphemes(true).next();
        self.caret + next.map_or(0, str::len)
    }

    fn word_before(&self) -> usize {
        let head = &self.text[..self.caret];
        let head = head.trim_end_matches(|c: char| !c.is_alphanumeric());
        let word = head.trim_end_matches(char::is_alphanumeric).len();
        word.max(self.begin())
    }

    fn word_after(&self) -> usize {
        let rest = &self.text[self.caret..];
        let rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
        self.text.len() - rest.trim_start_matches(char::is_alphanumeric).len()
    }

    fn line_start(&self) -> usize {
        let line = self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1);
        line.max(self.begin())
    }

    fn line_end(&self) -> usize {
        let rest = &self.text[self.caret..];
        rest.find('\n').map_or(self.text.len(), |i| self.caret + i)
    }

    pub fn backspace(&mut self) {
        if !self.leaves_mode() {
            self.remove(self.before(), self.caret);
        }
    }

    pub fn delete(&mut self) {
        let to = self.after();
        self.remove(self.caret, to);
    }

    pub fn left(&mut self) {
        self.move_to(self.before());
    }

    pub fn right(&mut self) {
        self.move_to(self.after());
    }

    pub fn word_left(&mut self) {
        self.move_to(self.word_before());
    }

    pub fn word_right(&mut self) {
        self.move_to(self.word_after());
    }

    pub fn home(&mut self) {
        self.move_to(self.line_start());
    }

    pub fn end(&mut self) {
        self.move_to(self.line_end());
    }

    // ------------------------------------------------------------ what Vim's keys need

    /// One character back, but not out of the line.
    pub fn back_in_line(&mut self) {
        if self.caret > self.line_start() {
            self.left();
        }
    }

    pub fn on_a_letter(&mut self) {
        if self.caret == self.line_end() && self.caret > self.line_start() {
            self.caret = self.before();
        }
    }

    pub fn on_in_line(&mut self) {
        if self.caret < self.line_end() {
            self.right();
        }
    }

    pub fn first_letter(&mut self) {
        let from = self.line_start();
        let line = &self.text[from..self.line_end()];
        self.move_to(from + line.len() - line.trim_start().len());
    }

    pub fn go_to_end(&mut self) {
        self.move_to(self.text.len());
    }

    pub fn go(&mut self, to: usize) {
        self.move_to(to);
    }

    /// The end of the character at `at`.
    pub fn past(&self, at: usize) -> usize {
        at + self.text[at..].graphemes(true).next().map_or(0, str::len)
    }

    /// Where `n` times the motion `c` leads.
    pub fn motion(&self, c: char, n: usize) -> Option<usize> {
        let kind = |g: &str| {
            if g.starts_with(char::is_whitespace) {
                0
            } else if g.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
                1
            } else {
                2
            }
        };
        let all: Vec<_> = self.text.grapheme_indices(true).collect();
        let kind_at = |i: usize| all.get(i).map_or(0, |(_, g)| kind(g));
        let mut at = all.partition_point(|(i, _)| *i < self.caret);
        let start = all.partition_point(|(i, _)| *i < self.line_start());
        let end = all.partition_point(|(i, _)| *i < self.line_end());
        for _ in 0..n {
            match c {
                'h' => at = at.saturating_sub(1).max(start),
                'l' | ' ' => at = (at + 1).min(end),
                '0' => at = start,
                '^' => at = (start..end).find(|i| kind_at(*i) != 0).unwrap_or(end),
                '$' => at = end,
                'w' => {
                    let k = kind_at(at);
                    while at < all.len() && k != 0 && kind_at(at) == k {
                        at += 1;
                    }
                    while at < all.len() && kind_at(at) == 0 {
                        at += 1;
                    }
                }
                'b' => {
                    while at > 0 && kind_at(at - 1) == 0 {
                        at -= 1;
                    }
                    let k = kind_at(at.saturating_sub(1));
                    while at > 0 && kind_at(at - 1) == k {
                        at -= 1;
                    }
                }
                'e' => {
                    let mut i = at + 1;
                    while i < all.len() && kind_at(i) == 0 {
                        i += 1;
                    }
                    while i + 1 < all.len() && kind_at(i + 1) == kind_at(i) {
                        i += 1;
                    }
                    at = i.min(all.len().saturating_sub(1));
                }
                _ => return None,
            }
        }
        let to = all.get(at).map_or(self.text.len(), |(i, _)| *i);
        Some(to.max(self.begin()))
    }

    /// Keeps what is between the caret and `to`, and with `away` takes it out.
    pub fn take(&mut self, to: usize, away: bool) {
        let (a, b) = (self.caret.min(to), self.caret.max(to));
        if away {
            self.cut = self.remove(a, b);
        } else {
            self.text[a..b].clone_into(&mut self.cut);
            self.move_to(a);
        }
    }

    pub fn cut_letter(&mut self) {
        if self.caret < self.line_end() {
            self.take(self.after(), true);
        }
    }

    pub fn cut_line_end(&mut self) {
        self.take(self.line_end(), true);
    }

    /// Keeps `n` lines, and with `away` takes them out.
    pub fn take_lines(&mut self, n: usize, away: bool) {
        let from = self.line_start();
        let mut to = from;
        for _ in 0..n {
            let rest = &self.text[to..];
            to = rest.find('\n').map_or(self.text.len(), |i| to + i + 1);
        }
        let mut lines = self.text[from..to].to_owned();
        if !lines.ends_with('\n') {
            lines.push('\n');
        }
        if away {
            // The last line goes with the line end before it.
            let last = to == self.text.len() && !self.text[from..to].ends_with('\n');
            let end_before = from.saturating_sub(1).max(self.begin());
            self.remove(if last { end_before } else { from }, to);
            self.home();
        }
        self.cut = lines;
    }

    pub fn is_whole_lines(&self) -> bool {
        self.cut.ends_with('\n')
    }

    /// Puts back what was kept: lines above or `below`, and else where the caret is.
    pub fn put(&mut self, below: bool) {
        if !self.is_whole_lines() {
            return self.put_back();
        }
        let mut lines = self.cut.clone();
        let end = self.line_end();
        if below && end == self.text.len() {
            lines.pop();
            self.move_to(end);
            self.insert(&format!("\n{lines}"));
            self.move_to(end + 1);
        } else {
            let at = if below { end + 1 } else { self.line_start() };
            self.move_to(at);
            self.insert(&lines);
            self.move_to(at);
        }
    }

    /// An empty line in place of one that was taken out.
    pub fn open_line(&mut self) {
        if self.is_blank() {
            return;
        }
        // At the end the line was the last one.
        let last = self.caret == self.line_start() && self.line_end() == self.text.len();
        if last && self.cut_was_last() {
            self.end();
            self.insert("\n");
        } else {
            self.insert("\n");
            self.left();
        }
    }

    /// Whether the lines that were taken out stood at the end.
    fn cut_was_last(&self) -> bool {
        let before = self.undo.last().map_or("", |(t, _)| t.as_str());
        before.ends_with(self.cut.trim_end_matches('\n'))
    }

    /// Writes `c` over the next `n` characters, if the line has as many.
    pub fn replace(&mut self, c: char, n: usize) {
        let rest = &self.text[self.caret..self.line_end()];
        if rest.graphemes(true).count() < n {
            return;
        }
        let to = self.caret + rest.graphemes(true).take(n).map(str::len).sum::<usize>();
        let at = self.caret;
        self.remove(at, to);
        self.text.insert_str(at, &c.to_string().repeat(n));
        self.move_to(at);
    }

    fn move_to(&mut self, at: usize) {
        self.typing = false;
        self.caret = at.max(self.begin());
    }

    /// Takes away the word before the caret, up to the last blank as shells do.
    pub fn cut_word(&mut self) {
        if self.leaves_mode() {
            return;
        }
        let head = self.text[..self.caret].trim_end();
        let from = head
            .char_indices()
            .rfind(|(_, c)| c.is_whitespace())
            .map_or(0, |(i, c)| i + c.len_utf8());
        self.cut = self.remove(from.max(self.begin()), self.caret);
    }

    pub fn delete_word_left(&mut self) {
        if self.leaves_mode() {
            return;
        }
        self.cut = self.remove(self.word_before(), self.caret);
    }

    pub fn delete_word_right(&mut self) {
        self.cut = self.remove(self.caret, self.word_after());
    }

    pub fn cut_to_start(&mut self) {
        if self.leaves_mode() {
            return;
        }
        self.cut = self.remove(self.line_start(), self.caret);
    }

    /// Takes away the rest of the line, or at its end the line end.
    pub fn cut_to_end(&mut self) {
        let end = self.line_end();
        let to = if end == self.caret { self.after() } else { end };
        self.cut = self.remove(self.caret, to);
    }

    /// Whether something was taken away that can be put back.
    pub fn has_cut(&self) -> bool {
        !self.cut.is_empty()
    }

    pub fn put_back(&mut self) {
        let s = self.cut.clone();
        self.insert(&s);
    }

    /// Goes up or down a line of a box that is `width` columns wide. `false` where there is none.
    pub fn vertical(&mut self, up: bool, width: usize) -> bool {
        let rows = self.rows(width);
        let (row, col) = place(&self.text, &rows, self.caret);
        let to = if up {
            row.checked_sub(1)
        } else {
            Some(row + 1).filter(|r| *r < rows.len())
        };
        let Some(to) = to else { return false };
        self.move_to(at_column(&self.text, &rows, to, col));
        true
    }

    /// Puts the caret where a click was.
    pub fn click(&mut self, row: usize, col: usize, width: usize) {
        let rows = self.rows(width);
        let row = row.min(rows.len() - 1);
        self.move_to(at_column(&self.text, &rows, row, col));
    }

    /// The bytes of each row at `width` columns. Unlike other text every character has its place,
    /// also blanks at the end, because the caret can be there.
    fn rows(&self, width: usize) -> Vec<(usize, usize)> {
        let width = width.max(1);
        let mut out = Vec::new();
        let mut from = self.begin();
        let mut col = 0;
        for line in self.text[from..].split_inclusive('\n') {
            let ends = line.ends_with('\n');
            let said = line.strip_suffix('\n').unwrap_or(line);
            let said = said.strip_suffix('\r').filter(|_| ends).unwrap_or(said);
            let plain = said.bytes().all(|b| (b' '..=b'~').contains(&b));
            col = if plain {
                plain_rows(said, from, width, &mut out)
            } else {
                broad_rows(said, from, width, &mut out)
            };
            from += line.len();
            if ends {
                col = 0;
            }
        }
        if self.is_blank() || self.text.ends_with('\n') {
            out.push((from, from));
        }
        // The caret needs a place after a row that is full.
        if col >= width {
            out.push((from, from));
        }
        out
    }

    /// Its rows at `width` columns, and the row and the column of the caret. `pills` are the words
    /// that stand for more. Rows far from the caret are empty.
    pub fn view(&self, width: usize, pills: &[Range<usize>]) -> (Vec<Line>, usize, usize) {
        let rows = self.rows(width);
        let (row, col) = place(&self.text, &rows, self.caret);
        let lines = rows
            .iter()
            .enumerate()
            .map(|(i, (a, b))| {
                let (mut l, mut at) = (Line::default(), *a);
                if i > 0 && rows[i - 1].1 == *a {
                    l.join = Join::Tight;
                }
                if i.abs_diff(row) > NEAR {
                    return l;
                }
                for p in pills.iter().filter(|p| p.start < *b && p.end > *a) {
                    let (from, to) = (p.start.max(*a), p.end.min(*b));
                    l.add(shown(&self.text[at..from]), TEXT);
                    l.add(shown(&self.text[from..to]), PILL);
                    at = to;
                }
                l.add(shown(&self.text[at..*b]), TEXT);
                l
            })
            .collect();
        (lines, row, col)
    }
}

/// Breaks the line `s`, which begins at the byte `at`, into rows, and says how wide the last is.
fn broad_rows(s: &str, at: usize, width: usize, out: &mut Vec<(usize, usize)>) -> usize {
    // Where the last word of the row begins.
    let (mut from, mut col, mut word) = (0, 0, 0);
    for (i, g) in s.grapheme_indices(true) {
        let w = shown_width(g);
        if col + w > width && i > from {
            let cut = if word > from && g != " " { word } else { i };
            out.push((at + from, at + cut));
            from = cut;
            col = width_of(&shown(&s[cut..i]));
        }
        col += w;
        if g == " " {
            word = i + 1;
        }
    }
    out.push((at + from, at + s.len()));
    col
}

/// The same where each byte is one column, which is quick.
fn plain_rows(s: &str, at: usize, width: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let mut from = 0;
    while s.len() - from > width {
        let end = from + width;
        let word = s[from..end].rfind(' ').map(|i| from + i + 1);
        let cut = word.filter(|_| s.as_bytes()[end] != b' ').unwrap_or(end);
        out.push((at + from, at + cut));
        from = cut;
    }
    out.push((at + from, at + s.len()));
    s.len() - from
}

/// What can't be seen is shown as a mark, so that nothing is sent by accident.
fn shown(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\t' => ' ',
            c if c.is_control() => '·',
            c => c,
        })
        .collect()
}

fn shown_width(g: &str) -> usize {
    width_of(&shown(g))
}

/// The row and the column of the byte `at`.
fn place(text: &str, rows: &[(usize, usize)], at: usize) -> (usize, usize) {
    let row = rows.iter().rposition(|(a, _)| *a <= at).unwrap_or(0);
    (row, width_of(&shown(&text[rows[row].0..at])))
}

/// The byte at a column of a row, or the row's end.
fn at_column(text: &str, rows: &[(usize, usize)], row: usize, col: usize) -> usize {
    let (a, b) = rows[row];
    let mut at = a;
    let mut c = 0;
    for g in text[a..b].graphemes(true) {
        c += shown_width(g);
        if c > col {
            break;
        }
        at += g.len();
    }
    // The end of a row that was broken is the begin of the next.
    if at == b && rows.get(row + 1).is_some_and(|n| n.0 == b) && b > a {
        at -= text[a..b].graphemes(true).next_back().map_or(0, str::len);
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(text: &str) -> Editor {
        let mut e = Editor::default();
        e.insert(text);
        e
    }

    fn rows(e: &Editor, w: usize) -> Vec<String> {
        e.view(w, &[]).0.iter().map(Line::text).collect()
    }

    #[test]
    fn words_and_lines() {
        let mut e = with("fix the cart.rs\nnow");
        e.word_left();
        e.home();
        e.cut_to_end();
        assert_eq!(e.text(), "fix the cart.rs\n");
        e.backspace();
        e.cut_word();
        assert_eq!(e.text(), "fix the ");
        e.put_back();
        assert_eq!(e.text(), "fix the cart.rs");
        e.delete_word_left();
        e.delete_word_left();
        assert_eq!(e.text(), "fix the ");
        e.cut_to_start();
        assert!(e.is_empty());
        e.undo();
        assert_eq!(e.text(), "fix the ");
    }

    #[test]
    fn letters_are_taken_back_by_words() {
        let mut e = Editor::default();
        for c in "one two".chars() {
            e.insert(&c.to_string());
        }
        e.undo();
        assert_eq!(e.text(), "one ");
        e.undo();
        e.undo();
        assert_eq!(e.text(), "");
        e.undo();
    }

    #[test]
    fn whole_characters_go_at_once() {
        let mut e = with("a👩‍💻é");
        e.left();
        e.backspace();
        assert_eq!(e.text(), "aé");
        e.delete();
        assert_eq!(e.text(), "a");
    }

    #[test]
    fn rows_are_broken_between_words_and_the_caret_is_always_in_one() {
        let e = with("aaa bbb ccc");
        assert_eq!(rows(&e, 8), ["aaa bbb ", "ccc"]);
        assert_eq!(rows(&with("aaaaaaaa"), 4), ["aaaa", "aaaa", ""]);
        assert_eq!(rows(&with("a\n"), 4), ["a", ""]);
        for text in [
            "aaa bbb ccc\nd  \n\nlooooooooong 日本語 x",
            "",
            "\n",
            "    ",
        ] {
            for w in 1..14 {
                let mut e = with(text);
                loop {
                    let (lines, row, col) = e.view(w, &[]);
                    assert!(row < lines.len() && col <= w.max(2), "{text:?} {w}");
                    if e.caret() == 0 {
                        break;
                    }
                    e.left();
                }
                let whole: String = rows(&e, w).concat();
                assert_eq!(whole, text.replace('\n', ""));
            }
        }
    }

    #[test]
    fn plain_text_breaks_as_other_text_does() {
        for s in [
            "",
            "a",
            "aaa bbb  cc",
            "    ",
            "aaaaaaaaaa b",
            " a  bb ccc dddd  e ",
        ] {
            for w in 1..12 {
                let (mut quick, mut slow) = (Vec::new(), Vec::new());
                let cols = [
                    plain_rows(s, 3, w, &mut quick),
                    broad_rows(s, 3, w, &mut slow),
                ];
                assert_eq!((quick, cols[0]), (slow, cols[1]), "{s:?} {w}");
            }
        }
    }

    #[test]
    fn a_long_message_keeps_no_more_than_it_may_to_be_taken_back() {
        let mut e = with(&"word ".repeat(1_000_000));
        for _ in 0..20 {
            e.insert("a ");
        }
        assert!(e.undo.iter().map(|u| u.0.len()).sum::<usize>() <= MOST_KEPT);
        e.undo();
        assert!(e.text().len() < 5_000_040);
    }

    #[test]
    fn going_up_and_down_keeps_the_column() {
        let mut e = with("first line\nab\nthird line");
        assert!(e.vertical(true, 40));
        assert_eq!(e.caret(), 13);
        assert!(e.vertical(true, 40) && !e.vertical(true, 40));
        assert_eq!(e.caret(), 2);
        e.click(2, 5, 40);
        assert_eq!(&e.text()[e.caret()..], " line");
        e.click(9, 99, 40);
        assert_eq!(e.caret(), e.text().len());
        let mut e = with("aaa bbb ccc");
        e.click(0, 50, 8);
        assert_eq!(e.view(8, &[]).1, 0);
    }
}
