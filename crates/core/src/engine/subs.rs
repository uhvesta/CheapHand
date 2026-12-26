//! Sub-agents: sessions of their own on the same runtime, with the same shell, for as long as they
//! work for the one that handed something off to them.

use cheaphand_protocol::{About, Command, Event, Happened};
use tokio::time::Instant;
use uuid::Uuid;

use super::Engine;
use crate::between::own_prompt_of;
use crate::core::{AgentSpec, BY_USER, Core, CoreOptions, Fx, JobDone, NO_START, Runner, Started};
use crate::prompt::of_child;
use crate::spending::For;
use crate::store::{Owed, now_ms, save_about};
use crate::text::first_line;

/// Most sub-agents at work at once, on every level together. Others wait. One that only waits for
/// its own doesn't count, or six that each hand something on would wait for ever.
const MOST: usize = 6;

/// How many that are done stay here, where they can be talked to at once. Others go on by an engine
/// of their own.
const KEPT: usize = 12;

pub(super) struct Sub {
    pub core: Core,
    /// The session that asked for it, and how many levels it is below the main one.
    pub parent: String,
    depth: u64,
    pub spec: AgentSpec,
    from: Instant,
    /// When it was begun, and last used.
    pub created: u64,
    pub used: u64,
    answer: String,
    /// How many tools it called, and whether other ones than `bash`.
    steps: (u64, bool),
    /// How it ended, once it has, and whether well.
    ended: Option<(String, bool)>,
    /// Whoever started it has its answer. It goes on only if somebody talks to it.
    told: bool,
    /// It said or did something, and its last turn went wrong.
    pub said: bool,
    pub failed: bool,
    /// Whoever handed it off got a result.
    pub done: bool,
    /// It is let go of once its turn is over.
    pub leaves: bool,
    /// The user stops it.
    halted: bool,
    /// What its record says that it hasn't heard.
    pub owed: Owed,
    /// Its name among what runs in the background, if whoever started it goes on meanwhile.
    pub task: Option<String>,
}

impl Sub {
    pub fn works(&self) -> bool {
        !self.told || self.core.busy
    }
}

impl Engine {
    /// Starts a sub-agent for the session `parent`, or keeps it for later when many are at work.
    pub(super) async fn start_sub(&mut self, parent: &str, spec: AgentSpec) {
        if !spec.model.is_empty() && !spec.named {
            return Box::pin(self.start_named(parent, spec)).await;
        }
        if self.at_work() >= MOST {
            return self.waiting_subs.push((parent.to_owned(), spec));
        }
        self.begin_sub(parent, spec).await;
    }

