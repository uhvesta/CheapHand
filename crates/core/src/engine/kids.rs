//! Sessions that this one started or sent something, and the one that it works for. They are
//! engines of their own, and the server passes on what goes between them.

use cheaphand_protocol::{Command, Event, Keep};
use tokio::time::Instant;

use super::Engine;
use super::subs::MOST;
use crate::core::{AgentSpec, JobDone, Spent, Started};
use crate::family::{Errand, Want, Word, from_above};
use crate::text::first_line;

/// What a session below is at for this one.
pub(super) struct Kid {
    pub spec: AgentSpec,
    session: String,
    from: Instant,
    /// Its name among what runs in the background, if this session goes on meanwhile.
    task: Option<String>,
}

impl Engine {
    /// Sends a session below its task, or has one started for it.
    pub(super) fn begin_kid(&mut self, spec: AgentSpec) {
        let core = &self.core;
        let own = |r: &cheaphand_protocol::Rule| r.keep == Keep::Session;
        let e = Errand {
            call: spec.call.clone(),
            to: Some(&spec.session)
                .filter(|s| *s != "new")
                .cloned()
                .unwrap_or_default(),
            task: spec.task.clone(),
            agent: spec.kind.clone(),
            model: core.model.clone(),
            effort: core.effort.clone(),
            mode: core.mode,
            permissions: core.permissions,
            rules: core.rules.list().into_iter().filter(own).collect(),
            depth: self.depth + 1,
        };
        self.kids.push(Kid {
            spec,
            session: String::new(),
            from: Instant::now(),
            task: None,
        });
        let _ = self.wants.send(Want::Child(e));
    }

    pub(super) async fn word(&mut self, w: Word) {
        match w {
            Word::Took {
                call,
                session,
                title,
            } => {
                let Some(k) = self.kids.iter_mut().find(|k| k.spec.call == call) else {
                    return;
                };
                k.session.clone_from(&session);
                let background = k.spec.background;
                self.tell(Event::Child {
                    call: call.clone(),
                    session,
                    title,
                });
                if background {
                    self.kid_goes_on(&call).await;
                }
            }
            Word::Done {
                call,
                text,
                status,
                ok,
            } => {
                let Some(at) = self.kids.iter().position(|k| k.spec.call == call) else {
                    return;
                };
                let k = self.kids.remove(at);
                let status = if k.session.is_empty() {
                    status
                } else {
                    format!("session {} {status}", k.session)
                };
                let d = JobDone {
                    text,
                    status,
                    ok,
                    ms: k.from.elapsed().as_millis() as u64,
                    ..JobDone::default()
                };
                match k.task {
                    Some(id) => {
                        self.with_core(|c, now, fx| c.task_ended(&id, &d, now, fx))
                            .await;
                    }
                    None => {
                        let main = self.core.session.clone();
                        self.answer_for(&main, &k.spec, d).await;
                    }
                }
            }
            Word::Used(s) => self.with_core(|c, _, fx| c.add_usage(s, fx)).await,
            Word::Told {
                session,
                title,
                text,
            } => {
                self.hired = true;
                self.with_core(|c, now, fx| {
                    if c.title.is_empty() {
                        c.title = first_line(&text, 60);
                    }
                    let whole = from_above(&title, &text);
                    let p = Command::Prompt {
                        text: whole,
                        queue: false,
                    };
                    c.command(p, now, fx);
                    for e in &mut fx.events {
                        if let Event::User { .. } = e {
                            *e = Event::Told {
                                session: session.clone(),
                                title: title.clone(),
                                text: text.clone(),
                            };
                        }
                    }
                })
                .await;
            }
        }
        self.end_subs().await;
    }

    /// This session goes on, and hears of the one below when that is done.
    pub(super) async fn kid_goes_on(&mut self, call: &str) {
        let waits = |k: &&mut Kid| k.spec.call == call && k.task.is_none();
        let Some(k) = self.kids.iter_mut().find(waits) else {
            return;
        };
        self.count += 1;
        let id = format!("agent-{}", self.count);
        k.task = Some(id.clone());
        let t = Started {
            call: call.to_owned(),
            id,
            command: first_line(&k.spec.task, 60),
            log: String::new(),
        };
        Box::pin(self.with_core(|c, now, fx| c.task_started(&t, "", now, fx))).await;
    }

    pub(super) fn kid_named(&self, task: &str) -> Option<String> {
        let k = self.kids.iter().find(|k| k.task.as_deref() == Some(task))?;
        Some(k.spec.call.clone())
    }

    /// Stops what the session below does for this call. It says itself when it has.
    pub(super) fn halt_kid(&self, call: &str) {
        if self.kids.iter().any(|k| k.spec.call == call) {
            let call = call.to_owned();
            let _ = self.wants.send(Want::Stop { call });
        }
    }

    /// Stops those below that this session waits for.
    pub(super) fn stop_kids(&mut self, why: &str) {
        let waited = self.kids.extract_if(.., |k| k.task.is_none());
        for k in waited.collect::<Vec<_>>() {
            self.tell(Event::ToolEnd {
                id: k.spec.call.clone(),
                ok: false,
                output: why.to_owned(),
                ms: k.from.elapsed().as_millis() as u64,
            });
            let _ = self.wants.send(Want::Stop { call: k.spec.call });
        }
    }

    /// Whether a call of this session's waits for a session below.
    pub(super) fn is_kid(&self, call: &str) -> bool {
        self.kids.iter().any(|k| k.spec.call == call)
    }

    /// Whether there is a place for one more in this session and all that belong to it.
    pub(super) fn has_place(&self) -> bool {
        // Those below that haven't said yet which session they are count here.
        let coming = self.kids.iter().filter(|k| k.session.is_empty()).count();
        let others = self
            .family
            .as_ref()
            .map_or(0, |f| f.others(&self.core.session));
        self.subs_at_work() + coming + others < MOST
    }

    /// Tells the others how many are at work here, and the one above what was used.
    pub(super) fn count_in(&mut self) {
        let Some(f) = &self.family else { return };
        // The person's own session takes no place; one that an agent started does.
        let waits = |c: &String| self.is_kid(c) || self.is_sub(c);
        let open = self.core.open_calls();
        let rests = !open.is_empty() && open.iter().all(waits);
        let own = self.hired && self.core.busy && !rests;
        f.set(&self.core.session, self.subs_at_work() + usize::from(own));
        self.hired &= self.core.busy;
        let now = self.core.spent();
        if let Some(before) = self.reported.replace(now) {
            let used = now.since(before);
            if used != Spent::default() {
                let _ = self.wants.send(Want::Used(used));
            }
        }
    }
}
