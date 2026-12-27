//! An open session, and what happened in it, for clients that join later.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use cheaphand_core::{Bounds, Env, Word, now_ms};
use cheaphand_protocol::{Command, Event, Happened, Permissions};
use serde_json::Value;
use tokio::sync::mpsc::{self, error::SendError};

use crate::handed::Handed;
use crate::pages::{Book, Piece, Wants, alone, begins, pieces, size};

/// How much of a running command's output is kept.
const MOST_OUTPUT: usize = 256 << 10;

/// How long a session may take to begin with what it was told.
const HEARS: Duration = Duration::from_secs(10);

/// How far back the last word of a sub-agent is looked for, and what clients said.
const NEAR: usize = 64;

pub(crate) struct Live {
    pub cwd: String,
    /// The session that it is a chat beside, and what for.
    pub beside: Option<(String, String)>,
    /// What it lets happen, which chats beside it are held to.
    pub bounds: Bounds,
    /// It is on the engine of another session.
    pub handed: Option<Handed>,
    /// An agent made it.
    pub made: bool,
    /// Its agent can say how far it is with an intent. One that got its intent since it was opened
    /// can't.
    pub reports: bool,
    /// When a turn began that its user asked for, until that is over.
    pub began: Option<u64>,
    /// Its user stopped its agent from elsewhere, so that nothing but a message has it go on: what ends
    /// in the background doesn't.
    pub halted: bool,
    /// Without it the session ends.
    pub commands: Option<mpsc::UnboundedSender<Command>>,
    /// What happened, the latest in `log` and all before that pressed, and how many that were.
    log: Vec<Happened>,
    past: Vec<Piece>,
    passed: usize,
    /// The calls that aren't over, and which thing of all that was said each is.
    running: BTreeMap<String, usize>,
    /// Those of them that nobody waits for, so that they outlast their turn.
    apart: Vec<String>,
    /// While the session is being opened: the end of what was said in it, as far as its file tells,
    /// and the clients that have that and wait for the rest.
    glance: Option<Vec<Happened>>,
    pub wait: Vec<u64>,
    /// Requests for what comes before the glance: the client, the request, before which thing, and how
    /// much of it.
    pub asks: Vec<(u64, Value, usize, usize)>,
    /// What was told when it was ready, as it is by now.
    ready: Option<Happened>,
    /// With which thing of all that was said the glance ends.
    glance_at: usize,
    /// What ran in it without asking when it began.
    begun: Option<Permissions>,
    /// The last word on what holds until it changes.
    state: BTreeMap<&'static str, Happened>,
    busy: bool,
    /// When its turn began.
    since: Instant,
    tasks: bool,
    /// Its conversation is being summarized, which has no turn of its own.
    compacting: bool,
    /// The user's own commands that run.
    own: Vec<String>,
    /// A message is on its way to it.
    coming: bool,
    /// How much of the log is in the file that others can read.
    written: Option<usize>,
    /// What it hears from other sessions.
    pub words: mpsc::UnboundedSender<Word>,
    /// Somebody follows what it writes.
    pub paired: bool,
    pub env: Env,
    /// Something went wrong since the last message.
    pub wrong: bool,
    /// When a client said something of which nothing has come yet.
    waits: Option<Instant>,
    /// What clients said last, and what of it came too late, because the session was ending.
    said: VecDeque<(u64, Command)>,
    pub late: Vec<(u64, Command)>,
    /// The clients that do something themselves once it is due.
    does: Vec<u64>,
    /// Who takes something back that waits here, and the session above where they do that.
    pub from_above: Vec<(u64, String)>,
}

/// The name of an event that only matters until the next of its kind.
fn state_of(e: &Event) -> Option<&'static str> {
    Some(match e {
        Event::Usage { .. } => "usage",
        Event::Mode { .. } => "mode",
        Event::Queue { .. } => "queue",
        Event::Schedules { .. } => "schedules",
        Event::Tasks { .. } => "tasks",
        Event::Goal { .. } => "goal",
        Event::Intent { .. } => "intent",
        Event::Title { .. } => "title",
        _ => return None,
    })
}