    /// Opens a session for a sub-agent and gives it its task.
    async fn begin_sub(&mut self, parent: &str, mut spec: AgentSpec) {
        if self.core.is_spent() {
            let text = "The credits for this are used up.".to_owned();
            return self.refuse_sub(parent, &spec, text).await;
        }
        if !spec.session.is_empty() {
            if parent != self.core.session || !self.core.opts.sessions {
                let text = "Only a sub-agent can be started here.".to_owned();
                return self.refuse_sub(parent, &spec, text).await;
            }
            return self.reach(spec);
        }
        let kind = self
            .kit
            .agents
            .iter()
            .find(|k| k.name == spec.kind)
            .cloned();
        if !spec.kind.is_empty() && kind.is_none() {
            let text = format!("There is no sub-agent named {}.", spec.kind);
            return self.refuse_sub(parent, &spec, text).await;
        }
        let depth = self.depth_of(parent) + 1;
        let nests = depth < self.c.agent_depth;
        let opts = CoreOptions {
            role: of_child(kind.as_ref()),
            agents: nests,
            questions: false,
            sessions: false,
            intent: false,
            child: true,
            guest: spec.guest,
            kind: String::new(),
            free_effort: false,
            shared_tokens: Vec::new(),
            ..self.core.opts.clone()
        };
        let mut core = Core::new(opts, Uuid::new_v4().to_string(), false);
        let (prompt, task) = own_prompt_of(&spec.task);
        if !prompt.is_none() {
            let about = About {
                prompt,
                ..About::default()
            };
            if let Err(e) = save_about(&self.c.home, &core.session, &about) {
                let text = format!("Its instructions can't be written down: {e}.");
                return self.refuse_sub(parent, &spec, text).await;
            }
            spec.task = task;
        }
        core.sizes = self.core.sizes.clone();
        core.title = match spec.title.trim() {
            "" => first_line(&spec.task, 60),
            title => first_line(title, 60),
        };
        // The runtime's own would be made of what was said last.
        core.named = true;
        core.model = Some(spec.model.clone())
            .into_iter()
            .chain(kind.map(|k| k.model))
            .find(|m| !m.is_empty())
            .unwrap_or_else(|| self.core.model.clone());
        if !spec.effort.is_empty() {
            core.effort.clone_from(&spec.effort);
        } else if core.model == self.core.model {
            core.effort.clone_from(&self.core.effort);
        }
        let mut fx = Fx::default();
        core.follow(&self.core, &mut fx);
        core.heed(&self.core, &mut fx);
        core.start(&mut fx);
        core.command(
            Command::Prompt {
                text: spec.task.clone(),
                queue: false,
            },
            self.now(),
            &mut fx,
        );
        let who = core.session.clone();
        let (call, background) = (spec.call.clone(), spec.background);
        let sub = Sub {
            core,
            parent: parent.to_owned(),
            depth,
            spec,
            from: Instant::now(),
            created: now_ms(),
            used: now_ms(),
            answer: String::new(),
            steps: (0, false),
            ended: None,
            told: false,
            said: false,
            failed: false,
            done: false,
            leaves: false,
            halted: false,
            owed: Owed::default(),
            task: None,
        };
        self.hand_off(&sub);
        self.subs.push(sub);
        self.tell_of_sub(&who);
        Box::pin(self.apply(&who, fx)).await;
        if background {
            self.sub_goes_on(&call).await;
        }
    }

    /// What the requests of a sub-agent are for.
    pub(super) fn cost_of(&self, who: &str) -> Option<For> {
        let of = |who: &str| self.subs.iter().find(|s| s.core.session == who);
        let s = of(who)?;
        Some(For::Agent {
            call: s.spec.call.clone(),
            above: of(&s.parent)
                .map(|p| p.spec.call.clone())
                .unwrap_or_default(),
            task: match s.spec.title.as_str() {
                "" => s.spec.task.clone(),
                title => title.to_owned(),
            },
        })
    }

    /// Tells what there is to know of the sub-agent whose session is `who`, which its user can't see
    /// by what it does.
    pub(super) fn tell_of_sub(&self, who: &str) {
        let of = |who: &str| self.subs.iter().find(|s| s.core.session == who);
        let Some(s) = of(who) else { return };
        let used = { self.core.ledger.agents.iter().rev() }.find(|a| a.call == s.spec.call);
        let _ = self.out.send(Happened {
            agent: of(&s.parent).map(|p| p.spec.call.clone()),
            event: Event::Agent {
                call: s.spec.call.clone(),
                title: s.spec.title.clone(),
                name: s.spec.kind.clone(),
                model: s.core.model.clone(),
                used: used.map(|a| a.used).unwrap_or_default(),
            },
        });
    }

    /// How many levels a session is below the main one.
    fn depth_of(&self, who: &str) -> u64 {
        let sub = self.subs.iter().find(|s| s.core.session == who);
        sub.map_or(0, |s| s.depth)
    }

    /// How many hold a place: all but those whose every open call is a sub-agent of their own.
    fn at_work(&self) -> usize {
        let theirs = |who: &str, call: &String| {
            let started = self.subs.iter().map(|s| (&s.parent, &s.spec.call));
            let waiting = self.waiting_subs.iter().map(|(p, s)| (p, &s.call));
            started.chain(waiting).any(|(p, c)| p == who && c == call)
        };
        let rests = |s: &&Sub| {
            let open = s.core.open_calls();
            !open.is_empty() && open.iter().all(|c| theirs(&s.core.session, c))
        };
        self.subs.iter().filter(|s| s.works() && !rests(s)).count()
    }

