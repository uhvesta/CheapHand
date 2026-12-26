//! What the model had written of an answer that the user stopped. The runtime writes none of it down.
//! The agent hears of it with the next message, so that it knows what the user read, and whoever
//! opens the session later finds it in there.

use cheaphand_protocol::Event;

use super::intent::asides;
use super::{Core, Fx, aside};
use crate::transcript::Item;

const CUT: &str = "The user stopped your last answer. They read it up to here:";
const BEGIN: &str = "<answer>";
const END: &str = "</answer>";

/// The part of an answer that such a word to the agent holds.
fn part_in(notice: &str) -> Option<&str> {
    let (_, rest) = notice.split_once(CUT)?;
    let (_, rest) = rest.split_once(BEGIN)?;
    Some(rest.split_once(END)?.0.trim())
}

impl Core {
    /// The turn was stopped, maybe in the middle of an answer.
    pub(super) fn keep_part(&mut self) {
        let part = std::mem::take(&mut self.part).replace(END, "< /answer>");
        let part = part.trim();
        if !part.is_empty() {
            self.notices.push(format!("{CUT}\n{BEGIN}\n{part}\n{END}"));
        }
    }

    /// Such words that the agent hasn't heard yet, for a copy of the session.
    pub fn parts_owed(&self) -> Vec<String> {
        let all = self.notices.iter().filter(|n| part_in(n).is_some());
        all.cloned().collect()
    }

    /// Shows the part that the message `text` tells the agent of, which stands before it.
    pub(super) fn show_part(text: &str, fx: &mut Fx) {
        if let Some(part) = asides(text).find_map(part_in) {
            fx.events.push(Event::Answer {
                text: part.to_owned(),
            });
            fx.note("Stopped.");
        }
    }

    /// The same for one that the agent is still to hear of.
    pub(super) fn show_parts_owed(&self, fx: &mut Fx) {
        for n in self.parts_owed() {
            let there = |i: &Item| matches!(i, Item::User { text, .. } if text.contains(&n));
            if !self.items.iter().any(there) {
                Self::show_part(&aside(&n), fx);
            }
        }
    }
}
