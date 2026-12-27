//! What the session reports.

use std::sync::Arc;

use cheaphand_protocol::{
    AgentMode, Event, GoalState, Happened, Permissions, Tally, Thread, note_ids, read_answers,
    read_notes,
};
use cheaphand_text::{count, first_line, plural};

use super::earlier::Whole;
use super::form::Form;
use super::questions::{Asked, Subject};
use super::{Ask, Chat, Goal, NoticeKind, Shows, Usage};
use crate::brief::short;
use crate::entry::{Body, Call, CallState, Entry, Made, Pill, Step, SubAgent, Summed};
use crate::intent::{Intent, but_draft};
use crate::menu::{Item, Menu, Pick};
use crate::show::plain_text;
use crate::spending::Table;

/// How much output of a running command is kept.
const MOST_RUNNING: usize = 256 << 10;

/// What the call of a sub-agent that nobody waits for answers with.
const APART: &str = "at work as ";

/// How long after a session was opened again its past may still come, in milliseconds.
const PAST: u64 = 1000;

/// Keeps the end of what a running command wrote: all of it comes when it ends.
fn grow(output: &mut String, text: &str) {
    output.push_str(text);
    if output.len() > MOST_RUNNING {
        let from = output.ceil_char_boundary(output.len() - MOST_RUNNING / 2);
        output.drain(..from);
    }
}

/// Whether what happened did so in a chat of another kind, which answers a comment, and in no
/// sub-agent.
pub(super) fn is_chat(id: &str) -> bool {
    id.starts_with('@')
}

impl Chat {
    pub fn happened(&mut self, session: &str, h: Happened) {
        if session != self.session {
            // The answer that says which session is ours may still be on its way.
            if self.opens || self.getting > 0 {
                self.early.push((session.to_owned(), h));
            }
            return;
        }
        self.moved = self.now;
        match h.agent {
            Some(call) => self.agent_did(&call, h.event),
            None => {
                let whole = matches!(h.event, Event::Ready { .. });
                self.did(h.event);
                self.one_more(whole);
                return self.mind_work();
            }
        }
        self.one_more(false);
        self.mind_work();
    }

    /// Tells of a pill that was made just now below what went into it: all but the first `past`
    /// messages with what belongs to them, and the last `rest`. That stays to be read.
    fn put_aside(&mut self, pill: Pill, sum: Summed, used: Tally, past: usize, rest: usize) {
        // What only stood in for the past isn't counted.
        self.past_comes();
        // Each begins with what was put aside before it.
        let begins = |n: usize| {
            let before = self.entries[..n].iter().rev();
            n - before.take_while(|e| e.aside.is_some()).count()
        };
        let at: Vec<_> = (0..self.entries.len())
            .filter(|i| self.entries[*i].counts())
            .map(begins)
            .collect();
        let end = self.entries.len();
        let from = match past {
            0 => {
                let hello = |e: &&Entry| matches!(e.body, Body::Hello);
                self.entries.iter().take_while(hello).count()
            }
            n => at.get(n).copied().unwrap_or(end),
        };
        let to = match rest {
            0 => end,
            n => at[at.len().saturating_sub(n)..]
                .first()
                .copied()
                .unwrap_or(end),
        };
        let to = to.max(from);
        let id: Arc<str> = pill.id.as_str().into();
        if past == 0 {
            self.earlier_goes(id.clone());
        }
        for e in &mut self.entries[from..to] {
            e.live = false;
            e.aside.get_or_insert_with(|| id.clone());
        }
        if from == to {
            self.add_line(pill);
        }
        self.add_sum(sum, used);
        let made: Vec<_> = self.entries.drain(end..).collect();
        self.entries.splice(to..to, made);
    }

    /// How many of the entries here are counted for where a pill stands.
    fn messages(&self) -> usize {
        self.entries.iter().filter(|e| e.counts()).count()
    }

    /// Puts it aside once all is here, though more may have been said since `key` was the last one.
    pub(super) fn put_aside_then(&mut self, mut e: Event, key: u64) {
        if let Event::Pill {
            place: Some((_, rest)),
            ..
        } = &mut e
        {
            // A pill that came later waits as well, and one before it is counted already.
            let pill = |e: &Entry| matches!(e.body, Body::Compacted(_));
            let since = |e: &&Entry| e.key > key && e.counts() && !pill(e);
            *rest += self.entries.iter().filter(since).count();
        }
        self.did(e);
    }

    /// The line that stands for what was said, until the user wants to read that.
    fn add_line(&mut self, pill: Pill) {
        let id = pill.id.as_str().into();
        self.add(Body::Pill(pill)).aside = Some(id);
    }

    fn add_sum(&mut self, sum: Summed, used: Tally) {
        // Of some nothing is told at all.
        let told = used.credits().is_some() || used.input + used.output > 0;
        self.add(Body::Compacted(sum)).cost = told.then_some(used);
    }

