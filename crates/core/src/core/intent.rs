//! What the user wants of a session, and the chats beside it: one for questions, and one to work
//! that intent out.
//!
//! What the agent was told of either is read off the conversation itself, so that a summary, an
//! edit or a copy that lost it is noticed, and it is told again word for word.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{Event, IntentState, IntentTo};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Core, Fx, aim_path, aside};
use crate::config::write_whole;
use crate::skills::{INTENT_TEXT, split_front};
use crate::store::session_dir;
use crate::transcript::Item;

const BEGIN: &str = "<intent>";
const END: &str = "</intent>";
const CLEARED: &str = "The user cleared their intent for this session: it no longer holds. What they asked for in messages does.";
const ORIENTED: &str = "This is a chat beside";

/// What a chat is for that works out an intent.
const FIND_OUT: &str = " Here the user finds out with you what there is to know, before that session's agent builds anything. Once they think that it is enough, they start the skill intent, which makes a spec of it. Until then write none.";
/// Begins what the agent hears when the user starts that skill.
const STARTED: &str = "The user started the skill intent.";
/// Where its spec goes. It isn't in the skill, so that no change to that can keep it from being found.
const SHOW: &str = "Put the spec at the end of your answer, in a block that begins with ```intent and ends with ```. The user can change it there and pin it to the session, whose agent then goes by it.";
/// The same in a session that is a draft in the tree.
const SHOW_DRAFT: &str = "Put the spec at the end of your answer, in a block that begins with ```intent and ends with ```. It becomes the intent of this session, where the user can change it. An agent works on it here once they mark it as ready. If it is more than one agent should do at once, say in a sentence what it falls into, and that you can lay that out under this session.";

/// How much of the end of the other conversation a chat beside it begins with, in bytes.
const TAIL: usize = 2_000;
/// How many earlier versions are kept.
const MOST_PAST: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Intent {
    pub text: String,
    pub state: IntentState,
    /// One that isn't pinned yet.
    pub draft: String,
    /// The versions before this one, the latest last.
    pub past: Vec<Was>,
    /// It is to be told, though it isn't pinned any more.
    owed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Was {
    text: String,
    state: IntentState,
}

/// A chat beside another session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Beside {
    /// The session it is beside.
    pub main: String,
    pub title: String,
    /// It works out the intent of that session.
    pub intent: bool,
    /// Its first message says all that it is about.
    pub brief: bool,
}

/// The file with what was said in the session that the chat `id` is beside.
pub fn said_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("said.md")
}

fn intent_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("intent.json")
}

pub(crate) fn load_intent(home: &Path, id: &str) -> Intent {
    let text = fs::read_to_string(intent_path(home, id)).ok();
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(crate) fn save_intent(home: &Path, id: &str, i: &Intent) -> std::io::Result<()> {
    fs::create_dir_all(session_dir(home, id))?;
    write_whole(&intent_path(home, id), &json!(i).to_string())
}

/// Keeps a draft for a session that isn't open.
pub fn keep_draft(home: &Path, id: &str, text: &str) -> std::io::Result<()> {
    let i = Intent {
        draft: text.trim().to_owned(),
        ..load_intent(home, id)
    };
    save_intent(home, id, &i)
}

pub(super) fn block(text: &str) -> String {
    let text = text.replace(END, "</ intent>");
    format!("{BEGIN}\n{}\n{END}", text.trim())
}

/// The last things that were said in a conversation, without what is in blocks.
fn end_of(said: &str) -> String {
    let mut open = String::new();
    let mut words = String::new();
    for l in said.lines() {
        let fence: String = l.chars().take_while(|c| *c == '`').collect();
        if !open.is_empty() {
            if l == open {
                open.clear();
            }
        } else if fence.len() > 2 {
            open = fence;
        } else if !(l.is_empty() && words.ends_with("\n\n")) {
            words.push_str(l);
            words.push('\n');
        }
    }
    let words = words.trim();
    let from = words.ceil_char_boundary(words.len().saturating_sub(TAIL));
    match words[from..].split_once('\n') {
        // From a line's beginning, where there is one.
        Some((_, t)) if from > 0 => t.trim().to_owned(),
        _ => words[from..].to_owned(),
    }
}

/// A line's label, such as `done when`, without the marks around it.
fn label(line: &str) -> Option<&'static str> {
    let bare: String = line
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '#' | '`' | '>'))
        .collect();
    let bare = bare.trim_start_matches(|c: char| c == '-' || c.is_whitespace());
    let (l, _) = bare.split_once(':')?;
    let l = l.trim().to_lowercase();
    ["what", "why", "done when", "leave alone", "found", "open"]
        .into_iter()
        .find(|k| *k == l)
}

