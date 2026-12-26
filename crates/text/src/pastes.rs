//! Long texts that were pasted into a message.
//!
//! In a message each stands in a block, `<pasted lines="60">`, whose end is found by counting its
//! lines, so that nothing in the text itself can end it. In the message box a word stands for it,
//! `[Pasted 60 lines]`, which the box handles as one thing. The blanks in the word are ones that no
//! line breaks at, so nobody types it by accident.
//!
//! A picture of this machine has such a word too, `[Picture shot.png]`, in place of its path, which
//! is long and says little where it is one from the clipboard.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use crate::images::{image_word, images_in, may_begin_after, may_end_before};
use crate::words::count;

const HEAD: &str = "<pasted lines=\"";
const END: &str = "\n</pasted>";
/// The blank in the words of a message box.
const BLANK: &str = "\u{a0}";
/// What each of them begins with.
const WORD: &str = "[Pasted\u{a0}";
const PICTURE: &str = "[Picture";
/// What the names of files begin with that hold a picture from the clipboard.
pub const FROM_CLIPBOARD: &str = "cheaphand-";

/// A text with more characters goes into a file, and the model gets its beginning and the path.
pub const LONG_PASTE: usize = 40_000;

/// A part of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Passage<'a> {
    Typed(&'a str),
    Pasted(Pasted<'a>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pasted<'a> {
    /// All of it, or its beginning if it lies in a file.
    pub text: &'a str,
    pub lines: usize,
    /// Where all of it is.
    pub file: Option<&'a str>,
}

impl Pasted<'_> {
    pub fn label(&self) -> String {
        // The end of the last line begins none. What is in a file has more than is here.
        match self.lines - usize::from(self.file.is_none() && self.text.ends_with('\n')) {
            0 | 1 => paste_label(self.text),
            n => format!("Pasted {n} lines"),
        }
    }
}

/// How many lines a reader would count, where a last one without an end counts too.
pub fn lines_of(text: &str) -> usize {
    text.lines().count().max(1)
}

/// What a pill says of a text with so many lines, or of a long line.
pub fn paste_label(text: &str) -> String {
    match lines_of(text) {
        1 => format!("Pasted {} characters", count(text.chars().count() as u64)),
        n => format!("Pasted {n} lines"),
    }
}

/// The text as it stands in a message.
pub fn paste_block(text: &str) -> String {
    format!("{HEAD}{}\">\n{text}{END}", text.split('\n').count())
}

/// The same for a text that lies in `file`, of which only the beginning stands in the message.
pub fn paste_in_file(text: &str, begins: &str, file: &str) -> String {
    format!(
        "{HEAD}{}\" characters=\"{}\" shown=\"{}\" all-in=\"{file}\">\n{begins}{END}",
        lines_of(text),
        text.chars().count(),
        begins.split('\n').count(),
    )
}

/// The block that `text` begins with, and how long it is.
fn block(text: &str) -> Option<(Pasted<'_>, usize)> {
    let (head, _) = text.split_once('\n')?;
    let said = head.strip_prefix(HEAD)?.strip_suffix("\">")?;
    let (lines, more) = said.split_once("\" ").unwrap_or((said, ""));
    let lines: usize = lines.parse().ok()?;
    let value = |name: &str| {
        let (_, v) = more.split_once(name)?.1.split_once("=\"")?;
        Some(v.split('"').next().unwrap_or(v))
    };
    let shown = match value("shown") {
        Some(n) => n.parse().ok()?,
        None => lines,
    };
    let from = head.len() + 1;
    let rest = &text[from..];
    // The end stands behind so many lines, whatever they say.
    let to = match rest.match_indices('\n').nth(shown.checked_sub(1)?) {
        Some((at, _)) => at,
        None => return None,
    };
    rest[to..].starts_with(END).then_some((
        Pasted {
            text: &rest[..to],
            lines,
            file: value("all-in"),
        },
        from + to + END.len(),
    ))
}

/// Where the first block in `text` begins and ends.
pub fn next_paste(text: &str) -> Option<Range<usize>> {
    let mut at = 0;
    while let Some(i) = text[at..].find(HEAD) {
        let begins = at + i;
        if let Some((_, len)) = block(&text[begins..]) {
            return Some(begins..begins + len);
        }
        at = begins + HEAD.len();
    }
    None
}

/// The parts of a message.
pub fn passages(message: &str) -> Vec<Passage<'_>> {
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    while let Some(i) = message[at..].find(HEAD) {
        let begins = at + i;
        let Some((p, len)) = block(&message[begins..]) else {
            at = begins + HEAD.len();
            continue;
        };
        if begins > from {
            out.push(Passage::Typed(&message[from..begins]));
        }
        out.push(Passage::Pasted(p));
        at = begins + len;
        from = at;
    }
    if from < message.len() {
        out.push(Passage::Typed(&message[from..]));
    }
    out
}

