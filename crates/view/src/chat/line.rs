//! What the user said that hasn't happened yet: how it shows, and how it is taken back or sent now.

use cheaphand_protocol::{Command, Queued, Waits};
use cheaphand_text::without_paths;

use super::{Chat, Next};
use crate::Body;
use crate::entry::{Call, CallState, Entry};
use crate::show::plain_command;

/// Names one thing that waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The session has it, under this number.
    There(u64),
    /// It is still here: this one of those behind a command that is done here.
    Behind(usize),
    /// It goes once the session is open.
    Early(usize),
}

/// When something happens that waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// At the model's next step.
    Step,
    /// Once the turn is over.
    After,
    /// Once the session is open.
    Open,
}

impl When {
    pub fn name(self) -> &'static str {
        match self {
            Self::Step => "at the next step",
            Self::After => "after this turn",
            Self::Open => "once the session is open",
        }
    }
}

/// One thing that waits, as it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub which: Which,
    pub text: String,
    pub when: When,
    /// The user said it, and can have it back to change it.
    pub own: bool,
}

/// A slash command that this front end does itself, once all that was said before it is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Own {
    line: String,
    /// The number that the session knows it by.
    id: Option<u64>,
    /// It is being done now.
    due: bool,
}

/// Slash commands that open or change the conversation in this window.
const HERE: &[&str] = &["new", "rewind", "undo"];

/// Those that are about the conversation, and so are done in the order in which things are said.
const IN_ORDER: &[&str] = &[
    "compact",
    "uncompact",
    "goal",
    "retry",
    "review",
    "init",
    "plan",
    "autopilot",
    "model",
    "effort",
];

/// A message or command as it is read.
fn shown(text: &str) -> String {
    plain_command(&without_paths(text)).into_owned()
}

impl Chat {
    /// All that waits, in the order in which it happens.
    pub fn line(&self) -> Vec<Waiting> {
        let early = self.early_ones().map(|(i, text)| Waiting {
            which: Which::Early(i),
            text,
            when: When::Open,
            own: true,
        });
        // What comes after a command waits for that, and so for the end of the turn.
        let command = |q: &Queued| matches!(q.what, Waits::Command | Waits::Model { .. });
        let first = self.queue.iter().position(command);
        let steps = first.unwrap_or(self.queue.len());
        let there = self.queue.iter().enumerate().map(move |(i, q)| Waiting {
            which: Which::There(q.id),
            text: match &q.what {
                Waits::Model { model, effort } => self.switch_named(model, effort),
                _ => shown(&q.text),
            },
            when: if q.what == Waits::Step && i < steps {
                When::Step
            } else {
                When::After
            },
            own: !q.comes,
        });
        let behind = self.behind.iter().enumerate().map(|(i, b)| Waiting {
            which: Which::Behind(i),
            text: shown(&b.0),
            when: When::After,
            own: true,
        });
        early.chain(there).chain(behind).collect()
    }

    /// What the first of those waits for, and what sending it now does to that.
    pub fn waits_for(&self) -> (String, String) {
        let to = |why: &str, now: &str| (why.to_owned(), now.to_owned());
        if self.stays {
            let why = if self.is_wrong() {
                "Held since the error, goes with /retry or your next message"
            } else {
                "Held since you stopped it, goes with your next message"
            };
            return to(why, "sends now");
        }
        if !self.ready {
            return to("Waits for the session to open", "sends now");
        }
        if self.compacting {
            return to("Waits for the summary", "sends now, without the summary");
        }
        if !self.questions.is_empty() {
            return to("Waits for your answer", "sends now instead of an answer");
        }
        let next = self.line().first().is_some_and(|w| w.when == When::Step);
        let runs = |c: &&Call| c.state == CallState::Running && c.tool != "!";
        let calls = self.entries.iter().filter_map(Entry::call).filter(runs);
        let (agents, commands): (Vec<_>, Vec<_>) = calls.partition(|c| c.is_agent());
        let some = |n: usize, one: &str| match n {
            1 => format!("the {one}"),
            n => format!("the {n} {one}s"),
        };
        let (a, c) = (agents.len(), commands.len());
        // The turn goes on without those in the background.
        let waited = agents.iter().filter(|a| !a.sub.apart).count();
        let goes = if a == 1 { "goes" } else { "go" };
        let now = match (a, c) {
            (0, 0) => "sends now".to_owned(),
            (0, _) => format!("sends now and stops {}", some(c, "command")),
            (_, 0) => format!("sends now, {} {goes} on", some(a, "agent")),
            _ => format!(
                "sends now and stops {}, but {} {goes} on",
                some(c, "command"),
                some(a, "agent"),
            ),
        };
        let why = match (waited, c) {
            _ if !next => "Waits for the turn to end".to_owned(),
            (0, 0) => "Waits for the model's next step".to_owned(),
            (0, _) => format!("Waits for {} to finish", some(c, "command")),
            (_, 0) => format!("Waits for {} to finish", some(waited, "agent")),
            _ => format!(
                "Waits for {} and {} to finish",
                some(waited, "agent"),
                some(c, "command")
            ),
        };
        (why, now)
    }

