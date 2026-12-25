//! Sub-agents: sessions of their own on the same runtime, with the same shell.

use cheaphand_protocol::{Command, Event, Happened};
use tokio::time::Instant;
use uuid::Uuid;

use super::{Engine, ask_only};
use crate::core::{AgentSpec, Core, CoreOptions, Fx, JobDone, Runner};
use crate::prompt::child_prompt;
use crate::store::session_dir;

/// Most sub-agents at work at once. Others wait.
const MOST: usize = 6;

pub(super) struct Sub {
    pub core: Core,
    spec: AgentSpec,
    from: Instant,
    answer: String,
    pub commands: u64,
    /// How it ended, once it has, and whether well.
    ended: Option<(String, bool)>,
}

impl Engine {
    /// Opens a session for a sub-agent and gives it its task, or keeps it for later when many are at
    /// work.
    pub(super) async fn start_sub(&mut self, spec: AgentSpec) {
        if self.subs.len() >= MOST {
            return self.waiting_subs.push(spec);
        }
        let kind = self
            .kit
            .agents
            .iter()
            .find(|k| k.name == spec.kind)
            .cloned();
        if !spec.kind.is_empty() && kind.is_none() {
            let text = format!("There is no sub-agent named {}.", spec.kind);
            let d = JobDone {
                text,
                status: "nothing was started".to_owned(),
                ok: false,
                ms: 0,
            };
            return self.answer_for(&spec, d).await;
        }
        let opts = CoreOptions {
            // Its files go inside the main session's folder.
            home: session_dir(&self.core.opts.home, &self.core.session),
            system: child_prompt(&self.child_system, kind.as_ref()),
            agents: false,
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
            spec,
            from: Instant::now(),
            answer: String::new(),
            commands: 0,
            ended: None,
        });
        Box::pin(self.apply(&who, fx)).await;
    }

    async fn answer_for(&mut self, spec: &AgentSpec, d: JobDone) {
        Box::pin(
            self.with_core(|c, now, fx| {
                c.job_done(&spec.call, Runner::Model, &spec.task, d, now, fx)
            }),
        )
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
            Box::pin(self.with_core(|c, _, fx| c.add_usage(&s.core, fx))).await;
            self.answer_for(&s.spec, d).await;
        }
        while self.subs.len() < MOST && !self.waiting_subs.is_empty() {
            let next = self.waiting_subs.remove(0);
            self.start_sub(next).await;
        }
    }

    fn let_go_of(&mut self, session: &str) {
        self.drop_jobs(session);
        self.sessions.remove(session);
        self.tools.clear(session);
        self.permits.clear(session);
        ask_only(&self.runtime.client, "session.delete", session);
    }

    pub(super) fn stop_subs(&mut self, why: &str) {
        for s in std::mem::take(&mut self.waiting_subs) {
            self.tell(Event::ToolEnd {
                id: s.call,
                ok: false,
                output: why.to_owned(),
                ms: 0,
            });
        }
        for s in std::mem::take(&mut self.subs) {
            self.let_go_of(&s.core.session);
            self.tell(Event::ToolEnd {
                id: s.spec.call,
                ok: false,
                output: why.to_owned(),
                ms: s.from.elapsed().as_millis() as u64,
            });
        }
    }
}
