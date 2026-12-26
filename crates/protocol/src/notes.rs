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
    /// Whether an agent said it.
    pub agent: bool,
    /// The kind of chat that said it or that it was said to, such as `ask`; empty for the session's
    /// own agent.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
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
    /// The kind of chat that it is with. Without one it is with the session's agent.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub with: String,
    /// The last chat of another kind that was asked, which knows what was said until then.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// While it is with such a chat: something in it still waits to be sent to the session's agent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub waits: bool,
}

/// Whom a comment is addressed to, by a name that it begins with: `@ask why?`, or `@! ask why?`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addressed {
    /// In small letters.
    pub to: String,
    /// It can't be meant otherwise, as `@name` can: that may be a word of the code.
    pub sure: bool,
    /// What is said to them.
    pub text: String,
}

/// Reads whom a comment is addressed to, if it may be somebody.
pub fn addressed(text: &str) -> Option<Addressed> {
    let rest = text.trim_start().strip_prefix('@')?;
    let (sure, rest) = match rest.strip_prefix('!') {
        Some(r) => (true, r.trim_start_matches([' ', '\t'])),
        None => (false, rest),
    };
    let name = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    let end = rest.find(|c| !name(c)).unwrap_or(rest.len());
    let (to, said) = rest.split_at(end);
    let said = match said.chars().next() {
        Some(':' | ',') => &said[1..],
        Some(c) if !c.is_whitespace() => return None,
        _ => said,
    };
    (!to.is_empty()).then(|| Addressed {
        to: to.to_lowercase(),
        sure,
        text: said.trim().to_owned(),
    })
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
        out.push_str(&format!("\n#{} {}", t.id, place_of(t)));
        unsent(t, &mut out);
    }
    out
}

/// Where in the code a comment is, with its line.
pub fn place_of(t: &Thread) -> String {
    if t.at.file.is_empty() {
        let root = if t.root.is_empty() { "" } else { " in " };
        return format!("the whole change{root}{}\n", t.root);
    }
    let gone = match (t.gone, t.at.side) {
        (true, _) => " (no longer there)",
        (_, Side::Old) => " (removed)",
        _ => "",
    };
    let root = if t.root.is_empty() { "" } else { "/" };
    format!(
        "{}{root}{}:{}{gone}\n> {}\n",
        t.root,
        t.at.file,
        t.at.line,
        t.code.trim(),
    )
}

/// All that wasn't sent, after what the agent said last. What was said with others about it comes
/// along, since the agent knows nothing of that.
fn unsent(t: &Thread, out: &mut String) {
    let last = t.said.iter().rposition(|s| s.agent && s.by.is_empty());
    for s in &t.said[last.map_or(0, |i| i + 1)..] {
        let text = match (s.agent, s.by.as_str()) {
            (_, "") => s.text.clone(),
            (true, by) => format!("(@{by} answered: {})", s.text),
            (false, by) => format!("(asked before, of @{by}: {})", s.text),
        };
        out.push_str(&text);
        out.push('\n');
    }
}

/// The message that takes what is new in a thread to the chat that it is with. The first one says
/// what it is about, beginning with `about`: where the change is.
pub fn question_message(t: &Thread, about: Option<&str>) -> String {
    let first = about.is_some();
    let own = |s: &&Said| s.agent && s.by == t.with;
    let from = if first {
        0
    } else {
        { t.said.iter().rposition(|s| own(&s)) }.map_or(0, |i| i + 1)
    };
    let mut out = String::new();
    if let Some(about) = about {
        out.push_str(&format!(
            "I am reviewing a change. {about}\nMy question is about {}",
            place_of(t)
        ));
    }
    let last = t.said.len().saturating_sub(1);
    for (i, s) in t.said.iter().enumerate().skip(from) {
        let text = addressed(&s.text).filter(|a| !s.agent && a.to == s.by);
        let text = text.map_or_else(|| s.text.clone(), |a| a.text);
        let text = match (s.agent, s.by.as_str()) {
            (true, "") => format!("(The agent that wrote the change said: {text})"),
            (true, by) => format!("(@{by} said: {text})"),
            (false, _) if i < last && first => format!("(I said before: {text})"),
            _ => text,
        };
        out.push('\n');
        out.push_str(&text);
        out.push('\n');
    }
    out.trim().to_owned()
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
    fn a_name_in_front_says_whom_it_is_for() {
        let to = |t: &str| addressed(t).map(|a| (a.to, a.sure, a.text));
        let is = |n: &str, sure, t: &str| Some((n.to_owned(), sure, t.to_owned()));
        assert_eq!(to("@ask why twice?"), is("ask", false, "why twice?"));
        assert_eq!(to("@! ask why?"), is("ask", true, "why?"));
        assert_eq!(to("@!ask: why?"), is("ask", true, "why?"));
        assert_eq!(to(" @Ask\nwhy?"), is("ask", false, "why?"));
        assert_eq!(to("@ask"), is("ask", false, ""));
        assert_eq!(to("@ü-1 x"), is("ü-1", false, "x"));
        for none in [
            "ask why",
            "@",
            "@ ask",
            "@types/node is old",
            "a @ask",
            "@!",
            "@ask.md x",
        ] {
            assert_eq!(to(none), None, "{none}");
        }
    }

    #[test]
    fn a_question_goes_to_its_chat_and_with_the_thread_to_the_agent() {
        let say = |agent, by: &str, text: &str| Said {
            agent,
            by: by.into(),
            text: text.into(),
            ..Said::default()
        };
        let mut t = thread(3, 7, "");
        t.with = "ask".into();
        t.said = vec![say(false, "ask", "@ask why?")];
        assert_eq!(
            question_message(&t, Some("It is there.\n")),
            "I am reviewing a change. It is there.\n\nMy question is about a.rs:7\n> code();\n\nwhy?"
        );
        t.said.push(say(true, "ask", "Because."));
        t.said.push(say(false, "ask", "since when?"));
        assert_eq!(question_message(&t, None), "since when?");
        t.said.push(say(true, "ask", "Always."));
        t.said.push(say(false, "", "then take it out"));
        t.with.clear();
        let all = note_message(&[&t]);
        let end = "#3 a.rs:7\n> code();\n(asked before, of @ask: @ask why?)\n(@ask answered: Because.)\n(asked before, of @ask: since when?)\n(@ask answered: Always.)\nthen take it out\n";
        assert!(all.ends_with(end), "{all}");
        // A thread of the agent's in which somebody else is asked.
        t.said = vec![
            say(false, "", "shorter"),
            say(true, "", "Done."),
            say(false, "ask", "@ask is it?"),
        ];
        t.with = "ask".into();
        assert!(question_message(&t, Some("")).ends_with(
            "(I said before: shorter)\n\n(The agent that wrote the change said: Done.)\n\nis it?"
        ));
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
