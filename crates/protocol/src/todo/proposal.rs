//! Items that an agent proposes in a chat. They are a block in its answer, and nothing in the tree
//! until the person adds them.

use super::{Mark, TodoNew};

/// How a model writes them down, for its ears.
pub const FORMAT: &str = "```todo\n- A short title\n  Done when: what is true once it is done\n  Notes: what whoever does it has to know, if anything\n  - One that is a part of it\n    Done when: …\n```";

/// Reads `title`, and a mark in brackets at its end.
fn titled(text: &str) -> TodoNew {
    let text = text.trim();
    let text = ["[ ]", "[x]"]
        .iter()
        .find_map(|b| text.strip_prefix(b))
        .unwrap_or(text)
        .trim();
    let (title, mark) = match text.strip_suffix(')').and_then(|t| t.rsplit_once('(')) {
        Some((t, "draft")) => (t, Mark::Draft),
        Some((t, "incomplete" | "incomplete spec")) => (t, Mark::Incomplete),
        _ => (text, Mark::Ready),
    };
    TodoNew {
        title: title.trim().trim_matches('*').trim().to_owned(),
        mark,
        ..TodoNew::default()
    }
}

/// What follows a word such as `Done when:`, whatever its case.
fn after<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let line = line.trim_start_matches("**");
    let head = line.get(..word.len())?;
    let rest = head
        .eq_ignore_ascii_case(word)
        .then(|| &line[word.len()..])?;
    let rest = rest.trim_start_matches('*').strip_prefix(':')?;
    Some(rest.trim_start_matches('*').trim())
}

/// The items in the last block marked `todo` of an answer. `None` if there is none, or nothing in it.
pub fn items_in(answer: &str) -> Option<Vec<TodoNew>> {
    let mut found = None;
    let mut lines = answer.lines();
    while let Some(l) = lines.next() {
        let l = l.trim_start();
        let fence: String = l.chars().take_while(|c| *c == '`').collect();
        if fence.len() < 3 {
            continue;
        }
        let ours = l[fence.len()..].trim() == "todo";
        let block: Vec<&str> = lines
            .by_ref()
            .take_while(|b| !(b.trim_start().starts_with(&fence) && b.trim().len() == fence.len()))
            .collect();
        if ours {
            found = Some(read(&block)).filter(|f| !f.is_empty()).or(found);
        }
    }
    found
}

/// Which of the words of an item a line goes on with.
#[derive(Clone, Copy)]
enum Part {
    Title,
    Done,
    Notes,
}

fn read(lines: &[&str]) -> Vec<TodoNew> {
    let mut top: Vec<TodoNew> = Vec::new();
    // The indents of the items that the next one may be in.
    let mut open: Vec<usize> = Vec::new();
    let mut part = Part::Title;
    for l in lines {
        let l = l.replace('\t', "    ");
        let text = l.trim();
        let indent = l.len() - l.trim_start().len();
        if text.is_empty() {
            continue;
        }
        let bullet = text.strip_prefix("- ").or_else(|| text.strip_prefix("* "));
        let word = bullet.unwrap_or(text);
        let (done, notes) = (after(word, "Done when"), after(word, "Notes"));
        if let (Some(b), None, None) = (bullet, done, notes) {
            while open.last().is_some_and(|i| *i >= indent) {
                open.pop();
            }
            let to = last(&mut top, open.len());
            to.push(titled(b));
            open.push(indent);
            part = Part::Title;
            continue;
        }
        let Some(it) = last(&mut top, open.len().saturating_sub(1)).last_mut() else {
            continue;
        };
        let more = if let Some(d) = done {
            part = Part::Done;
            d
        } else if let Some(n) = notes {
            part = Part::Notes;
            n
        } else {
            word
        };
        let into = match part {
            Part::Done => &mut it.done_when,
            Part::Title | Part::Notes => &mut it.notes,
        };
        if !into.is_empty() {
            into.push('\n');
        }
        into.push_str(more);
    }
    top
}

/// The list that is `deep` levels down, always the last one.
fn last(top: &mut Vec<TodoNew>, deep: usize) -> &mut Vec<TodoNew> {
    let mut at = top;
    for _ in 0..deep {
        if at.is_empty() {
            break;
        }
        let end = at.len() - 1;
        at = &mut at[end].items;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(all: &[TodoNew], deep: usize) -> String {
        let line = |t: &TodoNew| {
            format!(
                "{}{} | {} | {} | {:?}\n{}",
                "  ".repeat(deep),
                t.title,
                t.done_when,
                t.notes,
                t.mark,
                show(&t.items, deep + 1)
            )
        };
        all.iter().map(line).collect()
    }

    #[test]
    fn items_are_read_as_models_write_them() {
        let answer = "So:\n\n```todo\n- Old\n```\n\nBetter:\n```todo\n- **Checkout**\n  Done when: a customer can pay\n  - Coupon codes\n    - Done when: a code comes off once\n    Notes: see src/cart.rs\n    and the help page\n  - Refunds (draft)\n* Accounts (incomplete)\n\n  - Sign in\n```\nFine?";
        let got = show(&items_in(answer).unwrap(), 0);
        assert_eq!(
            got,
            "Checkout | a customer can pay |  | Ready\n  Coupon codes | a code comes off once | see src/cart.rs\nand the help page | Ready\n  Refunds |  |  | Draft\nAccounts |  |  | Incomplete\n  Sign in |  |  | Ready\n"
        );
        assert_eq!(items_in("```todo\n```\nno items"), None);
        assert_eq!(items_in("```rust\n- not one\n```"), None);
        assert_eq!(items_in("no block"), None);
        // One that is still being written, and one that begins further in.
        let got = items_in("```todo\n    - a\n      Done when: b\n      - c").unwrap();
        assert_eq!(
            show(&got, 0),
            "a | b |  | Ready\n  c |  |  | Ready\n".replace("  c", "  c")
        );
        assert_eq!(items_in(FORMAT).unwrap()[0].items.len(), 1);
    }
}
