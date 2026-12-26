//! One thing in the conversation.

use std::ops::Range;

use cheaphand_protocol::{ContextPart, FileChange, Tally};
use cheaphand_text::{
    Passage, duration, first_line, has_pastes, passages, plain_message, read_summary,
};

use crate::brief;
use crate::show::clean;
use crate::spending::Table;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CallState {
    /// It waits for the user's yes.
    Asking,
    #[default]
    Running,
    Done,
    Failed,
    /// The user or a rule said no.
    Denied,
}

/// What is known of a sub-agent, besides its task.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubAgent {
    /// What it is for, in a few words.
    pub title: String,
    /// The named agent that it is.
    pub name: String,
    pub model: String,
    pub used: Tally,
    /// The session that it is, which can be gone on with once it is done.
    pub(crate) child: String,
    /// It is at work, also where whoever started it goes on meanwhile.
    pub works: bool,
    /// Whoever started it didn't wait for it.
    pub(crate) apart: bool,
    /// For how many seconds it is at work, where that is known.
    pub seconds: u64,
}

impl SubAgent {
    pub(crate) fn at_work(works: bool) -> Self {
        Self {
            works,
            ..Self::default()
        }
    }
}

/// A tool call of a sub-agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    pub tool: String,
    pub args: String,
    /// The same for a line on it, where that is shorter.
    pub short: Option<String>,
    pub state: CallState,
    pub output: String,
    /// When it began, by the clock of the front end. 0 where that isn't known.
    pub since: u64,
    /// What it did in turn, where this is a call that started another sub-agent.
    pub steps: Vec<Step>,
    pub sub: SubAgent,
}

impl Step {
    pub fn is_agent(&self) -> bool {
        self.tool == "agent"
    }

    pub(crate) fn said(&self) -> &str {
        self.short.as_ref().unwrap_or(&self.args)
    }

    /// What it does, or did, on one line.
    pub fn line(&self) -> String {
        brief::step(self)
    }

    /// The step `id` among these, or among those below them.
    pub(crate) fn find<'a>(steps: &'a [Self], id: &str) -> Option<&'a Self> {
        steps.iter().find_map(|s| {
            if s.id == id {
                Some(s)
            } else {
                Self::find(&s.steps, id)
            }
        })
    }

    pub(crate) fn find_mut<'a>(steps: &'a mut [Self], id: &str) -> Option<&'a mut Self> {
        steps.iter_mut().find_map(|s| {
            if s.id == id {
                Some(s)
            } else {
                Self::find_mut(&mut s.steps, id)
            }
        })
    }

    /// The steps one after another, each followed by its own, with how many levels down it is.
    pub fn flat(steps: &[Self]) -> Vec<(usize, &Self)> {
        fn add<'a>(steps: &'a [Step], depth: usize, out: &mut Vec<(usize, &'a Step)>) {
            for s in steps {
                out.push((depth, s));
                add(&s.steps, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        add(steps, 0, &mut out);
        out
    }
}

/// A tool call, or a command of the user's, whose tool is `!`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub tool: String,
    pub args: String,
    /// The same for a line on it, where that is shorter.
    pub short: Option<String>,
    pub state: CallState,
    pub output: String,
    pub ms: u64,
    /// When it began, by the clock of the front end. 0 where that isn't known.
    pub since: u64,
    /// What the sub-agent did, where this is the call that started it.
    pub steps: Vec<Step>,
    pub sub: SubAgent,
    /// The session that this call made or wrote to. It goes its own way, so nothing more is heard
    /// of it here.
    pub session: Option<Made>,
}

/// A session that a call made, or wrote to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub id: String,
    pub title: String,
    pub new: bool,
}

impl Made {
    /// The one that the result of a call names. In a session that is opened again nothing else says
    /// so.
    pub fn read(output: &str) -> Option<Self> {
        let new = output.strip_prefix("Started the session \"");
        let rest = new.or_else(|| output.strip_prefix("Told the session \""))?;
        let (head, _) = rest.split_once("). It")?;
        let (title, id) = head.rsplit_once("\" (")?;
        Some(Self {
            id: id.to_owned(),
            title: title.to_owned(),
            new: new.is_some(),
        })
    }
}

impl Call {
    /// What came of a question to the user. The model was told so in other words.
    fn told(&self) -> &str {
        let said = &self.output;
        match said.strip_prefix("The user answered:") {
            Some(answer) => answer.trim_start(),
            None if said.starts_with("The user doesn't want to") => "You declined to answer.",
            None if said.starts_with("The user cancelled") => "You cancelled the question.",
            None => said,
        }
    }