/// Whether it says more than its labels.
fn says_something(text: &str) -> bool {
    text.lines().any(|l| {
        let rest = label(l).map_or(l, |_| l.split_once(':').map_or("", |x| x.1));
        rest.chars().any(char::is_alphanumeric)
    })
}

/// What the agent hears when the user starts the skill intent, with the words behind it. `file` is
/// read anew each time, since the user may have changed it. `draft` says that the session is one in
/// the tree itself, and no chat beside another.
pub(crate) fn intent_skill(file: Option<&Path>, words: &str, draft: bool) -> String {
    let text = file.and_then(|f| fs::read_to_string(f).ok());
    let text = text.unwrap_or_else(|| INTENT_TEXT.to_owned());
    let body = split_front(&text).map_or(text, |(_, body)| body);
    let from = file.map_or(String::new(), |f| format!(" It is in {}.", f.display()));
    let show = if draft { SHOW_DRAFT } else { SHOW };
    let told = aside(&format!("{STARTED}{from}\n\n{}\n\n{show}", body.trim()));
    format!("/intent {words}").trim_end().to_owned() + "\n\n" + &told
}

/// The intent in an answer of the model's: the last block marked as one. Where it was asked for one,
/// the lines that begin as its lines do are it too.
pub(crate) fn intent_in(answer: &str, asked: bool) -> Option<String> {
    let lines: Vec<&str> = answer.lines().collect();
    let fence = |l: &str| {
        let l = l.trim_start();
        let c = l.chars().next().filter(|c| matches!(c, '`' | '~'))?;
        let n = l.chars().take_while(|x| *x == c).count();
        (n >= 3).then(|| (c, n, l[n..].trim().to_lowercase()))
    };
    let mut found = None;
    let mut at = 0;
    while at < lines.len() {
        let Some((c, n, info)) = fence(lines[at]) else {
            at += 1;
            continue;
        };
        let ends = |l: &&str| fence(l).is_some_and(|f| f.0 == c && f.1 >= n && f.2.is_empty());
        let body = &lines[at + 1..];
        // One that isn't closed goes to the end.
        let len = body.iter().position(ends).unwrap_or(body.len());
        if info.trim_end_matches(':') == "intent" {
            found = Some(body[..len].join("\n"));
        }
        at += len + 2;
    }
    let tagged = || {
        let (_, rest) = answer.rsplit_once(BEGIN)?;
        Some(rest.split_once(END).map_or(rest, |x| x.0).to_owned())
    };
    let labelled = || {
        let first = lines.iter().rposition(|l| label(l) == Some("what"))?;
        let last = lines.iter().rposition(|l| label(l).is_some())?;
        (last > first).then_some(())?;
        // The last one goes on until an empty line.
        let more = lines[last..].iter().position(|l| l.trim().is_empty());
        let end = more.map_or(lines.len(), |m| last + m);
        let text = lines[first..end].join("\n");
        Some(text.replace("**", "").replace("__", ""))
    };
    let text = found.or_else(tagged).or_else(|| asked.then(labelled)?)?;
    let text = without_blanks(&text);
    says_something(&text).then_some(text)
}

