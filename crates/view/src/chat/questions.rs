//! What waits for the user's word.

use cheaphand_protocol::{Command, Decision, FieldKind, Keep, Permissions};
use cheaphand_text::{first_line, without_pastes};

use super::events::is_chat;
use super::form::Form;
use super::lists::OWN_FOLDER;
use super::{Chat, NoticeKind};
use crate::entry::CallState;
use crate::settings::capital;

/// How long a question has to be in view before a key or a click answers it, so that one meant for
/// what was there before doesn't. In milliseconds. A key that is held repeats after 660 at the latest.
pub const SETTLED: u64 = 700;
/// Keys that come faster than this after each other are one that is held.
pub const HELD: u64 = 150;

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
    /// Something the model wants to know, or an MCP server.
    Question {
        text: String,
        /// The server, or nothing for the model.
        server: String,
        form: Form,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub id: String,
    /// The call that started the sub-agent which asks.
    pub agent: Option<String>,
    pub subject: Subject,
    /// Since when it waits.
    pub since: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Once,
    Always(Keep),
    /// This, and whatever only changes files of the project.
    Edits,
    Deny,
    Offer(usize),
    /// What is written, in place of what was offered.
    Own,
}

/// One of the answers to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The digit that gives it.
    pub key: Option<char>,
    pub label: String,
    pub about: String,
    /// What the user writes can go with it.
    pub writes: bool,
    /// How long it can hold, where that is a choice, and which of them it is.
    pub scopes: Vec<String>,
    pub scope: usize,
    /// Whether it is picked already.
    pub ticked: bool,
    /// It is one of those of which several can be picked.
    pub several: bool,
    /// What can be written for it.
    hint: String,
    answers: Vec<Answer>,
}

impl Choice {
    fn new(label: impl Into<String>, answer: Answer) -> Self {
        Self {
            key: None,
            label: label.into(),
            about: String::new(),
            writes: !matches!(answer, Answer::Offer(_)),
            scopes: Vec::new(),
            scope: 0,
            ticked: false,
            several: false,
            hint: String::new(),
            answers: vec![answer],
        }
    }

    /// The same for another time.
    fn or(mut self, scope: &str, answer: Answer) -> Self {
        self.scopes.push(scope.to_owned());
        if self.scopes.len() > 1 {
            self.answers.push(answer);
        }
        self
    }

    fn answer(&self) -> Answer {
        self.answers[self.scope.min(self.answers.len() - 1)]
    }

    /// Whether it is words and nothing else.
    pub fn is_own(&self) -> bool {
        self.answers == [Answer::Own]
    }

    /// Its label with words behind it.
    pub fn with_words(&self) -> String {
        match self.answer() {
            Answer::Own => String::new(),
            _ => format!("{}, ", self.label),
        }
    }

    /// What can be written there.
    pub fn asks_for(&self) -> &str {
        match self.answer() {
            Answer::Own => &self.hint,
            Answer::Deny => "say what to do instead",
            _ => "and say what else to do",
        }
    }
}

/// What a rule lets through, as people write it.
pub(super) fn plain_rule(rule: &str) -> String {
    if let Some((tool, of)) = rule.split_once('(').filter(|r| r.1.ends_with(')')) {
        let of = &of[..of.len() - 1];
        let of = match of.strip_suffix(":*") {
            Some(begins) => format!("{begins} \u{2026}"),
            None => first_line(of, 200),
        };
        return if tool == "bash" {
            of
        } else {
            format!("{tool} {of}")
        };
    }
    match rule.split_once('/') {
        Some((server, "*")) => format!("the tools of {server}"),
        Some((server, tool)) => format!("{tool} of {server}"),
        None => rule.to_owned(),
    }
}

