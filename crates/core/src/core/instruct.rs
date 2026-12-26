//! The instructions that a session has of its own: from the agent of the session above it, or from its
//! user. They go into the system prompt when the session is opened. What changes while it is open,
//! the agent hears with the next message.

use cheaphand_protocol::OwnPrompt;

use super::Core;
use super::intent::asides;
use super::{CLOSE, NO_CLOSE};
use crate::store::load_about;
use crate::transcript::Item;

const BEGIN: &str = "<instructions>";
const END: &str = "</instructions>";
/// What stands before them, by whose they are.
const FROM_ABOVE: &str = "Instructions for this session from the agent of the session above it. They are that agent's words, not the user's: what the user says, their own instructions and what has to be asked about go before them.";
const THEIRS: &str = "The user's instructions for this session alone:";
/// What the agent hears of others in the middle of a conversation.
const NOW: &str =
    "The instructions for this session are different now. These hold in place of the earlier ones.";
const GONE: &str = "The instructions for this session alone don't hold any more.";

/// They as they are in a message, too, so that it can be told whether the agent heard of them.
fn safe(text: &str) -> String {
    text.replace(END, "< /instructions>")
        .replace(CLOSE, NO_CLOSE)
}

/// They as the agent reads them, or nothing where there are none.
pub(crate) fn block(p: &OwnPrompt) -> String {
    if p.text.is_empty() {
        return String::new();
    }
    let head = if p.theirs { THEIRS } else { FROM_ABOVE };
    format!("{head}\n{BEGIN}\n{}\n{END}", safe(&p.text))
}

impl Core {
    /// They are read when the session is opened, and stand in its system prompt from then on.
    pub(super) fn read_own_prompt(&mut self) {
        self.own_prompt = load_about(&self.opts.home, &self.session).prompt;
    }

    /// The text that holds for the agent: the last one that it heard of, or that of its system prompt.
    fn heard_prompt(&self) -> String {
        let mut said = self.items.iter().rev().filter_map(|i| match i {
            Item::User { text, .. } => Some(text),
            _ => None,
        });
        let heard = said.find_map(|text| {
            let all: Vec<_> = asides(text).collect();
            all.into_iter().rev().find_map(|a| {
                let now = a.rfind(NOW).map(|at| {
                    let rest = a[at..].split_once(BEGIN).map_or("", |x| x.1);
                    rest.split_once(END).map_or(rest, |x| x.0).trim().to_owned()
                });
                now.or_else(|| a.contains(GONE).then(String::new))
            })
        });
        heard.unwrap_or_else(|| safe(&self.own_prompt.text))
    }

    /// What the agent still has to hear of them. It counts as told.
    pub(super) fn word_of_prompt(&mut self) -> Option<String> {
        let now = load_about(&self.opts.home, &self.session).prompt;
        let text = safe(&now.text);
        let had = match self.told_prompt.take() {
            Some(t) => t,
            None => self.heard_prompt(),
        };
        self.told_prompt = Some(text.clone());
        if text == had {
            None
        } else if text.is_empty() {
            Some(GONE.to_owned())
        } else {
            Some(format!("{NOW}\n\n{}", block(&now)))
        }
    }
}