    pub fn is_shell(&self) -> bool {
        self.tool == "bash" || self.tool == "!"
    }

    /// Whether it started a sub-agent.
    pub fn is_agent(&self) -> bool {
        self.tool == "agent" && self.session.is_none()
    }

    /// Whether the output is a diff of the file that it changed.
    pub fn is_diff(&self) -> bool {
        matches!(self.tool.as_str(), "edit" | "write") && self.output.starts_with("@@ ")
    }

    /// Whether it is a command that printed one, such as `git diff`.
    pub fn shows_diff(&self) -> bool {
        self.is_shell() && self.state == CallState::Done && self.output.starts_with("diff --git ")
    }

    pub(crate) fn said(&self) -> &str {
        self.short.as_ref().unwrap_or(&self.args)
    }

    /// The command, or the tool and what it is given: all of it, but for the folder that a file of
    /// the session's own is in.
    pub fn head(&self) -> String {
        let known = self.is_shell() || self.is_agent() || self.tool == "ask";
        let file = matches!(self.tool.as_str(), "read" | "edit" | "write");
        let args = if file { self.said() } else { &self.args };
        match (known, args.trim_end()) {
            (true, args) if !args.is_empty() => args.to_owned(),
            (_, "") => self.tool.clone(),
            (_, args) => format!("{} {args}", self.tool),
        }
    }

    /// The output, and a line on how it ended, which a command that went well and quickly doesn't
    /// get.
    pub fn result(&self) -> (&str, String) {
        match self.state {
            CallState::Denied if self.output.is_empty() => return ("", "not run".to_owned()),
            CallState::Denied => {
                return ("", format!("not run: {}", first_line(&self.output, 200)));
            }
            CallState::Asking | CallState::Running => return (&self.output, String::new()),
            CallState::Done | CallState::Failed => {}
        }
        let took = if self.ms >= 1000 {
            duration(self.ms)
        } else {
            String::new()
        };
        if self.tool == "ask" {
            return (self.told(), String::new());
        }
        if !(self.is_shell() || self.is_agent()) {
            let failed =
                took.is_empty() && self.state == CallState::Failed && self.output.trim().is_empty();
            return (
                &self.output,
                if failed { "failed".to_owned() } else { took },
            );
        }
        // The last line of a command's output, and of an agent's answer, says how it ended.
        let t = self.output.trim_end();
        let (body, last) = t.rsplit_once('\n').unwrap_or(("", t));
        // In a session that is read back it is what the model was told.
        let told = last
            .strip_prefix('[')
            .and_then(|l| match l.split_once("; context ") {
                Some((head, _)) => Some(head),
                None => l.strip_suffix(']'),
            });
        let status = match told {
            Some(head) => head.replace(',', " ·"),
            None if took.is_empty() => last.to_owned(),
            None => format!("{last} · {took}"),
        };
        let dull = self.state == CallState::Done
            && took.is_empty()
            && (status == "exit 0" || status.starts_with("exit 0 · 0."));
        (body, if dull { String::new() } else { status })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// What a new session begins with.
    Hello,
    User(String),
    Answer(String),
    Thinking(String),
    Call(Box<Call>),
    Note(String),
    Error(String),
    /// The files a turn changed. The diff is there once it was asked for.
    Changed {
        turn: String,
        files: Vec<FileChange>,
        diff: String,
    },
    Summary {
        head: String,
        text: String,
    },
    /// A part of the conversation that was put aside, and what stands for it.
    Pill(Pill),
    /// What was said until here is a summary now for the model.
    Compacted(Summed),
    /// A question on the side.
    Aside {
        question: String,
        answer: String,
    },
    /// What fills the context.
    Context {
        parts: Vec<ContextPart>,
        /// What goes with every request, piece by piece.
        loaded: Vec<ContextPart>,
        limit: u64,
        compact_at: u64,
        profile: String,
    },
    /// What the session used.
    Usage(Box<Table>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pill {
    pub id: String,
    pub label: String,
    /// About how many tokens it held, and how many stand for it now.
    pub before: u64,
    pub after: u64,
    /// What it holds, once that was asked for.
    pub inner: Option<Vec<Entry>>,
}

impl Pill {
    /// What it is, in a line.
    pub fn head(&self) -> String {
        format!("Before the summary: {}", self.label)
    }
}

/// A summary that stands for what was said, for the user to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summed {
    /// The pill that holds what was said, or nothing.
    pub id: String,
    /// The number of its checkpoint, or 0.
    pub n: u64,
    pub title: String,
    pub text: String,
}

impl Summed {
    pub(crate) fn new(id: &str, n: u64, label: &str, text: &str) -> Self {
        let (title, text) = read_summary(text);
        Self {
            id: id.to_owned(),
            n,
            title: title.unwrap_or_else(|| label.to_owned()),
            text,
        }
    }

    /// What tells of it, in a few lines: the first says what happened, and in the last a part
    /// between two others is a command.
    pub fn lines(&self) -> (&'static str, &'static str, [String; 3]) {
        let (begins, command, ends) = match self.n {
            0 => (
                "Open this to view",
                String::new(),
                "the compaction summary.",
            ),
            n => (
                "Use",
                format!("/session checkpoints {n}"),
                "to view the compaction summary.",
            ),
        };
        let last = [format!("{begins} "), command, format!(" {ends}")];
        let new = "A new checkpoint has been added to your session.";
        ("Compaction completed", new, last)
    }
}

/// How much of an entry there is to see.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shown {
    /// One line, which says what happened.
    #[default]
    Line,
    /// The first or last lines as well.
    Some,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Tells it from every other entry of this front end.
    pub key: u64,
    /// Changes whenever it does, so that what was drawn of it can be kept until then.
    pub rev: u64,
    /// Pieces are still coming.
    pub live: bool,
    /// The user opened or folded it. Otherwise it goes with the rest.
    pub open: Option<bool>,
    /// It only looked at files, so that it can share a line with others that did.
    pub(crate) reads: bool,
    /// The user took the line that it shared apart.
    pub(crate) apart: bool,
    /// The parts of a message that a long text was pasted into, where that stands folded.
    pub(crate) parts: Vec<Part>,
    /// A message for the turn at work that the model hasn't read yet.
    pub waits: bool,
    /// When it was sent, as the user reads it.
    pub sent: String,
    /// What the turn took that ends here.
    pub cost: Option<Tally>,
    pub body: Body,
}

/// A part of a message, and what the pill says where it is a text that was pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    at: Range<usize>,
    pill: Option<String>,
}

