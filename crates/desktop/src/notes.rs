//! Comments on lines of a diff, which go to the session's agent, and what it answers to each.

use crate::changes::{Kind, Line};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Old,
    New,
}

/// A line that can be spoken about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub file: String,
    pub side: Side,
    pub line: u32,
}

impl Place {
    /// Where a line of the diff stands: in the file as it is now, unless it is gone from it.
    pub fn of(file: &str, line: &Line) -> Option<Self> {
        let (side, line) = match line.kind {
            Kind::Removed => (Side::Old, line.old?),
            Kind::Same | Kind::Added => (Side::New, line.new?),
            _ => return None,
        };
        Some(Self {
            file: file.to_owned(),
            side,
            line,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stands {
    /// Only its writer knows of it.
    Unsent,
    /// The agent has it.
    Sent,
    Answered,
    /// Its writer is done with it.
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Said {
    /// Whether the agent said it.
    pub agent: bool,
    pub text: String,
    /// What the agent changed for it.
    pub changed: Option<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Thread {
    pub id: u64,
    pub session: String,
    pub at: Place,
    /// The code that it is about, which it stays on when the lines move.
    pub code: String,
    pub said: Vec<Said>,
    pub stands: Stands,
}

/// What is being written: a new thread, or a reply to one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Writing {
    pub at: Place,
    pub code: String,
    pub to: Option<u64>,
    pub text: String,
}

/// The comments of all sessions.
#[derive(Debug, Default)]
pub struct Notes {
    pub threads: Vec<Thread>,
    pub writing: Option<Writing>,
    last: u64,
    /// Changes with what shows of them.
    pub rev: u64,
}

impl Notes {
    pub fn on(&self, session: &str, at: &Place) -> impl Iterator<Item = &Thread> {
        self.threads
            .iter()
            .filter(move |t| t.session == session && t.at == *at)
    }

    /// How many comments a press of Send takes along.
    pub fn unsent(&self, session: &str) -> usize {
        let kept = self.threads.iter();
        let kept = kept.filter(|t| t.session == session && t.stands == Stands::Unsent);
        let writes = self
            .writing
            .as_ref()
            .is_some_and(|w| !w.text.trim().is_empty());
        kept.count() + usize::from(writes)
    }

    pub fn write(&mut self, at: Place, code: String, to: Option<u64>) {
        self.rev += 1;
        self.writing = Some(Writing {
            at,
            code,
            to,
            text: String::new(),
        });
    }

    /// Takes what is being written into its thread, still unsent.
    pub fn keep(&mut self, session: &str) {
        self.rev += 1;
        let Some(w) = self.writing.take().filter(|w| !w.text.trim().is_empty()) else {
            return;
        };
        let said = Said {
            agent: false,
            text: w.text.trim().to_owned(),
            changed: None,
        };
        let old = self.threads.iter_mut().find(|t| Some(t.id) == w.to);
        if let Some(t) = old {
            t.said.push(said);
            t.stands = Stands::Unsent;
            return;
        }
        self.last += 1;
        self.threads.push(Thread {
            id: self.last,
            session: session.to_owned(),
            at: w.at,
            code: w.code,
            said: vec![said],
            stands: Stands::Unsent,
        });
    }

    /// Takes all that is unsent, and marks it as sent.
    pub fn send(&mut self, session: &str) -> Vec<Thread> {
        self.send_but(session, None)
    }

    /// The same, or only this thread.
    pub fn send_but(&mut self, session: &str, only: Option<u64>) -> Vec<Thread> {
        self.keep(session);
        let all = self.threads.iter_mut();
        let all = all.filter(|t| t.session == session && t.stands == Stands::Unsent);
        let all = all.filter(|t| only.is_none_or(|id| t.id == id));
        all.map(|t| {
            t.stands = Stands::Sent;
            t.clone()
        })
        .collect()
    }

    /// Puts back what couldn't be sent.
    pub fn unsend(&mut self, ids: &[u64]) {
        self.rev += 1;
        for t in &mut self.threads {
            if ids.contains(&t.id) && t.stands == Stands::Sent {
                t.stands = Stands::Unsent;
            }
        }
    }

    pub fn answer(&mut self, id: u64, text: String, changed: Option<Place>) {
        self.rev += 1;
        if let Some(t) = self.threads.iter_mut().find(|t| t.id == id) {
            t.said.push(Said {
                agent: true,
                text,
                changed,
            });
            t.stands = Stands::Answered;
        }
    }

    pub fn resolve(&mut self, id: u64) {
        self.rev += 1;
        if let Some(t) = self.threads.iter_mut().find(|t| t.id == id) {
            t.stands = if t.stands == Stands::Resolved {
                Stands::Answered
            } else {
                Stands::Resolved
            };
        }
    }

    /// Takes away what was never sent.
    pub fn drop_unsent(&mut self, id: u64) {
        self.rev += 1;
        self.threads
            .retain(|t| t.id != id || t.stands != Stands::Unsent);
    }
}

/// The message that takes comments to the agent, which says how each is answered.
pub fn message(threads: &[Thread]) -> String {
    let mut out = String::from("Comments on your changes. Answer each in its thread.\n");
    for t in threads {
        let last = t.said.iter().rev().find(|s| !s.agent);
        let gone = if t.at.side == Side::Old {
            " (removed)"
        } else {
            ""
        };
        out.push_str(&format!(
            "\n#{} {}:{}{gone}\n> {}\n{}\n",
            t.id,
            t.at.file,
            t.at.line,
            t.code.trim(),
            last.map_or("", |s| s.text.as_str()),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_press_sends_all_that_waits() {
        let at = |line| Place {
            file: "a.rs".into(),
            side: Side::New,
            line,
        };
        let mut n = Notes::default();
        for (line, text) in [(3, "why?"), (7, "  "), (9, "shorter")] {
            n.write(at(line), "code();".into(), None);
            n.writing.as_mut().unwrap().text = text.into();
            if line != 9 {
                n.keep("s");
            }
        }
        assert_eq!((n.unsent("s"), n.unsent("t")), (2, 1));
        let sent = n.send("s");
        assert_eq!(
            message(&sent),
            "Comments on your changes. Answer each in its thread.\n\n#1 a.rs:3\n> code();\nwhy?\n\n#2 a.rs:9\n> code();\nshorter\n"
        );
        assert_eq!(n.unsent("s"), 0);
        n.answer(1, "because".into(), Some(at(4)));
        n.unsend(&[1, 2]);
        let stands: Vec<_> = n.threads.iter().map(|t| t.stands).collect();
        assert_eq!(stands, [Stands::Answered, Stands::Unsent]);
    }
}