/// Whether what stands after a label only says that its writer doesn't know.
fn is_blank(says: &str) -> bool {
    /// As in "not yet known" and "to be decided".
    const OPEN: [&str; 14] = [
        "agreed",
        "clarified",
        "clear",
        "confirmed",
        "decided",
        "defined",
        "determined",
        "discussed",
        "known",
        "sure",
        "specified",
        "stated",
        "tbd",
        "worked",
    ];
    const ALONE: [&str; 6] = [
        "tbd",
        "unknown",
        "unclear",
        "undefined",
        "unspecified",
        "undecided",
    ];
    let low = says.to_lowercase();
    let mut words = low
        .split(|c: char| !c.is_alphanumeric() && c != '/')
        .filter(|w| !w.is_empty());
    let first = words.next();
    let rest: Vec<_> = words.clone().take(3).collect();
    let open = |w: Option<&&str>| w.is_some_and(|w| OPEN.contains(w));
    match (first, rest.as_slice()) {
        (None, _) | (Some("none" | "n/a" | "nothing"), [] | ["yet", ..]) => true,
        (Some("not"), ["yet", r @ ..]) => r.is_empty() || open(r.first()),
        (Some("yet"), ["to", "be", w, ..]) => open(Some(w)),
        (Some("to"), ["be", w, ..]) | (Some("not"), [w, ..]) => open(Some(w)),
        (Some(w), _) => ALONE.contains(&w),
    }
}

/// The text without the lines that are left open. Without saying what is wanted it is none at all.
fn without_blanks(text: &str) -> String {
    // What goes on from a line with a label goes with it.
    let mut parts: Vec<(Option<&str>, Vec<&str>)> = vec![(None, Vec::new())];
    for l in text.trim().lines() {
        match label(l) {
            Some(name) => parts.push((Some(name), vec![l])),
            None => parts.last_mut().expect("there is one").1.push(l),
        }
    }
    let says = |(name, lines): &(Option<&str>, Vec<&str>)| {
        let Some(name) = name else { return true };
        let first = lines[0].split_once(':').map_or("", |x| x.1);
        // Points may begin on the next line.
        let more = lines[1..].iter().copied();
        let mut all = std::iter::once(first)
            .chain(more)
            .skip_while(|l| bare(l).is_empty())
            .take(1);
        // What is open may well be "not decided yet" and more.
        all.any(|l| match *name {
            "open" => !matches!(bare(l).as_str(), "" | "none" | "nothing" | "n/a"),
            _ => !is_blank(l),
        })
    };
    if parts.iter().any(|p| p.0 == Some("what") && !says(p)) {
        return String::new();
    }
    parts.retain(says);
    let lines: Vec<_> = parts.into_iter().flat_map(|p| p.1).collect();
    lines.join("\n").trim().to_owned()
}

/// A line in small letters, without the marks around it.
fn bare(line: &str) -> String {
    let marks = |c: char| !c.is_alphanumeric();
    line.trim_matches(marks).to_lowercase()
}

/// The asides of the harness in a message.
fn asides(text: &str) -> impl Iterator<Item = &str> {
    let parts = super::by_whom(text).into_iter();
    parts.filter(|(theirs, _)| !theirs).map(|(_, t)| t)
}

/// Whether the user started the skill with this message.
fn asks_for_intent(text: &str) -> bool {
    asides(text).any(|a| a.starts_with(STARTED))
}

impl Core {
    /// The intent as the agent has it in its conversation.
    fn heard_intent(&self) -> Option<String> {
        let (mut now, mut asked) = (None, false);
        for i in &self.items {
            match i {
                Item::User { text, .. } => {
                    asked = asks_for_intent(text);
                    for a in asides(text) {
                        if a.contains(CLEARED) {
                            now = None;
                        } else if let Some((_, rest)) = a.rsplit_once(BEGIN) {
                            let t = rest.split_once(END).map_or(rest, |x| x.0);
                            now = Some(t.trim().to_owned());
                        }
                    }
                }
                Item::Assistant { text, .. } if self.works_out() => {
                    now = intent_in(text, asked).or(now);
                }
                _ => {}
            }
        }
        now
    }

    fn works_out(&self) -> bool {
        self.beside.as_ref().is_some_and(|b| b.intent)
    }

    /// The conversation isn't what it was: what the agent knows is read off it again.
    pub(super) fn mind_intent(&mut self) {
        self.told_intent = self.heard_intent();
        self.oriented = self.items.iter().any(|i| {
            matches!(i, Item::User { text, .. } if asides(text).any(|a| a.starts_with(ORIENTED)))
        });
    }

