//! Keeps the line ends of Markdown. What draws it joins the lines of a paragraph unless their ends
//! are marked, as an answer's are not.

use std::ops::Range;

use super::cut::heading;

/// `t` with the line ends in its paragraphs marked as ones to keep, and without empty lines at its
/// end. As `t` goes on this only goes on too, but for rare cases, so that what is there of an
/// answer isn't read again with each new piece.
pub(super) fn kept(t: &str) -> String {
    let t = t.trim_end();
    let mut out = String::with_capacity(t.len() + t.len() / 16);
    let mut done = 0;
    for r in ends(t) {
        out.push_str(&t[done..r.start]);
        out.push_str("  ");
        done = r.end;
    }
    out.push_str(&t[done..]);
    out
}

/// Where a line of a paragraph ends and one more follows: the blanks before that end, if any.
fn ends(t: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    // Where the paragraph began that is being read, and which ends it has.
    let mut open: Option<usize> = None;
    let mut found = Vec::new();
    let mut fence: Option<(u8, usize, bool)> = None;
    // Text that stands as it is, up to where it is closed.
    let mut raw = false;
    // How far in the text of each list item stands around this line.
    let mut lists: Vec<usize> = Vec::new();
    let mut before = 0..0;
    let mut at = 0;
    for full in t.split_inclusive('\n') {
        let from = at;
        at += full.len();
        let line = full.trim_end_matches(['\n', '\r']);
        let said = line.trim_end_matches([' ', '\t']);
        let end = from + said.len()..from + line.len();
        let before = std::mem::replace(&mut before, end);
        let quoted = said.trim_start().starts_with('>');
        if let Some((mark, long, in_quote)) = fence {
            let inner =
                said.trim_start_matches(|c: char| c == ' ' || c == '\t' || in_quote && c == '>');
            let n = inner.bytes().take_while(|b| *b == mark).count();
            if n >= long && n == inner.len() {
                fence = None;
            }
            if !in_quote || quoted {
                continue;
            }
            fence = None;
        }
        if raw {
            raw = !said.contains("</pre>");
            continue;
        }
        let close = |open: &mut Option<usize>, found: &mut Vec<Range<usize>>, out: &mut Vec<_>| {
            if let Some(from) = open.take() {
                settle(t, from..before.start, found, out);
            }
        };
        // What is inside quotes and lists, and how far in it stands.
        let mut inner = said;
        while let Some(rest) = inner.trim_start().strip_prefix('>') {
            inner = rest.strip_prefix(' ').unwrap_or(rest);
        }
        let mut deep = indent(inner);
        inner = inner.trim_start();
        if inner.is_empty() {
            close(&mut open, &mut found, &mut out);
            continue;
        }
        if open.is_none() {
            while lists.last().is_some_and(|l| deep < *l) {
                lists.pop();
            }
            if deep >= lists.last().unwrap_or(&0) + 4 {
                // Code by how far in it stands.
                continue;
            }
        } else if !before.is_empty()
            || !t[..before.end].ends_with('\\')
            || is_escaped(&t[..before.end])
        {
            found.push(before.clone());
        }
        while let Some((mark, room)) = item(inner) {
            close(&mut open, &mut found, &mut out);
            lists.retain(|l| *l <= deep);
            deep += mark + room;
            lists.push(deep);
            inner = inner[mark..].trim_start();
        }
        // An item may hold a quote.
        let quoted = quoted || inner.starts_with('>');
        inner = inner.trim_start_matches(['>', ' ']);
        let mark = inner.bytes().next().unwrap_or_default();
        let long = inner.bytes().take_while(|b| *b == mark).count();
        let fenced = match mark {
            b'~' => long >= 3,
            b'`' => long >= 3 && !inner[long..].contains('`'),
            // A formula.
            b'$' => long >= 2 && !inner[long..].contains('$'),
            _ => false,
        };
        if fenced {
            close(&mut open, &mut found, &mut out);
            fence = Some((mark, long, quoted));
        } else if inner.starts_with("<pre") && !inner.contains("</pre>") {
            close(&mut open, &mut found, &mut out);
            raw = true;
        } else if heading(inner) > 0 {
            close(&mut open, &mut found, &mut out);
        } else {
            open.get_or_insert(at - full.len() + (said.len() - inner.len()));
        }
    }
    if let Some(from) = open {
        settle(t, from..t.len(), &mut found, &mut out);
    }
    out
}

