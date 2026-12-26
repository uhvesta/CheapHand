//! What the user wants of a session, and the chats beside it.

use cheaphand_protocol::{IntentState, OpenSession, item_name};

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

/// What a chat beside a session is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Questions, which the session learns nothing of.
    Chat,
    /// To work out what is wanted of the session.
    Intent,
}

impl Side {
    /// As the server and the commands call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Chat => "side",
            Self::Intent => "intent",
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

/// The chat that a line of the message box asks for, if it does.
pub fn side_wanted(line: &str) -> Option<Wanted> {
    let line = line.trim();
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
    /// A chat beside this session. It opens the one there is, unless it is to be `anew`. Side chats
    /// may have a model of their own to begin with.
    pub fn beside(&self, side: Side, anew: bool) -> Self {
        let own = match side {
            Side::Chat => self.setting(SIDE_MODEL).split_whitespace().collect(),
            Side::Intent => Vec::new(),
        };
        let (model, effort) = match own[..] {
            [] => (self.model.as_str(), self.effort.as_str()),
            [model] => (model, ""),
            [model, effort, ..] => (model, effort),
        };
        let o = OpenSession {
            beside: self.session.clone(),
            side: side.name().to_owned(),
            anew,
            model: model.to_owned(),
            effort: effort.to_owned(),
            env: self.env().clone(),
            ..OpenSession::default()
        };
        let (model, effort) = (o.model.clone(), o.effort.clone());
        let mut c = self.like(o);
        (c.model, c.effort) = (model, effort);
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
        let want = |l: &str| side_wanted(l).map(|w| (w.side, w.anew, w.text));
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