    /// Puts what a pill holds in place of its line.
    fn pill_read(&mut self, id: &str, events: Vec<Event>) {
        let is = |e: &Entry| matches!(&e.body, Body::Pill(p) if p.id == id);
        let Some(at) = self.entries.iter().position(is) else {
            return;
        };
        let mut then = Self::new(&self.cwd, &self.home, self.opening.clone());
        then.keys = self.keys;
        for e in events {
            then.did(e);
        }
        then.entries.retain(|e| !matches!(e.body, Body::Hello));
        let id: Arc<str> = id.into();
        for e in &mut then.entries {
            e.live = false;
            e.aside.get_or_insert_with(|| id.clone());
        }
        self.keys = then.keys;
        self.entries.splice(at..=at, then.entries);
    }

    /// What a pill held is the conversation again.
    pub(super) fn pill_gone(&mut self, id: &str) {
        let of = |e: &Entry| matches!(&e.body, Body::Compacted(s) if s.id == id);
        self.entries.retain(|e| !of(e));
        if self.waits_no_more(id) {
            return;
        }
        self.earlier_is_back(id);
        let held = |e: &&mut Entry| e.aside.as_deref() == Some(id);
        self.entries
            .iter_mut()
            .filter(held)
            .for_each(|e| e.aside = None);
    }

    /// The tool call `id`, looked for from the end.
    pub(super) fn call_at(&self, id: &str) -> Option<usize> {
        self.entries
            .iter()
            .rposition(|e| e.call().is_some_and(|c| c.id == id))
    }

    pub(super) fn change_call(&mut self, id: &str, change: impl FnOnce(&mut Call)) {
        let Some(at) = self.call_at(id) else { return };
        let e = &mut self.entries[at];
        e.rev += 1;
        if let Some(c) = e.call_mut() {
            change(c);
            e.reads = c.only_read();
        }
    }

    /// Changes how a call stands, or a call of the sub-agent that `agent` started, if it stands
    /// as `from`.
    pub(super) fn mark(&mut self, agent: Option<&str>, call: &str, from: CallState, to: CallState) {
        let mark = |state: &mut CallState| {
            if *state == from {
                *state = to;
            }
        };
        match agent {
            None => self.change_call(call, |c| mark(&mut c.state)),
            Some(id) => self.change_steps(id, |steps| {
                if let Some(s) = steps.iter_mut().find(|s| s.id == call) {
                    mark(&mut s.state);
                }
            }),
        }
    }

    /// The entry whose sub-agent `id` started, or started one that did.
    fn agent_at(&self, id: &str) -> Option<usize> {
        self.entries.iter().rposition(|e| {
            let c = e.call();
            c.is_some_and(|c| c.id == id || Step::find(&c.steps, id).is_some())
        })
    }

    /// Changes what the sub-agent that the call `id` started did.
    fn change_steps(&mut self, id: &str, change: impl FnOnce(&mut Vec<Step>)) {
        let Some(at) = self.agent_at(id) else { return };
        let e = &mut self.entries[at];
        e.rev += 1;
        let Some(c) = e.call_mut() else { return };
        if c.id == id {
            change(&mut c.steps);
        } else if let Some(s) = Step::find_mut(&mut c.steps, id) {
            change(&mut s.steps);
        }
    }