    /// What the agent still has to hear of the intent and of where it is. It counts as told.
    pub(super) fn intent_word(&mut self) -> Option<String> {
        if let Some(b) = self.beside.clone() {
            return self.word_beside(&b);
        }
        // It may have got its place in the tree while it is open.
        self.opts.intent |= !self.opts.child && aim_path(&self.opts.home, &self.session).exists();
        if self.opts.intent {
            return self.word_of_aim();
        }
        let i = &mut self.intent;
        let holds = i.state == IntentState::Pinned || i.state == IntentState::Held && i.owed;
        let owed = std::mem::take(&mut i.owed);
        if !holds {
            let gone = !matches!(i.state, IntentState::Pinned | IntentState::Held);
            return (gone && self.told_intent.take().is_some()).then(|| CLEARED.to_owned());
        }
        let text = i.text.trim().to_owned();
        if owed {
            self.keep_intent();
        }
        let was = self.told_intent.replace(text.clone());
        if was.as_ref() == Some(&text) {
            return None;
        }
        let head = match (was, self.opts.child) {
            (Some(_), _) => {
                "The user changed their intent. This one holds now, in place of the earlier one:"
            }
            (None, true) => {
                "What the user wants of the whole work that your task is a part of. The task goes before it where the two differ:"
            }
            (None, false) => {
                "The user pinned their intent for this session. It holds until they change it, and what they ask for in a message goes before it:"
            }
        };
        Some(format!("{head}\n{}", block(&text)))
    }

    fn word_beside(&mut self, b: &Beside) -> Option<String> {
        let mut out = Vec::new();
        let at = said_path(&self.opts.home, &self.session);
        let said = fs::read_to_string(&at).unwrap_or_default();
        let lines = said.lines().count();
        if !std::mem::replace(&mut self.oriented, true) {
            let title = match b.title.trim() {
                "" => "session".to_owned(),
                t => format!("session \"{t}\""),
            };
            let mut text = format!(
                "{ORIENTED} the user's {title}, which goes on by itself and hears nothing of what is said here."
            );
            let tail = end_of(&said).replace(BEGIN, "< intent>");
            let at = at.display();
            if tail.is_empty() {
                text.push_str(" Nothing was said there yet.");
            } else if b.brief {
                text.push_str(&format!(" What was said there is in {at}, {lines} lines. Search it where the reason for something may have been told."));
            } else if tail == said.trim() {
                // There is nothing to look up.
                text.push_str(&format!(" This is all that was said there so far; {at} is kept up to date with it:\n\n{tail}"));
            } else {
                text.push_str(&format!(" What was said there is in {at}, {lines} lines, kept up to date; search it, or read the part you need. This is its end, without what the tools gave:\n\n{tail}"));
            }
            // The prompts of these say it.
            let told = self.profile.as_ref();
            if !told.is_some_and(|p| matches!(p.kind.as_str(), "ask" | "side" | "intent")) {
                text.push_str("\n\nYou share that session's folder. Look at whatever helps, and change files only if the user asks for it here.");
            }
            if b.intent {
                text.push_str(FIND_OUT);
            }
            out.push(text);
        } else if lines != self.said_lines {
            let at = at.display();
            out.push(format!("{at} has {lines} lines now."));
        }
        self.said_lines = lines;
        if b.intent {
            let i = load_intent(&self.opts.home, &b.main);
            let pinned = matches!(i.state, IntentState::Pinned | IntentState::Held);
            let now = match i.draft.trim() {
                "" if pinned => i.text.trim(),
                d => d,
            };
            if !now.is_empty() && self.told_intent.as_deref() != Some(now) {
                self.told_intent = Some(now.to_owned());
                out.push(format!(
                    "The intent as it stands, by the user's hand:\n{}",
                    block(now)
                ));
            }
        }
        (!out.is_empty()).then(|| out.join("\n\n"))
    }