    /// The last that there is to say of the model is that something went wrong.
    fn is_wrong(&self) -> bool {
        let own = |e: &&Entry| !matches!(e.body, Body::Note(_) | Body::Changed { .. });
        let last = self.entries.iter().rev().find(own);
        last.is_some_and(|e| matches!(e.body, Body::Error(_)))
    }

    /// What of the user's own waits, as they typed it, for when the session is gone.
    pub(super) fn unheard(&self) -> Vec<String> {
        let own = |q: &&Queued| !q.comes && !matches!(q.what, Waits::Model { .. });
        let there = self.queue.iter().filter(own).map(|q| q.text.clone());
        there
            .chain(self.behind.iter().map(|b| b.0.clone()))
            .collect()
    }

    fn switch_named(&self, model: &str, effort: &str) -> String {
        let (name, now) = (self.short_name(model), self.short_name(&self.model));
        match (model == self.model, effort) {
            (true, "") => format!("{now} with its own effort"),
            (true, e) => format!("{now} with {e} effort"),
            (_, "") => format!("the model {name}"),
            (_, e) => format!("the model {name} with {e} effort"),
        }
    }

    /// The messages that go once the session is open.
    fn early_ones(&self) -> impl DoubleEndedIterator<Item = (usize, String)> {
        let text = |c: &Command| match c {
            Command::Prompt { text, .. } => Some(text.clone()),
            Command::Shell { command, share } => {
                Some(format!("{}{command}", if *share { "!" } else { "!!" }))
            }
            _ => None,
        };
        let all = self.after.iter().enumerate();
        all.filter_map(move |(i, c)| Some((i, text(c)?)))
    }

    /// The session says what waits there.
    pub(super) fn line_is(&mut self, list: Vec<Queued>, held: bool) {
        self.said = false;
        self.queue = list;
        self.stays = held;
        let model = self.queue.iter().find_map(|q| match &q.what {
            Waits::Model { model, effort } => Some((model, effort)),
            _ => None,
        });
        self.next = Next::default();
        if let Some((model, effort)) = model {
            let other = *model != self.model;
            self.next.model = other.then(|| model.clone());
            let level = other && !effort.is_empty() || !other && *effort != self.effort;
            self.next.effort = level.then(|| effort.clone());
        }
        let Some(own) = &mut self.does else { return };
        if own.due {
            return;
        }
        let is = |q: &&Queued| q.what == Waits::Command && q.text == own.line;
        match (own.id, self.queue.iter().find(is)) {
            (None, Some(q)) => own.id = Some(q.id),
            // Somebody took it away, so there is nothing to wait for behind it.
            (Some(id), _) if !self.queue.iter().any(|q| q.id == id) => {
                self.does = None;
                self.go_on_behind();
            }
            _ => {}
        }
    }

    /// Nothing is at work in the session, and nothing waits, so that a command can be done at once.
    fn at_rest(&self) -> bool {
        let empty = self.queue.is_empty() || self.stays;
        !self.busy && !self.compacting && !self.said && empty
    }

    /// Whether a command waits, so that what is said now comes after it.
    fn behind_command(&self) -> bool {
        let command = |q: &Queued| matches!(q.what, Waits::Command | Waits::Model { .. });
        !self.stays && self.queue.iter().any(command)
    }

    /// Keeps what was typed if it comes after a command that is still to be done here. What only
    /// shows something is done at once.
    pub(super) fn stands_behind(&mut self, typed: &str, queue: bool) -> bool {
        if self.does.is_none() && self.behind.is_empty() {
            return false;
        }
        if typed.starts_with('@') && self.wants_side(typed).is_some() {
            return false;
        }
        if let Some(line) = typed.strip_prefix('/') {
            let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let bare = rest.trim().is_empty();
            let shows = match self.command_named(name) {
                Some("model" | "effort" | "goal" | "plan" | "autopilot") if bare => true,
                Some(n) => !HERE.contains(&n) && !IN_ORDER.contains(&n),
                None => false,
            };
            if shows {
                return false;
            }
        }
        self.behind.push((typed.to_owned(), queue));
        true
    }

    /// Leaves a command that is done here for when all that was said before it is. `false` where it
    /// can be done now.
    pub(super) fn comes_later(&mut self, command: &str, line: &str) -> bool {
        let due = self.does.as_ref().is_some_and(|o| o.due);
        if !HERE.contains(&command) || due || !self.ready || self.at_rest() {
            return false;
        }
        let line = format!("/{line}");
        self.does = Some(Own {
            line: line.clone(),
            id: None,
            due: false,
        });
        self.tell(Command::Later {
            line,
            then: Vec::new(),
            to: 0,
        });
        true
    }