/// Whether the user wants this done though the session is another one by then.
pub(crate) fn says(c: &Command) -> bool {
    matches!(
        c,
        Command::Prompt { .. }
            | Command::Run { .. }
            | Command::Later { .. }
            | Command::Shell { .. }
            | Command::Retry
    )
}

/// Whether its user makes the session theirs with this, if an agent made it.
pub(crate) fn is_theirs(c: &Command) -> bool {
    let sets = matches!(
        c,
        Command::Goal { .. }
            | Command::Schedule { .. }
            | Command::Rename { .. }
            | Command::Intent { .. }
            | Command::Compact { .. }
    );
    sets || says(c)
}

/// Whether it was only an answer to whoever asked for it.
fn momentary(e: &Event) -> bool {
    matches!(
        e,
        Event::Models { .. }
            | Event::Device { .. }
            | Event::Points { .. }
            | Event::Checkpoints { .. }
            | Event::Plan { .. }
            | Event::Diff { .. }
            | Event::Notes { .. }
            | Event::Pull { .. }
            | Event::Moved { .. }
            | Event::Rules { .. }
            | Event::Mcp { .. }
            | Event::Context { .. }
            | Event::Spending { .. }
            | Event::Aside { .. }
            | Event::Due { .. }
            | Event::TakenBack { .. }
    )
}

/// Things are counted back from here while it isn't known how many there are.
const UNKNOWN: usize = 1 << 32;

/// How much is kept as it is, in bytes.
const MUCH: usize = 64 * 1024;

/// What the call of a sub-agent that nobody waits for answers with.
const APART: &str = "at work as ";

/// What comes after `glance` in what was said, where it begins, and how many things begin before it.
/// `None` where it isn't the end of that.
fn lacking(all: &[Happened], glance: &[Happened]) -> Option<(Vec<Happened>, usize, usize)> {
    let first = glance.first()?;
    let count = |all: &[Happened]| all.iter().filter(|h| begins(h)).count();
    // Only little can have come after it.
    let near = count(all).saturating_sub(count(glance) + 8);
    let mut before = 0;
    for (i, h) in all.iter().enumerate() {
        if before >= near && h == first {
            let rest = alone(all[i..].to_vec());
            if rest.starts_with(glance) {
                return Some((rest[glance.len()..].to_vec(), i, before));
            }
        }
        before += usize::from(begins(h));
    }
    None
}

impl Live {
    pub fn new(
        cwd: String,
        commands: mpsc::UnboundedSender<Command>,
        words: mpsc::UnboundedSender<Word>,
        env: Env,
    ) -> Self {
        Self {
            cwd,
            beside: None,
            bounds: Bounds::default(),
            handed: None,
            made: false,
            reports: false,
            began: None,
            words,
            paired: false,
            env,
            coming: false,
            written: None,
            wrong: false,
            halted: false,
            commands: Some(commands),
            log: Vec::new(),
            past: Vec::new(),
            passed: 0,
            running: BTreeMap::new(),
            apart: Vec::new(),
            glance: None,
            wait: Vec::new(),
            asks: Vec::new(),
            glance_at: 0,
            ready: None,
            begun: None,
            state: BTreeMap::new(),
            busy: false,
            since: Instant::now(),
            tasks: false,
            compacting: false,
            own: Vec::new(),
            waits: None,
            said: VecDeque::new(),
            late: Vec::new(),
            does: Vec::new(),
            from_above: Vec::new(),
        }
    }

    /// Passes on what a client says. If the session is ending, the client hears of it at the end.
    pub fn give(&mut self, peer: u64, c: Command) {
        let Some(to) = &self.commands else { return };
        self.halted &= matches!(
            c,
            Command::Abort
                | Command::WrapUp
                | Command::Kill { .. }
                | Command::Rename { .. }
                | Command::Done { .. }
                | Command::Gone { .. }
                | Command::TakeBack { .. }
        );
        if says(&c) {
            if self.said.len() == NEAR {
                self.said.pop_front();
            }
            self.said.push_back((peer, c.clone()));
            self.waits = Some(Instant::now());
        }
        if let Err(SendError(c)) = to.send(c)
            && says(&c)
        {
            self.late.push((peer, c));
        }
    }

    /// Stops what its agent does, until somebody has something to say to it.
    pub fn halt(&mut self) {
        self.halted = true;
        self.give(0, Command::Abort);
    }

