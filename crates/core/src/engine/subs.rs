//! Sub-agents: sessions of their own on the same runtime, with the same shell.

use cheaphand_protocol::{Command, Event, Happened};
use tokio::time::Instant;
use uuid::Uuid;

use super::{Engine, ask_only};
use crate::core::{AgentSpec, Core, CoreOptions, Fx, JobDone, Runner};
use crate::prompt::child_prompt;
use crate::store::session_dir;

/// Most sub-agents at work at once, on every level together. Others wait. One that only waits for
/// its own doesn't count, or six that each hand something on would wait for ever.
const MOST: usize = 6;

pub(super) struct Sub {
    pub core: Core,
    /// The session that asked for it, and how many levels it is below the main one.
    parent: String,
    depth: u64,
    spec: AgentSpec,
    from: Instant,
    answer: String,
    pub commands: u64,
    /// How it ended, once it has, and whether well.
    ended: Option<(String, bool)>,
}

impl Engine {
    /// Starts a sub-agent for the session `parent`, or keeps it for later when many are at work.
    pub(super) async fn start_sub(&mut self, parent: &str, spec: AgentSpec) {
        if self.subs_at_work() >= MOST {
            return self.waiting_subs.push((parent.to_owned(), spec));
        }
        self.begin_sub(parent, spec).await;
    }

    /// Opens a session for a sub-agent and gives it its task.
    async fn begin_sub(&mut self, parent: &str, spec: AgentSpec) {
        if self.core.is_spent() {
            let text = "The credits for this are used up.".to_owned();
            return self.refuse_sub(parent, &spec, text).await;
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
        let system = if nests {
            &self.parent_system
        } else {
            &self.child_system
        };
        let opts = CoreOptions {
            // Its files go inside the main session's folder.
            home: session_dir(&self.core.opts.home, &self.core.session),
            system: child_prompt(system, kind.as_ref()),
            agents: nests,
            questions: false,
            child: true,
            shared_tokens: Vec::new(),
            ..self.core.opts.clone()
        };
        let mut core = Core::new(opts, Uuid::new_v4().to_string(), false);
        core.model = kind
            .map(|k| k.model)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| self.core.model.clone());
        if core.model == self.core.model {
            core.effort.clone_from(&self.core.effort);
        }
        let mut fx = Fx::default();
        core.follow(&self.core, &mut fx);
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
        self.subs.push(Sub {
            core,
            parent: parent.to_owned(),
            depth,
            spec,
            from: Instant::now(),
            answer: String::new(),
            commands: 0,
            ended: None,
        });
        Box::pin(self.apply(&who, fx)).await;
    }

    /// How many levels a session is below the main one.
    fn depth_of(&self, who: &str) -> u64 {
        let sub = self.subs.iter().find(|s| s.core.session == who);
        sub.map_or(0, |s| s.depth)
    }

    /// How many hold a place: all but those whose every open call is a sub-agent of their own.
    fn subs_at_work(&self) -> usize {
        let theirs = |who: &str, call: &String| {
            let started = self.subs.iter().map(|s| (&s.parent, &s.spec.call));
            let waiting = self.waiting_subs.iter().map(|(p, s)| (p, &s.call));
            started.chain(waiting).any(|(p, c)| p == who && c == call)
        };
        let rests = |s: &&Sub| {
            let open = s.core.open_calls();
            !open.is_empty() && open.iter().all(|c| theirs(&s.core.session, c))
        };
        self.subs.len() - self.subs.iter().filter(rests).count()
    }

    async fn refuse_sub(&mut self, parent: &str, spec: &AgentSpec, text: String) {
        let d = JobDone {
            text,
            status: "nothing was started".to_owned(),
            ok: false,
            ms: 0,
        };
        self.answer_for(parent, spec, d).await;
    }