impl Part {
    /// Those of a message, or none where nothing was pasted into it.
    pub fn all(body: &Body) -> Vec<Self> {
        let Body::User(message) = body else {
            return Vec::new();
        };
        if !has_pastes(message) {
            return Vec::new();
        }
        let from = message.as_ptr() as usize;
        let one = |p: Passage<'_>| {
            let (text, pill) = match p {
                Passage::Typed(t) => (t, None),
                Passage::Pasted(p) => (p.text, Some(p.label())),
            };
            let at = text.as_ptr() as usize - from;
            Self {
                at: at..at + text.len(),
                pill,
            }
        };
        passages(message).into_iter().map(one).collect()
    }
}

impl Pill {
    /// The texts of what it holds, or what that is called while it wasn't read.
    fn source(&self) -> String {
        let Some(inner) = &self.inner else {
            return self.label.clone();
        };
        let texts = inner.iter().map(|e| e.source().0);
        texts
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The entry with this key among what it holds, or what the pills in it hold.
    pub(crate) fn find_mut(&mut self, key: u64) -> Option<&mut Entry> {
        self.inner
            .iter_mut()
            .flatten()
            .find_map(|e| e.find_mut(key))
    }

    /// The pill `id` among what it holds.
    pub(crate) fn pill_mut(&mut self, id: &str) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        self.inner
            .iter_mut()
            .flatten()
            .find_map(|e| match &mut e.body {
                Body::Pill(p) => p.pill_mut(id),
                _ => None,
            })
    }
}

impl Entry {
    /// Whether it lists what a turn changed.
    pub fn changed(&self) -> bool {
        matches!(self.body, Body::Changed { .. })
    }

    /// Whether it is the entry `key`, or a pill that holds that.
    pub(crate) fn has(&self, key: u64) -> bool {
        let held = match &self.body {
            Body::Pill(p) => p.inner.as_deref().unwrap_or_default(),
            _ => &[],
        };
        self.key == key || held.iter().any(|e| e.has(key))
    }

    pub(crate) fn find_mut(&mut self, key: u64) -> Option<&mut Self> {
        if self.key == key {
            return Some(self);
        }
        match &mut self.body {
            Body::Pill(p) => p.find_mut(key),
            _ => None,
        }
    }