    /// Gives the session what a slash command stands for: at once, or once the turn is over.
    pub(super) fn in_turn(&mut self, line: &str, then: Vec<Command>) {
        if self.ready && !self.at_rest() {
            self.put_in_line(line, then);
        } else {
            let same = |c: &Command| matches!(c, Command::Mode { mode } if *mode == self.mode);
            let new: Vec<_> = then.into_iter().filter(|c| !same(c)).collect();
            new.into_iter().for_each(|c| self.send(c));
        }
    }

    /// The same for one that needn't wait for the turn, but for the commands before it.
    pub(super) fn after_commands(&mut self, line: &str, c: Command) {
        if self.ready && self.behind_command() {
            self.put_in_line(line, vec![c]);
        } else {
            self.send(c);
        }
    }

    fn put_in_line(&mut self, line: &str, then: Vec<Command>) {
        self.tell(Command::Later {
            line: format!("/{line}"),
            then,
            to: 0,
        });
    }

    /// All that was said before this is done.
    pub(super) fn is_due(&mut self, id: u64, line: &str) {
        self.does = Some(Own {
            line: line.to_owned(),
            id: Some(id),
            due: true,
        });
        // Then it is where one looks, whatever was open.
        self.menu = None;
        self.slash(line.trim_start_matches('/'));
        self.is_it_done();
    }

    /// Whether the command that was due is done: nothing of it is asked or on its way any more.
    pub(super) fn is_it_done(&mut self) {
        let Some(own) = self.does.as_ref().filter(|o| o.due) else {
            return;
        };
        let asks = self.trip.is_some() || self.plans || self.moving;
        if asks || self.menu.as_ref().is_some_and(|m| !m.typed) {
            return;
        }
        // Another session knows nothing of it.
        if let Some(id) = own.id.filter(|_| self.ready) {
            self.tell(Command::Done { id });
        }
        self.does = None;
        self.go_on_behind();
    }

    /// Does what was typed after a command that is over now.
    pub(super) fn go_on_behind(&mut self) {
        if !self.ready || self.does.is_some() {
            return;
        }
        for (typed, queue) in std::mem::take(&mut self.behind) {
            if !self.stands_behind(&typed, queue) {
                self.do_typed(typed, queue);
            }
        }
    }

    /// Takes back what the user said last and what still waits, to change it. `false` where nothing
    /// does.
    pub fn take_back(&mut self) -> bool {
        let early = self.early_ones().next_back().map(|e| e.0);
        let which = if !self.behind.is_empty() {
            Which::Behind(self.behind.len() - 1)
        } else if self.queue.iter().any(|q| !q.comes) {
            // The session knows which was last.
            Which::There(0)
        } else if let Some(i) = early {
            Which::Early(i)
        } else {
            return false;
        };
        self.take_away(which);
        true
    }

    /// Takes one thing back that waits. It goes into the message box, but for what came by itself.
    pub fn take_away(&mut self, which: Which) {
        match which {
            Which::There(id) if self.queue.iter().any(|q| q.id == id && q.comes) => {
                self.tell(Command::Unqueue { id });
            }
            Which::There(id) => self.tell(Command::TakeBack { id, to: 0 }),
            Which::Behind(i) if i < self.behind.len() => {
                let (text, _) = self.behind.remove(i);
                self.write_before(&text);
            }
            Which::Early(i) => {
                let text = self.early_ones().find(|e| e.0 == i).map(|e| e.1);
                if let Some(text) = text {
                    self.after.remove(i);
                    self.write_before(&text);
                }
            }
            Which::Behind(_) => {}
        }
    }

    /// The session gave this back, or it was too late for that.
    pub(super) fn taken_back(&mut self, text: &str) {
        if text.is_empty() {
            return self.flash("Too late to take it back: the model has it.");
        }
        let switch = text.strip_prefix("/model ");
        if switch.is_some() {
            // It was picked rather than typed.
            let now = self.short_name(&self.model);
            return self.flash(format!("The model stays {now}."));
        }
        self.write_before(text);
    }

    /// Before another conversation takes the place of this one: what a stop left waiting goes back
    /// into the message box.
    pub(super) fn take_along(&mut self) {
        if !self.stays {
            return;
        }
        let own: Vec<_> = self.queue.iter().filter(|q| !q.comes).cloned().collect();
        for q in &own {
            self.tell(Command::Unqueue { id: q.id });
        }
        if !own.is_empty() {
            let texts: Vec<_> = own.into_iter().map(|q| q.text).collect();
            self.write_before(&texts.join("\n\n"));
        }
    }

    /// Sends what is typed and all that waits right now: what the model does is stopped for it.
    pub fn force(&mut self) {
        let typed = !self.draft.trim().is_empty();
        if typed {
            self.send_box(false, true);
            if self.ready {
                self.tell(Command::Force);
            }
        } else {
            self.send_waiting();
        }
    }

    /// Sends all that waits right now, and nothing of what is being written.
    pub fn send_waiting(&mut self) {
        let waits = !self.queue.is_empty() || !self.behind.is_empty() || self.does.is_some();
        if self.ready && waits {
            self.tell(Command::Force);
        } else {
            self.flash("Nothing waits to be sent.");
        }
    }
}
