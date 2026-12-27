//! The commands in flight.

use std::collections::HashMap;
use std::path::PathBuf;

use cheaphand_protocol::Event;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::time::Instant;

use super::{Engine, Inbox};
use crate::core::{BY_USER, JobDone, JobSpec, Runner, Started, Work};
use crate::filetools::{FileCall, Worked, stamp_of};
use crate::job::{Control, Job, News, read_output, run};
use crate::past::LOOKS_FOR;
use crate::prompt::CONTEXT;
use crate::review_base::SESSION;
use crate::sandbox::Sandbox;
use crate::sending::{SENDS, sends_of};
use crate::shell::resolve;
use crate::store::{no_room, room_in, session_dir};

/// Commands at work in the background at once.
const MOST_TASKS: usize = 16;

pub(super) struct Running {
    pub who: String,
    pub spec: JobSpec,
    pub from: Instant,
    log: PathBuf,
    control: mpsc::UnboundedSender<Control>,
    /// Its name among the commands in the background, if it is one.
    task: Option<String>,
}

impl Running {
    pub fn is_background(&self) -> bool {
        self.task.is_some()
    }
}

/// Work on a file that waits for its turn.
pub(super) struct FileJob {
    job: u64,
    call: FileCall,
    cwd: PathBuf,
    limit: usize,
    /// Where it may write, if that isn't everywhere.
    roots: Option<Vec<PathBuf>>,
    orders: mpsc::UnboundedReceiver<Control>,
    inbox: mpsc::UnboundedSender<Inbox>,
}

/// Does work on files one after another, so that two changes to a file don't undo each other.
pub(super) fn work_on_files() -> mpsc::UnboundedSender<FileJob> {
    let (to, mut from) = mpsc::unbounded_channel::<FileJob>();
    tokio::spawn(async move {
        // What the files held when the model last saw or wrote them.
        let mut known: HashMap<PathBuf, u64> = HashMap::new();
        while let Some(mut j) = from.recv().await {
            let (job, inbox) = (j.job, j.inbox.clone());
            // It was stopped before it began.
            if let Some(why) = j.stopped() {
                let d = JobDone {
                    status: why.to_owned(),
                    ..JobDone::default()
                };
                let news = News::Done(d);
                let _ = inbox.send(Inbox::News { job, news });
                continue;
            }
            let from = Instant::now();
            let cwd = j.cwd.clone();
            let writes = j.call.writes();
            let path = j.call.path().to_owned();
            let had = known.get(&path).copied();
            let did = tokio::task::spawn_blocking(move || {
                // One that is written whole would lose what somebody else put there meanwhile.
                if j.call.replaces() && had.is_some() && stamp_of(&path) != had {
                    return Err(format!(
                        "{} was changed since you last read it. Read it again, and keep what is new",
                        path.display()
                    ));
                }
                let did = j.run();
                let now = did.is_ok().then(|| stamp_of(&path)).flatten();
                did.map(|w| (w, path, now))
            })
            .await;
            let did = did.unwrap_or_else(|_| Err("it failed".to_owned()));
            let did = did.map(|(w, path, now)| {
                match now {
                    Some(now) => known.insert(path, now),
                    None => known.remove(&path),
                };
                w
            });
            let ok = did.is_ok();
            // What was read stays as it is.
            let short = |t: String| {
                if writes || !ok {
                    FileCall::short(&t, &cwd)
                } else {
                    t
                }
            };
            let w = did.unwrap_or_else(|why| Worked {
                shown: short(why.clone()),
                text: why,
            });
            let d = JobDone {
                text: short(w.text),
                status: String::new(),
                ok,
                ms: from.elapsed().as_millis() as u64,
                shown: Some(w.shown),
                file: true,
            };
            let news = News::Done(d);
            let _ = inbox.send(Inbox::News { job, news });
        }
    });
    to
}

impl FileJob {
    /// Why it isn't to be done any more, if it isn't. In the background it is as good as at work.
    fn stopped(&mut self) -> Option<&'static str> {
        loop {
            match self.orders.try_recv() {
                Ok(Control::Kill(why)) => return Some(why),
                Ok(Control::Detach) => {}
                // Nobody waits for an answer either.
                Err(TryRecvError::Disconnected) => return Some(BY_USER),
                Err(TryRecvError::Empty) => return None,
            }
        }
    }

    fn run(&self) -> Result<Worked, String> {
        let path = self.call.path();
        if let Some(roots) = self.roots.as_ref().filter(|_| self.call.writes()) {
            let at = resolve(path);
            let within = |r: &PathBuf| {
                let r = r.canonicalize().unwrap_or_else(|_| r.clone());
                at.as_ref().is_some_and(|p| p.starts_with(r))
            };
            if !roots.iter().any(within) {
                return Err(format!(
                    "{} is outside what the sandbox lets you write to",
                    path.display()
                ));
            }
        }
        self.call.run(self.limit)
    }
}