    /// Whether there is more to it than what shows at first.
    pub fn folds(&self) -> bool {
        !self.parts.is_empty()
            || matches!(
                self.body,
                Body::Call(_)
                    | Body::Thinking(_)
                    | Body::Changed { .. }
                    | Body::Summary { .. }
                    | Body::Pill(_)
                    | Body::Compacted(_)
            )
    }

    /// The parts of a message that a long text was pasted into, each with what its pill says where it
    /// is such a text.
    pub fn said(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        let text = match &self.body {
            Body::User(t) => t.as_str(),
            _ => "",
        };
        let parts = self.parts.iter();
        parts.map(move |p| (&text[p.at.clone()], p.pill.as_deref()))
    }

    pub fn call(&self) -> Option<&Call> {
        match &self.body {
            Body::Call(c) => Some(c),
            _ => None,
        }
    }

    pub(crate) fn call_mut(&mut self) -> Option<&mut Call> {
        match &mut self.body {
            Body::Call(c) => Some(c),
            _ => None,
        }
    }

    /// What copying it takes, and what to call that.
    pub fn source(&self) -> (String, &'static str) {
        match &self.body {
            Body::Changed { diff, files, .. } if diff.is_empty() => {
                let names: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
                (names.join("\n"), "the names")
            }
            Body::Changed { diff, .. } => (diff.clone(), "the diff"),
            Body::Call(c) => match c.result().0 {
                "" => (c.args.clone(), "the command"),
                body => (clean(body).into_owned(), "the output"),
            },
            Body::Answer(t) => (t.clone(), "the answer"),
            Body::Aside { answer, .. } => (answer.clone(), "the answer"),
            Body::User(t) => (plain_message(t).into_owned(), "the block"),
            Body::Thinking(t) | Body::Note(t) | Body::Error(t) => (t.clone(), "the block"),
            Body::Summary { text, .. } | Body::Compacted(Summed { text, .. }) => {
                (text.clone(), "the summary")
            }
            Body::Pill(p) => (p.source(), "what it holds"),
            Body::Hello => (String::new(), ""),
            Body::Usage(t) => (t.text(), "the block"),
            Body::Context { parts, loaded, .. } => {
                let rows: Vec<_> = parts
                    .iter()
                    .chain(loaded)
                    .map(|p| format!("{} {}", p.name, p.tokens))
                    .collect();
                (rows.join("\n"), "the block")
            }
        }
    }

    /// The texts that a search looks through.
    pub(crate) fn texts(&self) -> Vec<&str> {
        match &self.body {
            Body::Hello | Body::Context { .. } | Body::Usage(_) => Vec::new(),
            Body::User(t)
            | Body::Answer(t)
            | Body::Thinking(t)
            | Body::Note(t)
            | Body::Error(t) => vec![t],
            Body::Call(c) => vec![&c.args, &c.output],
            Body::Changed { diff, files, .. } if diff.is_empty() => {
                files.iter().map(|f| f.path.as_str()).collect()
            }
            Body::Changed { diff, .. } => vec![diff],
            Body::Summary { text, .. } | Body::Compacted(Summed { text, .. }) => vec![text],
            Body::Pill(p) => vec![&p.label],
            Body::Aside { question, answer } => vec![question, answer],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash(state: CallState, output: &str, ms: u64) -> Call {
        Call {
            tool: "bash".into(),
            args: "ls".into(),
            state,
            output: output.into(),
            ms,
            ..Call::default()
        }
    }

    #[test]
    fn the_end_of_a_command_shows_when_it_says_something() {
        use CallState::{Denied, Done, Failed, Running};
        for (c, body, status) in [
            (bash(Done, "a\nexit 0", 20), "a", ""),
            (bash(Done, "a\nexit 0", 2000), "a", "exit 0 · 2.0s"),
            (bash(Failed, "exit 3", 20), "", "exit 3"),
            (bash(Running, "a\nb", 0), "a\nb", ""),
            (bash(Denied, "", 0), "", "not run"),
            (bash(Denied, "use rg", 0), "", "not run: use rg"),
            (
                bash(Done, "a\n[exit 0, 3.1s; context 1k of 200k tokens]", 0),
                "a",
                "exit 0 · 3.1s",
            ),
        ] {
            let (b, s) = c.result();
            assert_eq!((b, s.as_str()), (body, status));
        }
    }
}