    /// The intent of an answer goes to the session that it is for.
    pub(super) fn find_intent(&mut self, answer: &str, fx: &mut Fx) {
        if !self.works_out() && !self.opts.intent {
            return;
        }
        if let Some(draft) = intent_in(answer, asks_for_intent(&self.sent)) {
            if self.works_out() {
                self.told_intent = Some(draft.clone());
            }
            fx.events.push(Event::Intent {
                text: String::new(),
                state: IntentState::None,
                draft,
            });
        }
    }

    fn keep_intent(&self) {
        // A file that can't be written costs only the way back after a restart.
        let _ = save_intent(&self.opts.home, &self.session, &self.intent);
    }

    pub(super) fn push_intent(&self, fx: &mut Fx) {
        let i = &self.intent;
        fx.events.push(Event::Intent {
            text: i.text.clone(),
            state: i.state,
            draft: i.draft.clone(),
        });
    }

    pub(super) fn has_intent(&self) -> bool {
        self.intent.state != IntentState::None || !self.intent.draft.is_empty()
    }

    pub(super) fn change_intent(&mut self, to: IntentTo, text: &str, fx: &mut Fx) {
        use IntentState::{Cleared, Held, None, Pinned};
        if self.beside.is_some() || self.opts.child {
            return fx.note("An intent is for a session, and this is a chat beside one.");
        }
        let told = self.told_intent.is_some();
        let i = &mut self.intent;
        let text = text.trim();
        let was = Was {
            text: i.text.clone(),
            state: i.state,
        };
        match to {
            IntentTo::Draft => {
                let pinned = i.state == Pinned && i.text == text;
                text.clone_into(&mut i.draft);
                if pinned {
                    i.draft.clear();
                }
            }
            IntentTo::Pin => {
                let next = [text, i.draft.trim(), i.text.trim()]
                    .into_iter()
                    .find(|t| !t.is_empty())
                    .map(str::to_owned);
                let Some(next) = next else {
                    return fx.note("There is no intent to pin yet. /intent opens a chat to work it out, and /intent pin TEXT pins your own words.");
                };
                // One that only stopped being pinned leaves a newer draft as it is.
                if (was.state, &was.text) != (Held, &next) {
                    i.draft.clear();
                }
                if was.state != None && (was.state, &was.text) != (Pinned, &next) {
                    i.past.push(was);
                }
                i.owed = true;
                (i.text, i.state) = (next, Pinned);
            }
            IntentTo::Unpin if i.state != Pinned => return fx.note("No intent is pinned."),
            IntentTo::Unpin => i.state = Held,
            IntentTo::Clear if matches!(i.state, Pinned | Held) => {
                i.past.push(was);
                i.state = Cleared;
            }
            // Nobody wants it back.
            IntentTo::Clear if i.state == Cleared => {
                i.text.clear();
                i.state = None;
            }
            IntentTo::Clear if !i.draft.is_empty() => i.draft.clear(),
            IntentTo::Clear => return fx.note("There is no intent to clear."),
            IntentTo::Back => {
                let Some(w) = i.past.pop() else {
                    return fx.note("There is no earlier intent to go back to.");
                };
                (i.text, i.state) = (w.text, w.state);
                // One that wasn't pinned is only told again if the agent was told that it is gone.
                i.owed = i.state == Held && !told;
            }
        }
        let over = i.past.len().saturating_sub(MOST_PAST);
        i.past.drain(..over);
        self.keep_intent();
        self.push_intent(fx);
        self.say_intent(fx);
    }

    /// While the model works it hears of a change at its next step, and otherwise with the next
    /// message.
    pub(super) fn say_intent(&mut self, fx: &mut Fx) {
        if !self.running || self.compacting || self.stopping || self.stage != super::Stage::None {
            return;
        }
        if let Some(word) = self.intent_word() {
            self.deliver(aside(&word), fx);
        }
    }

    /// A sub-agent takes over what holds in the session it works for.
    pub fn heed(&mut self, main: &Self, fx: &mut Fx) {
        let had = self.has_intent();
        self.intent = Intent {
            text: main.intent.text.clone(),
            state: main.intent.state,
            ..Intent::default()
        };
        if had || self.has_intent() {
            // It may go on by itself later, and knows of it by then.
            self.keep_intent();
        }
        self.say_intent(fx);
    }