pub fn has_pastes(message: &str) -> bool {
    message.contains(HEAD)
        && passages(message)
            .iter()
            .any(|p| matches!(p, Passage::Pasted(_)))
}

fn with<'a>(message: &'a str, each: impl Fn(&Pasted<'a>) -> Cow<'a, str>) -> Cow<'a, str> {
    if !message.contains(HEAD) {
        return Cow::Borrowed(message);
    }
    let parts = passages(message);
    let parts = parts.iter().map(|p| match p {
        Passage::Typed(t) => Cow::Borrowed(*t),
        Passage::Pasted(p) => each(p),
    });
    Cow::Owned(parts.collect())
}

/// The message with a word for each text that was pasted, for a list or a title.
pub fn without_pastes(message: &str) -> Cow<'_, str> {
    with(message, |p| Cow::Owned(format!("[{}]", p.label())))
}

/// The message as it was before anything stood in a block: what a command or a copy takes.
pub fn plain_message(message: &str) -> Cow<'_, str> {
    with(message, |p| Cow::Borrowed(p.text))
}

/// The message with every block replaced by what `each` makes of it; `None` leaves it.
pub fn change_pastes(message: &str, each: impl Fn(&Pasted<'_>) -> Option<String>) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(i) = rest.find(HEAD) {
        let (before, from) = rest.split_at(i);
        out.push_str(before);
        if let Some((p, len)) = block(from) {
            match each(&p) {
                Some(new) => out.push_str(&new),
                None => out.push_str(&from[..len]),
            }
            rest = &from[len..];
        } else {
            out.push_str(HEAD);
            rest = &from[HEAD.len()..];
        }
    }
    out.push_str(rest);
    out
}

/// A message that came back from an editor, where the texts in its blocks may have been changed: each
/// block gets the number of lines that it has now.
pub fn recount_pastes(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(i) = rest.find(HEAD) {
        let (before, from) = rest.split_at(i);
        out.push_str(before);
        let same = block(from).map(|(_, len)| len);
        let changed = || {
            let (head, text) = from.split_once('\n')?;
            head.ends_with("\">").then_some(())?;
            Some((text, text.find(END)?, head.len() + 1))
        };
        if let Some(len) = same {
            out.push_str(&from[..len]);
            rest = &from[len..];
        } else if let Some((text, to, head)) = changed() {
            out.push_str(&paste_block(&text[..to]));
            rest = &from[head + to + END.len()..];
        } else {
            out.push_str(HEAD);
            rest = &from[HEAD.len()..];
        }
    }
    out.push_str(rest);
    out
}

/// A text that was pasted, and the word that stands for it in the message box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paste {
    pub word: String,
    pub text: Arc<str>,
}

impl Paste {
    /// Its text is the path of a picture.
    pub fn is_picture(&self) -> bool {
        self.word.starts_with(PICTURE)
    }

    pub fn label(&self) -> String {
        if self.is_picture() {
            picture_label(&self.text)
        } else {
            paste_label(&self.text)
        }
    }

    /// What it is in the message.
    fn whole(&self) -> String {
        if self.is_picture() {
            image_word(&self.text)
        } else {
            paste_block(&self.text)
        }
    }

    /// The same as plain text.
    pub fn plain(&self) -> Cow<'_, str> {
        if self.is_picture() {
            Cow::Owned(image_word(&self.text))
        } else {
            Cow::Borrowed(&self.text)
        }
    }
}

/// What a pill says of the picture at `path`.
fn picture_label(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.starts_with(FROM_CLIPBOARD) {
        "Picture".to_owned()
    } else {
        format!("Picture {name}")
    }
}

/// The message with a word for each picture that it names with its whole path, to be read.
pub fn without_paths(message: &str) -> Cow<'_, str> {
    if !message.contains('@') {
        return Cow::Borrowed(message);
    }
    in_place_of_paths(message, |path| format!("[{}]", picture_label(path)))
}