    /// Whoever started a sub-agent goes on, and hears of it when it is done.
    pub(super) async fn sub_goes_on(&mut self, call: &str) {
        let waits = |s: &&mut Sub| s.spec.call == call && !s.told && s.task.is_none();
        let Some(s) = self.subs.iter_mut().find(waits) else {
            return;
        };
        self.count += 1;
        let id = format!("agent-{}", self.count);
        s.task = Some(id.clone());
        let parent = s.parent.clone();
        let t = Started {
            call: call.to_owned(),
            id,
            command: first_line(&s.spec.task, 60),
            log: String::new(),
        };
        Box::pin(self.with(&parent, |c, now, fx| c.task_started(&t, "", now, fx))).await;
    }

    /// The turn that started them is about to be stopped, and they are to go on without it.
    pub(super) async fn leave_subs(&mut self, parent: &str) {
        let mut stay = Vec::new();
        for (who, spec) in &mut self.waiting_subs {
            if who == parent && !std::mem::replace(&mut spec.background, true) {
                stay.push(first_line(&spec.task, 60));
            }
        }
        self.with(parent, |c, _, _| {
            stay.iter().for_each(|task| c.sub_stays(task));
        })
        .await;
        let theirs = self.subs.iter().filter(|s| s.parent == parent);
        let calls: Vec<_> = theirs.map(|s| s.spec.call.clone()).collect();
        for call in calls {
            self.sub_goes_on(&call).await;
        }
    }

    /// Says something to a sub-agent: at its next step while it works, and otherwise it goes on
    /// with its conversation.
    pub(super) async fn say_to_sub(&mut self, call: &str, text: String) {
        if let Some(s) = self.subs.iter_mut().find(|s| s.spec.call == call) {
            s.halted = false;
        }
        let Some(who) = self.sub_of(call) else {
            return self.tell(Event::error(
                "It goes on in a session of its own now. Open that one to write in it.".to_owned(),
            ));
        };
        // The user had their say, from which the credits of all count.
        self.core.land_anew();
        let images = self.images_of(&text);
        let c = Command::Prompt { text, queue: false };
        self.with(&who, |core, now, fx| {
            core.images.extend(images);
            core.command(c, now, fx);
        })
        .await;
    }

    /// Does something with what waits for a sub-agent.
    pub(super) async fn within_sub(&mut self, call: &str, c: Command) {
        let waits = matches!(
            c,
            Command::TakeBack { .. } | Command::Unqueue { .. } | Command::Force
        );
        if let Some(who) = self.sub_of(call).filter(|_| waits) {
            self.with(&who, |core, now, fx| core.command(c, now, fx))
                .await;
        }
    }

    /// Gives whoever started a sub-agent what it said last.
    pub(super) async fn report_sub(&mut self, call: &str) {
        let Some(s) = self.subs.iter().find(|s| s.spec.call == call && s.told) else {
            return;
        };
        let text = format!(
            "The sub-agent for `{}` was asked more, and now says:\n\n{}",
            first_line(&s.spec.task, 60),
            s.answer
        );
        // The conversation it was started from may have gone on as a copy.
        let parent = if self.core_of(&s.parent).is_some() {
            s.parent.clone()
        } else {
            self.core.session.clone()
        };
        self.with(&parent, |c, now, fx| c.hear(text, now, fx)).await;
    }

    /// Stops one sub-agent, with what is under it.
    pub(super) async fn halt_sub(&mut self, call: &str) {
        let Some(who) = self.sub_of(call) else {
            return self.halt_waiting(call).await;
        };
        self.stop_below(who.clone(), Some(call.to_owned()), BY_USER, true);
        if let Some(s) = self.subs.iter_mut().find(|s| s.spec.call == call) {
            s.halted = s.works();
        }
        self.with(&who, |c, now, fx| c.command(Command::Abort, now, fx))
            .await;
        self.stop_jobs(BY_USER, |j| j.who == who).await;
    }