    /// What the sub-agent is for that the call `id` started, or the kind of chat that `@id` is.
    pub fn task_of<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        if is_chat(id) {
            return Some(id);
        }
        let c = self.entries[self.agent_at(id)?].call()?;
        let (sub, task) = if c.id == id {
            (&c.sub, &c.args)
        } else {
            Step::find(&c.steps, id).map(|s| (&s.sub, &s.args))?
        };
        let titled = !sub.title.is_empty();
        Some(if titled { &sub.title } else { task })
    }

    /// Changes what is known of the sub-agent that the call `id` started.
    pub(super) fn change_sub(&mut self, id: &str, change: impl FnOnce(&mut SubAgent)) {
        let Some(at) = self.agent_at(id) else { return };
        let e = &mut self.entries[at];
        e.rev += 1;
        let Some(c) = e.call_mut() else { return };
        if c.id == id {
            change(&mut c.sub);
        } else if let Some(s) = Step::find_mut(&mut c.steps, id) {
            change(&mut s.sub);
        }
    }

    /// When something began that is told of now. 0 while the past of the session comes.
    fn began(&self) -> u64 {
        if self.came > 0 && self.now < self.came + PAST {
            0
        } else {
            self.now
        }
    }

    /// Whether the sub-agent that `call` started, or one under it, asks something.
    pub fn agent_asks(&self, call: &str) -> bool {
        let below = |id: &str| {
            let c = self.entries.iter().filter_map(Entry::call);
            c.filter(|c| c.id == call)
                .any(|c| Step::find(&c.steps, id).is_some())
        };
        let agents = self.questions.iter().filter_map(|q| q.agent.as_deref());
        agents.into_iter().any(|a| a == call || below(a))
    }

    /// Something a sub-agent did, kept under the call that started it.
    pub(super) fn agent_did(&mut self, id: &str, e: Event) {
        match e {
            Event::ToolStart {
                id: call,
                tool,
                args,
            } => {
                let s = Step {
                    short: short(&tool, &args, &self.cwd, &self.home),
                    since: self.began(),
                    sub: SubAgent::at_work(tool == "agent"),
                    id: call,
                    tool,
                    args,
                    ..Step::default()
                };
                self.change_steps(id, |steps| steps.push(s));
            }
            e @ Event::Agent { .. } => self.agent_is(e),
            Event::Busy => self.change_sub(id, |s| s.works = true),
            Event::Idle { aborted } => self.agent_rests(id, aborted),
            Event::ToolEnd {
                id: call,
                ok,
                output,
                ..
            } => self.change_steps(id, |steps| {
                for s in steps.iter_mut().filter(|s| s.id == call) {
                    s.sub.works = false;
                    if s.state != CallState::Denied {
                        s.state = if ok {
                            CallState::Done
                        } else {
                            CallState::Failed
                        };
                        s.output.clone_from(&output);
                    }
                }
            }),
            Event::Permission {
                id: question,
                call,
                tool,
                detail,
                why,
                suggest,
                edits,
            } => {
                let who = first_line(self.task_of(id).unwrap_or_default(), 40);
                self.asked(
                    Asked {
                        id: question,
                        agent: Some(id.to_owned()),
                        since: 0,
                        subject: Subject::Permission {
                            call,
                            tool: tool.clone(),
                            detail: detail.clone(),
                            why,
                            suggest,
                            edits,
                        },
                    },
                    &if is_chat(id) {
                        format!("{who} asks: run {tool}? {detail}")
                    } else {
                        format!("The sub-agent {who} asks: run {tool}? {detail}")
                    },
                );
            }
            Event::Settled { id, allowed } => self.settled(&id, allowed),
            Event::Question {
                id: q,
                text,
                choices,
                fields,
                server,
            } => {
                let subject = Subject::Question {
                    text,
                    server,
                    form: Form::of(choices, fields),
                };
                let said = subject.in_a_line();
                let agent = Some(id.to_owned());
                self.asked(
                    Asked {
                        id: q,
                        agent,
                        subject,
                        since: 0,
                    },
                    &said,
                );
            }
            Event::Answered { id, .. } => drop(self.take_question(&id)),
            // What it says later is no longer the answer that was given.
            Event::Answer { text } => self.change_call(id, |c| {
                if c.state == CallState::Running {
                    c.output = text;
                }
            }),
            Event::Note { text } => self.note(format!("Sub-agent: {text}")),
            Event::Error { text, .. } => self.error(format!("Sub-agent: {text}")),
            _ => {}
        }
    }

    /// Adds a piece to what is being written, or begins it.
    fn piece(&mut self, body: Body) {
        let at = self.at_work();
        if let Some(at) = at {
            let e = &mut self.entries[at];
            match (&mut e.body, &body) {
                (Body::Answer(had), Body::Answer(t)) | (Body::Thinking(had), Body::Thinking(t)) => {
                    had.push_str(t);
                    e.rev += 1;
                    return;
                }
                _ => {}
            }
        }
        self.written();
        let answer = matches!(body, Body::Answer(_));
        self.add(body).live = true;
        if answer {
            self.pieces.push(self.keys);
        }
        self.stands_after(at);
    }

    /// The whole of an answer stands where its pieces do. A model may think in between, so there
    /// may be several, and a thought after the last.
    fn whole_answer(&mut self, text: String) {
        let pieces = std::mem::take(&mut self.pieces);
        let is = |e: &Entry| pieces.contains(&e.key) && matches!(e.body, Body::Answer(_));
        let at = self.at_work();
        self.written();
        let Some(last) = self.entries.iter().rposition(is) else {
            self.add(Body::Answer(text));
            return self.stands_after(at);
        };
        let mut rest = Some(text.as_str());
        for e in self.entries[..last].iter().filter(|e| is(e)) {
            if let Body::Answer(had) = &e.body {
                rest = rest.and_then(|r| r.trim_start().strip_prefix(had.trim()));
            }
        }
        let rest = rest.map(str::trim_start).filter(|r| !r.is_empty());
        let split = rest.is_some();
        let rest = rest.map_or_else(|| text.clone(), str::to_owned);
        let e = &mut self.entries[last];
        (e.body, e.rev) = (Body::Answer(rest), e.rev + 1);
        if !split {
            let key = e.key;
            self.entries.retain(|e| e.key == key || !is(e));
        }
    }

    /// A piece of an answer whose draft of an intent shows elsewhere.
    fn piece_apart(&mut self, text: &str) {
        let at = self.at_work();
        let goes_on = at.is_some_and(|at| matches!(self.entries[at].body, Body::Answer(_)));
        if !goes_on {
            self.whole.clear();
        }
        self.whole.push_str(text);
        let shown = but_draft(&self.whole, true);
        let Some(at) = at.filter(|_| goes_on) else {
            return self.piece(Body::Answer(shown));
        };
        let e = &mut self.entries[at];
        if let Body::Answer(had) = &mut e.body
            && *had != shown
        {
            *had = shown;
            e.rev += 1;
        }
    }

    /// The answer or thought that is being written. What was said meanwhile, by the user or in a
    /// note, stands behind it already: the model hears of it once this is done.
    fn at_work(&self) -> Option<usize> {
        let meanwhile = |e: &&Entry| {
            !e.live
                && matches!(
                    e.body,
                    Body::User(_)
                        | Body::Note(_)
                        | Body::Error(_)
                        | Body::Summary { .. }
                        | Body::Compacted(_)
                )
        };
        let after = self.entries.iter().rev().take_while(meanwhile).count();
        let at = self.entries.len().checked_sub(after + 1)?;
        let e = &self.entries[at];
        (e.live && matches!(e.body, Body::Answer(_) | Body::Thinking(_))).then_some(at)
    }

    /// Moves the last entry to where it follows the entry `at`, before what was said meanwhile.
    fn stands_after(&mut self, at: Option<usize>) {
        if let Some(at) = at
            && let Some(e) = self.entries.pop()
        {
            self.entries.insert(at + 1, e);
        }
    }

    /// What helps against the last error shows from now on, or no more.
    fn way_changes(&mut self) {
        let key = self.way.map(|w| w.0);
        if let Some(e) = self.entries.iter_mut().rev().find(|e| Some(e.key) == key) {
            e.rev += 1;
        }
    }

    /// Nothing is being written any more.
    fn written(&mut self) {
        // An answer on the side comes after what is written meanwhile, so it isn't always the last.
        for e in self.entries.iter_mut().rev().take(8) {
            if e.live && !matches!(e.body, Body::Aside { .. }) {
                e.live = false;
                e.rev += 1;
            }
        }
    }

    pub(super) fn did(&mut self, e: Event) {
        // What it stands for may be further up than what is here.
        if let Event::Pill {
            place: Some((past, rest)),
            ..
        } = e
            && self.is_part()
            && (past > 0 || rest > self.messages() || self.pill_waits())
        {
            self.compacting = false;
            return self.once_whole(Whole::Aside(Box::new(e), self.keys));
        }
        match e {
            // For those who look on beside the conversation.
            Event::Writing { .. }
            | Event::Wrote { .. }
            | Event::ShellOutput { .. }
            | Event::ShellEnded { .. } => {}
            Event::Ready {
                model,
                effort,
                cwd,
                mode,
                permissions,
                lent,
                ..
            } => {
                self.lent = lent;
                self.model = model;
                self.effort = effort;
                self.mode = mode;
                self.permissions = permissions;
                if !cwd.is_empty() && cwd != self.cwd {
                    // It was begun in another folder.
                    self.cwd = cwd;
                    self.files_since = None;
                    self.look_around();
                }
                self.is_ready();
            }
            Event::Earlier { before } => self.earlier_is(before),
            // Only the server gets this.
            Event::Past { .. } | Event::Sessions | Event::Settings | Event::Intents => {}
            // It shows as a sub-agent.
            Event::Child {
                call,
                child,
                handed: true,
                ..
            } => self.change_call(&call, |c| c.sub.child = child),
            Event::Child {
                call,
                child: session,
                title,
                ..
            } => {
                let is = |c: &Call| c.session.as_ref().is_some_and(|m| m.id == session);
                let new = !self.entries.iter().filter_map(Entry::call).any(is);
                self.change_call(&call, |c| {
                    c.steps.clear();
                    c.sub.works = false;
                    c.session = Some(Made {
                        id: session,
                        title,
                        new,
                    });
                });
            }
            Event::Told { title, text, .. } => {
                self.note(format!("From the session {title:?}: {text}"));
            }
            Event::User { text } => {
                if self.at_work().is_none() {
                    self.written();
                }
                self.all_seen();
                if let Some((n, comments)) = read_notes(&text) {
                    self.noted.extend(note_ids(comments));
                    let head = format!(
                        "{n} comment{} on the changes",
                        if n == 1 { "" } else { "s" }
                    );
                    let text = notes_text(&self.cwd, comments.trim());
                    let e = self.add(Body::Summary { head, text });
                    e.said = true;
                    self.noted_in = e.key;
                } else {
                    self.add(Body::User(text));
                }
            }
            Event::Sent { at } => {
                let mut back = self.entries.iter_mut().rev();
                let said = back.find(|e| matches!(e.body, Body::User(_)));
                if let (Some(e), Some(clock)) = (said, self.clock) {
                    e.sent = clock(at);
                    e.rev += 1;
                }
            }
            Event::Waits => {
                let mut back = self.entries.iter_mut().rev();
                if let Some(e) = back.find(|e| matches!(e.body, Body::User(_))) {
                    e.waits = true;
                    e.rev += 1;
                }
            }
            Event::Heard => self.heard(false),
            // Most of it goes into the threads, so it shows once it is known what doesn't.
            Event::Delta { .. } if !self.noted.is_empty() => {}
            Event::Delta { text } if self.drafts_apart || self.in_tree => self.piece_apart(&text),
            Event::Delta { text } => self.piece(Body::Answer(text)),
            Event::Thinking { text } => self.piece(Body::Thinking(text)),
            Event::Answer { text } => {
                let Some(mut text) = self.but_answers(text) else {
                    self.pieces.clear();
                    return self.written();
                };
                if self.drafts_apart || self.in_tree {
                    text = but_draft(&text, false);
                }
                self.whole_answer(text);
            }
            Event::ToolStart { id, tool, args } => {
                self.written();
                self.pieces.clear();
                if self.call_at(&id).is_none() {
                    self.add(Body::Call(Box::new(Call {
                        short: short(&tool, &args, &self.cwd, &self.home),
                        since: self.began(),
                        sub: SubAgent::at_work(tool == "agent"),
                        id,
                        tool,
                        args,
                        ..Call::default()
                    })));
                }
            }
            Event::ToolOutput { id, text } => {
                self.change_call(&id, |c| grow(&mut c.output, &text));
            }
            e @ Event::Agent { .. } => self.agent_is(e),
            // It goes on in the background, or did until the session ended.
            Event::ToolEnd { id, output, .. }
                // What is kept of it has what the model was told of the turn in the same line.
                if output.trim_start_matches('[').starts_with(APART)
                    && self
                        .call_at(&id)
                        .is_some_and(|at| self.entries[at].call().is_some_and(Call::is_agent)) =>
            {
                self.change_call(&id, |c| {
                    c.sub.apart = true;
                    c.sub.works = false;
                    c.state = CallState::Done;
                    "no longer at work".clone_into(&mut c.output);
                });
                self.agents_go_on();
            }
            Event::ToolEnd { id, ok, output, ms } => {
                self.change_call(&id, |c| {
                    c.sub.works = false;
                    if c.is_agent() {
                        c.session = Made::read(&output);
                    }
                    if c.state != CallState::Denied {
                        c.state = if ok {
                            CallState::Done
                        } else {
                            CallState::Failed
                        };
                        c.output = output;
                    }
                    // How long the user took is known already.
                    if c.tool != "ask" || ms > 0 {
                        c.ms = ms;
                    }
                });
            }
            Event::Permission {
                id,
                call,
                tool,
                detail,
                why,
                suggest,
                edits,
            } => {
                let said = format!("Run {tool}? {detail}");
                let subject = Subject::Permission {
                    call,
                    tool,
                    detail,
                    why,
                    suggest,
                    edits,
                };
                self.asked(
                    Asked {
                        id,
                        agent: None,
                        subject,
                        since: 0,
                    },
                    &said,
                );
            }
            Event::Settled { id, allowed } => self.settled(&id, allowed),
            Event::Question {
                id,
                text,
                choices,
                fields,
                server,
            } => {
                let subject = Subject::Question {
                    text,
                    server,
                    form: Form::of(choices, fields),
                };
                let said = subject.in_a_line();
                self.asked(
                    Asked {
                        id,
                        agent: None,
                        subject,
                        since: 0,
                    },
                    &said,
                );
            }
            Event::Answered { id, .. } => drop(self.take_question(&id)),
            Event::Usage {
                context,
                limit,
                compact_at,
                input,
                output,
                cached,
                millicredits,
                requests,
                untold,
            } => {
                self.usage = Usage {
                    context,
                    limit,
                    compact_at,
                    input,
                    output,
                    cached,
                    millicredits: (requests > untold).then_some(millicredits),
                    more: untold > 0,
                }
            }
            Event::Spent { turn, used } => self.spent(turn, used),
            Event::Spending { spending } => {
                self.add(Body::Usage(Box::new(Table::of(&spending))));
            }
            Event::Quota { list } => self.tell_quota(&list),
            Event::Busy => {
                if !self.busy {
                    self.since = self.now;
                    // Something may have been noted between the message and this.
                    let near = self.entries.iter().rev().take_while(|e| {
                        matches!(e.body, Body::User(_) | Body::Note(_) | Body::Error(_))
                    });
                    let first = near.filter(|e| matches!(e.body, Body::User(_))).last();
                    let from = first.or(self.entries.last());
                    self.turn_from = from.map_or(0, |e| e.key);
                }
                self.way_changes();
                self.way = None;
                self.busy = true;
                self.said = false;
            }
            Event::Idle { aborted } => self.idle(aborted),
            Event::Queue { list, held } => self.line_is(list, held),
            Event::TakenBack { text, .. } => self.taken_back(&text),
            Event::Unsaid { text } => {
                let is = |e: &Entry| matches!(&e.body, Body::User(t) if *t == text);
                if let Some(at) = self.entries.iter().rposition(is) {
                    self.entries.remove(at);
                }
            }
            Event::Due { id, line, .. } => self.is_due(id, &line),
            Event::Title { text } => self.title = text,
            Event::Models { list, failed, more } => self.models_are(list, &failed, more),
            Event::ModelChanged { id, effort, waited } => self.model_is(id, effort, waited),
            Event::Mode { mode, permissions } => self.mode_is(mode, permissions),
            Event::Rules { list } => {
                self.rules = list;
                if self.shows.take_if(|s| *s == Shows::Permissions).is_some() {
                    self.offer_permissions();
                } else if self.shows.take_if(|s| *s == Shows::Rules).is_some() {
                    self.offer_rules();
                }
            }
            Event::Goal {
                text,
                state,
                turns,
                why,
            } => self.goal_is(Goal {
                text,
                state,
                turns,
                why,
            }),
            // What it is in the tree of intents is told by that.
            Event::Intent { .. } if self.in_tree => {}
            Event::Intent { text, state, draft } => self.intent = Intent { text, state, draft },
            Event::Landed { how, why } => self.landed(&how, &why),
            Event::Aside { question, answer } => self.got_aside(question, answer),
            Event::Schedules { list } => self.schedules = list,
            Event::Tasks { list } => {
                self.tasks_are(list);
                self.agents_go_on();
            }
            Event::Mcp { list, off } => {
                self.servers = list;
                self.servers_off = off;
                if self.shows.take_if(|s| *s == Shows::Servers).is_some() {
                    self.offer_servers();
                }
            }
            Event::ContextEdited { before, after } => self.note(format!(
                "The model edited its context: about {} to {} tokens.",
                count(before),
                count(after)
            )),
            Event::Compacting => {
                self.compacting = true;
                if !self.busy {
                    self.since = self.now;
                }
            }
            Event::Uncompacted => self.compacting = false,
            Event::Compacted {
                before,
                after,
                summary,
                n,
                used,
            } => {
                self.compacting = false;
                if summary.is_empty() {
                    self.note(format!(
                        "The conversation was summarized: {} to {} tokens.",
                        count(before),
                        count(after)
                    ));
                } else {
                    self.add_sum(Summed::new("", n, "", &summary), used);
                }
            }
            Event::Pill {
                id,
                label,
                before,
                after,
                text,
                n,
                used,
                place,
            } => {
                self.compacting = false;
                let sum = Summed::new(&id, n, &label, &text);
                let pill = Pill {
                    id,
                    label,
                    before,
                    after,
                    asked: false,
                };
                if let Some((past, rest)) = place {
                    self.put_aside(pill, sum, used, past, rest);
                } else {
                    self.add_line(pill);
                    self.add_sum(sum, used);
                }
            }
            Event::Draft { text } => {
                self.write(&format!("/compact with {text}"));
                self.flash("Change it as you like. Enter puts it in place of the conversation.");
            }
            Event::PillRead { id, events } => self.pill_read(&id, events),
            Event::PillGone { id } => self.pill_gone(&id),
            Event::Context {
                parts,
                loaded,
                limit,
                compact_at,
                profile,
            } => {
                self.add(Body::Context {
                    parts,
                    loaded,
                    limit,
                    compact_at,
                    profile,
                });
            }
            Event::Changed { turn, files } => {
                self.add(Body::Changed {
                    turn,
                    files,
                    diff: String::new(),
                });
            }
            Event::Notes { threads } => self.notes_are(threads),
            Event::Pull { pull } => self.pull_is(pull),
            Event::Diff {
                turn,
                since: true,
                text,
            } => {
                let last = self.since_turn.as_ref().map_or(0, |s| s.2);
                self.since_turn = Some((turn, text, last + 1));
            }
            Event::Diff { turn, text, .. } => {
                for e in &mut self.entries {
                    if let Body::Changed { turn: t, diff, .. } = &mut e.body
                        && *t == turn
                    {
                        diff.clone_from(&text);
                        e.rev += 1;
                    }
                }
            }
            Event::Checkpoints { list } => self.offer_checkpoints(&list),
            Event::Points { list, back, why } => self.offer_points(&list, back, &why),
            Event::Plan {
                at,
                files,
                left,
                why,
            } => self.offer_plan(&at, &files, &left, &why),
            Event::Moved { to, how, text } => self.moved(&to, &how, &text),
            Event::Device { url, code } => self.note(if code.is_empty() {
                format!("Open {url} to sign in.")
            } else {
                format!("Open {url} and enter the code {code} to sign in.")
            }),
            Event::SignedIn { login } => self.note(format!("Signed in as {login}.")),
            // The call that did it lists them already.
            Event::Note { text } if text.starts_with("Laid out ") && self.lists_laid() => {}
            Event::Note { text } => {
                self.plans = false;
                self.note(text);
            }
            Event::Again => {
                let half = std::mem::take(&mut self.pieces);
                self.entries.retain(|e| !half.contains(&e.key));
            }
            Event::Error { text, way } => {
                // What was said to be done wasn't.
                self.unflash();
                self.choosing = super::Choosing::default();
                self.shows = None;
                (self.said, self.plans) = (false, false);
                if self.does.is_some() {
                    self.trip = None;
                }
                self.checks = None;
                if self.busy {
                    self.notify(NoticeKind::Error, &text);
                }
                self.error(text);
                let last = self.entries.last().map(|e| e.key);
                self.way = last.filter(|_| !way.is_none()).map(|key| (key, way));
            }
            Event::Unheard { commands } => {
                let session = self.session.clone();
                for c in &commands {
                    self.came_late(&session, c);
                }
            }
            Event::Stopped => {
                self.written();
                self.ended = true;
                self.earlier_stays_away();
                self.busy = false;
                self.nothing_works();
                let began = std::mem::take(&mut self.ready);
                self.compacting = false;
                self.nothing_asked();
                self.catches_up = false;
                if !began {
                    // Nothing would send what waits for it.
                    self.give_back();
                }
                self.stands_in = None;
                self.way_changes();
                // An error may have said what to do.
                if self.way.is_none() && self.moves_to().is_none() {
                    self.note(if self.has_talk() {
                        "The session ended. Your next message goes on from here."
                    } else {
                        "The session ended. Your next message starts a new one."
                    });
                }
            }
        }
    }

    fn is_ready(&mut self) {
        self.ready = true;
        self.catches_up = false;
        self.past_comes();
        self.mend_cut_off();
        // A call that was cut off in an earlier run never got its end.
        self.cut_calls(|_| true);
        if let Some(text) = self.later.take() {
            self.note(text);
        }
        for c in std::mem::take(&mut self.after) {
            self.tell(c);
        }
        self.go_on_behind();
    }

    /// Ends the calls of which nobody tells any more.
    pub(super) fn cut_calls(&mut self, which: impl Fn(&Call) -> bool) {
        for e in &mut self.entries {
            let running = |c: &&mut Call| c.state == CallState::Running && which(c);
            if let Some(c) = e.call_mut().filter(running) {
                c.state = CallState::Failed;
                "stopped".clone_into(&mut c.output);
                c.sub.works = false;
                e.rev += 1;
            }
        }
    }

    /// Takes over the comments on the changes as they are now.
    pub fn notes_are(&mut self, threads: Vec<Thread>) {
        self.notes = threads;
        self.notes_rev += 1;
    }

    /// Whether the last call laid out sessions with intents.
    fn lists_laid(&self) -> bool {
        let mut calls = self.entries.iter().rev().filter_map(Entry::call);
        calls.next().is_some_and(|c| c.laid().is_some())
    }

    /// What the agent wrote without its answers to comments, which are kept with the line that
    /// tells of those.
    fn but_answers(&mut self, text: String) -> Option<String> {
        if self.noted.is_empty() {
            return Some(text);
        }
        let (rest, answers) = read_answers(&text, &self.noted);
        if answers.is_empty() {
            return Some(text);
        }
        let of = self.entries.iter_mut().rfind(|e| e.key == self.noted_in);
        if let Some(e) = of
            && let Body::Summary { text, .. } = &mut e.body
        {
            for (id, said) in answers {
                text.push_str(&format!("\n\nAnswer to #{id}: {said}"));
            }
            e.rev += 1;
        }
        (!rest.is_empty()).then_some(rest)
    }

    /// The model has the first of the messages that wait for it, or there is no turn for `all` of
    /// them any more.
    fn heard(&mut self, all: bool) {
        let some = if all { usize::MAX } else { 1 };
        let waiting = self.entries.iter_mut().filter(|e| e.waits).take(some);
        for e in waiting {
            e.waits = false;
            e.rev += 1;
        }
    }

    fn idle(&mut self, aborted: bool) {
        self.way_changes();
        self.written();
        self.pieces.clear();
        self.noted.clear();
        if self.busy && !aborted {
            let body = match self.entries.last().map(|e| &e.body) {
                // It has said so.
                Some(Body::Error(_)) => None,
                Some(Body::Answer(t)) => Some(plain_text(t)),
                _ => Some("Finished.".to_owned()),
            };
            if let Some(b) = body.filter(|_| self.queue.is_empty()) {
                self.notify(NoticeKind::Done, &b);
            }
        }
        self.busy = false;
        self.said = false;
        self.compacting = false;
        self.heard(true);
        self.nothing_asked();
        if !aborted {
            self.over();
        }
        if aborted {
            // A command and a sub-agent tell of their end themselves.
            self.cut_calls(|c| !c.is_shell() && !c.is_agent());
            self.note("Stopped.");
        } else if self.mode == AgentMode::Plan {
            self.offer_to_go();
        }
    }

    /// Asks what to do with a plan that was just written.
    fn offer_to_go(&mut self) {
        let planned = matches!(self.entries.last().map(|e| &e.body), Some(Body::Answer(_)));
        if !planned || !self.draft.is_empty() || self.menu.is_some() || !self.queue.is_empty() {
            return;
        }
        let now = self.permissions;
        let go = |label: &str, hint: &str, mode, permissions| {
            Item::new(label, hint, Pick::Go(mode, permissions))
        };
        let mut items = Vec::new();
        if now == Permissions::Ask {
            items.push(go(
                "Carry it out",
                "asking before each change",
                AgentMode::Chat,
                now,
            ));
            items.push(go(
                "Carry it out, and edit files without asking",
                &self.covers(),
                AgentMode::Chat,
                Permissions::Edits,
            ));
        } else {
            items.push(go(
                "Carry it out",
                &format!("\"{}\" stays as it is", now.label()),
                AgentMode::Chat,
                now,
            ));
        }
        items.push(go(
            "Carry it out on autopilot",
            "it goes on until all of it is done",
            AgentMode::Autopilot,
            now,
        ));
        items.push(Item::new(
            "Not yet",
            "say what to change in the plan",
            Pick::Nothing,
        ));
        self.leave_trail();
        self.menu = Some(Menu::new("The plan is ready", items));
    }

    fn mode_is(&mut self, mode: AgentMode, permissions: Permissions) {
        if mode != self.mode {
            self.lent.retain(|l| l != "mode");
        }
        if mode != self.mode {
            self.mode = mode;
            self.flash(match mode {
                AgentMode::Chat => "Chat mode: it does what you ask, and stops.",
                AgentMode::Plan => "Plan mode: it looks around and writes a plan first.",
                AgentMode::Autopilot => "Autopilot: it goes on by itself until the task is done.",
            });
        }
        if permissions != self.permissions {
            self.permissions = permissions;
            if permissions == Permissions::All {
                self.note(
                    "Everything runs without asking now, as you. /allow off goes back to asking.",
                );
            } else {
                self.flash(format!("{}: {}.", permissions.label(), permissions.about()));
            }
        }
    }

    fn goal_is(&mut self, g: Goal) {
        let old = self.goal.take().filter(|_| g.state != GoalState::Off);
        let same = old
            .as_ref()
            .is_some_and(|o| o.text == g.text && o.state == g.state);
        let why = if g.why.is_empty() {
            String::new()
        } else {
            format!(" {}", g.why)
        };
        let turns = plural(g.turns as usize, "turn");
        match g.state {
            _ if same => {}
            // One that was paused goes on.
            GoalState::On if old.is_some_and(|o| o.text == g.text) => {
                self.note("Going on with the goal.");
            }
            GoalState::On => self.note(format!(
                "Working toward this goal, checked after each turn: {}",
                g.text
            )),
            GoalState::Paused => {
                self.note(format!("The goal is paused.{why} /goal resume goes on."))
            }
            GoalState::Met => self.note(format!("The goal is met, after {turns}.{why}")),
            GoalState::Impossible => self.note(format!("The goal can't be met.{why}")),
            GoalState::Off => self.note("There is no goal any more."),
        }
        self.goal = Some(g).filter(|g| matches!(g.state, GoalState::On | GoalState::Paused));
    }

    fn landed(&mut self, how: &str, why: &str) {
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(" {why}")
        };
        self.note(match how {
            "done" => format!("Autopilot: the task is done.{why}"),
            "blocked" => format!("Autopilot stopped, because it needs you.{why}"),
            "limit" => format!("Autopilot stopped.{why}"),
            "credits" => format!("Stopped.{why}"),
            _ => format!("Autopilot stopped, because something went wrong.{why}"),
        });
    }

    fn got_aside(&mut self, question: String, answer: String) {
        let waits = |e: &&mut Entry| {
            e.live && matches!(&e.body, Body::Aside { question: q, .. } if *q == question)
        };
        if let Some(e) = self.entries.iter_mut().rev().find(waits) {
            e.live = false;
            e.rev += 1;
            e.body = Body::Aside { question, answer };
        } else {
            self.add(Body::Aside { question, answer });
        }
    }

    /// Shows a list once the session has told of what is in it.
    pub(super) fn show_when_told(&mut self, what: Shows, ask: cheaphand_protocol::Command) {
        if self.session.is_empty() || !self.ready {
            return self.flash("The session isn't open yet.");
        }
        self.shows = Some(what);
        self.tell(ask);
    }

    pub(super) fn leave_session(&mut self) {
        let session = std::mem::take(&mut self.session);
        if !session.is_empty() {
            self.ask(Ask::Leave(session));
        }
    }
}

/// Comments as they went to the agent, with each line of code apart from the words on it.
fn notes_text(cwd: &str, comments: &str) -> String {
    let mut out = String::new();
    let mut nth = 0;
    for line in comments.lines() {
        // The place and the line of code come first in each.
        let code = line.strip_prefix("> ").filter(|_| nth == 1);
        match code {
            Some(code) => {
                let ticks = if code.contains('`') { "``" } else { "`" };
                out.push_str(&format!("\n> {ticks} {code} {ticks}\n\n"));
            }
            // The folder of the session goes without saying.
            None if nth == 0 => {
                out.push_str(&line.replacen(&format!(" {cwd}/"), " ", 1));
                out.push('\n');
            }
            None => out.push_str(&format!("{line}\n")),
        }
        nth = if line.is_empty() { 0 } else { nth + 1 };
    }
    out.trim_end().to_owned()
}