    async fn answer_for(&mut self, parent: &str, spec: &AgentSpec, d: JobDone) {
        Box::pin(self.with(parent, |c, now, fx| {
            c.job_done(&spec.call, Runner::Model, &spec.task, d, now, fx)
        }))
        .await;
    }

    /// Passes on what happened in a session: the main one's events as they are, and of a
    /// sub-agent's those that say what it does.
    pub(super) fn show(&mut self, who: &str, e: Event) {
        if who == self.core.session {
            return self.tell(e);
        }
        let Some(s) = self.subs.iter_mut().find(|s| s.core.session == who) else {
            return;
        };
        match &e {
            Event::Answer { text } => s.answer.clone_from(text),
            Event::Idle { aborted } => {
                let how = if *aborted { "stopped" } else { "done" };
                s.ended.get_or_insert((how.to_owned(), !aborted));
                return;
            }
            Event::Error { text } => {
                // Its session didn't open, or the model failed.
                if s.answer.is_empty() {
                    s.answer.clone_from(text);
                }
                s.ended.get_or_insert(("failed".to_owned(), false));
            }
            Event::ToolStart { .. }
            | Event::ToolOutput { .. }
            | Event::ToolEnd { .. }
            | Event::Permission { .. }
            | Event::Settled { .. }
            | Event::Note { .. }
            | Event::ContextEdited { .. } => {}
            _ => return,
        }
        let _ = self.out.send(Happened {
            agent: Some(s.spec.call.clone()),
            event: e,
        });
    }

    /// Gives the answers of sub-agents that are done to the agent that asked, and lets go of them.
    pub(super) async fn end_subs(&mut self) {
        while let Some(at) = self.subs.iter().position(|s| s.ended.is_some()) {
            let s = self.subs.remove(at);
            let (how, ok) = s.ended.unwrap_or_default();
            // It may have failed while its own were at work.
            let why = format!("stopped, since the sub-agent above {how}");
            self.stop_below(s.core.session.clone(), Some(s.spec.call.clone()), &why);
            self.let_go_of(&s.core.session);
            let status = format!(
                "agent {how}, {} command{}",
                s.commands,
                if s.commands == 1 { "" } else { "s" }
            );
            let d = JobDone {
                text: s.answer,
                status,
                ok,
                ms: s.from.elapsed().as_millis() as u64,
            };
            self.answer_for(&s.parent, &s.spec, d).await;
        }
        while self.subs_at_work() < MOST {
            // The deepest first: what is begun ends before more is begun.
            let deepest = self.waiting_subs.iter().map(|w| self.depth_of(&w.0)).max();
            let Some(deepest) = deepest else { return };
            let next = |w: &(String, AgentSpec)| self.depth_of(&w.0) == deepest;
            let Some(at) = self.waiting_subs.iter().position(next) else {
                return;
            };
            let (parent, spec) = self.waiting_subs.remove(at);
            self.begin_sub(&parent, spec).await;
        }
    }

    fn let_go_of(&mut self, session: &str) {
        self.drop_jobs(session);
        self.held.retain(|h| h.0 != session);
        self.sessions.remove(session);
        self.tools.clear(session);
        self.permits.clear(session);
        ask_only(&self.runtime.client, "session.delete", session);
    }

    pub(super) fn stop_subs(&mut self, why: &str) {
        self.stop_below(self.core.session.clone(), None, why);
    }

    /// Stops the sub-agents of a session, and theirs with them. `call` is what started it, if it
    /// is a sub-agent itself.
    fn stop_below(&mut self, session: String, call: Option<String>, why: &str) {
        let mut above = vec![(session, call)];
        let mut ends = Vec::new();
        while let Some((who, agent)) = above.pop() {
            for (_, s) in self.waiting_subs.extract_if(.., |w| w.0 == who) {
                ends.push((agent.clone(), s.call, 0));
            }
            while let Some(at) = self.subs.iter().position(|s| s.parent == who) {
                let s = self.subs.remove(at);
                self.let_go_of(&s.core.session);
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
