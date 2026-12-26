//! What the user wants of a session, and the chats beside it.

use std::sync::{Mutex, PoisonError};

use cheaphand_protocol::{IntentState, OpenSession, addressed, item_name};

use crate::chat::Chat;

/// The intent of a session, as the session has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Intent {
    pub text: String,
    pub state: IntentState,
    /// One that isn't pinned yet.
    pub draft: String,
}

impl Intent {
    /// Whether the agent goes by it.
    pub fn holds(&self) -> bool {
        matches!(self.state, IntentState::Pinned | IntentState::Held)
    }

    /// The one to go on working out: the draft, or else what holds.
    pub fn latest(&self) -> &str {
        match self.draft.as_str() {
            "" if self.holds() => &self.text,
            d => d,
        }
    }

    /// What an intent comes to on one line.
    pub fn line_of(text: &str) -> String {
        let line = text.lines().find(|l| !l.trim().is_empty());
        let line = line
            .unwrap_or_default()
            .trim_start_matches(['#', '-', '*', ' ']);
        cheaphand_text::first_line(line.strip_prefix("What: ").unwrap_or(line), 200)
    }

    /// About how many tokens a text takes.
    pub fn tokens_of(text: &str) -> u64 {
        text.trim().len().div_ceil(4) as u64
    }
}

/// An answer without the draft of an intent in it, for where that shows by itself. While it is `live`,
/// what may become the beginning of one is held back.
pub(crate) fn but_draft(answer: &str, live: bool) -> String {
    const OPENS: &str = "```intent";
    let mut out: Vec<&str> = Vec::new();
    let (mut within, mut cut) = (false, false);
    for l in answer.lines() {
        let bare = l.trim();
        if within {
            within = !(bare.len() > 2 && bare.chars().all(|c| c == '`'));
        } else if bare.trim_end_matches(':').eq_ignore_ascii_case(OPENS) {
            (within, cut) = (true, true);
            // What comes after it is a paragraph of its own.
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push("");
            }
        } else if !(cut && bare.is_empty() && out.last().is_none_or(|l| l.trim().is_empty())) {
            out.push(l);
        }
    }
    if live
        && !answer.ends_with('\n')
        && out
            .last()
            .is_some_and(|l| !l.trim().is_empty() && OPENS.starts_with(l.trim()))
    {
        (cut, _) = (true, out.pop());
    }
    if !cut {
        return answer.to_owned();
    }
    let text = out.join("\n").trim_end().to_owned();
    if text.is_empty() && !live {
        return "The draft is below.".to_owned();
    }
    text
}

/// What a chat beside a session is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Questions, which the session learns nothing of.
    Chat,
    /// To work out what is wanted of the session.
    Intent,
    /// Another kind, by its name.
    Kind(&'static str),
}

/// The kinds of chats that there are without anybody adding one, with what each is for.
pub(crate) const KINDS: [(&str, &str); 2] = [
    (
        "side",
        "answers beside the session, which goes on undisturbed",
    ),
    ("intent", "finds out with you what to build"),
];

impl Side {
    /// As the server and the commands call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chat => "side",
            Self::Intent => "intent",
            Self::Kind(name) => name,
        }
    }

    /// The kind of this name. There are only a few, so their names stay for good.
    pub fn named(name: &str) -> Self {
        static KNOWN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
        match name {
            "side" => Self::Chat,
            "intent" => Self::Intent,
            _ => {
                let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(n) = known.iter().find(|n| **n == name) {
                    return Self::Kind(n);
                }
                let name: &'static str = name.to_owned().leak();
                known.push(name);
                Self::Kind(name)
            }
        }
    }

    /// What its window is called.
    pub fn title(self) -> String {
        match self {
            Self::Chat => "Side chat".to_owned(),
            Self::Intent => "Intent".to_owned(),
            Self::Kind(name) => {
                let mut c = name.chars();
                let first = c.next().map(|c| c.to_uppercase().to_string());
                first.unwrap_or_default() + c.as_str()
            }
        }
    }
}

/// The setting with the model that new side chats begin with, and its effort if it has one.
pub(crate) const SIDE_MODEL: &str = "side_model";

/// A chat beside the session, as somebody asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub side: Side,
    /// In place of the one there is.
    pub anew: bool,
    /// What to say there.
    pub text: String,
}

impl Wanted {
    /// What is typed for it.
    pub fn line(&self) -> String {
        let sign = match self.side {
            Side::Kind(_) => '@',
            _ => '/',
        };
        format!("{sign}{} {}", self.side.name(), self.text)
            .trim()
            .to_owned()
    }
}

