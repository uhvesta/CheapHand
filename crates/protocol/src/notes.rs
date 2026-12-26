//! What the user says about lines of a change, and what the session's agent answers to each.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The file as it was.
    Old,
    #[default]
    New,
}

/// A line that can be spoken about, or without a file the whole change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub file: String,
    pub side: Side,
    pub line: u32,
}

/// How a comment stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    /// Only its writer knows of it.
    #[default]
    Unsent,
    /// The agent has it.
    Sent,
    Answered,
    /// The agent's turn is over, and it said nothing to it.
    Open,
    /// Its writer is done with it.
    Resolved,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    /// Whether the agent said it.
    pub agent: bool,
    pub text: String,
    /// What the agent changed for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<Spot>,
    /// When, in milliseconds since 1970, where that is known.
    #[serde(skip_serializing_if = "is_none")]
    pub at: u64,
    /// review-base has it as well.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rb: bool,
}

/// The same thread in review-base.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RbThread {
    pub review: u64,
    /// The number of its comment there, and when that was made, in seconds: a number may be given
    /// again once its comment is deleted.
    pub id: u64,
    pub at: u64,
    /// How much of what is said there is known here.
    pub seen: usize,
    pub resolved: bool,
}

fn is_none(at: &u64) -> bool {
    *at == 0
}

/// A line of code and what was said about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub id: u64,
    /// The checkout that the file is in, or nothing for that of the session.
    pub root: String,
    pub at: Spot,
    /// The line, with the ones before and after it: it is found again by them when lines move.
    pub code: String,
    pub before: String,
    pub after: String,
    /// The line isn't in the file any more.
    pub gone: bool,
    pub said: Vec<Said>,
    pub stands: Stands,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rb: Option<RbThread>,
}

/// What the user does with comments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum NoteChange {
    Add {
        #[serde(default)]
        root: String,
        at: Spot,
        code: String,
        text: String,
    },
    Reply {
        id: u64,
        text: String,
    },
    Resolve {
        id: u64,
        on: bool,
    },
    /// Takes back what wasn't sent yet.
    Remove {
        id: u64,
    },
}

const HEAD: &str = "[Comments on the changes: ";

/// The message that takes comments to the agent. How they are answered is all said in it.
pub fn note_message(threads: &[&Thread]) -> String {
    let mut out = format!(
        "{HEAD}{}]\nDo what each one asks for. Then answer each by itself, beginning with its number:\n[#{}] what you did or found\n",
        threads.len(),
        threads.first().map_or(1, |t| t.id),
    );
    for t in threads {
        if t.at.file.is_empty() {
            let root = if t.root.is_empty() { "" } else { " in " };
            out.push_str(&format!("\n#{} the whole change{root}{}\n", t.id, t.root));
            unsent(t, &mut out);
            continue;
        }
        let gone = match (t.gone, t.at.side) {
            (true, _) => " (no longer there)",
            (_, Side::Old) => " (removed)",
            _ => "",
        };
        let root = if t.root.is_empty() { "" } else { "/" };
        out.push_str(&format!(
            "\n#{} {}{root}{}:{}{gone}\n> {}\n",
            t.id,
            t.root,
            t.at.file,
            t.at.line,
            t.code.trim(),
        ));
        unsent(t, &mut out);
    }
    out
}

/// All that wasn't sent, after what the agent said last.
fn unsent(t: &Thread, out: &mut String) {
    let last = t.said.iter().rposition(|s| s.agent);
    for s in &t.said[last.map_or(0, |i| i + 1)..] {
        out.push_str(&s.text);
        out.push('\n');
    }
}

/// How many comments a message took to the agent, and the comments, if it is one that did.
pub fn read_notes(text: &str) -> Option<(usize, &str)> {
    let (n, rest) = text.strip_prefix(HEAD)?.split_once(']')?;
    Some((
        n.parse().ok()?,
        rest.split_once("\n\n").map_or(rest, |x| x.1),
    ))
}

/// The numbers of the comments in such a message.
pub fn note_ids(comments: &str) -> Vec<u64> {
    let heads = comments.split("\n\n#").map(|c| c.trim_start_matches('#'));
    heads
        .filter_map(|c| c.split_once(' ')?.0.parse().ok())
        .collect()
}