/// The temporary folders, which the sandbox leaves open.
const DOCTOR: &str = "cheaphand doctor";

/// A command of cheaphand's own with the program that runs here.
fn own_program(command: &str) -> String {
    let own = std::env::current_exe().ok();
    let own = own.filter(|p| p.file_name().is_some_and(|n| n == "cheaphand"));
    match (own, command.split_once(' ')) {
        (Some(p), Some((_, rest))) => {
            format!(
                "'{}' {rest}",
                p.display().to_string().replace('\'', "'\\''")
            )
        }
        _ => command.to_owned(),
    }
}

fn temporary() -> Vec<PathBuf> {
    let dirs = if cfg!(target_os = "macos") {
        &["/tmp", "/private/tmp", "/private/var/folders"][..]
    } else {
        &["/tmp"]
    };
    dirs.iter().map(PathBuf::from).collect()
}

impl Engine {
    pub(super) async fn start_job(&mut self, who: &str, mut spec: JobSpec) {
        let Some(core) = self.core_of(who) else {
            return;
        };
        if let Work::File(f) = &spec.work {
            let f = f.clone();
            return self.start_file_job(who, spec, f);
        }
        let (cwd, roots) = (core.ground.cwd.clone(), core.ground.roots.clone());
        let busy = self.jobs.values().filter(|j| j.task.is_some()).count() >= MOST_TASKS;
        if spec.background && busy {
            let d = JobDone {
                text: format!("{MOST_TASKS} commands run in the background already."),
                status: "not started".to_owned(),
                ok: false,
                ms: 0,
                ..JobDone::default()
            };
            return self.finish(who, &spec, d).await;
        }
        let home = &self.core.opts.home;
        let (dir, own) = (
            session_dir(home, &self.core.session),
            session_dir(home, who),
        );
        let _ = std::fs::create_dir_all(&dir);
        self.count += 1;
        let job = self.count;
        let now = crate::store::now_ms();
        let mut log = dir.join(format!("output-{now}-{job}.txt"));
        // With nowhere to write to, a command fails that would have gone well.
        let aside = std::env::temp_dir();
        if let Err(e) = room_in(&dir) {
            if room_in(&aside).is_ok() {
                let name = format!("cheaphand-output-{}-{now}-{job}.txt", std::process::id());
                log = aside.join(name);
            }
            if no_room(&e) {
                self.no_room();
            }
        }
        let sandbox = self.c.sandbox.then(|| Sandbox {
            home: self.c.home.clone(),
            roots: [roots, vec![dir, own]].concat(),
            network: self.c.sandbox_network,
        });
        let (control, orders) = mpsc::unbounded_channel();
        let (input, mut vars) = match &mut spec.work {
            Work::Custom { input, vars } => (std::mem::take(input), std::mem::take(vars)),
            _ => Default::default(),
        };
        if matches!(spec.runner, Runner::Model) {
            // What a sub-agent sends for review is its own: it is a session too.
            let to = sends_of(&self.c.home, who);
            vars.push((SENDS.to_owned(), to.display().to_string()));
            // A sub-agent isn't told that what it looks for was said by whoever asked it.
            vars.push((LOOKS_FOR.to_owned(), self.core.session.clone()));
            let context = session_dir(&self.c.home, who).join("context.jsonl");
            vars.push((CONTEXT.to_owned(), context.display().to_string()));
            // What it writes with review-base's own program is marked as this session's.
            vars.push((SESSION.to_owned(), who.to_owned()));
        }
        let work = Job {
            command: match spec.runner {
                // Whatever program of that name there is, it is this one that is asked about.
                Runner::User { .. } if spec.command == DOCTOR => own_program(DOCTOR),
                _ => spec.command.clone(),
            },
            input,
            vars,
            cwd,
            env: self.env.clone(),
            log: log.clone(),
            home: self.c.home.clone(),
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

    /// Puts work on a file behind what there is.
    fn start_file_job(&mut self, who: &str, spec: JobSpec, call: FileCall) {
        // The sandbox is for commands, and this is none, so its limits are looked at here.
        let roots = self.c.sandbox.then(|| {
            let main = &self.core;
            let own = [&main.session, who].map(|id| session_dir(&main.opts.home, id));
            [main.ground.roots.clone(), own.to_vec(), temporary()].concat()
        });
        self.count += 1;
        let job = self.count;
        let (control, orders) = mpsc::unbounded_channel();
        let _ = self.files_work.send(FileJob {
            job,
            call,
            cwd: self.core.ground.cwd.clone(),
            limit: self.c.output_limit,
            roots,
            orders,
            inbox: self.inbox.clone(),
        });
        self.jobs.insert(
            job,
            Running {
                who: who.to_owned(),
                spec,
                from: Instant::now(),
                log: PathBuf::new(),
                control,
                task: None,
            },
        );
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

    /// Ends one command, by its name in the background or by the call that runs it.
    pub(super) async fn kill_task(&mut self, id: &str) {
        // One that waits until the files are copied never begins.
        let waits: Vec<_> = { self.held.extract_if(.., |h| h.1.call == id) }.collect();
        for (who, spec) in &waits {
            let d = JobDone {
                status: BY_USER.to_owned(),
                ..JobDone::default()
            };
            self.finish(who, spec, d).await;
        }
        let is = |j: &&Running| j.task.as_deref() == Some(id) || j.spec.call == id;
        let mut found = !waits.is_empty();
        for j in self.jobs.values().filter(is) {
            found = true;
            let _ = j.control.send(Control::Kill(BY_USER));
        }
        if !found {
            // It shows already, but the runtime hasn't had it run yet.
            let mut all =
                std::iter::once(&mut self.core).chain(self.subs.iter_mut().map(|s| &mut s.core));
            all.any(|c| c.stop_early(id));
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
                    ..JobDone::default()
                };
                self.finish(&j.who, &j.spec, d).await;
            }
        }
    }

    /// The user stopped the turn: everything ends but what is in the background.
    /// With `leave` the user's own commands go on.
    pub(super) async fn stop_all(&mut self, leave: bool) {
        self.stop_all_for(BY_USER, leave).await;
    }

    pub(super) async fn stop_all_for(&mut self, why: &'static str, leave: bool) {
        // The sub-agents' turns stop before their commands, so no result starts a new step.
        self.stop_subs(why);
        // Those in the background go on, with their commands.
        let subs: Vec<_> = self.subs.iter().map(|s| s.core.session.clone()).collect();
        let goes_on = |who: &String| subs.contains(who);
        for (who, spec) in std::mem::take(&mut self.held) {
            if goes_on(&who) {
                self.held.push((who, spec));
            } else if who == self.core.session {
                self.tell(Event::ToolEnd {
                    id: spec.call,
                    ok: false,
                    output: why.to_owned(),
                    ms: 0,
                });
            }
        }
        let stops = |j: &Running| {
            let own = leave && j.spec.runner != Runner::Model;
            j.task.is_none() && !goes_on(&j.who) && !own
        };
        self.stop_jobs(why, stops).await;
    }

    /// Ends the commands that the turn of `who` waits for.
    pub(super) async fn stop_jobs_of(&mut self, who: &str) {
        self.stop_jobs(BY_USER, |j| j.who == who && j.task.is_none())
            .await;
    }

    /// Ends whatever the session `who` left running.
    pub(super) fn drop_jobs(&mut self, who: &str) {
        // Letting go of its control ends a command.
        self.jobs.retain(|_, j| j.who != who);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn work_on_a_file_that_is_stopped_before_its_turn_is_answered() {
        let t = tempfile::tempdir().unwrap();
        let (inbox, mut news) = mpsc::unbounded_channel();
        let work = work_on_files();
        for (job, order) in [
            (1, Control::Kill(BY_USER)),
            // There is nothing in it that could go on by itself.
            (2, Control::Detach),
        ] {
            let args = json!({"path": format!("{job}"), "content": "x"});
            let (control, orders) = mpsc::unbounded_channel();
            control.send(order).unwrap();
            let _ = work.send(FileJob {
                job,
                call: FileCall::parse("write", &args, t.path(), t.path()).unwrap(),
                cwd: t.path().into(),
                limit: 100,
                roots: None,
                orders,
                inbox: inbox.clone(),
            });
            let Some(Inbox::News {
                job: of,
                news: News::Done(d),
            }) = news.recv().await
            else {
                panic!()
            };
            let done = job == 2;
            assert_eq!((of, d.ok), (job, done));
            assert_eq!(d.status, if done { "" } else { BY_USER });
            assert_eq!(t.path().join(format!("{job}")).exists(), done);
        }
    }

    #[test]
    fn the_sandbox_holds_for_tools_that_write_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(t.path(), root.join("out")).unwrap();
        let go = |tool: &str, path: &str| {
            let args = json!({"path": path, "content": "x"});
            let (_, orders) = mpsc::unbounded_channel();
            FileJob {
                job: 1,
                call: FileCall::parse(tool, &args, &root, t.path()).unwrap(),
                cwd: root.clone(),
                limit: 100,
                roots: Some(vec![root.clone()]),
                orders,
                inbox: mpsc::unbounded_channel().0,
            }
            .run()
        };
        assert!(go("write", "new/a").is_ok());
        assert!(go("read", "../p/new/a").is_ok());
        for path in ["../b", "~/b", "out/b", "new/../../b"] {
            let why = go("write", path).unwrap_err();
            assert!(
                why.ends_with("is outside what the sandbox lets you write to"),
                "{why}"
            );
        }
        assert!(!t.path().join("b").exists());
        assert!(go("read", "out/p/new/a").is_ok(), "reading is free");
    }
}