/// The chat that a line of the message box asks for, if it does. `is_kind` says which names are
/// kinds of chats.
pub fn side_wanted(line: &str, is_kind: impl Fn(&str) -> bool) -> Option<Wanted> {
    let line = line.trim();
    let named = |text: &str| {
        let a = addressed(text).filter(|a| is_kind(&a.to))?;
        Some(Wanted {
            side: Side::named(&a.to),
            anew: false,
            text: a.text,
        })
    };
    if line.starts_with('@') {
        return named(line);
    }
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    let side = match word {
        "/side" | "/btw" => Side::Chat,
        "/intent" => Side::Intent,
        _ => return None,
    };
    let (first, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if side == Side::Intent && does_something(first, more) {
        return None;
    }
    if side == Side::Chat
        && let Some(w) = named(rest)
    {
        return Some(w);
    }
    let anew = first == "new" && word != "/btw";
    let text = if anew { more.trim() } else { rest };
    Some(Wanted {
        side,
        anew,
        text: text.to_owned(),
    })
}

/// Whether these words after `/intent` are for the session itself.
fn does_something(first: &str, more: &str) -> bool {
    first == "pin" || more.is_empty() && matches!(first, "unpin" | "clear" | "undo" | "back")
}

impl Chat {
    /// Whether a kind of chat goes by this name.
    pub fn is_kind(&self, name: &str) -> bool {
        let known = &self.folder.kinds;
        if known.is_empty() {
            return KINDS.iter().any(|k| k.0 == name);
        }
        known.iter().any(|k| k.name == name)
    }

    /// The kinds of chats whose name begins so, with what they are for.
    pub(crate) fn kinds_like(&self, word: &str) -> Vec<(String, String)> {
        let known = self.folder.kinds.iter();
        let known = known.map(|k| (k.name.clone(), k.description.clone()));
        let mut all: Vec<_> = known.collect();
        if all.is_empty() {
            all.extend(KINDS.map(|(n, about)| (n.to_owned(), about.to_owned())));
        }
        all.retain(|k| k.0.starts_with(word));
        all
    }

    /// A chat beside this session. It opens the one there is, unless it is to be `anew`. Side chats
    /// may have a model of their own to begin with.
    pub fn beside(&self, side: Side, anew: bool) -> Self {
        let own = match side {
            Side::Chat => self.setting(SIDE_MODEL).split_whitespace().collect(),
            _ => Vec::new(),
        };
        let (model, effort) = match own[..] {
            [] => ("", ""),
            [model] => (model, ""),
            [model, effort, ..] => (model, effort),
        };
        let o = OpenSession {
            beside: self.session.clone(),
            side: side.name().to_owned(),
            anew,
            model: model.to_owned(),
            effort: effort.to_owned(),
            like_model: self.model.clone(),
            like_effort: self.effort.clone(),
            // What the user lets run here may run there.
            permissions: self.ready.then_some(self.permissions),
            env: self.env().clone(),
            ..OpenSession::default()
        };
        let (model, effort) = (o.model.clone(), o.effort.clone());
        let mut c = self.like(o);
        if !model.is_empty() {
            (c.model, c.effort) = (model, effort);
        }
        c.open("");
        c
    }

    /// The chat of an item of the todo tree: the session that works on it, or the one in which it is
    /// `planned`.
    pub fn of_item(&self, item: u64, planned: bool) -> Self {
        let mut o = OpenSession {
            env: self.env().clone(),
            ..OpenSession::default()
        };
        if planned {
            o.beside = item_name(item);
            Side::Intent.name().clone_into(&mut o.side);
        } else {
            o.item = item;
        }
        let mut c = self.like(o);
        c.open("");
        c
    }

    /// The chat of another session, to look into it without leaving this one.
    pub fn of_session(&self, session: &str) -> Self {
        let env = self.env().clone();
        let mut c = self.like(OpenSession {
            env,
            ..OpenSession::default()
        });
        c.open(session);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_after_a_command_say_which_chat() {
        let is = |n: &str| ["ask", "side"].contains(&n);
        let want = |l: &str| side_wanted(l, is).map(|w| (w.side, w.anew, w.text));
        let chat = |anew, text: &str| Some((Side::Chat, anew, text.to_owned()));
        let intent = |anew, text: &str| Some((Side::Intent, anew, text.to_owned()));
        assert_eq!(want("/side"), chat(false, ""));
        assert_eq!(want("/side new  why?"), chat(true, "why?"));
        assert_eq!(want("/btw new or old?"), chat(false, "new or old?"));
        assert_eq!(want("/intent"), intent(false, ""));
        assert_eq!(
            want("/intent clear the cart"),
            intent(false, "clear the cart")
        );
        assert_eq!(want("/intent clear"), None);
        assert_eq!(want("/intent pin What: a"), None);
        assert_eq!(want("/sideways"), None);
        let kind = |k: &'static str, text: &str| Some((Side::Kind(k), false, text.to_owned()));
        assert_eq!(want("@ask why?"), kind("ask", "why?"));
        assert_eq!(want("/side @ask"), kind("ask", ""));
        assert_eq!(want("@! side why?"), chat(false, "why?"));
        assert_eq!(want("@askew why?"), None);
        assert_eq!(want("why @ask"), None);
        assert_eq!(Side::Kind("ask").title(), "Ask");
    }

    #[test]
    fn a_draft_is_taken_out_of_its_answer() {
        let all = "Is that it?\n\n```intent\nWhat: a\n```\n\nOr more?\n\n```sh\nls\n```";
        assert_eq!(
            but_draft(all, false),
            "Is that it?\n\nOr more?\n\n```sh\nls\n```"
        );
        // Letter by letter nothing of it shows.
        for at in 0..=all.len() {
            let now = but_draft(&all[..at], true);
            assert!(!now.contains("intent") && !now.contains("What"), "{now:?}");
        }
        assert_eq!(
            but_draft("```intent\nWhat: a", false),
            "The draft is below."
        );
        assert_eq!(but_draft("```intent\nWhat: a", true), "");
        let other = "```sh\nls\n```\n";
        assert_eq!(but_draft(other, true), other);
    }

    #[test]
    fn an_intent_on_one_line() {
        assert_eq!(Intent::line_of("\n- What: the ü\nWhy: b"), "the ü");
        assert_eq!(Intent::line_of(""), "");
        let mut i = Intent {
            text: "a".into(),
            ..Intent::default()
        };
        assert_eq!(i.latest(), "");
        i.state = IntentState::Held;
        assert_eq!(i.latest(), "a");
        i.draft = "b".into();
        assert_eq!(i.latest(), "b");
    }
}