    /// Stops one that hasn't begun yet.
    async fn halt_waiting(&mut self, call: &str) {
        let Some(at) = self.waiting_subs.iter().position(|w| w.1.call == call) else {
            return;
        };
        let (parent, spec) = self.waiting_subs.remove(at);
        let d = JobDone {
            status: BY_USER.to_owned(),
            ..JobDone::default()
        };
        self.answer_for(&parent, &spec, d).await;
    }

    fn sub_of(&self, call: &str) -> Option<String> {
        let s = self.subs.iter().find(|s| s.spec.call == call)?;
        Some(s.core.session.clone())
    }

    /// The sub-agent with this name in the background.
    pub(super) fn sub_named(&self, task: &str) -> Option<String> {
        let s = self
            .subs
            .iter()
            .find(|s| !s.told && s.task.as_deref() == Some(task))?;
        Some(s.spec.call.clone())
    }

    pub(super) async fn refuse_sub(&mut self, parent: &str, spec: &AgentSpec, text: String) {
        let d = JobDone {
            text,
            status: NO_START.to_owned(),
            ok: false,
            ms: 0,
            ..JobDone::default()
        };
        self.answer_for(parent, spec, d).await;
    }

    pub(super) async fn answer_for(&mut self, parent: &str, spec: &AgentSpec, d: JobDone) {
        Box::pin(self.with(parent, |c, now, fx| {
            c.job_done(&spec.call, Runner::Model, &spec.task, d, now, fx)
        }))
        .await;
    }

    /// Passes on what happened in a session: the main one's events as they are, and those of a
    /// sub-agent with the call that started it.
    pub(super) fn show(&mut self, who: &str, e: Event) {
        if who == self.core.session {
            return self.tell(e);
        }
        let Some(s) = self.subs.iter_mut().find(|s| s.core.session == who) else {
            return;
        };
        match &e {
            // The server says when one is over.
            Event::Stopped => return,
            Event::Busy => s.failed = false,
            Event::Delta { .. } => s.said = true,
            Event::ToolStart { tool, .. } => {
                s.said = true;
                s.steps.0 += 1;
                s.steps.1 |= tool != "bash";
            }
            Event::Answer { text } => {
                s.said = true;
                s.answer.clone_from(text);
            }
            // The next one begins with what the user said to it.
            Event::Idle { .. } if s.core.goes_on_with_line() => {}
            Event::Idle { aborted } => {
                let how = match aborted {
                    false => "done",
                    true if s.halted => BY_USER,
                    true => "stopped",
                };
                s.ended.get_or_insert((how.to_owned(), !aborted));
            }
            Event::Error { text, .. } => {
                s.failed = true;
                // Its session didn't open, or the model failed.
                if s.answer.is_empty() {
                    s.answer.clone_from(text);
                }
                s.ended.get_or_insert(("failed".to_owned(), false));
            }
            _ => {}
        }
        let _ = self.out.send(Happened {
            agent: Some(s.spec.call.clone()),
            event: e,
        });
    }