    /// The intent of a session that is opened again, or a copy of another.
    pub fn recall_intent(&mut self) {
        self.intent = load_intent(&self.opts.home, &self.session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_intent_is_found_in_an_answer() {
        let one = "Fine.\n\n```intent\nWhat: a\nDone when: b\n```\nPin it?";
        assert_eq!(
            intent_in(one, true).as_deref(),
            Some("What: a\nDone when: b")
        );
        // The last one, whatever other blocks there are.
        let two = format!("```sh\n```intent\nls\n```\n{one}\n~~~ Intent:\nWhat: c\n~~~\n");
        assert_eq!(intent_in(&two, true).as_deref(), Some("What: c"));
        let open = "```intent\nWhat: a\nWhy: b";
        assert_eq!(intent_in(open, true).as_deref(), Some("What: a\nWhy: b"));
        let bare = "Here it is:\n\n- **What:** the ü shop\n- **Done when:** it pays\n  and prints\n\nIs that right?";
        assert_eq!(
            intent_in(bare, true).as_deref(),
            Some("- What: the ü shop\n- Done when: it pays\n  and prints")
        );
        // A line that is left open isn't one.
        let some = "```intent\nWhat: a\nWhy: Not yet known\n  and more\nDone when: b\nLeave alone: None\n```";
        assert_eq!(
            intent_in(some, true).as_deref(),
            Some("What: a\nDone when: b")
        );
        let kept = "```intent\nWhat: a\nLeave alone: Nothing to do with prices changes\n```";
        assert!(intent_in(kept, true).unwrap().contains("prices"));
        let points = "```intent\nWhat:\n- a\nFound:\n- `src/a.rs:3` adds up\nLeave alone:\nOpen: Not decided yet whether b\n```";
        assert_eq!(
            intent_in(points, false).as_deref(),
            Some("What:\n- a\nFound:\n- `src/a.rs:3` adds up\nOpen: Not decided yet whether b")
        );
        assert_eq!(
            intent_in("```intent\nWhat: a\nOpen: None.\n```", true).as_deref(),
            Some("What: a")
        );
        // Nobody asked for one, so it only looks like it.
        assert_eq!(intent_in(bare, false), None);
        let tagged = "<intent>What: x</intent> ok";
        assert_eq!(intent_in(tagged, true).as_deref(), Some("What: x"));
    }

    #[test]
    fn a_line_that_is_left_open() {
        for t in [
            "",
            "…",
            "Unknown.",
            "TBD",
            "not yet known, ask",
            "To be decided",
            "None",
            "N/A",
            "Yet to be agreed on",
            "nothing yet",
        ] {
            assert!(is_blank(t), "{t}");
        }
        for t in [
            "To be able to pay",
            "Not one test fails",
            "Nothing is charged twice",
            "None of the tests change",
            "Not yet paid orders show in red",
        ] {
            assert!(!is_blank(t), "{t}");
        }
    }

    #[test]
    fn the_end_of_a_conversation_is_what_was_said() {
        let said =
            "\n## You\n\ncount\n\n```\n$ seq 3\n```\n\n````text\n1\n```\n3\n````\n\nDone, ü.\n";
        assert_eq!(end_of(said), "## You\n\ncount\n\nDone, ü.");
        let long = format!("{}\nlast ü", "ü".repeat(TAIL));
        assert_eq!(end_of(&long), "last ü");
        assert!(end_of(&"ü".repeat(TAIL)).len() <= TAIL);
    }

    #[test]
    fn what_only_looks_like_one_is_none() {
        for t in [
            "",
            "What: do you want?",
            "```intent\n```",
            "```intent\nWhat: …\nWhy: …\n```",
            "What do you mean by \"done when\"?",
            // What a small model made of it when nothing was known.
            "```intent\nWhat: Not yet known. Start by finding out what problem the session is about.\nWhy: The session asked for work but gave no goal, files, or error.\nDone when: We agree on the problem and where its code lives.\nLeave alone: Nothing in this folder yet; it is empty.\n```",
            "```intent\n- **What:** TBD\n- **Why:** a\n```",
        ] {
            assert_eq!(intent_in(t, true), None, "{t:?}");
        }
    }
}