    /// Whether it can go once nobody looks at it. What runs in the background doesn't keep one that was
    /// stopped.
    pub fn is_through(&self) -> bool {
        // Whoever says something and leaves at once wants it done all the same.
        let waits = self.waits.is_some_and(|t| t.elapsed() < HEARS);
        !waits && !self.at_work() && (self.halted || !self.tasks)
    }

    /// Fills in for the client `who` what only the server knows, and keeps in mind that it is to do
    /// something.
    pub fn sign(&mut self, c: &mut Command, who: u64) {
        match c {
            Command::Later { then, to, .. } => {
                *to = who;
                if then.is_empty() && !self.does.contains(&who) {
                    self.does.push(who);
                }
            }
            Command::TakeBack { to, .. } | Command::Gone { to } => *to = who,
            Command::Within { command, .. } => self.sign(command, who),
            _ => {}
        }
    }

    /// What a client was to do is nobody's any more once it has gone.
    pub fn let_go(&mut self, stays: impl Fn(u64) -> bool) {
        let gone = |to: &u64| !stays(*to);
        for to in self.does.extract_if(.., |to| gone(to)) {
            if let Some(core) = &self.commands {
                let _ = core.send(Command::Gone { to });
            }
        }
    }

    /// The session ended before it came to these.
    pub fn missed(&mut self, all: &[Command]) {
        for c in all {
            // What was said last is the likelier one of two that are the same.
            if let Some(i) = self.said.iter().rposition(|s| s.1 == *c)
                && let Some(s) = self.said.remove(i)
            {
                self.late.push(s);
            }
        }
    }

    /// Whether the model or a command is at work, or something waits for that to be over.
    pub fn working(&self) -> bool {
        let waits = self.state.get("queue").is_some_and(
            |h| matches!(&h.event, Event::Queue { list, held: false } if !list.is_empty()),
        );
        self.busy || self.tasks || self.compacting || !self.own.is_empty() || self.coming || waits
    }

    /// Whether a turn or a command of the user's isn't over.
    pub fn at_work(&self) -> bool {
        // What is held stays so until the user says something.
        let waits = |h: &Happened| matches!(&h.event, Event::Queue { list, held: false } if !list.is_empty());
        self.busy
            || self.compacting
            || !self.own.is_empty()
            || self.coming
            || self.state.get("queue").is_some_and(waits)
    }

    /// What would end with it, each in a line: commands in the background, and what is done again
    /// and again.
    pub fn runs(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(Event::Tasks { list }) = self.state.get("tasks").map(|h| &h.event) {
            out.extend(list.iter().map(|t| t.command.clone()));
        }
        if let Some(Event::Schedules { list }) = self.state.get("schedules").map(|h| &h.event) {
            out.extend(list.iter().map(|t| t.text.clone()));
        }
        out
    }

    /// Whether messages wait in it, be it for its user to go on.
    fn has_waiting(&self) -> bool {
        let is = |h: &Happened| matches!(&h.event, Event::Queue { list, .. } if !list.is_empty());
        self.state.get("queue").is_some_and(is)
    }

    /// Whether something runs on after its turns.
    pub fn has_tasks(&self) -> bool {
        self.tasks
    }

    /// How long its turn has gone on, in milliseconds.
    pub fn works(&self) -> u64 {
        if self.busy {
            self.since.elapsed().as_millis() as u64
        } else {
            0
        }
    }

    /// Whether it still takes commands.
    pub fn open(&self) -> bool {
        self.commands.is_some() || self.handed.as_ref().is_some_and(|h| !h.leaves)
    }

    /// What a client that joins has to hear.
    pub fn replay(&self) -> impl Iterator<Item = Happened> {
        self.log().into_iter().chain(self.states().cloned())
    }

    /// What holds until it changes.
    pub fn states(&self) -> impl Iterator<Item = &Happened> {
        self.state.values()
    }

    pub fn log(&self) -> Vec<Happened> {
        let past = self.past.iter().flat_map(Piece::open);
        past.chain(self.log.iter().cloned()).collect()
    }

    /// Whether more is kept as it is than has to be.
    pub fn is_much(&self) -> bool {
        self.log.iter().map(size).sum::<usize>() > MUCH
    }

