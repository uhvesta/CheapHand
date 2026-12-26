//! What waits for the user's word.

use cheaphand_protocol::{Choice as Offer, Command, Decision, Keep, Permissions};
use cheaphand_text::without_pastes;

use super::lists::OWN_FOLDER;
use super::{Chat, NoticeKind};
use crate::entry::CallState;

/// How long a question has to be in view before a key or a click answers it, so that one meant for
/// what was there before doesn't. In milliseconds.
const SETTLED: u64 = 600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// Whether a tool may run.
    Permission {
        call: String,
        tool: String,
        detail: String,
        /// Why this is asked, where it isn't plain.
        why: String,
        /// Rules that together would let it through.
        suggest: Vec<String>,
        /// It only changes files of the project.
        edits: bool,
    },
    /// Something the model wants to know.
    Question { text: String, choices: Vec<Offer> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub id: String,
    /// The call that started the sub-agent which asks.
    pub agent: Option<String>,
    pub subject: Subject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Once,
    Always(Keep),
    /// This, and whatever only changes files of the project.
    Edits,
    Deny,
    Offer(usize),
}

/// An answer the user can give with one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub key: char,
    pub label: String,
    pub about: String,
    pub(crate) answer: Answer,
}

/// Where a rule holds that is kept for good. A folder that was made for one session is no place to keep
/// it in: the next session has another one.
fn kept_in(covers: &str) -> &str {
    if covers == OWN_FOLDER {
        "in every session"
    } else {
        covers
    }
}

impl Asked {
    /// The rules that "don't ask again" would add, as one line.
    fn rules(&self) -> String {
        match &self.subject {
            Subject::Permission { suggest, .. } => suggest.join(" and "),
            Subject::Question { .. } => String::new(),
        }
    }

    /// `covers` says where a rule holds that is kept, as [`Chat::covers`] does.
    pub fn choices(&self, covers: &str) -> Vec<Choice> {
        let choice = |key, label: String, about: &str, answer| Choice {
            key,
            label,
            about: about.to_owned(),
            answer,
        };
        match &self.subject {
            Subject::Permission {
                suggest,
                tool,
                edits,
                ..
            } => {
                let mut out = vec![choice('y', "Yes".to_owned(), "", Answer::Once)];
                let r = self.rules();
                let never = || {
                    choice(
                        'p',
                        if covers == OWN_FOLDER {
                            format!("Yes, and never ask again for {r}")
                        } else {
                            format!("Yes, and never ask here for {r}")
                        },
                        &format!("{}, from now on", kept_in(covers)),
                        Answer::Always(Keep::Project),
                    )
                };
                if *edits {
                    out.push(choice(
                        'a',
                        "Yes, and allow edits in this session".to_owned(),
                        covers,
                        Answer::Edits,
                    ));
                    // A rule for this one command alone won't fit the next edit.
                    let alone = |r: &String| r.ends_with(')') && !r.ends_with(":*)");
                    if !suggest.is_empty() && !suggest.iter().any(alone) {
                        out.push(never());
                    }
                } else if !suggest.is_empty() {
                    out.push(choice(
                        'a',
                        format!("Yes, and don't ask again for {r}"),
                        "in this session",
                        Answer::Always(Keep::Session),
                    ));
                    out.push(never());
                } else if tool == "sign-in" {
                    out.clear();
                    out.push(choice('y', "Allow".to_owned(), "", Answer::Once));
                }
                out.push(choice(
                    'n',
                    "No".to_owned(),
                    "or type what to do instead",
                    Answer::Deny,
                ));
                out
            }
            Subject::Question { choices, .. } => choices
                .iter()
                .take(9)
                .enumerate()
                .map(|(i, c)| {
                    let key = char::from_digit(i as u32 + 1, 10).unwrap_or('9');
                    choice(key, c.label.clone(), &c.about, Answer::Offer(i))
                })
                .collect(),
        }
    }
}

impl Chat {
    /// Something waits for the user, who is told so in the words of `said`.
    pub(super) fn asked(&mut self, q: Asked, said: &str) {
        if self.questions.is_empty() {
            self.notify(NoticeKind::Question, said);
            self.asked_since = self.now;
            self.answer_at = 0;
            // What would cover the question goes away.
            self.menu = self.menu.take().filter(|m| m.typed);
        }
        if let Subject::Permission { call, .. } = &q.subject {
            let call = call.clone();
            self.mark(
                q.agent.as_deref(),
                &call,
                CallState::Running,
                CallState::Asking,
            );
        }
        self.questions.push(q);
    }

    /// Whether the question in view has been there long enough for a key to mean it.
    pub fn takes_answers(&self) -> bool {
        !self.questions.is_empty() && self.now >= self.asked_since + SETTLED
    }

    /// A question is answered, here or elsewhere.
    pub(super) fn settled(&mut self, id: &str, allowed: bool) {
        let Some(q) = self.take_question(id) else {
            return;
        };
        if let Subject::Permission { call, .. } = &q.subject {
            let to = if allowed {
                CallState::Running
            } else {
                CallState::Denied
            };
            self.mark(q.agent.as_deref(), call, CallState::Asking, to);
        }
    }

    fn take_question(&mut self, id: &str) -> Option<Asked> {
        let at = self.questions.iter().position(|q| q.id == id)?;
        if at == 0 {
            self.asked_since = self.now;
            self.answer_at = 0;
        }
        Some(self.questions.remove(at))
    }

    /// Moves between the answers to the question in view.
    pub fn step_answer(&mut self, back: bool) {
        let n = self.questions.first().map_or(0, |q| q.choices("").len());
        if n > 0 {
            self.answer_at = (self.answer_at + if back { n - 1 } else { 1 }) % n;
        }
    }