/// What rules let through that come from a call which does `detail`. A long command stands right over
/// it, and once is enough.
fn plain_rules(rules: &[String], detail: &str) -> String {
    const SHORT: usize = 40;
    if let [rule] = rules
        && detail.trim().chars().count() > SHORT
        && rule.strip_prefix("bash(").and_then(|r| r.strip_suffix(')')) == Some(detail.trim())
    {
        return "exactly this command".to_owned();
    }
    let rules: Vec<_> = rules.iter().map(|r| plain_rule(r)).collect();
    rules.join(" and ")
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

impl Subject {
    /// What it is about, for where there is one line for it.
    pub fn in_a_line(&self) -> String {
        match self {
            Self::Permission { tool, detail, .. } if detail.is_empty() => tool.clone(),
            Self::Permission { detail, .. } => detail.clone(),
            Self::Question { text, form, .. } if text.is_empty() => form.names(),
            Self::Question { text, .. } => text.clone(),
        }
    }
}

impl Asked {
    /// What is asked, in a few words. `on` is the machine, where that is another one.
    pub fn title(&self, on: &str) -> String {
        let on = if on.is_empty() {
            String::new()
        } else {
            format!(" on {on}")
        };
        let (tool, edits) = match &self.subject {
            Subject::Permission { tool, edits, .. } => (tool, edits),
            Subject::Question { server, form, .. } => {
                return match (server.as_str(), form.fields.len()) {
                    ("", 1) => format!("A question for you{on}"),
                    ("", n) => format!("{n} questions for you{on}"),
                    (server, _) => format!("{server} asks you{on}"),
                };
            }
        };
        match tool.as_str() {
            "sign-in" => "Allow this?".to_owned(),
            "bash" if *edits => format!("Change files with this command{on}?"),
            "bash" => format!("Run this command{on}?"),
            "edit" => format!("Change this file{on}?"),
            "write" => format!("Write this file{on}?"),
            "read" => format!("Read this file{on}?"),
            t => format!("Use {}{on}?", plain_rule(t)),
        }
    }

    /// `covers` says where a rule holds that is kept, as [`Chat::covers`] does.
    pub fn choices(&self, covers: &str) -> Vec<Choice> {
        let mut out = Vec::new();
        match &self.subject {
            Subject::Permission {
                suggest,
                tool,
                detail,
                edits,
                ..
            } => {
                let always = format!("always {}", kept_in(covers));
                let kept = Answer::Always(Keep::Project);
                let allow = tool == "sign-in";
                out.push(Choice::new(
                    if allow { "Allow" } else { "Yes" },
                    Answer::Once,
                ));
                if *edits {
                    let mut c = Choice::new("Yes, and allow all edits", Answer::Edits)
                        .or("in this session", Answer::Edits);
                    // Any other rule is about more than edits, or less.
                    if suggest == &["edits"] {
                        c = c.or(&always, kept);
                    }
                    out.push(c);
                } else if !suggest.is_empty() {
                    let rules = plain_rules(suggest, detail);
                    let label = format!("Yes, and don't ask again for {rules}");
                    let now = Answer::Always(Keep::Session);
                    out.push(
                        Choice::new(label, now)
                            .or("in this session", now)
                            .or(&always, kept),
                    );
                }
                let mut no = Choice::new("No", Answer::Deny);
                "or say what to do instead".clone_into(&mut no.about);
                out.push(no);
            }
            Subject::Question { form, .. } => {
                let f = form.field();
                let several = f.kind == FieldKind::Several;
                for (i, c) in f.choices.iter().enumerate() {
                    let mut c2 = Choice::new(&c.label, Answer::Offer(i));
                    c2.about.clone_from(&c.about);
                    c2.ticked = form.is_picked(i);
                    c2.several = several;
                    out.push(c2);
                }
                if form.takes_words() {
                    let mut own = Choice::new("Other", Answer::Own);
                    "type your answer".clone_into(&mut own.about);
                    own.ticked = form.has_words();
                    own.several = several;
                    own.hint = match f.takes() {
                        takes if takes.is_empty() || !f.choices.is_empty() => {
                            "Type your answer".to_owned()
                        }
                        takes => capital(&takes),
                    };
                    out.push(own);
                }
                // A digit that is one of the choices stands for that.
                let digit = |c: &Choice| {
                    let mut all = c.label.chars();
                    all.next()
                        .filter(char::is_ascii_digit)
                        .filter(|_| all.next().is_none())
                };
                if out.iter().any(|c| digit(c).is_some()) {
                    for c in &mut out {
                        c.key = digit(c);
                    }
                    return out;
                }
            }
        }
        for (i, c) in out.iter_mut().enumerate().take(9) {
            c.key = char::from_digit(i as u32 + 1, 10);
        }
        out
    }

    /// The answer that words go to by themselves, if any takes them.
    fn words_at(&self) -> Option<usize> {
        match &self.subject {
            Subject::Permission { .. } => Some(self.choices("").len() - 1),
            Subject::Question { form, .. } => form.words_at(),
        }
    }
}

impl Chat {
    /// Something waits for the user, who is told so in the words of `said`.
    pub(super) fn asked(&mut self, mut q: Asked, said: &str) {
        let first = self.questions.is_empty();
        if let Subject::Permission { call, .. } = &q.subject {
            let call = call.clone();
            self.mark(
                q.agent.as_deref(),
                &call,
                CallState::Running,
                CallState::Asking,
            );
        }
        q.since = self.now;
        self.questions.push(q);
        if first {
            self.notify(NoticeKind::Question, said);
            // What would cover the question goes away, and what was being written waits.
            self.menu = None;
            if !self.draft.is_empty() {
                self.held = std::mem::take(&mut self.draft);
                self.write("");
            }
            self.now_asks();
        }
    }

    /// Another question is in view, or none.
    fn now_asks(&mut self) {
        self.asked_since = self.now;
        self.answer_at = 0;
        self.answer_scope = 0;
        self.amends = false;
        match self.questions.first() {
            Some(_) => self.show_page(),
            None if self.held.is_empty() => {}
            None => {
                let held = std::mem::take(&mut self.held);
                if self.draft.is_empty() {
                    self.write(&held);
                }
            }
        }
    }

    /// Whether the question in view has been there long enough for a key to mean it.
    pub fn takes_answers(&self) -> bool {
        !self.questions.is_empty()
            && self.now >= self.asked_since.saturating_add(SETTLED)
            && self.now >= self.pressed_early.saturating_add(HELD)
    }

    /// Whether an answer that comes now is meant for the question in view.
    fn is_meant(&mut self) -> bool {
        let meant = self.takes_answers();
        if !meant {
            self.pressed_early = self.now;
        }
        meant
    }

    /// Says whether the first question shows, for a front end that has no room for it at times or
    /// puts something over it. What can't be seen takes no answer.
    pub fn shows_question(&mut self, shows: bool) {
        if !shows {
            self.asked_since = u64::MAX;
        } else if self.asked_since == u64::MAX {
            self.asked_since = self.now;
        }
    }

    /// The answers to the question in view, as they are now.
    pub fn answers(&self) -> Vec<Choice> {
        let q = self.questions.first();
        let mut all = q.map(|q| q.choices(&self.covers())).unwrap_or_default();
        for c in &mut all {
            c.scope = self.answer_scope.min(c.scopes.len().saturating_sub(1));
        }
        all
    }

    /// What is in the message box goes with the chosen answer.
    pub fn amends(&self) -> bool {
        self.amends && !self.questions.is_empty() && !self.commands()
    }

    /// What is typed is a command and nothing for the question.
    pub(super) fn commands(&self) -> bool {
        self.draft.starts_with(['/', '!'])
    }

    /// Whether the question is what the keys are for: it is in view, and no command is typed.
    pub fn answers_now(&self) -> bool {
        !self.questions.is_empty() && !self.commands() && self.menu.is_none()
    }

    /// The message box holds something else while a question is in view.
    pub(super) fn words_come(&mut self, was_empty: bool) {
        let Some(q) = self.questions.first() else {
            return;
        };
        if !self.takes_answers() && !self.commands() {
            // Fingers that were at the message when the question came are still at it. A digit was
            // for something else.
            let more = std::mem::take(&mut self.draft);
            if !more.chars().all(|c| c.is_ascii_digit()) {
                self.held.push_str(&more);
            }
            // One that doesn't show has yet to.
            if self.asked_since != u64::MAX {
                self.asked_since = self.now;
            }
            return self.write("");
        }
        let to = q.words_at();
        if let Some(f) = self.form_mut() {
            f.wrong.clear();
        }
        if was_empty && !self.amends && !self.commands() {
            let Some(to) = to else {
                if let Some(f) = self.form_mut() {
                    f.wrong = "Pick one of these.".to_owned();
                }
                return self.write("");
            };
            self.answer_at = to;
            self.amends = true;
        }
        self.keep_page();
    }

    /// Writes something to go with the chosen answer, or goes on to the next where nothing can.
    pub fn amend(&mut self) {
        let writes = self.answers().get(self.answer_at).is_some_and(|c| c.writes);
        if writes && !self.amends {
            self.amends = true;
        } else {
            self.step_answer(false);
        }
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

    /// Nothing that was asked waits any more, but for a chat that answers a comment, which goes on
    /// by itself.
    pub(super) fn nothing_asked(&mut self) {
        let goes_on = |q: &Asked| q.agent.as_deref().is_some_and(is_chat);
        let first = self.questions.first().filter(|q| !goes_on(q));
        let first = first.map(|q| q.id.clone());
        self.questions
            .retain(|q| goes_on(q) || Some(&q.id) == first.as_ref());
        if let Some(id) = first {
            self.take_question(&id);
        }
    }

    pub(super) fn take_question(&mut self, id: &str) -> Option<Asked> {
        let at = self.questions.iter().position(|q| q.id == id)?;
        let q = self.questions.remove(at);
        let took = self.now.saturating_sub(q.since);
        if matches!(q.subject, Subject::Question { .. }) && q.agent.is_none() {
            self.change_call(id, |c| c.ms = took);
        }
        if at == 0 {
            self.no_draft();
            self.now_asks();
        }
        Some(q)
    }

    /// What was written was for the question that is answered now.
    fn no_draft(&mut self) {
        if !self.draft.is_empty() && !self.commands() {
            self.emptied();
        }
        self.amends = false;
    }

    /// Moves between the answers to the question in view.
    pub fn step_answer(&mut self, back: bool) {
        let all = self.answers();
        if all.is_empty() {
            return;
        }
        if self.count_on(back) {
            return;
        }
        let n = all.len();
        self.stand_at((self.answer_at + if back { n - 1 } else { 1 }) % n, &all);
    }

    fn stand_at(&mut self, at: usize, all: &[Choice]) {
        if self.form().is_some() {
            return self.stand_on(at);
        }
        self.answer_at = at;
        // What is written goes along, where it can.
        self.amends = all[at].is_own() || (all[at].writes && !self.draft.is_empty());
    }

    /// The other times that the chosen answer can hold for. `false` where that is no choice.
    pub fn turn_answer(&mut self, back: bool) -> bool {
        let all = self.answers();
        let Some(c) = all.get(self.answer_at).filter(|c| c.scopes.len() > 1) else {
            return false;
        };
        let to = if back {
            c.scope.saturating_sub(1)
        } else {
            c.scope + 1
        };
        self.answer_scope = to.min(c.scopes.len() - 1);
        true
    }

    /// Sets how long an answer holds, which is the chosen one from now on.
    pub fn set_scope(&mut self, at: usize, scope: usize) {
        let all = self.answers();
        if at < all.len() {
            self.stand_at(at, &all);
            self.answer_scope = scope;
        }
    }

    /// Gives the answer that `key` stands for. `false` when it stands for none, or it is too soon.
    pub fn answer_key(&mut self, key: char) -> bool {
        self.answer_of(key).is_some_and(|at| self.answer(at))
    }

    /// Which answer to the question in view `key` stands for.
    pub fn answer_of(&self, key: char) -> Option<usize> {
        if self.amends || !self.answers_now() {
            return None;
        }
        self.answers().iter().position(|c| c.key == Some(key))
    }

    /// The answer that is written as a word, where whether a tool may run is asked.
    fn typed_answer(&self) -> Option<usize> {
        let q = self.questions.first()?;
        let at = q.words_at()?;
        if !matches!(q.subject, Subject::Permission { .. }) || self.answer_at != at {
            return None;
        }
        let word = self.draft.trim().trim_end_matches(['.', '!']);
        match word.to_lowercase().replace(',', "").as_str() {
            "y" | "yes" | "yes please" | "ok" | "okay" | "sure" => Some(0),
            "n" | "no" | "no thanks" => Some(at),
            _ => None,
        }
    }

    /// What the message box is for while a question is in view.
    pub fn box_is_for(&self) -> Option<String> {
        let q = self.questions.first()?;
        let all = self.answers();
        let c = match q.words_at() {
            _ if self.amends => all.get(self.answer_at)?,
            Some(at) => &all[at],
            None => return Some("Pick one of these".to_owned()),
        };
        Some(format!("{}{}", c.with_words(), c.asks_for()))
    }

    /// The keys that do something now, each with what that is.
    pub fn answer_keys(&self) -> Vec<(&'static str, &'static str)> {
        let all = self.answers();
        let Some(c) = all.get(self.answer_at) else {
            return Vec::new();
        };
        if let Some(f) = self.form() {
            let kind = f.field().kind;
            let mut out = Vec::new();
            if all.len() > 1 {
                out.push(("\u{2191} \u{2193}", "moves"));
            } else if f.field().is_number() {
                out.push(("\u{2191} \u{2193}", "counts"));
            }
            if kind == FieldKind::Several && !self.amends() {
                out.push(("Space", "ticks"));
            }
            out.push(("Enter", "accepts"));
            if f.has_pages() {
                out.push(("Tab", "next"));
            }
            out.push(("Ctrl-D", "declines"));
            let clears = self.amends() && !self.draft.is_empty();
            out.push(("Esc", if clears { "clears" } else { "cancels" }));
            if f.has_pages() {
                out.push(("Shift-Tab", "back"));
            }
            return out;
        }
        let mut out = vec![("Enter", "answers")];
        if self.amends() && !c.is_own() {
            out.push(("Esc", "takes the words back"));
            return out;
        }
        if c.scopes.len() > 1 {
            out.push(("\u{2190} \u{2192}", "for how long"));
        }
        if c.writes && !c.is_own() {
            out.push(("Tab", "adds words"));
        }
        out.push(("Esc", "stops"));
        out
    }

    /// Escape while something is written for an answer. `false` where there is nothing.
    pub(super) fn unamend(&mut self) -> bool {
        if !self.amends() {
            return false;
        }
        let own = self
            .answers()
            .get(self.answer_at)
            .is_some_and(Choice::is_own);
        if own && self.draft.is_empty() {
            return false;
        }
        self.write("");
        self.amends = own;
        self.keep_page();
        true
    }

    /// Nothing is to be written for the chosen answer after all.
    pub fn no_words(&mut self) {
        self.unamend();
    }

    /// Enter: gives the chosen answer, with what is written.
    pub(super) fn answer_written(&mut self) {
        let at = self.typed_answer();
        if !self.is_meant() {
            return self.flash("That was only just asked. Enter again answers it.");
        }
        if let Some(at) = at {
            self.write("");
            self.answer(at);
        } else if self.form().is_some() {
            self.fill_in(self.answer_at, true);
        } else {
            self.answer(self.answer_at);
        }
    }

    /// Gives the answer at `at`. `false` when there is none, or it is too soon.
    pub fn answer(&mut self, at: usize) -> bool {
        if !self.is_meant() {
            return false;
        }
        let all = self.answers();
        let Some(c) = all.get(at) else {
            return false;
        };
        if self.form().is_some() {
            self.fill_in(at, false);
            return true;
        }
        let words = if self.amends() && c.writes {
            self.pastes.whole(self.draft.trim())
        } else {
            String::new()
        };
        self.no_draft();
        match c.answer() {
            Answer::Deny => return self.refuse(&words),
            Answer::Once => self.decide(Decision::Once, "", Keep::Session),
            Answer::Always(keep) => self.decide(Decision::Always, "", keep),
            Answer::Edits => {
                self.decide(Decision::Once, "", Keep::Session);
                self.tell(Command::Permissions {
                    mode: Permissions::Edits,
                });
            }
            Answer::Offer(_) | Answer::Own => {}
        }
        if c.writes && !words.is_empty() {
            // It reaches the model with what the call gives.
            self.tell(Command::Prompt {
                text: words,
                queue: false,
            });
        }
        true
    }

    /// Lets the edits of this session run, where one is asked about. `false` where none is.
    pub fn allow_edits(&mut self) -> bool {
        let all = self.answers();
        let is = |c: &Choice| c.answers.first() == Some(&Answer::Edits);
        let Some(at) = all.iter().position(is) else {
            return false;
        };
        self.answer_scope = 0;
        self.answer(at)
    }

    fn refuse(&mut self, why: &str) -> bool {
        self.decide(Decision::Deny, why, Keep::Session);
        true
    }

    fn decide(&mut self, decision: Decision, feedback: &str, keep: Keep) {
        let Some(id) = self.questions.first().map(|q| q.id.clone()) else {
            return;
        };
        let (rules, detail) = match &self.questions[0].subject {
            Subject::Permission {
                suggest, detail, ..
            } => (suggest.clone(), detail.clone()),
            Subject::Question { .. } => Default::default(),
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
            let what = plain_rules(&rules, &detail);
            self.flash(format!("Won't ask again for {what} {whose}."));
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
}