    /// Presses what is over and written down, once that is much.
    pub fn press(&mut self) {
        if self.busy || !self.is_much() || self.written != Some(self.passed + self.log.len()) {
            return;
        }
        let Some(all) = pieces(&self.log) else {
            return;
        };
        self.past.extend(all);
        self.passed += self.log.len();
        self.log = Vec::new();
    }

    /// A message is on its way to it.
    pub fn told(&mut self) {
        (self.coming, self.halted) = (true, false);
    }

    /// What was on its way came to it, and it was no message.
    pub fn done(&mut self) {
        self.coming = false;
    }

    /// What the file with its conversation lacks, and whether there is none of this run yet. While
    /// it works, what is still growing waits for the next time.
    pub fn unwritten(&mut self) -> (bool, &[Happened]) {
        let from = self.written.unwrap_or(0).saturating_sub(self.passed);
        let from = from.min(self.log.len());
        let grows =
            |h: &Happened| matches!(h.event, Event::ToolOutput { .. } | Event::Delta { .. });
        let to = self.log[from..]
            .iter()
            .position(grows)
            .filter(|_| self.busy);
        let to = to.map_or(self.log.len(), |n| from + n);
        let new = self.written.replace(self.passed + to).is_none();
        (new, &self.log[from..to])
    }

    /// What runs in it without asking.
    pub fn permissions(&self) -> Option<Permissions> {
        let of = |h: &Happened| match &h.event {
            Event::Mode { permissions, .. } | Event::Ready { permissions, .. } => {
                Some(*permissions)
            }
            _ => None,
        };
        let now = self.state.get("mode").and_then(of);
        now.or(self.begun)
    }

    pub fn title(&self) -> String {
        match self.state.get("title") {
            Some(Happened {
                event: Event::Title { text },
                ..
            }) => text.clone(),
            _ => String::new(),
        }
    }

