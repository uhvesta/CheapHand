//! Text from outside, made fit to show.

use std::borrow::Cow;
use std::fmt::Write;

use cheaphand_text::plural;

/// What a terminal would act on.
fn control(c: char) -> bool {
    c.is_control() && c != '\n'
}

/// What a reader wouldn't see, or would see in the wrong place.
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{2028}' | '\u{2029}' | '\u{fff9}'..='\u{fffb}' | '\u{e0100}'..='\u{e01ef}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// What looks like a blank and is a part of the word for a shell.
fn blank(c: char) -> bool {
    (c.is_whitespace() && c != ' ' && !control(c) && c != '\n')
        || matches!(
            c,
            '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
        )
}

/// Leaves out escape sequences and other control characters. Of a line that overwrote itself, as
/// progress bars do, only what was last on screen stays.
pub fn clean(s: &str) -> Cow<'_, str> {
    if !s.chars().any(|c| control(c) || unseen(c)) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let line = line.trim_end_matches('\r');
        let last = line.rsplit('\r').next().unwrap_or_default();
        let mut rest = last.chars();
        while let Some(c) = rest.next() {
            match c {
                '\t' => out.push_str("    "),
                '\u{1b}' => skip_escape(&mut rest),
                // Joins the parts of an emoji.
                '\u{200d}' => out.push(c),
                c if control(c) || unseen(c) => {}
                c => out.push(c),
            }
        }
    }
    Cow::Owned(out)
}

/// Passes over the rest of an escape sequence.
fn skip_escape(rest: &mut std::str::Chars<'_>) {
    let mut ahead = rest.clone();
    match ahead.next() {
        Some('[') => {
            *rest = ahead;
            let _ = rest.find(|c| ('\u{40}'..='\u{7e}').contains(c));
        }
        Some(']' | 'P' | '_' | '^' | 'X') => {
            *rest = ahead;
            let mut before = ' ';
            for c in rest.by_ref() {
                if c == '\u{7}' || (before == '\u{1b}' && c == '\\') {
                    break;
                }
                before = c;
            }
        }
        Some('(' | ')' | '#' | '%') => {
            *rest = ahead;
            let _ = rest.next();
        }
        Some(_) => *rest = ahead,
        None => {}
    }
}

/// A command with nothing hidden: what a terminal would act on, or a reader wouldn't see, is
/// written out. This is what the user approves, so it has to be what runs.
pub fn plain_command(s: &str) -> Cow<'_, str> {
    if !s.chars().any(|c| control(c) || unseen(c) || blank(c)) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' => out.push_str("    "),
            '\r' => out.push_str("\\r"),
            '\u{1b}' => out.push_str("\\e"),
            c if control(c) => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if unseen(c) || blank(c) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// How many lines `n` are, of the text `s`: more than that where the middle of a long output was
/// left out.
pub fn lines_of(n: usize, s: &str) -> String {
    let cut = s.contains(" bytes left out; all of it is in ");
    let over = if cut { "over " } else { "" };
    format!("{over}{}", plural(n, "line"))
}

/// The last `most` lines of `s`, and how many came before.
pub fn tail_lines(s: &str, most: usize) -> (&str, usize) {
    match s.rmatch_indices('\n').nth(most.saturating_sub(1)) {
        Some((at, _)) => (&s[at + 1..], s[..=at].matches('\n').count()),
        None => (s, 0),
    }
}

/// The fenced code blocks of Markdown text.
pub fn code_blocks(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<(&str, Vec<&str>)> = None;
    for l in text.lines() {
        let t = l.trim();
        match &mut open {
            Some((fence, block)) if t.starts_with(*fence) => {
                out.push(block.join("\n"));
                open = None;
            }
            Some((_, block)) => block.push(l),
            None => {
                open = ["```", "~~~"]
                    .into_iter()
                    .find(|f| t.starts_with(f))
                    .map(|f| (f, Vec::new()));
            }
        }
    }
    out
}

/// Markdown without most of its marks, for a notification.
pub fn plain_text(s: &str) -> String {
    let mut out = Vec::new();
    for l in clean(s).lines() {
        let t = l.trim().trim_start_matches('#').trim_start();
        if t.starts_with("```") || t.is_empty() {
            continue;
        }
        out.push(t.replace("**", "").replace('`', ""));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_that_redraws_itself_shows_its_last_state() {
        assert_eq!(clean("10%\r50%\r100%\ndone"), "100%\ndone");
        assert_eq!(clean("\u{1b}[31mred\u{1b}[0m\r\n"), "red\n");
        assert_eq!(clean("a\u{1b}]0;title\u{7}b\u{1b}(Bc\td"), "abc    d");
        assert_eq!(
            clean("\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
            "link"
        );
        assert_eq!(clean("👩‍💻 a\u{202e}b"), "👩‍💻 ab");
        assert!(matches!(clean("plain\ntext"), Cow::Borrowed(_)));
    }

    #[test]
    fn a_command_hides_nothing() {
        assert_eq!(
            plain_command("rm -rf x\r\techo hi\u{1b}[2K\nls"),
            "rm -rf x\\r    echo hi\\e[2K\nls"
        );
        assert_eq!(
            plain_command("a\u{202e}b\u{200b}c \\n"),
            "a\\u{202e}b\\u{200b}c \\n"
        );
        assert_eq!(
            plain_command("rm a\u{a0}b\u{3000}\u{3164}\u{ad}\u{61c}c é 日本"),
            "rm a\\u{a0}b\\u{3000}\\u{3164}\\u{ad}\\u{61c}c é 日本"
        );
    }

    #[test]
    fn the_end_of_a_long_text() {
        assert_eq!(tail_lines("a\nb\nc", 2), ("b\nc", 1));
        assert_eq!(tail_lines("a\nb", 2), ("a\nb", 0));
        assert_eq!(tail_lines("a\nb\n", 1), ("", 2));
    }

    #[test]
    fn code_is_taken_out_of_markdown() {
        let t = "x\n```sh\nls\n\npwd\n```\ny\n  ~~~\n  ```\n  ~~~\n```\nopen";
        assert_eq!(code_blocks(t), ["ls\n\npwd", "  ```"]);
        assert_eq!(
            plain_text("## Done\n\nAll **good** in `x`."),
            "Done\nAll good in x."
        );
    }
}