    /// Gives the answers of sub-agents that are done to the agent that asked, and lets go of them.
    pub(super) async fn end_subs(&mut self) {
        while let Some(s) = self.subs.iter_mut().find(|s| s.ended.is_some()) {
            let (how, ok) = s.ended.take().unwrap_or_default();
            if std::mem::replace(&mut s.told, true) {
                continue;
            }
            let (who, parent, spec) = (s.core.session.clone(), s.parent.clone(), s.spec.clone());
            let (task, answer) = (s.task.take(), s.answer.clone());
            s.done = ok;
            let (steps, ms) = (s.steps, s.from.elapsed().as_millis() as u64);
            // It may have failed while its own were at work.
            let why = format!("stopped, since the sub-agent above {how}");
            self.stop_below(who.clone(), Some(spec.call.clone()), &why, true);
            if how == "failed" {
                self.let_go_of(&who);
            } else {
                self.rest(&who);
                if let Some(s) = self.subs.iter().find(|s| s.core.session == who) {
                    self.keep_sub(s);
                }
            }
            let (steps, others) = steps;
            let what = if others { "step" } else { "command" };
            let status = match steps {
                0 => format!("agent {how}"),
                1 => format!("agent {how}, 1 {what}"),
                n => format!("agent {how}, {n} {what}s"),
            };
            let d = JobDone {
                text: answer,
                status,
                ok,
                ms,
                ..JobDone::default()
            };
            match task {
                Some(id) => {
                    Box::pin(self.with(&parent, |c, now, fx| c.task_ended(&id, &d, now, fx))).await;
                }
                None => self.answer_for(&parent, &spec, d).await,
            }
        }
        while self.subs.iter().filter(|s| !s.works()).count() > KEPT {
            let Some(s) = self.subs.iter().find(|s| !s.works()) else {
                break;
            };
            self.let_go_of(&s.core.session.clone());
        }
        while let Some(s) = self.subs.iter().find(|s| s.leaves && !s.works()) {
            self.let_go_of(&s.core.session.clone());
        }
        while self.at_work() < MOST {
            // The deepest first: what is begun ends before more is begun.
            let deepest = self.waiting_subs.iter().map(|w| self.depth_of(&w.0)).max();
            let Some(deepest) = deepest else { break };
            let next = |w: &(String, AgentSpec)| self.depth_of(&w.0) == deepest;
            let Some(at) = self.waiting_subs.iter().position(next) else {
                break;
            };
            let (parent, spec) = self.waiting_subs.remove(at);
            self.begin_sub(&parent, spec).await;
        }
    }

    /// Its turn is over, but it can still be talked to.
    pub(super) fn rest(&mut self, session: &str) {
        self.drop_jobs(session);
        self.held.retain(|h| h.0 != session);
        self.tools.clear(session);
        self.permits.clear(session);
        self.forms.clear(session);
        self.leave_served(session);
    }

    fn let_go_of(&mut self, session: &str) {
        if let Some(at) = self.subs.iter().position(|s| s.core.session == session) {
            let s = self.subs.remove(at);
            self.part_with(&s);
        }
    }

    pub(super) fn stop_subs(&mut self, why: &str) {
        self.stop_below(self.core.session.clone(), None, why, false);
        self.drop_errands(why);
    }

    /// Stops the sub-agents of a session, and theirs with them. `call` is what started it, if it
    /// is a sub-agent itself. Those in the background are only stopped with `all`.
    fn stop_below(&mut self, session: String, call: Option<String>, why: &str, all: bool) {
        let mut above = vec![(session, call)];
        let mut ends = Vec::new();
        while let Some((who, agent)) = above.pop() {
            let stops = |w: &mut (String, AgentSpec)| {
                w.0 == who && (all || agent.is_some() || !w.1.background)
            };
            for (_, s) in self.waiting_subs.extract_if(.., stops) {
                ends.push((agent.clone(), s.call, 0));
            }
            while let Some(at) = self.subs.iter().position(|s| {
                s.parent == who && !s.told && (all || agent.is_some() || s.task.is_none())
            }) {
                let s = self.subs.remove(at);
                self.part_with(&s);
                let ms = s.from.elapsed().as_millis() as u64;
                ends.push((agent.clone(), s.spec.call.clone(), ms));
                above.push((s.core.session, Some(s.spec.call)));
            }
        }
        // Each ends before the one that started it.
        for (agent, id, ms) in ends.into_iter().rev() {
            let event = Event::ToolEnd {
                id,
                ok: false,
                output: why.to_owned(),
                ms,
            };
            let _ = self.out.send(Happened { agent, event });
        }
    }
}