/// The number that a line answers, and what follows it. Models don't all write it the same.
fn answer_head<'a>(line: &'a str, ids: &[u64]) -> Option<(u64, &'a str)> {
    let from = line.trim_start_matches([' ', '*', '#', '>', '-', '[', '`', '(']);
    let led = &line[..line.len() - from.len()];
    if !led.ends_with('#') {
        return None;
    }
    let digits = from.len() - from.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let id = from[..digits].parse().ok().filter(|id| ids.contains(id))?;
    let rest = &from[digits..];
    if !rest.is_empty() && !rest.starts_with([']', ')', ':', '.', '*', '`', ' ', ',']) {
        return None;
    }
    let rest = rest.trim_start_matches([']', ')', ':', '.', '*', '`', ' ', ',']);
    Some((id, rest))
}

/// Takes the answers to the comments `ids` out of what the agent wrote: what is left, and each
/// answer with the number of its comment.
pub fn read_answers(text: &str, ids: &[u64]) -> (String, Vec<(u64, String)>) {
    let mut rest = String::new();
    let mut all: Vec<(u64, String)> = Vec::new();
    let mut fence = false;
    for line in text.lines() {
        if !fence && let Some((id, first)) = answer_head(line, ids) {
            all.push((id, first.to_owned()));
        } else {
            let to = all.last_mut().map_or(&mut rest, |a| &mut a.1);
            to.push('\n');
            to.push_str(line);
        }
        fence ^= line.trim_start().starts_with("```");
    }
    for (_, a) in &mut all {
        *a = a.trim().to_owned();
    }
    all.retain(|a| !a.1.is_empty());
    (rest.trim().to_owned(), all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: u64, line: u32, text: &str) -> Thread {
        Thread {
            id,
            at: Spot {
                file: "a.rs".into(),
                line,
                ..Spot::default()
            },
            code: "  code();".into(),
            said: vec![Said {
                text: text.into(),
                ..Said::default()
            }],
            ..Thread::default()
        }
    }

    #[test]
    fn a_message_is_known_again() {
        let (a, mut b) = (thread(3, 7, "why?"), thread(12, 9, "shorter"));
        b.said.push(Said {
            agent: true,
            text: "done".into(),
            ..Said::default()
        });
        b.said.push(Said {
            text: "even shorter".into(),
            ..Said::default()
        });
        let text = note_message(&[&a, &b]);
        assert_eq!(
            text,
            "[Comments on the changes: 2]\nDo what each one asks for. Then answer each by itself, beginning with its number:\n[#3] what you did or found\n\n#3 a.rs:7\n> code();\nwhy?\n\n#12 a.rs:9\n> code();\neven shorter\n"
        );
        let mut whole = thread(4, 0, "Split it.");
        whole.at.file.clear();
        assert!(note_message(&[&whole]).ends_with("\n\n#4 the whole change\nSplit it.\n"));
        let (n, comments) = read_notes(&text).unwrap();
        assert_eq!((n, note_ids(comments)), (2, vec![3, 12]));
        assert_eq!(read_notes("[Comments"), None);
    }

    #[test]
    fn answers_are_found_however_they_are_written() {
        let ids = [3, 12];
        let said = |text: &str| read_answers(text, &ids);
        let both = vec![(3, "Because.".to_owned()), (12, "Done.\n\nReally.".into())];
        assert_eq!(
            said("[#3] Because.\n[#12] Done.\n\nReally."),
            (String::new(), both.clone())
        );
        assert_eq!(
            said("All done:\n\n**#3** Because.\n\n### #12:\nDone.\n\nReally.\n"),
            ("All done:".to_owned(), both.clone())
        );
        assert_eq!(said("- [#3]: Because.\n- (#12) Done.\n\nReally.").1, both);
        for other in ["#4 no", "3. a list", "#33 x", "#3rd", "# 3", "[#3]"] {
            let (rest, all) = said(other);
            assert!(all.is_empty(), "{other}: {all:?}");
            assert!(other == "[#3]" || rest == other.trim(), "{other}");
        }
        let code = "[#3] so:\n```\n#12 stays\n```";
        assert_eq!(said(code).1, [(3, "so:\n```\n#12 stays\n```".to_owned())]);
    }
}