    /// Takes in what happened. Pieces grow together, and a whole replaces its pieces.
    pub fn remember(&mut self, h: &Happened) {
        let main = h.agent.is_none();
        if main {
            self.compacting = match &h.event {
                Event::Compacting => true,
                Event::Compacted { .. }
                | Event::Uncompacted
                | Event::Pill { .. }
                | Event::Idle { .. } => false,
                _ => self.compacting,
            };
        }
        if main && let Event::Busy | Event::Idle { .. } | Event::Error { .. } = h.event {
            self.waits = None;
        }
        match &h.event {
            Event::Busy if main => {
                if !self.busy {
                    self.since = Instant::now();
                    // It goes on, also without a new message.
                    self.wrong = false;
                }
                (self.busy, self.coming) = (true, false);
            }
            Event::Idle { aborted } if main => {
                self.busy = false;
                // Nobody may tell of the end of a call that was stopped.
                let (own, apart) = (&self.own, &self.apart);
                self.running
                    .retain(|id, _| own.contains(id) || apart.contains(id));
                // What came during a turn that was stopped is held there, and begins none.
                self.coming &= !(*aborted && self.has_waiting());
            }
            Event::User { .. } | Event::Told { .. } if main => {
                self.wrong = false;
                if !self.busy && matches!(h.event, Event::User { .. }) {
                    self.began = Some(now_ms());
                }
                // One that is still starting gets to it later, and mustn't be let go of before.
                self.coming &= !self.busy;
            }
            // What came before was only shown again.
            Event::Ready { permissions, .. } if main => {
                (self.began, self.begun) = (None, Some(*permissions));
                self.ready = Some(h.clone());
            }
            Event::ModelChanged {
                id: now, effort: e, ..
            } if main => {
                if let Some(Event::Ready { model, effort, .. }) =
                    self.ready.as_mut().map(|h| &mut h.event)
                {
                    (*model, *effort) = (now.clone(), e.clone());
                }
            }
            Event::Error { .. } if main => (self.wrong, self.coming) = (true, false),
            Event::Tasks { list } if main => self.tasks = !list.is_empty(),
            Event::ToolStart { id, tool, .. } if tool == "!" => self.own.push(id.clone()),
            Event::ToolEnd { id, output, .. } => {
                self.own.retain(|o| o != id);
                // Nobody waits for a sub-agent that answers with this, and it goes on.
                if main && output.starts_with(APART) {
                    self.apart.push(id.clone());
                } else if main {
                    self.running.remove(id);
                }
            }
            _ => {}
        }
        if let (Event::Idle { .. }, Some(call)) = (&h.event, &h.agent) {
            self.running.remove(call);
            self.apart.retain(|a| a != call);
        }
        if momentary(&h.event) {
            return;
        }
        if let Event::Unsaid { text } = &h.event {
            let is = |l: &Happened| {
                l.agent == h.agent && matches!(&l.event, Event::User { text: t } if t == text)
            };
            if !self.log.iter().any(is)
                && let Some(p) = self.past.pop()
            {
                let all = p.open();
                self.passed -= all.len();
                self.log.splice(..0, all);
            }
            if let Some(at) = self.log.iter().rposition(is) {
                self.log.remove(at);
            }
            return;
        }
        if main && let Some(name) = state_of(&h.event) {
            self.state.insert(name, h.clone());
            return;
        }
        if h.event == Event::Again {
            // It is written anew, with the thoughts that came between.
            for at in (0..self.log.len()).rev().take(NEAR) {
                match &self.log[at] {
                    l if l.agent != h.agent => {}
                    l if matches!(l.event, Event::Delta { .. }) => drop(self.log.remove(at)),
                    l if matches!(l.event, Event::Thinking { .. }) => {}
                    _ => break,
                }
            }
            return;
        }
        // Of what waits for a sub-agent only the latest is told too.
        if let Event::Queue { list, .. } = &h.event {
            let same = |l: &Happened| l.agent == h.agent && matches!(l.event, Event::Queue { .. });
            if let Some(at) = self.log.iter().rposition(same) {
                self.log.remove(at);
            }
            if !list.is_empty() {
                self.log.push(h.clone());
            }
            return;
        }
        // What a sub-agent used changes with every step, and only the latest of it is told.
        if let Event::Agent { call, .. } = &h.event {
            let same = |l: &Happened| matches!(&l.event, Event::Agent { call: c, .. } if c == call);
            if let Some(at) = self.log.iter().rposition(same) {
                self.log[at] = h.clone();
                return;
            }
        }
        // Several may write at the same time.
        let near = self.log.iter_mut().rev().take(NEAR);
        if let Some(last) = { near }.find(|l| l.agent == h.agent) {
            match (&mut last.event, &h.event) {
                (Event::Delta { text: had }, Event::Delta { text })
                | (Event::Thinking { text: had }, Event::Thinking { text }) => {
                    had.push_str(text);
                    return;
                }
                (Event::ToolOutput { id: a, text: had }, Event::ToolOutput { id: b, text })
                    if a == b =>
                {
                    had.push_str(text);
                    // It comes whole with its command's end. Until then its latest part is enough.
                    if had.len() > MOST_OUTPUT {
                        let from = had.ceil_char_boundary(had.len() - MOST_OUTPUT / 2);
                        had.drain(..from);
                    }
                    return;
                }
                (Event::Delta { .. }, Event::Answer { .. }) => {
                    *last = h.clone();
                    return;
                }
                (Event::ToolOutput { id: a, .. }, Event::ToolEnd { id: b, .. }) if a == b => {
                    *last = h.clone();
                    return;
                }
                _ => {}
            }
        }
        // A sub-agent's output comes whole with its command's end too.
        if !main && matches!(h.event, Event::ToolOutput { .. }) {
            return;
        }
        self.log.push(h.clone());
        if let Event::ToolStart { id, .. } = &h.event
            && main
        {
            let at = self.book().len();
            self.running.insert(id.clone(), at);
        }
    }