/// Takes those of the ends in a paragraph that aren't within code or a formula.
fn settle(t: &str, all: Range<usize>, found: &mut Vec<Range<usize>>, out: &mut Vec<Range<usize>>) {
    if found.is_empty() {
        return;
    }
    let spans = spans(&t[all.clone()]);
    let mut spans = spans.iter().peekable();
    for r in found.drain(..) {
        while spans.next_if(|s| all.start + s.end <= r.start).is_some() {}
        if spans.peek().is_none_or(|s| all.start + s.start > r.start) {
            out.push(r);
        }
    }
}

/// The pieces of a paragraph that stand between two signs of the same kind and length.
fn spans(t: &str) -> Vec<Range<usize>> {
    let b = t.as_bytes();
    let mut signs = Vec::new();
    let mut at = 0;
    while let Some(n) = b[at..].iter().position(|c| matches!(c, b'`' | b'$')) {
        at += n;
        let long = b[at..].iter().take_while(|c| **c == b[at]).count();
        signs.push((at, long));
        at += long;
    }
    let mut out = Vec::new();
    let mut alone = Vec::new();
    let mut i = 0;
    while let Some(&(at, long)) = signs.get(i) {
        i += 1;
        let first = usize::from(is_escaped(&t[..=at]));
        let sign = (b[at], long - first);
        if sign.1 == 0 || alone.contains(&sign) {
            continue;
        }
        match signs[i..]
            .iter()
            .position(|(at, long)| (b[*at], *long) == sign)
        {
            Some(n) => {
                i += n + 1;
                let (last, long) = signs[i - 1];
                out.push(at..last + long);
            }
            None => alone.push(sign),
        }
    }
    out
}

/// Whether the last sign of `t` has a backslash before it that is no sign itself.
fn is_escaped(t: &str) -> bool {
    let b = &t.as_bytes()[..t.len() - 1];
    b.iter().rev().take_while(|c| **c == b'\\').count() % 2 == 1
}

fn indent(line: &str) -> usize {
    let blank = line.bytes().take_while(|b| matches!(b, b' ' | b'\t'));
    blank.fold(0, |n, b| if b == b'\t' { n / 4 * 4 + 4 } else { n + 1 })
}

/// How long the sign of a list item is that a line begins with, and the room behind it.
fn item(line: &str) -> Option<(usize, usize)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let sign = line.as_bytes().get(digits)?;
    let is = if digits == 0 {
        b"-*+".contains(sign)
    } else {
        digits < 10 && b".)".contains(sign)
    };
    let rest = line.get(digits + 1..).filter(|_| is)?;
    let room = indent(rest);
    // More than four of them begin code in the item.
    let room = if (1..5).contains(&room) { room } else { 1 };
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then_some((digits + 1, room))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text with a sign wherever a line end is kept.
    fn shown(t: &str) -> String {
        kept(t).replace("  \n", "+\n")
    }

    #[test]
    fn the_lines_of_paragraphs_are_kept() {
        assert_eq!(shown("a\nb \nc\n\nd\ne\n"), "a+\nb+\nc\n\nd+\ne");
        assert_eq!(shown("a\r\nb"), "a  \r\nb");
        assert_eq!(
            shown("- a\n  b\nc\n\n> a\n> b"),
            "- a+\n  b+\nc\n\n> a+\n> b"
        );
        assert_eq!(shown("1. a\n\n    b\n    c"), "1. a\n\n    b+\n    c");
        // One that has a sign already gets no other, and a backslash may be none.
        assert_eq!(shown("a  \nb\\\nc\\\\\nd"), "a+\nb\\\nc\\\\+\nd");
    }

    #[test]
    fn what_is_no_paragraph_stays_as_it_is() {
        for t in [
            "```rust\na\n\nb\n```",
            "~~~\na\n```\nb",
            "- ```\n  a\n  b\n  ```",
            "> ```\n> a\n> b\n> ```",
            "- > ```\n  > a\n  > b\n  > ```",
            "    a\n    b",
            "- a\n\n      b\n      c",
            "# a\n# b",
            "$$\na\nb\n$$",
            "<pre>\na\nb\n</pre>",
            "is `a\nb` one",
            "is ``a`\nb`` one",
            "from $5\nto $10",
        ] {
            assert_eq!(kept(t), t);
        }
        assert_eq!(shown("a `\nb \\`\nc`\nd"), "a `\nb \\`+\nc`+\nd");
    }

    #[test]
    fn it_goes_on_as_the_text_does() {
        let t = "Some\nlines, `code`\n\n- one\n  more\n- two\n\n```sh\nls\n\nls -l\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nThe\nend";
        let whole = kept(t);
        for (i, _) in t.char_indices() {
            assert!(whole.starts_with(&kept(&t[..i])), "{:?}", &t[..i]);
        }
    }
}
