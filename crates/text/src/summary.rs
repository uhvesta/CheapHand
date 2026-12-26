//! Summaries that a model wrote with its parts between tags, such as `<next_steps>`.

/// The last part, which only names the summary.
const TITLE: &str = "checkpoint_title";

/// The name of the tag that `line` begins with, and what follows it.
fn opened(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.trim_start().strip_prefix('<')?.split_once('>')?;
    let plain = |b: u8| b.is_ascii_lowercase() || b == b'_';
    (!name.is_empty() && name.bytes().all(plain)).then_some((name, rest))
}

/// `text` up to the line that ends with the tag's other half, and what follows it.
fn closed<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let end = format!("</{name}>");
    let ends = |rest: &str| rest.lines().next().is_none_or(|l| l.trim().is_empty());
    text.match_indices(&end).find_map(|(at, _)| {
        let rest = &text[at + end.len()..];
        ends(rest).then(|| (&text[..at], rest))
    })
}

fn heading(name: &str) -> String {
    let words = name.replace('_', " ");
    let (first, rest) = words.split_at(1);
    format!("### {}{rest}", first.to_uppercase())
}

/// The title of a summary, if it has one, and the rest as Markdown, with a heading for each part.
/// Whatever isn't between two such tags stays as it is.
pub fn read_summary(text: &str) -> (Option<String>, String) {
    let (mut title, mut out) = (None, String::new());
    let mut rest = text;
    let mut code = false;
    while !rest.is_empty() {
        let (line, after) = match rest.find('\n') {
            Some(i) => rest.split_at(i + 1),
            None => (rest, ""),
        };
        code ^= line.trim_start().starts_with("```");
        let part = opened(line).filter(|_| !code).and_then(|(name, _)| {
            let from = rest.find('>')? + 1;
            closed(&rest[from..], name).map(|(inner, after)| (name, inner, after))
        });
        let Some((name, inner, after)) = part else {
            out.push_str(line);
            rest = after;
            continue;
        };
        if name == TITLE {
            let words = inner.split_whitespace().collect::<Vec<_>>().join(" ");
            title = (!words.is_empty()).then_some(words);
        } else {
            let (inside, inner) = read_summary(inner.trim_start_matches([' ', '\t']));
            title = title.or(inside);
            // One around all the others says nothing.
            let holds = inner.starts_with("### ");
            if !holds && !inner.is_empty() {
                out.push_str(&format!("\n\n{}\n\n", heading(name)));
            }
            out.push_str(&inner);
            out.push_str("\n\n");
        }
        rest = after;
    }
    (title, spaced(&out))
}

/// Without the lines at either end that say nothing, and with one at most between others.
fn spaced(text: &str) -> String {
    let (mut out, mut blank, mut code) = (String::new(), 0, false);
    for line in text.trim_end().lines() {
        code ^= line.trim_start().starts_with("```");
        if line.trim().is_empty() && !code {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        out.push_str(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_become_headings() {
        let text = "<overview>\nA `Vec<string>` game.\n</overview>\n\n<work_done>\n- One\n   - Two\n\n\n- Three </work_done>\n<checkpoint_title>Snake\nfixed</checkpoint_title>";
        assert_eq!(
            read_summary(text),
            (
                Some("Snake fixed".into()),
                "### Overview\n\nA `Vec<string>` game.\n\n### Work done\n\n- One\n   - Two\n\n- Three"
                    .into()
            )
        );
        let one = "<overview>The goal.</overview>\n\n<next_steps> None. </next_steps>";
        let read = "### Overview\n\nThe goal.\n\n### Next steps\n\nNone.";
        assert_eq!(read_summary(one), (None, read.into()));
    }

    #[test]
    fn one_around_the_others_goes() {
        let text = "<summary>\n<history>\n1. Asked\n</history>\n<checkpoint_title>T</checkpoint_title>\n</summary>";
        let read = (Some("T".into()), "### History\n\n1. Asked".into());
        assert_eq!(read_summary(text), read);
    }

    #[test]
    fn what_only_looks_like_a_tag_stays() {
        for text in [
            "Plain words.\n- a <b> c",
            "<overview> without an end",
            "<T>\nx\n</T>",
            "```\n<div>\n\n\nx\n</div>\n```",
            "    indented",
            "",
        ] {
            assert_eq!(read_summary(text), (None, text.into()), "{text}");
        }
        let code = "<work_done>\n```html\n<p>\n</p>\n```\n</work_done>";
        assert_eq!(
            read_summary(code).1,
            "### Work done\n\n```html\n<p>\n</p>\n```"
        );
        let inside = "<work_done>\nWrote `</work_done>` in a file.\n</work_done>";
        assert_eq!(
            read_summary(inside).1,
            "### Work done\n\nWrote `</work_done>` in a file."
        );
    }
}
