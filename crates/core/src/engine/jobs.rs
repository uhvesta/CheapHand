//! The commands in flight.

use std::path::PathBuf;

use cheaphand_protocol::Event;
use tokio::sync::mpsc;
use tokio::time::Instant;

use super::{Engine, Inbox};
use crate::core::{JobDone, JobSpec, Runner, Started};
use crate::job::{Control, Job, News, read_output, run};
use crate::sandbox::Sandbox;
use crate::store::session_dir;

/// Commands at work in the background at once.
const MOST_TASKS: usize = 16;

pub(super) struct Running {
    pub who: String,
    pub spec: JobSpec,
    from: Instant,
    log: PathBuf,
    control: mpsc::UnboundedSender<Control>,
    /// Its name among the commands in the background, if it is one.
    task: Option<String>,
}

impl Engine {
    pub(super) async fn start_job(&mut self, who: &str, mut spec: JobSpec) {
        let Some(core) = self.core_of(who) else {
            return;
        };
        let (cwd, roots) = (core.ground.cwd.clone(), core.ground.roots.clone());
        let busy = self.jobs.values().filter(|j| j.task.is_some()).count() >= MOST_TASKS;
        if spec.background && busy {
            let d = JobDone {
                text: format!("{MOST_TASKS} commands run in the background already."),
                status: "not started".to_owned(),
                ok: false,
                ms: 0,
            };
            return self.finish(who, &spec, d).await;
        }
        let home = &self.core.opts.home;
        let dir = session_dir(home, &self.core.session);
        let _ = std::fs::create_dir_all(&dir);
        self.count += 1;
        let job = self.count;
        let log = dir.join(format!("output-{}-{job}.txt", crate::store::now_ms()));
        let sandbox = self.c.sandbox.then(|| Sandbox {
            roots: [roots, vec![dir]].concat(),
            network: self.c.sandbox_network,
        });
        let (control, orders) = mpsc::unbounded_channel();
        let work = Job {
            command: spec.command.clone(),
            cwd,
            env: self.env.clone(),
            log: log.clone(),
            timeout: spec.timeout,
            limit: self.c.output_limit,
            sandbox,
            background: spec.background,
        };
        let inbox = self.inbox.clone();
        tokio::spawn(async move {
            run(work, orders, |news| {
                let _ = inbox.send(Inbox::News { job, news });
            })
            .await;
        });
        let background = std::mem::take(&mut spec.background);
        self.jobs.insert(
            job,
            Running {
                who: who.to_owned(),
                spec,
                from: Instant::now(),
                log,
                control,
                task: None,
            },
        );
        if background {
            self.go_on(job, "").await;
        }
    }

    /// The command goes on in the background, and the model with its turn.
    async fn go_on(&mut self, job: u64, so_far: &str) {
        let Some(j) = self.jobs.get_mut(&job) else {
            return;
        };
        let id = format!("bg-{job}");
        j.task = Some(id.clone());
        let who = j.who.clone();
        let t = Started {
            call: j.spec.call.clone(),
            id,
            command: j.spec.command.clone(),
            log: j.log.display().to_string(),
        };
        self.with(&who, |c, now, fx| c.task_started(&t, so_far, now, fx))
            .await;
    }

    pub(super) async fn job_news(&mut self, job: u64, news: News) {
        let Some(j) = self.jobs.get(&job) else { return };
        match news {
            News::Output(text) => self.show(
                &j.who.clone(),
                Event::ToolOutput {
                    id: j.spec.call.clone(),
                    text,
                },
            ),
            News::Detached(so_far) => self.go_on(job, &so_far).await,
            News::Done(d) => {
                let Some(j) = self.jobs.remove(&job) else {
                    return;
                };
                match &j.task {
                    Some(id) => {
                        self.with(&j.who, |c, now, fx| c.task_ended(id, &d, now, fx))
                            .await
                    }
                    None => self.finish(&j.who, &j.spec, d).await,
                }
            }
        }
    }

    pub(super) async fn finish(&mut self, who: &str, spec: &JobSpec, d: JobDone) {
        if let Some(s) = self.subs.iter_mut().find(|s| s.core.session == who) {
            s.commands += 1;
        }
        Box::pin(self.with(who, |c, now, fx| {
            c.job_done(&spec.call, spec.runner, &spec.command, d, now, fx)
        }))
        .await;
    }

    pub(super) fn detach(&self, call: &str) {
        for j in self
            .jobs
            .values()
            .filter(|j| j.spec.call == call && j.task.is_none() && j.spec.runner == Runner::Model)
        {
            let _ = j.control.send(Control::Detach);
        }
    }

    pub(super) fn kill_task(&self, id: &str) {
        for j in self.jobs.values().filter(|j| j.task.as_deref() == Some(id)) {
            let _ = j.control.send(Control::Kill("ended by the user"));
        }
    }

    /// Ends the commands that `which` picks, and takes them for done without waiting for them.
    pub(super) async fn stop_jobs(&mut self, why: &'static str, which: impl Fn(&Running) -> bool) {
        let mut ids: Vec<_> = self
            .jobs
            .iter()
            .filter(|(_, j)| which(j))
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            let Some(j) = self.jobs.remove(&id) else {
                continue;
            };
            let (text, _) = read_output(&j.log, self.c.output_limit);
            let _ = j.control.send(Control::Kill(why));
            if j.task.is_none() {
                let d = JobDone {
                    text,
                    status: why.to_owned(),
                    ok: false,
                    ms: j.from.elapsed().as_millis() as u64,
                };
                self.finish(&j.who, &j.spec, d).await;
            }
        }
    }

    /// The user stopped the turn: everything ends but what is in the background.
    pub(super) async fn stop_all(&mut self) {
        const WHY: &str = "stopped by the user";
        // The sub-agents' turns stop before their commands, so no result starts a new step.
        self.stop_subs(WHY);
        for (who, spec) in std::mem::take(&mut self.held) {
            if who == self.core.session {
                self.tell(Event::ToolEnd {
                    id: spec.call,
                    ok: false,
                    output: WHY.to_owned(),
                    ms: 0,
                });
            }
        }
        let subs_too = |j: &Running| j.task.is_none();
        self.stop_jobs(WHY, subs_too).await;
    }

    /// Ends whatever the session `who` left running.
    pub(super) fn drop_jobs(&mut self, who: &str) {
        // Letting go of its control ends a command.
        self.jobs.retain(|_, j| j.who != who);
    }
}
