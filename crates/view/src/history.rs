//! The messages the user sent before, in this session and in earlier ones of the folder.

/// Most messages that are kept.
const MOST: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    said: Vec<String>,
    /// Which one is in the message box; the length for none.
    at: usize,
    /// What was being typed before.
    draft: String,
}

impl History {
    /// `said` with the oldest first.
    pub fn new(mut said: Vec<String>) -> Self {
        said.drain(..said.len().saturating_sub(MOST));
        Self {
            at: said.len(),
            said,
            draft: String::new(),
        }
    }

    /// Notes a message. `false` when it is the same as the one before.
    pub(crate) fn add(&mut self, text: &str) -> bool {
        let new = self.said.last().is_none_or(|l| l != text);
        if new {
            self.said.push(text.to_owned());
            if self.said.len() > MOST {
                self.said.remove(0);
            }
        }
        self.rest();
        new
    }

    /// Keeps what was typed and not sent, so that going back finds it. It isn't written anywhere.
    pub(crate) fn keep(&mut self, text: &str) {
        self.add(text.trim());
    }

    /// The user types something of their own again.
    pub(crate) fn rest(&mut self) {
        self.at = self.said.len();
    }

    /// The message before or after the one in the box, where `now` is what the box holds.
    pub fn step(&mut self, back: bool, now: &str) -> Option<String> {
        if back {
            let at = self.at.checked_sub(1)?;
            if self.at == self.said.len() {
                now.clone_into(&mut self.draft);
            }
            self.at = at;
        } else {
            if self.at >= self.said.len() {
                return None;
            }
            self.at += 1;
        }
        Some(self.said.get(self.at).unwrap_or(&self.draft).clone())
    }

    /// The messages, the latest first, each once.
    pub(crate) fn latest(&self) -> Vec<&str> {
        let mut seen = std::collections::HashSet::new();
        self.said
            .iter()
            .rev()
            .map(String::as_str)
            .filter(|s| seen.insert(*s))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_through_earlier_messages_keeps_the_draft() {
        let mut h = History::new(vec!["a".into(), "b".into()]);
        assert!(h.add("c") && !h.add("c"));
        assert_eq!(h.step(true, "dra").as_deref(), Some("c"));
        assert_eq!(h.step(true, "c").as_deref(), Some("b"));
        assert_eq!(h.step(false, "b").as_deref(), Some("c"));
        assert_eq!(h.step(false, "c").as_deref(), Some("dra"));
        assert_eq!(h.step(false, "dra"), None);
        assert_eq!(h.latest(), ["c", "b", "a"]);
        assert_eq!(History::default().step(true, ""), None);
    }
}