    /// Gives the answer that `key` stands for. `false` when it stands for none, or it is too soon.
    pub fn answer_key(&mut self, key: char) -> bool {
        self.answer_of(key).is_some_and(|at| self.answer(at))
    }

    /// Which answer to the question in view `key` stands for.
    pub fn answer_of(&self, key: char) -> Option<usize> {
        let q = self.questions.first();
        let choices = q.map(|q| q.choices("")).unwrap_or_default();
        match (q.map(|q| &q.subject), key.to_digit(10)) {
            // Fingers that know other programs of this kind count: yes, yes for the session, no.
            // The answer that holds for good has to be picked by its own key.
            (Some(Subject::Permission { .. }), Some(n)) => choices
                .iter()
                .enumerate()
                .filter(|(_, c)| c.answer != Answer::Always(Keep::Project))
                .nth((n as usize).wrapping_sub(1))
                .map(|(i, _)| i),
            _ => choices.iter().position(|c| c.key == key),
        }
    }

    /// The answer to whether a tool may run that the message box holds as a word, by where it is and
    /// what it says: `y` or `yes` and the other keys, where they are typed like a message.
    pub(super) fn typed_answer(&self) -> Option<(usize, String)> {
        let q = self.questions.first()?;
        if !matches!(q.subject, Subject::Permission { .. }) {
            return None;
        }
        let word = self.draft.trim().trim_end_matches(['.', '!']);
        let key = match word.to_lowercase().replace(',', "").as_str() {
            "yes" | "yes please" | "ok" | "okay" | "sure" => 'y',
            "no" | "no thanks" => 'n',
            w if w.len() == 1 => w.chars().next()?,
            _ => return None,
        };
        let choices = q.choices("");
        let at = choices.iter().position(|c| c.key == key)?;
        Some((at, choices[at].label.clone()))
    }

    /// Which answer Enter gives, and what it does with what is typed, in words. Nothing is said of
    /// an empty box, and what isn't for the question picks no answer.
    pub fn enter_does(&self) -> (Option<usize>, String) {
        let typed = self.draft.trim();
        let Some(q) = self.questions.first() else {
            return (None, String::new());
        };
        if typed.is_empty() {
            return (Some(self.answer_at), String::new());
        }
        if typed.starts_with(['/', '!']) {
            return (None, String::new());
        }
        if let Some((at, label)) = self.typed_answer() {
            return (Some(at), format!("Enter answers: {label}"));
        }
        match q.subject {
            Subject::Permission { .. } => {
                let no = q.choices("").iter().position(|c| c.answer == Answer::Deny);
                (no, "Enter refuses, and sends what you wrote".to_owned())
            }
            Subject::Question { .. } => (None, "Enter answers with what you wrote".to_owned()),
        }
    }

    /// Gives the answer at `at`. `false` when there is none, or it is too soon.
    pub fn answer(&mut self, at: usize) -> bool {
        if !self.takes_answers() {
            return false;
        }
        let Some(c) = self
            .questions
            .first()
            .and_then(|q| q.choices("").into_iter().nth(at))
        else {
            return false;
        };
        match c.answer {
            Answer::Once => self.decide(Decision::Once, "", Keep::Session),
            Answer::Always(keep) => self.decide(Decision::Always, "", keep),
            Answer::Edits => {
                self.decide(Decision::Once, "", Keep::Session);
                self.tell(Command::Permissions {
                    mode: Permissions::Edits,
                });
            }
            Answer::Deny => self.decide(Decision::Deny, "", Keep::Session),
            Answer::Offer(_) => self.reply(&c.label),
        }
        true
    }

    /// Words in place of one of the answers: the reason to refuse a call, or the answer itself.
    pub(super) fn say_instead(&mut self, text: &str) {
        match self.questions.first().map(|q| &q.subject) {
            Some(Subject::Permission { .. }) => self.decide(Decision::Deny, text, Keep::Session),
            Some(Subject::Question { .. }) => self.reply(text),
            None => {}
        }
    }

    fn decide(&mut self, decision: Decision, feedback: &str, keep: Keep) {
        let Some(id) = self.questions.first().map(|q| q.id.clone()) else {
            return;
        };
        let rules = match &self.questions[0].subject {
            Subject::Permission { suggest, .. } => suggest.clone(),
            Subject::Question { .. } => Vec::new(),
        };
        let own = keep == Keep::Project && self.covers() == OWN_FOLDER;
        let keep = if own { Keep::User } else { keep };
        let q = &self.questions[0];
        if let (Subject::Permission { call, .. }, None, false) =
            (&q.subject, &q.agent, feedback.is_empty())
        {
            let call = call.clone();
            self.change_call(&call, |c| c.output = without_pastes(feedback).into_owned());
        }
        self.settled(&id, decision != Decision::Deny);
        if decision == Decision::Always {
            let whose = match keep {
                Keep::Project => self.covers(),
                Keep::User => "in any session".to_owned(),
                Keep::Session => "in this session".to_owned(),
            };
            self.flash(format!(
                "Won't ask again for {} {whose}.",
                rules.join(" and ")
            ));
        }
        self.tell(Command::Answer {
            id,
            decision,
            feedback: feedback.to_owned(),
            rule: if decision == Decision::Always {
                rules.join("\n")
            } else {
                String::new()
            },
            keep,
        });
    }

    fn reply(&mut self, text: &str) {
        let Some(id) = self.questions.first().map(|q| q.id.clone()) else {
            return;
        };
        self.take_question(&id);
        self.tell(Command::Reply {
            id,
            text: text.to_owned(),
        });
    }
}
