//! What is at work right now: sub-agents, tool calls, commands in the background and what is
//! scheduled. And the conversation of a sub-agent.

use cheaphand_protocol::{AgentMode, Command, Event, Happened, OpenSession, Permissions};
use cheaphand_text::{first_line, plural};

use super::lists::when;
use super::{Ask, Chat, Effect};
use crate::brief::{doing, so_long, steps_of};
use crate::entry::{Call, CallState, Entry, Step, SubAgent};
use crate::menu::{Item, Menu, Pick};
use crate::show::plain_command;

/// The headings, in the order in which they stand.
const GROUPS: [&str; 4] = [
    "Agents",
    "Running now",
    "Commands in the background",
    "Scheduled",
];

/// The commands that make sense where only a sub-agent listens.
const OF_AGENT: [&str; 4] = ["copy", "find", "help", "theme"];

/// One sub-agent, whether it is a call of the session or a step of another.
struct Of<'a> {
    id: &'a str,
    task: &'a str,
    state: CallState,
    since: u64,
    sub: &'a SubAgent,
    steps: &'a [Step],
}

fn joined(parts: Vec<String>) -> String {
    let parts = parts.into_iter().filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

impl Chat {
    /// Lists what is at work, beginning at the sub-agent `call` if there is one.
    pub(super) fn offer_work(&mut self, call: Option<&str>) {
        let items = self.all_work();
        if items.is_empty() {
            return self.note(
                "Nothing is at work in this session. Its sub-agents, tool calls and commands in the background show here while they are. /intents shows what the others do.",
            );
        }
        let at = |p: &Pick| matches!((p, call), (Pick::Agent(a), Some(c)) if a == c);
        let mut m = Menu::new("At work", items).starting(at);
        m.works = true;
        self.menu = Some(m);
    }

    /// Opens the conversation of the sub-agent that the entry `at` started. `false` where it did
    /// something else.
    pub fn open_agent(&mut self, at: usize) -> bool {
        let c = self.entries.get(at).and_then(Entry::call);
        let Some(c) = c.filter(|c| c.is_agent()) else {
            return false;
        };
        self.effects.push(Effect::Agent {
            call: c.id.clone(),
            listed: false,
        });
        true
    }

    /// Goes to the session of a sub-agent that is done, where nothing else is known of what it did.
    /// `false` if it has none.
    pub fn open_handed(&mut self, call: &str) -> bool {
        let c = self.call_at(call).and_then(|at| self.entries[at].call());
        let child = c.filter(|c| !c.sub.works && !c.sub.child.is_empty());
        let Some(child) = child.map(|c| c.sub.child.clone()) else {
            return false;
        };
        self.open(&child);
        true
    }

    /// Goes back to that list from the sub-agent `call`, unless nothing is at work any more.
    pub fn back_to_work(&mut self, call: &str) {
        if !self.all_work().is_empty() {
            self.offer_work(Some(call));
        }
    }

    /// What is at work besides the turn itself, in a few words. Empty where nothing is.
    pub fn work_line(&self) -> String {
        let commands = self.tasks.iter().filter(|t| !t.log.is_empty()).count();
        let mut parts = Vec::new();
        for (n, what) in [(self.agents_at_work(), "agent"), (commands, "command")] {
            if n > 0 {
                parts.push(plural(n, what));
            }
        }
        parts.join(" and ")
    }

    /// The same once the turn is over and agents go on. Then it stands for what the session does.
    pub fn still_at_work(&self) -> Option<String> {
        let rests = !self.busy && !self.compacting && self.questions.is_empty();
        (rests && self.agents_at_work() > 0).then(|| format!("{} still at work", self.work_line()))
    }

    fn so_long(&self, since: u64) -> String {
        match self.now.saturating_sub(since) / 1000 {
            s if since > 0 && s > 0 => so_long(s),
            _ => String::new(),
        }
    }

    fn all_work(&self) -> Vec<Item> {
        let mut out = Vec::new();
        let mut runs = Vec::new();
        for c in self.entries.iter().filter_map(Entry::call) {
            if c.is_agent() {
                let a = Of {
                    id: &c.id,
                    task: &c.args,
                    state: c.state,
                    since: c.since,
                    sub: &c.sub,
                    steps: &c.steps,
                };
                self.agents_of(&a, 0, &mut out);
            } else if matches!(c.state, CallState::Running | CallState::Asking) && c.tool != "ask" {
                let b = c.brief();
                let asks = c.state == CallState::Asking;
                let asks = if asks { "waits for your answer" } else { "" };
                runs.push(Item {
                    group: GROUPS[1],
                    ..Item::new(
                        first_line(format!("{} {}", b.verb, b.what).trim(), 200),
                        joined(vec![self.so_long(c.since), asks.to_owned()]),
                        Pick::Running(c.id.clone()),
                    )
                });
            }
        }
        out.extend(runs);
        for t in self.tasks.iter().filter(|t| !t.log.is_empty()) {
            let call = self.call_at(&t.call).and_then(|at| self.entries[at].call());
            let text = call.map_or(t.command.as_str(), Call::said);
            out.push(Item {
                group: GROUPS[2],
                ..Item::new(
                    first_line(&plain_command(text), 200),
                    // The call isn't known where the window came later.
                    self.so_long(call.map(|c| c.since).filter(|s| *s > 0).unwrap_or(t.ms)),
                    Pick::Task {
                        id: t.id.clone(),
                        call: t.call.clone(),
                    },
                )
            });
        }
        out.extend(self.schedules.iter().map(|s| Item {
            group: GROUPS[3],
            ..Item::new(first_line(&s.text, 80), when(s), Pick::Schedule(s.clone()))
        }));
        out
    }

    /// The sub-agent, if it is at work, and those that it started.
    fn agents_of(&self, a: &Of<'_>, depth: usize, out: &mut Vec<Item>) {
        if a.sub.works {
            let now = doing(a.steps, a.state, self.now.saturating_sub(a.since) / 1000);
            // Blanks at the begin of a line of a menu are cut off.
            let mark = if depth > 0 { "↳ " } else { "" };
            let mut label = format!("{}{}", mark.repeat(depth), a.sub.title_or(a.task));
            if !a.sub.name.is_empty() {
                label.push_str(&format!(" ({})", a.sub.name));
            }
            let facts = a
                .sub
                .facts(&self.short_name(&a.sub.model), self.shows_cost());
            out.push(Item {
                group: GROUPS[0],
                ..Item::new(
                    label,
                    joined(vec![self.so_long(a.since), facts, now]),
                    Pick::Agent(a.id.to_owned()),
                )
            });
        }
        for s in a.steps.iter().filter(|s| s.is_agent()) {
            let below = Of {
                id: &s.id,
                task: &s.args,
                state: s.state,
                since: s.since,
                sub: &s.sub,
                steps: &s.steps,
            };
            self.agents_of(&below, depth + 1, out);
        }
    }

    /// Time went by, which shows on what is at work.
    pub fn tick(&mut self, now: u64) {
        let next = now / 1000 != self.now / 1000;
        self.now = now;
        if next {
            for e in self.entries.iter_mut().rev() {
                let Some(c) = e.call_mut().filter(|c| c.sub.works && c.since > 0) else {
                    continue;
                };
                c.sub.seconds = now.saturating_sub(c.since) / 1000;
                e.rev += 1;
            }
        }
        self.mind_work();
    }

    /// Those that nobody waits for are at work for as long as they are among the tasks.
    pub(super) fn agents_go_on(&mut self) {
        for call in self.tasks.iter().filter(|t| t.log.is_empty()) {
            let call = call.call.clone();
            let at = self
                .entries
                .iter()
                .rposition(|e| e.call().is_some_and(|c| c.id == call));
            let Some(at) = at else { continue };
            let e = &mut self.entries[at];
            if let Some(c) = e.call_mut().filter(|c| c.sub.apart && !c.sub.works) {
                c.state = CallState::Running;
                c.sub.works = true;
                c.output.clear();
                e.rev += 1;
            }
        }
    }

    /// The turn of a sub-agent ended. The end of the call says how, unless nobody waited for that.
    pub(super) fn agent_rests(&mut self, id: &str, aborted: bool) {
        let now = self.now;
        self.change_sub(id, |s| s.works = false);
        self.change_call(id, |c| {
            if !(c.sub.apart && c.state == CallState::Running) {
                return;
            }
            c.state = if aborted {
                CallState::Failed
            } else {
                CallState::Done
            };
            let how = if aborted { "stopped" } else { "done" };
            let steps = steps_of(&c.steps);
            c.output = format!("{}\nagent {how}, {steps}", c.output.trim_end());
            if c.since > 0 {
                c.ms = now.saturating_sub(c.since);
            }
        });
    }

    /// Keeps the list of what is at work as things are. What ended meanwhile stays in it, and says
    /// so.
    pub fn mind_work(&mut self) {
        let Some(m) = self.menu.as_ref().filter(|m| m.works) else {
            return;
        };
        let now = self.all_work();
        let still = |i: &Item| {
            let halted = m.halted.contains(&i.pick);
            match now.iter().find(|n| n.pick == i.pick) {
                Some(n) if halted => Item {
                    hint: "stops".to_owned(),
                    ..n.clone()
                },
                Some(n) => n.clone(),
                None if i.plain => i.clone(),
                None => Item {
                    hint: if halted {
                        "stopped by you".to_owned()
                    } else {
                        self.how_ended(&i.pick)
                    },
                    plain: true,
                    ..i.clone()
                },
            }
        };
        let mut items: Vec<_> = m.items().iter().map(still).collect();
        let new = |n: &&Item| !m.items().iter().any(|i| i.pick == n.pick);
        items.extend(now.iter().filter(new).cloned());
        items.sort_by_key(|i| GROUPS.iter().position(|g| *g == i.group));
        if m.items() != items
            && let Some(m) = &mut self.menu
        {
            m.renew(items);
        }
    }

    fn how_ended(&self, pick: &Pick) -> String {
        let (Pick::Agent(id) | Pick::Running(id)) = pick else {
            return "ended".to_owned();
        };
        let mut calls = self.entries.iter().rev().filter_map(Entry::call);
        let state = calls.find_map(|c| {
            if c.id == *id {
                Some(c.state)
            } else {
                Step::find(&c.steps, id).map(|s| s.state)
            }
        });
        match state {
            Some(CallState::Failed) => "failed",
            Some(CallState::Denied) => "not run",
            _ => "done",
        }
        .to_owned()
    }

    /// Stops what is chosen in the list of what is at work, and nothing else. `false` where that
    /// list isn't in view.
    pub fn stop_chosen(&mut self) -> bool {
        let Some(m) = self.menu.as_ref().filter(|m| m.works) else {
            return false;
        };
        let Some(i) = m.chosen().filter(|i| !i.plain) else {
            self.flash("It has ended.");
            return true;
        };
        let pick = i.pick.clone();
        let command = match &pick {
            Pick::Agent(call) => Command::Halt {
                agent: call.clone(),
            },
            Pick::Task { id, .. } => Command::Kill { id: id.clone() },
            Pick::Schedule(s) => Command::Unschedule { id: s.id },
            Pick::Running(call) if self.can_stop(call) => Command::Kill { id: call.clone() },
            _ => {
                self.flash(
                    "It stops only with the turn. Esc closes this, and Esc again does that.",
                );
                return true;
            }
        };
        if let Some(m) = &mut self.menu {
            m.halted.push(pick);
        }
        self.tell(command);
        self.mind_work();
        true
    }

    /// Whether a tool call can be stopped by itself, which is a command that runs.
    fn can_stop(&self, call: &str) -> bool {
        let c = self.call_at(call).and_then(|at| self.entries[at].call());
        c.is_some_and(|c| c.is_shell() && c.state == CallState::Running)
    }

    /// Opens the tool call `id`, and brings it into view.
    pub fn go_to_call(&mut self, id: &str) {
        let Some(at) = self.call_at(id) else {
            return self.flash("It isn't in the conversation any more.");
        };
        let e = &mut self.entries[at];
        e.open = Some(true);
        e.rev += 1;
        let key = e.key;
        self.opens(key, true);
        self.reveal = Some(at);
    }

    /// The session is gone, and with it all that worked in it.
    pub(super) fn nothing_works(&mut self) {
        fn rest(steps: &mut [Step]) {
            for s in steps {
                s.sub.works = false;
                rest(&mut s.steps);
            }
        }
        self.tasks.clear();
        for e in &mut self.entries {
            if let Some(c) = e.call_mut().filter(|c| c.sub.works) {
                c.sub.works = false;
                rest(&mut c.steps);
                e.rev += 1;
            }
        }
    }

    // ------------------------------------------------------------ a sub-agent's conversation

    /// More is known of a sub-agent.
    pub(super) fn agent_is(&mut self, e: Event) {
        let Event::Agent {
            call,
            title,
            name,
            model,
            used,
        } = e
        else {
            return;
        };
        self.change_sub(&call, |s| {
            for (had, now) in [
                (&mut s.title, title),
                (&mut s.name, name),
                (&mut s.model, model),
            ] {
                if !now.is_empty() {
                    *had = now;
                }
            }
            if !used.is_empty() {
                s.used = used;
            }
        });
    }

    /// The conversation of the sub-agent that `call` started in the session `session`, which is
    /// this one or one beside it. It is told what happens there from now on.
    pub fn conversation_of(&self, session: &str, call: &str) -> Self {
        let mut chat = Self::new(&self.cwd, &self.home, OpenSession::default());
        chat.of_agent = true;
        chat.now = self.now;
        chat.models.clone_from(&self.models);
        chat.session = format!("{session}/{call}");
        chat.agent_did_so(
            None,
            Event::Ready {
                model: self.model.clone(),
                effort: self.effort.clone(),
                cwd: self.cwd.clone(),
                resumed: false,
                mode: AgentMode::Chat,
                permissions: Permissions::Ask,
                lent: Vec::new(),
            },
        );
        chat.agent_did_so(None, Event::Busy);
        chat
    }

    /// Something that the sub-agent did whose conversation this is, or with `agent` one under it.
    pub fn agent_did_so(&mut self, agent: Option<String>, event: Event) {
        let own = self.session.clone();
        self.happened(&own, Happened { agent, event });
    }

    /// What is told of the sub-agent whose conversation this is.
    pub fn is_agent(&mut self, e: &Event) {
        let Event::Agent {
            title, model, used, ..
        } = e
        else {
            return;
        };
        if !title.is_empty() {
            self.title.clone_from(title);
        }
        if !model.is_empty() && self.model != *model {
            self.model.clone_from(model);
            self.effort.clear();
        }
        if !used.is_empty() {
            self.usage.input = used.input;
            self.usage.output = used.output;
            self.usage.cached = used.cached;
            self.usage.millicredits = used.credits().map(|n| n / 1_000_000);
            self.usage.more = used.untold > 0;
        }
    }

    /// Whether a line is for the session and not for its sub-agent, which is told then.
    pub(super) fn not_here(&mut self, line: &str) -> bool {
        let what = if let Some(rest) = line.strip_prefix('/') {
            let name = rest.split_whitespace().next().unwrap_or_default();
            // A path that begins a message is no command.
            if name.contains('/') || OF_AGENT.contains(&name) {
                return false;
            }
            format!("/{name} is")
        } else if line.starts_with('!') {
            "Commands of your own are".to_owned()
        } else {
            return false;
        };
        self.flash(format!(
            "{what} for the session, and this is its sub-agent."
        ));
        true
    }

    /// Whether a command is offered here.
    pub(super) fn is_here(&self, name: &str) -> bool {
        !self.of_agent || OF_AGENT.contains(&name)
    }
}

/// What the conversation of the sub-agent `call` in the session `session` wants, as what is asked
/// of that session. `None` for what makes no sense there.
pub fn of_agent(session: &str, call: &str, wish: Effect) -> Option<Effect> {
    let command = match wish {
        Effect::Ask(Ask::Command { command, .. }) => match command {
            Command::Prompt { text, .. } => Command::Say {
                agent: call.to_owned(),
                text,
            },
            Command::Abort => Command::Halt {
                agent: call.to_owned(),
            },
            c @ (Command::TakeBack { .. } | Command::Unqueue { .. } | Command::Force) => {
                Command::Within {
                    agent: call.to_owned(),
                    command: Box::new(c),
                }
            }
            // The session knows the question by its id, whoever asks it.
            c @ (Command::Answer { .. } | Command::Reply { .. }) => c,
            _ => return None,
        },
        Effect::Ask(_) | Effect::Notify(_) | Effect::Beside(_) => return None,
        w => return Some(w),
    };
    Some(Effect::Ask(Ask::Command {
        session: session.to_owned(),
        command,
    }))
}