    /// Everything that was said, to be read page by page.
    pub fn book(&self) -> Book<'_> {
        Book {
            past: &self.past,
            log: &self.log,
        }
    }

    /// The last of what was said, with all that isn't over, and how much there is before it.
    pub fn last(&self, wants: Wants) -> (Vec<Happened>, usize) {
        if let Some(log) = &self.glance {
            let book = Book { past: &[], log };
            let all = book.len();
            let (page, from) = book.page(all, usize::MAX, wants);
            return (page, UNKNOWN - (all - from));
        }
        let book = self.book();
        let running = self.running.values().min().copied();
        let (mut page, from) = book.page(book.len(), running.unwrap_or(usize::MAX), wants);
        // What stands further up and still holds is told before the first that isn't over.
        let runs = |h: &Happened| match &h.event {
            Event::ToolStart { id, .. } => h.agent.is_none() && self.running.contains_key(id),
            _ => false,
        };
        let at = page.iter().position(runs).unwrap_or(page.len());
        let says = |page: &[Happened], f: fn(&Event) -> bool| {
            page.iter().any(|h| h.agent.is_none() && f(&h.event))
        };
        let mut holds = Vec::new();
        if !says(&page, |e| matches!(e, Event::Ready { .. })) {
            holds.extend(self.ready.clone());
        }
        if self.busy && !says(&page, |e| matches!(e, Event::Busy)) {
            holds.push(Event::Busy.into());
        }
        if self.compacting && !says(&page, |e| matches!(e, Event::Compacting)) {
            holds.push(Event::Compacting.into());
        }
        page.splice(at..at, holds);
        (page, from)
    }

    /// The page before the `end`th thing. Nothing while nobody knows yet what is there.
    pub fn earlier(&self, end: usize, wants: Wants) -> Option<(Vec<Happened>, usize)> {
        // One that is counted from the end of the glance.
        let back = end
            .checked_sub(UNKNOWN / 2)
            .map(|_| UNKNOWN.saturating_sub(end));
        match (back, &self.glance) {
            (Some(back), Some(log)) => {
                let book = Book { past: &[], log };
                let all = book.len();
                let end = all.checked_sub(back).filter(|n| *n > 0)?;
                let (page, from) = book.page(end, usize::MAX, wants);
                Some((page, UNKNOWN - (all - from)))
            }
            (Some(back), None) => {
                let end = self.glance_at.saturating_sub(back);
                Some(self.book().page(end, usize::MAX, wants))
            }
            (None, _) => Some(self.book().page(end, usize::MAX, wants)),
        }
    }

    /// What there is of it now is only the end, until all of it comes.
    pub fn is_opening(&mut self, glance: Vec<Event>) {
        let all = glance.into_iter().map(Happened::from).collect();
        self.glance = Some(alone(all));
    }

    /// Whether what was said before the session was opened isn't there yet, but for a glance at it.
    pub const fn has_glance(&self) -> bool {
        self.glance.is_some()
    }

    /// What happened since the session began to open, which isn't of the past.
    pub fn since(&self) -> &[Happened] {
        &self.log
    }

    /// All that was said before the session was opened. Answers with what of it those lack who had a
    /// glance at the end. Where there was none, or it showed something else, that is the end of it, as
    /// much as `wants` says, and how much there is before that.
    pub fn past_came(
        &mut self,
        events: Vec<Event>,
        wants: Wants,
    ) -> (Vec<Happened>, Option<usize>) {
        let glance = self.glance.take().unwrap_or_default();
        let shown = Book {
            past: &[],
            log: &glance,
        };
        let shown = shown.len();
        let all: Vec<_> = events.into_iter().map(Happened::from).collect();
        let lacks = lacking(&all, &glance);
        // What happened meanwhile, such as a note on the model, comes after it, and is known.
        let since = std::mem::replace(&mut self.log, all);
        let out = match lacks {
            Some((rest, at, before)) => {
                // What stands before the first thing of all counts as one more.
                let some = at > 0 && !self.log.first().is_none_or(begins);
                self.glance_at = usize::from(some) + before + shown;
                (rest, None)
            }
            None => {
                let (end, before) = self.last(wants);
                (end, Some(before))
            }
        };
        if !since.is_empty() {
            self.log.extend(since);
            // Its file has these at its begin, if it has them.
            self.written = None;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::Queued;

    use super::*;

    fn live(events: impl IntoIterator<Item = Event>) -> Live {
        let mut l = Live::new(
            "/w".into(),
            mpsc::unbounded_channel().0,
            mpsc::unbounded_channel().0,
            Env::default(),
        );
        events.into_iter().for_each(|e| l.remember(&e.into()));
        l
    }

    #[test]
    fn pieces_grow_together_and_a_whole_replaces_them() {
        let d = |t: &str| Event::Delta { text: t.into() };
        let out = |t: &str| Event::ToolOutput {
            id: "1".into(),
            text: t.into(),
        };
        let end = Event::ToolEnd {
            id: "1".into(),
            ok: true,
            output: "ab".into(),
            ms: 1,
        };
        let l = live([d("a"), d("b")]);
        assert_eq!(l.log, [d("ab").into()]);
        let answer = Event::Answer { text: "abc".into() };
        let l = live([
            d("a"),
            d("b"),
            answer.clone(),
            out("a"),
            out("b"),
            end.clone(),
            d("x"),
        ]);
        assert_eq!(l.log, [answer.into(), end.into(), d("x").into()]);
    }

    /// A long conversation takes little once it is over, and whoever joins hears all of it.
    #[test]
    fn what_is_over_is_pressed_and_told_as_it_was() {
        let turn = |i: usize| {
            [
                Event::User {
                    text: format!("go {i}"),
                },
                Event::Busy,
                Event::ToolEnd {
                    id: i.to_string(),
                    ok: true,
                    output: "one more line\n".repeat(1000),
                    ms: 1,
                },
                Event::Answer {
                    text: format!("done {i}"),
                },
                Event::Idle { aborted: false },
            ]
        };
        let mut l = live([]);
        let mut all = Vec::new();
        for h in (0..100).flat_map(turn).map(Happened::from) {
            l.remember(&h);
            if matches!(h.event, Event::Idle { .. }) {
                l.unwritten();
                l.press();
                assert!(l.log.len() < 40);
            }
            all.push(h);
        }
        assert!(l.past.len() > 10);
        assert_eq!(l.replay().collect::<Vec<_>>(), all);
        assert_eq!(l.unwritten().1, []);
        // The last message is taken back though it was pressed by then.
        let user = |h: &Happened| match &h.event {
            Event::User { text } => Some(text.clone()),
            _ => None,
        };
        let past = l.past.last().unwrap().open();
        let text = past.iter().rev().find_map(user);
        let last = Event::User {
            text: text.clone().unwrap(),
        };
        l.remember(
            &Event::Unsaid {
                text: text.unwrap(),
            }
            .into(),
        );
        assert_eq!(l.log().len(), all.len() - 1);
        assert!(l.log().iter().all(|h| h.event != last));
    }

    /// Its client leaves right after a message.
    #[test]
    fn a_message_is_heard_before_the_session_goes() {
        let user = Event::User { text: "go".into() };
        let mut l = live([]);
        assert!(l.is_through());
        // The other end is kept, so that it is taken.
        let (commands, _heard) = mpsc::unbounded_channel();
        l.commands = Some(commands);
        let text = "go".to_owned();
        l.give(1, Command::Prompt { text, queue: false });
        assert!(!l.is_through());
        for e in [user, Event::Busy] {
            l.remember(&e.into());
            assert!(!l.is_through());
        }
        l.remember(&Event::Idle { aborted: false }.into());
        assert!(l.is_through());
    }

    /// A note on the model comes while the session is being opened.
    #[test]
    fn what_happens_meanwhile_is_no_part_of_the_past() {
        let user = |i: usize| Event::User {
            text: format!("go {i}"),
        };
        let all: Vec<_> = (0..3).map(user).collect();
        let note = Event::Note {
            text: "Careful.".into(),
        };
        let told = |l: &Live, end: usize| {
            let (page, before) = l.earlier(end, Wants::default()).unwrap();
            (
                page.into_iter().map(|h| h.event).collect::<Vec<_>>(),
                before,
            )
        };
        // All of it could be seen at a glance.
        let mut l = live([]);
        l.is_opening(all.clone());
        l.remember(&note.clone().into());
        l.unwritten();
        let (seen, before) = l.last(Wants::default());
        assert_eq!((seen.len(), l.since().len()), (3, 1));
        assert_eq!(l.past_came(all.clone(), Wants::default()), (vec![], None));
        assert_eq!(told(&l, before), (vec![], 0));
        let whole: Vec<_> = [all.clone(), vec![note.clone()]].concat();
        let whole: Vec<_> = whole.into_iter().map(Happened::from).collect();
        assert_eq!(l.log(), whole);
        let (new, lines) = l.unwritten();
        assert_eq!((new, lines), (true, &whole[..]));
        // Nothing could, and who saw the note doesn't get it again.
        let mut l = live([]);
        l.is_opening(Vec::new());
        l.remember(&note.into());
        let (end, before) = l.past_came(all, Wants::default());
        assert_eq!((&end[..], before), (&whole[..3], Some(0)));
        assert_eq!(l.log(), whole);
    }

    #[test]
    fn a_call_that_was_stopped_runs_no_more() {
        let start = |id: &str, tool: &str| Event::ToolStart {
            id: id.into(),
            tool: tool.into(),
            args: String::new(),
        };
        let apart = Event::ToolEnd {
            id: "agent".into(),
            ok: true,
            output: format!("{APART}x"),
            ms: 1,
        };
        let l = live([
            Event::Busy,
            start("agent", "agent"),
            apart,
            start("own", "!"),
            start("call", "bash"),
            Event::Idle { aborted: true },
        ]);
        let runs: Vec<_> = l.running.keys().map(String::as_str).collect();
        assert_eq!(runs, ["agent", "own"]);
    }

    #[test]
    fn one_that_goes_on_after_an_error_has_failed_no_more() {
        let error = Event::Error {
            text: "The provider refused.".into(),
            way: cheaphand_protocol::Way::None,
        };
        let over = || Event::Idle { aborted: false };
        let mut l = live([Event::Busy, error, over()]);
        assert!(l.wrong);
        l.remember(&Event::Busy.into());
        l.remember(&over().into());
        assert!(!l.wrong);
    }

    #[test]
    fn who_said_what_came_too_late_is_known() {
        let (to, mut from) = mpsc::unbounded_channel();
        let mut l = live([]);
        l.commands = Some(to);
        l.give(1, Command::Retry);
        assert!(from.try_recv().is_ok());
        l.give(2, Command::Retry);
        l.give(2, Command::Abort);
        // The session ends, and hands back what it didn't come to.
        from.close();
        let left: Vec<_> = std::iter::from_fn(|| from.try_recv().ok()).collect();
        assert_eq!(left, [Command::Retry, Command::Abort]);
        l.missed(&left);
        l.give(3, Command::Retry);
        assert_eq!(l.late, [(2, Command::Retry), (3, Command::Retry)]);
    }

    #[test]
    fn a_state_is_told_once_and_last() {
        let title = |t: &str| Event::Title { text: t.into() };
        let l = live([
            title("a"),
            Event::Busy,
            title("b"),
            Event::Tasks { list: vec![] },
        ]);
        assert_eq!(l.title(), "b");
        assert_eq!(
            l.replay()
                .filter(|h| matches!(h.event, Event::Title { .. }))
                .count(),
            1
        );
        assert!(l.working());
        assert!(!live([Event::Busy, Event::Idle { aborted: false }]).working());
        let done = Event::Compacted {
            before: 9,
            after: 1,
            summary: "S".into(),
            n: 0,
            used: Default::default(),
        };
        assert!(live([Event::Compacting]).working());
        assert!(!live([Event::Compacting, done]).working());
    }

    #[test]
    fn one_that_was_stopped_with_a_message_on_its_way_rests() {
        let queue = |held| Event::Queue {
            list: vec![Queued::default()],
            held,
        };
        let mut l = live([Event::Busy]);
        l.told();
        l.remember(&queue(false).into());
        l.remember(&Event::Idle { aborted: true }.into());
        l.remember(&queue(true).into());
        assert!(!l.working());
        // One that comes only after that is still on its way.
        let mut l = live([Event::Busy]);
        l.told();
        l.remember(&Event::Idle { aborted: true }.into());
        assert!(l.working());
    }

    #[test]
    fn output_that_goes_on_and_on_keeps_its_end() {
        let piece = "é".repeat(50_000);
        let l = live((0..20).map(|_| Event::ToolOutput {
            id: "1".into(),
            text: piece.clone(),
        }));
        let Event::ToolOutput { text, .. } = &l.log[0].event else {
            panic!()
        };
        assert!(text.len() <= MOST_OUTPUT + piece.len() && text.len() > MOST_OUTPUT / 2);
    }
}
