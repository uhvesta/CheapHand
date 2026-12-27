//! What the agent wants of other sessions, and what they send it. Those are engines of their own,
//! and the server passes on what goes between them.

use cheaphand_protocol::{Command, Event, Keep, Verdict};

use serde_json::Value;

use super::Engine;
use crate::between::{Errand, Want, Word};
use crate::core::{AgentSpec, JobDone};

impl Engine {
    /// Has something done in another session. The answer is there at once.
    pub(super) fn reach(&mut self, spec: AgentSpec) {
        let core = &self.core;
        let less =
            |r: &cheaphand_protocol::Rule| r.keep == Keep::Session && r.verdict != Verdict::Allow;
        // One that is asked for brings the effort that it has by itself.
        let (model, effort) = if spec.model.is_empty() {
            (&core.model, core.effort.clone())
        } else {
            (&spec.model, String::new())
        };
        let e = Errand {
            call: spec.call.clone(),
            to: Some(&spec.session)
                .filter(|s| *s != "new")
                .cloned()
                .unwrap_or_default(),
            text: spec.task.clone(),
            agent: spec.kind.clone(),
            model: model.clone(),
            effort,
            mode: core.mode,
            permissions: core.permissions,
            rules: core.rules.list().into_iter().filter(less).collect(),
            progress: None,
        };
        self.errands.push(spec);
        let _ = self.wants.send(Want::Errand(Box::new(e)));
    }

    /// Passes on how far the agent says it is with its intent.
    pub(super) fn say_progress(&mut self, call: String, said: Value) {
        self.errands.push(AgentSpec {
            call: call.clone(),
            ..AgentSpec::default()
        });
        let _ = self.wants.send(Want::Errand(Box::new(Errand {
            call,
            progress: Some(said),
            ..Errand::default()
        })));
    }

    pub(super) async fn word(&mut self, w: Word) {
        match w {
            Word::Back {
                call,
                text,
                ok,
                new,
            } => {
                let Some(at) = self.errands.iter().position(|e| e.call == call) else {
                    return;
                };
                let spec = self.errands.remove(at);
                if let Some((session, title)) = new {
                    self.tell(Event::Child {
                        call,
                        child: session,
                        title,
                        handed: false,
                    });
                }
                let d = JobDone {
                    text,
                    ok,
                    ..JobDone::default()
                };
                let main = self.core.session.clone();
                self.answer_for(&main, &spec, d).await;
            }
            Word::Called { title } => {
                self.with_core(|c, _, fx| c.is_called(&title, fx)).await;
                self.save();
            }
            Word::Heard { text } => {
                self.core.learn(text);
                if !self.core.title.is_empty() {
                    self.save();
                }
            }
            Word::Came { text } => {
                self.with_core(|c, _, fx| c.came(text, fx)).await;
            }
            Word::Says { text } => self.with_core(|c, now, fx| c.hear(text, now, fx)).await,
            Word::Release { session } => self.release(session),
            // One that rests has none that run, and needn't wake for it.
            Word::Servers if self.is_resting() => self.look_at_servers().await,
            Word::Servers => self.servers(Command::Mcp).await,
            Word::Bounds(most) => {
                self.with_core(|c, _, fx| c.bound(most, fx)).await;
                self.hold_subs().await;
            }
            Word::Above(rules) => {
                self.with_core(|c, _, fx| c.goes_by(&rules, fx)).await;
                self.hold_subs().await;
            }
            Word::Told {
                session,
                title,
                text,
            } => {
                self.with_core(|c, now, fx| c.told_by(session, title, text, now, fx))
                    .await;
            }
        }
        self.end_subs().await;
    }

    pub(super) fn drop_errands(&mut self, why: &str) {
        for e in std::mem::take(&mut self.errands) {
            self.tell(Event::ToolEnd {
                id: e.call,
                ok: false,
                output: why.to_owned(),
                ms: 0,
            });
        }
    }
}