fn in_place_of_paths(text: &str, mut each: impl FnMut(&str) -> String) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    let mut all = images_in(text);
    all.retain(|p| p.starts_with('/'));
    // One path may begin with another.
    all.sort_by_key(|p| std::cmp::Reverse(p.len()));
    for path in all {
        let word = each(&path);
        for named in [format!("@\"{path}\""), format!("@{path}")] {
            if out.contains(&named) {
                out = Cow::Owned(out.replace(&named, &word));
            }
        }
    }
    out
}

/// Those of one message box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pastes(Vec<Paste>);

impl Pastes {
    /// The word for `text`, which is kept.
    pub fn add(&mut self, text: &str) -> &str {
        self.keep(text, &paste_label(text), false)
    }

    /// The word for the picture at `path`.
    pub fn add_picture(&mut self, path: &str) -> &str {
        self.keep(path, &picture_label(path), true)
    }

    fn keep(&mut self, text: &str, label: &str, picture: bool) -> &str {
        let same = |p: &Paste| *p.text == *text && p.is_picture() == picture;
        let known = self.0.iter().position(same);
        let at = known.unwrap_or_else(|| {
            let label = label.replace([' ', '[', ']', '\n'], BLANK);
            let mut word = format!("[{label}]");
            let mut n = 1;
            while self.0.iter().any(|p| p.word == word) {
                n += 1;
                word = format!("[{label},{BLANK}no.{BLANK}{n}]");
            }
            self.0.push(Paste {
                word,
                text: text.into(),
            });
            self.0.len() - 1
        });
        &self.0[at].word
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn word_of(&self, text: &str) -> Option<&str> {
        let p = self.0.iter().find(|p| *p.text == *text);
        p.map(|p| p.word.as_str())
    }

    pub fn of(&self, word: &str) -> Option<&Paste> {
        self.0.iter().find(|p| p.word == word)
    }

    /// Takes in one with the word that it had before.
    pub fn take(&mut self, p: Paste) {
        if self.of(&p.word).is_none() {
            self.0.push(p);
        }
    }

    /// Where the words are in what the box holds.
    pub fn spans(&self, boxed: &str) -> Vec<(Range<usize>, &Paste)> {
        if self.0.is_empty() || !(boxed.contains(WORD) || boxed.contains(PICTURE)) {
            return Vec::new();
        }
        let mut out: Vec<_> = self
            .0
            .iter()
            .flat_map(|p| {
                let found = boxed.match_indices(p.word.as_str());
                found.map(move |(i, w)| (i..i + w.len(), p))
            })
            .collect();
        out.sort_by_key(|(r, _)| r.start);
        out
    }

    fn change(&self, boxed: &str, each: impl Fn(&Paste) -> Cow<'_, str>) -> String {
        let (mut out, mut from) = (String::new(), 0);
        for (r, p) in self.spans(boxed) {
            out.push_str(&boxed[from..r.start]);
            // In the box a pill may touch the words around it. In the message, the picture would be
            // a part of them then and not be sent along.
            if p.is_picture() && !may_begin_after(&out) {
                out.push(' ');
            }
            out.push_str(&each(p));
            if p.is_picture() && !may_end_before(&boxed[r.end..]) {
                out.push(' ');
            }
            from = r.end;
        }
        out.push_str(&boxed[from..]);
        out
    }

    /// The message that the box stands for.
    pub fn whole(&self, boxed: &str) -> String {
        self.change(boxed, |p| Cow::Owned(p.whole()))
    }

    /// The same as plain text.
    pub fn plain(&self, boxed: &str) -> String {
        self.change(boxed, Paste::plain)
    }

    /// What the box holds for a message.
    pub fn boxed(&mut self, message: &str) -> String {
        if !message.contains(HEAD) && !message.contains("@/") && !message.contains("@\"/") {
            return message.to_owned();
        }
        passages(message)
            .into_iter()
            .map(|p| match p {
                Passage::Typed(t) => {
                    in_place_of_paths(t, |p| self.add_picture(p).to_owned()).into_owned()
                }
                Passage::Pasted(p) => self.add(p.text).to_owned(),
            })
            .collect()
    }

    /// Where the caret goes that was at `was` and moved to `at`: never into a word.
    pub fn beside(&self, boxed: &str, was: usize, at: usize) -> usize {
        let spans = self.spans(boxed);
        let within = spans.iter().find(|(r, _)| r.start < at && at < r.end);
        match within {
            Some((r, _)) if at < was => r.start,
            Some((r, _)) => r.end,
            None => at,
        }
    }

    /// The word that the caret is at, the one behind it before the one in front.
    pub fn at(&self, boxed: &str, caret: usize) -> Option<(Range<usize>, &Paste)> {
        let mut spans = self.spans(boxed).into_iter();
        let near: Vec<_> = spans
            .by_ref()
            .filter(|(r, _)| r.start <= caret && caret <= r.end)
            .collect();
        near.into_iter().next()
    }

    /// A box that held `old` holds `new`, with the caret at `caret`. If that broke a word, what is
    /// left of it goes as well; the new text and caret come back then.
    pub fn mend(&self, old: &str, new: &str, caret: usize) -> Option<(String, usize)> {
        let spans = self.spans(old);
        if spans.is_empty() || old == new {
            return None;
        }
        let same = |(a, b): &(char, char)| a == b;
        let front: usize = old
            .chars()
            .zip(new.chars())
            .take_while(same)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let most = old.len().min(new.len()) - front;
        let mut back = 0;
        for (a, b) in old.chars().rev().zip(new.chars().rev()) {
            if a != b || back + a.len_utf8() > most {
                break;
            }
            back += a.len_utf8();
        }
        let (mut from, mut to) = (front, old.len() - back);
        // Where a letter is taken out of a row of the same ones, the caret says which it was.
        while from > caret {
            let last = |t: &str| t.chars().next_back();
            let c = last(&old[..from]);
            if c != last(&old[..to]) || c != last(&new[..new.len() - (old.len() - to)]) {
                break;
            }
            let len = c.map_or(1, char::len_utf8);
            (from, to) = (from - len, to - len);
        }
        // Going back to an earlier text can put another word in the place of one.
        let new_to = new.len() - (old.len() - to);
        let inside = |all: &[(Range<usize>, &Paste)], at: usize| {
            all.iter().any(|(r, _)| r.start < at && at < r.end)
        };
        let now = self.spans(new);
        if (inside(&now, from) || !inside(&spans, from))
            && (inside(&now, new_to) || !inside(&spans, to))
        {
            return None;
        }
        let hit: Vec<_> = spans
            .iter()
            .map(|(r, _)| r.clone())
            .filter(|r| r.start < to && from < r.end && !(from <= r.start && r.end <= to))
            .collect();
        let (first, last) = (hit.first()?, hit.last()?);
        if from == to {
            // Something was written into one: it goes behind it.
            let put = &new[from..new_to];
            let text = format!("{}{put}{}", &old[..first.end], &old[first.end..]);
            return Some((text, first.end + put.len()));
        }
        let (a, b) = (first.start.min(from), last.end.max(to));
        let put = &new[from..new_to];
        Some((format!("{}{put}{}", &old[..a], &old[b..]), a + put.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ODD: &[&str] = &[
        "a",
        "a\n",
        "\n",
        "a\n</pasted>\nb",
        "</pasted>",
        "<pasted lines=\"1\">\nx\n</pasted>",
        "é\u{1f600}\u{202e}x\n\n\n",
    ];

    #[test]
    fn a_message_comes_back_as_it_was() {
        for a in ODD {
            for b in ODD {
                let mut p = Pastes::default();
                let (x, y) = (p.add(a).to_owned(), p.add(b).to_owned());
                assert_eq!(x == y, a == b);
                let boxed = format!("see {x} and {y}, é");
                let whole = p.whole(&boxed);
                assert!(has_pastes(&whole));
                let parts = passages(&whole);
                let pasted: Vec<_> = parts
                    .iter()
                    .filter_map(|p| match p {
                        Passage::Pasted(p) => Some(p.text),
                        Passage::Typed(_) => None,
                    })
                    .collect();
                assert_eq!(pasted, [*a, *b]);
                assert_eq!(p.clone().boxed(&whole), boxed);
                assert_eq!(
                    Pastes::default().boxed(&whole).matches("[Pasted").count(),
                    2
                );
                assert_eq!(p.plain(&boxed), format!("see {a} and {b}, é"));
                assert_eq!(plain_message(&whole), p.plain(&boxed));
            }
        }
    }

    #[test]
    fn what_only_looks_like_a_block_is_typed() {
        for t in [
            "<pasted lines=\"3\">\na\n</pasted>",
            "<pasted lines=\"0\">\n</pasted>",
            "<pasted lines=\"x\">\na\n</pasted>",
            "<pasted lines=\"99999999999999999999\">\na\n</pasted>",
            "<pasted lines=\"",
        ] {
            assert_eq!(passages(t), [Passage::Typed(t)], "{t}");
            assert_eq!(change_pastes(t, |_| Some("no".into())), t);
        }
    }

    #[test]
    fn a_text_in_a_file_says_where() {
        let all = "a\nb\nc";
        let block = paste_in_file(all, "a\nb", "/h/pastes/1.txt");
        let m = format!("see\n{block}\nthen");
        let [_, Passage::Pasted(p), Passage::Typed("\nthen")] = &passages(&m)[..] else {
            panic!("{m}")
        };
        assert_eq!(
            (p.text, p.lines, p.file),
            ("a\nb", 3, Some("/h/pastes/1.txt"))
        );
        assert_eq!(without_pastes(&m), "see\n[Pasted 3 lines]\nthen");
        let back = change_pastes(&m, |p| p.file.map(|_| paste_block(all)));
        assert_eq!(plain_message(&back), "see\na\nb\nc\nthen");
        // The end of the last line begins none, for the word in the message box neither.
        let block = paste_in_file("a\nb\nc\n", "a\nb", "/h/pastes/1.txt");
        assert_eq!(without_pastes(&block), "[Pasted 3 lines]");
        assert_eq!(paste_label("a\nb\nc\n"), "Pasted 3 lines");
    }

    #[test]
    fn a_text_changed_in_an_editor_is_counted_again() {
        let m = format!("a {} b", paste_block("1\n2"));
        assert_eq!(recount_pastes(&m), m);
        let longer = m.replace("1\n", "1\n1.5\n");
        assert_eq!(
            recount_pastes(&longer),
            format!("a {} b", paste_block("1\n1.5\n2"))
        );
        // A text with an end in it that wasn't touched stays whole.
        let odd = paste_block("x\n</pasted>\ny");
        assert_eq!(recount_pastes(&odd), odd);
        for t in ["<pasted lines=\"3\">\na", "<pasted lines=\"3\"", ""] {
            assert_eq!(recount_pastes(t), t);
        }
    }

    #[test]
    fn labels() {
        assert_eq!(paste_label("a\nb\n"), "Pasted 2 lines");
        for t in ["", "\n", "a", "a\n", "a\nb", "a\nb\n", "a\n\n", "\n\n\n"] {
            let m = paste_block(t);
            let [Passage::Pasted(p)] = &passages(&m)[..] else {
                panic!("{t:?}")
            };
            assert_eq!(p.label(), paste_label(t), "{t:?}");
        }
        assert_eq!(paste_label(&"x".repeat(1200)), "Pasted 1.2k characters");
    }

    #[test]
    fn a_word_is_one_thing() {
        let mut p = Pastes::default();
        let w = p.add("1\n2\n3").to_owned();
        let old = format!("a {w} b");
        let (from, to) = (2, 2 + w.len());
        // Backspace behind it, and Delete in front.
        let new = format!("a {} b", &w[..w.len() - 1]);
        assert_eq!(p.mend(&old, &new, to - 1), Some(("a  b".into(), 2)));
        let new = format!("a {} b", &w[1..]);
        assert_eq!(p.mend(&old, &new, from), Some(("a  b".into(), 2)));
        // A word was taken, or something written over the end of it and more.
        let new = "a [Pasted\u{a0}3 b";
        assert_eq!(p.mend(&old, new, 11), Some(("a  b".into(), 2)));
        let new = format!("a {}!", &w[..5]);
        assert_eq!(p.mend(&old, &new, 8), Some(("a !".into(), 3)));
        // Written into it.
        let new = format!("a {}x{} b", &w[..4], &w[4..]);
        assert_eq!(p.mend(&old, &new, 7), Some((format!("a {w}x b"), to + 1)));
        // Beside it all is as ever, and so is taking all of it.
        for new in [
            format!("a {w}x b"),
            format!("ax {w} b"),
            "a  b".into(),
            String::new(),
        ] {
            assert_eq!(p.mend(&old, &new, 0), None, "{new}");
        }
        assert_eq!((p.beside(&old, 2, 3), p.beside(&old, to, to - 1)), (to, 2));
        assert_eq!(p.beside(&old, 0, 1), 1);
        // Another one in its place.
        let v = p.add("1\n2\n3\n4").to_owned();
        assert_eq!(p.mend(&old, &format!("a {v} b"), 9), None);

        assert_eq!(p.at(&old, to).unwrap().1.word, w);
        assert!(p.at(&old, 1).is_none());

        // Two of the same beside each other: the caret says which one was hit.
        let two = format!("{w}{w}");
        let new = format!("{}{w}", &w[..w.len() - 1]);
        assert_eq!(p.mend(&two, &new, w.len() - 1), Some((w.clone(), 0)));
    }
}
