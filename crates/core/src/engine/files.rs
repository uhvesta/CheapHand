//! The files' side of a session: copies before and after each turn, and going back to them.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cheaphand_protocol::{About, Command, Event, FileChange, Point};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};

use super::subs::Sub;
use super::{Engine, Inbox};
use crate::config::Config;
use crate::core::{Branched, Fx, START, save_own};
use crate::snapshot::{SnapError, TurnFiles, off_mark, read_mark};
use crate::spending::Ledger;
use crate::store::{
    Owed, SessionInfo, is_full, list_sessions, load_about, load_session, now_ms, save_about,
    save_session, session_dir,
};
use crate::text::first_line;
use crate::turns::{BACK, Back, Outcome, Task, Turn, Turns, work};

/// The longest that commands wait for the copy.
const PATIENCE: Duration = Duration::from_secs(30);

/// The longest that the end of a session waits for a copy.
const LAST_COPY: Duration = Duration::from_secs(3);

/// What a piece of work on the copies is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum What {
    /// Everything once, so that the first turn needn't wait for it.
    Warm,
    /// The files before the turn at `turn`, and after it.
    Before {
        turn: usize,
    },
    After {
        turn: usize,
    },
    /// What going back to `at` would do to the files.
    Plan {
        at: String,
    },
    Restore {
        at: String,
        talk: bool,
        to: String,
        seen: String,
        paths: Vec<String>,
    },
    Diff {
        turn: String,
        since: bool,
    },
    /// What a command of session `who` changed, for somebody who looks on.
    Seen {
        who: String,
    },
}

/// What the user was last shown about going back to `at`.
#[derive(Debug, Clone)]
struct Planned {
    at: String,
    to: String,
    seen: String,
    files: Vec<FileChange>,
}

pub(super) struct Files {
    root: PathBuf,
    /// Why there are no copies, or empty.
    off: String,
    /// Why some turns have none.
    missed: String,
    turns: Turns,
    /// The messages known when the last turn began.
    points: usize,
    queue: VecDeque<What>,
    now: Option<What>,
    /// Counts the pieces of work, to know the result of one that nobody waits for any more.
    work: u64,
    planned: Option<Planned>,
    /// The files as they were last looked at.
    seen: String,
    /// What a rewind did to the files, until its session is there.
    done: Option<TurnFiles>,
    /// A copy of the conversation that waits for those of the files, or it would go without the
    /// last turn's: up to which message, and whether it is for a rewind.
    branch: Option<(String, bool)>,
}

impl Files {
    pub fn new(c: &Config, root: &Path, turns: Turns) -> Self {
        let off = if !c.snapshots {
            "\"snapshots\" is off in the settings".to_owned()
        } else if root == c.user_home || root == Path::new("/") {
            "this folder is too much to keep copies of".to_owned()
        } else {
            read_mark(&off_mark(&c.home, root))
        };
        Self {
            root: root.to_owned(),
            off,
            missed: String::new(),
            turns,
            points: 0,
            queue: VecDeque::new(),
            now: None,
            work: 0,
            planned: None,
            seen: String::new(),
            done: None,
            branch: None,
        }
    }

    /// Whether the last turn's files are still being copied.
    fn unsettled(&self) -> bool {
        let of_turn = |w: &What| matches!(w, What::Before { .. } | What::After { .. });
        self.off.is_empty() && self.now.iter().chain(&self.queue).any(of_turn)
    }

    /// Whether commands have to wait for a copy of the files.
    pub fn holds(&self) -> bool {
        self.now
            .iter()
            .chain(&self.queue)
            .any(|w| matches!(w, What::Before { .. }))
    }

    pub fn waits_for(&self, turn: usize) -> bool {
        self.now
            .iter()
            .chain(&self.queue)
            .any(|w| *w == What::Before { turn })
    }

    pub fn rename(&mut self, ids: &[(String, String)]) {
        for (old, new) in ids {
            for t in self.turns.turns.iter_mut().filter(|t| t.event == *old) {
                t.event.clone_from(new);
            }
        }
    }

    /// The conversation went in anew. The message of a turn that has no name yet is still to come.
    pub fn recount(&mut self, points: usize) {
        let unnamed = |t: &Turn| t.event.is_empty();
        if self.turns.turns.last().is_some_and(unnamed) {
            self.points = points;
        }
    }

    /// The task for a piece of work, or nothing when there is nothing to do.
    fn task(&self, w: &What) -> Option<Task> {
        let t = &self.turns;
        Some(match w {
            What::Warm | What::Before { .. } => Task::Take {
                since: String::new(),
            },
            What::Seen { .. } => Task::Take {
                since: Some(self.seen.clone()).filter(|s| !s.is_empty())?,
            },
            What::After { turn } => Task::Take {
                since: t.turns[*turn].before.tree.clone(),
            },
            What::Plan { at } => Task::Plan {
                turns: Some(t.taken_back(at)).filter(|l| !l.is_empty())?,
            },
            What::Restore {
                to, seen, paths, ..
            } => Task::Restore {
                to: to.clone(),
                seen: seen.clone(),
                paths: paths.clone(),
            },
            What::Diff { turn, since: true } => {
                let (a, b) = t.since(turn)?;
                // Of the whole session only what it changed itself counts.
                let of = if turn.is_empty() {
                    Some(t.touched()).filter(|of| !of.is_empty())?
                } else {
                    Vec::new()
                };
                Task::Diff { a, b, of }
            }
            What::Diff { turn, .. } => {
                let t = &t.turns[t.find(turn)?];
                if t.before.tree.is_empty() || t.after.tree.is_empty() {
                    return None;
                }
                Task::Diff {
                    a: t.before.tree.clone(),
                    b: t.after.tree.clone(),
                    of: Vec::new(),
                }
            }
        })
    }
}

impl Engine {
    /// Waits for work on the copies that shouldn't be left half done: the copy after the last
    /// turn, for a while, and a rewind of files until it is through.
    pub(super) async fn finish_files(&mut self, inbox: &mut mpsc::UnboundedReceiver<Inbox>) {
        let until = Instant::now() + LAST_COPY;
        loop {
            let news = match self.files.now {
                Some(What::Restore { .. }) => inbox.recv().await,
                Some(What::Before { .. } | What::After { .. }) => {
                    timeout_at(until, inbox.recv()).await.ok().flatten()
                }
                _ => return,
            };
            match news {
                Some(Inbox::Copied { work, result }) => self.copied(work, result).await,
                Some(_) => {}
                None => return,
            }
        }
    }

    pub(super) fn save_turns(&self) {
        self.files
            .turns
            .save(&self.core.opts.home, &self.core.session);
    }

    pub(super) fn begin_files(&mut self) {
        if !self.files.off.is_empty() {
            return;
        }
        self.copy(What::Warm);
        // A turn that was cut off has no copy of its files yet.
        let last = self.files.turns.turns.len().checked_sub(1);
        if let Some(turn) = last
            && let Some(t) = self
                .files
                .turns
                .turns
                .get_mut(turn)
                .filter(|t| !t.before.tree.is_empty() && t.after.tree.is_empty())
        {
            t.loose = true;
            self.copy(What::After { turn });
        }
    }

    /// Begins a turn: its files are copied while the model starts to think.
    pub(super) fn begin_turn(&mut self) {
        self.full = self.full && is_full(&self.c.home);
        self.files.planned = None;
        self.files.turns.back = None;
        self.files.points = self.core.points.len();
        self.files.turns.turns.push(Turn::default());
        if self.files.off.is_empty() {
            let turn = self.files.turns.turns.len() - 1;
            self.copy(What::Before { turn });
            let inbox = self.inbox.clone();
            tokio::spawn(async move {
                tokio::time::sleep(PATIENCE).await;
                let _ = inbox.send(Inbox::Late { turn });
            });
        }
    }

    pub(super) fn end_turn(&mut self) {
        self.name_turn();
        match self.files.turns.turns.len() {
            0 => {}
            n if self.files.off.is_empty() => self.copy(What::After { turn: n - 1 }),
            _ => self.save_turns(),
        }
    }

    /// Gives the turn the id of the message that began it, once the runtime has told.
    pub(super) fn name_turn(&mut self) {
        let Some(point) = self.core.points.get(self.files.points) else {
            return;
        };
        let Some(t) = self
            .files
            .turns
            .turns
            .last_mut()
            .filter(|t| t.event.is_empty() && t.after.tree.is_empty())
        else {
            return;
        };
        t.event.clone_from(&point.id);
        if !t.before.tree.is_empty() {
            self.save_turns();
        }
    }

    /// The same, unless it waits to be done already or can't be.
    pub(super) fn look_at(&mut self, w: What) {
        if self.files.off.is_empty() && !self.files.queue.contains(&w) {
            self.copy(w);
        }
    }

    fn copy(&mut self, w: What) {
        self.files.queue.push_back(w);
        self.next_copy();
    }

    /// Starts the next piece of work on copies, if none runs. They are done one after the other.
    fn next_copy(&mut self) {
        while self.files.now.is_none()
            && let Some(w) = self.files.queue.pop_front()
        {
            if let What::After { turn } = w
                && self.files.turns.turns[turn].before.tree.is_empty()
            {
                continue;
            }
            let why = match (self.files.off.as_str(), self.files.missed.as_str()) {
                ("", "") => "there are no copies of the files from then".to_owned(),
                ("", why) => format!("the files from then couldn't be copied: {why}"),
                (off, _) => off.to_owned(),
            };
            let Some(task) = self.files.task(&w).filter(|_| self.files.off.is_empty()) else {
                self.not_copied(&w, &why);
                continue;
            };
            self.files.now = Some(w);
            self.files.work += 1;
            let n = self.files.work;
            let (home, root, inbox) = (
                self.c.home.clone(),
                self.files.root.clone(),
                self.inbox.clone(),
            );
            tokio::spawn(async move {
                let result = work(home, root, task).await;
                let _ = inbox.send(Inbox::Copied { work: n, result });
            });
        }
    }

    /// Starts what waited for the copy.
    pub(super) async fn let_go(&mut self) {
        if self.files.holds() {
            return;
        }
        for (who, spec) in std::mem::take(&mut self.held) {
            Box::pin(self.start_job(&who, spec)).await;
        }
        if !self.files.unsettled()
            && let Some((at, rewind)) = self.files.branch.take()
        {
            Box::pin(self.branch(&at, rewind)).await;
        }
    }

    pub(super) async fn copied(&mut self, work: u64, r: Result<Outcome, SnapError>) {
        let Some(w) = self.files.now.take_if(|_| self.files.work == work) else {
            return;
        };
        match r {
            Ok(o) => self.use_copy(w, o).await,
            Err(e) => {
                if e == SnapError::Full {
                    self.no_room();
                }
                match w {
                    // Another turn may have better luck.
                    What::Warm | What::Before { .. } if e == SnapError::Full => {
                        self.files.missed = e.to_string();
                    }
                    What::Warm | What::Before { .. } => {
                        self.no_copies(&e.to_string(), matches!(e, SnapError::TooMuch(..)));
                    }
                    _ => {
                        if matches!(w, What::After { .. }) {
                            self.files.missed = e.to_string();
                        }
                        self.not_copied(&w, &e.to_string());
                    }
                }
            }
        }
        self.next_copy();
        self.let_go().await;
    }

    async fn use_copy(&mut self, w: What, o: Outcome) {
        if let Outcome::Took { now, .. } = &o {
            self.files.seen.clone_from(&now.tree);
        }
        match (w, o) {
            (What::Warm, _) => {
                let _ = std::fs::remove_file(off_mark(&self.c.home, &self.files.root));
            }
            (What::Seen { who }, Outcome::Took { files, .. }) if !files.is_empty() => {
                let root = self.files.root.display().to_string();
                self.show(&who, Event::Wrote { root, files });
            }
            (What::Before { turn }, Outcome::Took { now, .. }) => {
                self.files.turns.turns[turn].before = now;
                // Kept at once, for a turn that is cut off.
                self.save_turns();
            }
            (What::After { turn }, Outcome::Took { now, files }) => {
                let name = self.files.turns.name(turn);
                let t = &mut self.files.turns.turns[turn];
                t.after = now;
                t.files.clone_from(&files);
                self.core.known_files.insert(name.clone(), files.clone());
                // While a session is read back, its turns show their files in their place.
                if self.core.ready && !files.is_empty() {
                    self.tell(Event::Changed { turn: name, files });
                }
                self.save_turns();
            }
            (What::Plan { at }, Outcome::Planned { now, files, left }) => {
                self.files.planned = Some(Planned {
                    at: at.clone(),
                    to: self.files.turns.target(&at),
                    seen: now.tree,
                    files: files.clone(),
                });
                self.tell(Event::Plan {
                    at,
                    files,
                    left,
                    why: String::new(),
                });
            }
            (What::Diff { turn, since }, Outcome::Diffed(text)) => {
                self.tell(Event::Diff { turn, since, text });
            }
            (
                What::Restore { at, talk, .. },
                Outcome::Restored {
                    files,
                    count,
                    failed,
                },
            ) => {
                self.files.planned = None;
                self.tell(Event::Note {
                    text: format!(
                        "{count} file{} put back.",
                        if count == 1 { " was" } else { "s were" }
                    ),
                });
                if !failed.is_empty() {
                    self.tell(Event::error(format!(
                        "These can't be put back: {}",
                        failed.join(", ")
                    )));
                }
                if talk {
                    return self.go_back(&at, Some(files)).await;
                }
                // In this session it is a step like a turn, which can be taken back too.
                self.files.turns.turns.push(Turn {
                    before: files.before.clone(),
                    after: files.after.clone(),
                    ..Turn::default()
                });
                self.files.turns.back = (at != BACK).then(|| Back {
                    session: String::new(),
                    files: Some(files),
                });
                self.save_turns();
            }
            _ => {}
        }
    }

    fn not_copied(&mut self, w: &What, why: &str) {
        match w {
            What::Warm | What::Before { .. } | What::After { .. } | What::Seen { .. } => {}
            What::Plan { at } => {
                self.files.planned = None;
                self.tell(Event::Plan {
                    at: at.clone(),
                    files: Vec::new(),
                    left: Vec::new(),
                    why: why.to_owned(),
                });
            }
            What::Diff { turn, since } => self.tell(Event::Diff {
                turn: turn.clone(),
                since: *since,
                text: format!("The changes can't be shown: {why}."),
            }),
            What::Restore { .. } => {
                self.files.planned = None;
                self.tell(Event::error(format!("The files are as they were: {why}.")));
            }
        }
    }

    /// From now on without copies, and if it `lasts` also in later sessions of this project.
    pub(super) fn no_copies(&mut self, why: &str, lasts: bool) {
        self.files
            .queue
            .retain(|w| !matches!(w, What::Before { .. }));
        self.files.now = self
            .files
            .now
            .take()
            .filter(|w| !matches!(w, What::Before { .. }));
        if self.files.off.is_empty() {
            why.clone_into(&mut self.files.off);
            if lasts {
                let mark = off_mark(&self.c.home, &self.files.root);
                let known = mark.exists();
                let _ = std::fs::write(mark, format!("{why}\n"));
                if !known {
                    let text = format!(
                        "/undo and /rewind can't put files back in this project: {why}. Files that Git ignores don't count."
                    );
                    self.tell(Event::Note { text });
                }
            }
        }
    }

    /// Leaves this session for one that ends before the message `at`, or for the one that was left
    /// at the last rewind. `files` is what was done to the files on the way.
    async fn go_back(&mut self, at: &str, files: Option<TurnFiles>) {
        if at == BACK {
            let back = self.files.turns.back.as_ref();
            if let Some(to) = back.map(|b| b.session.clone()).filter(|to| !to.is_empty()) {
                // Both were one until then, and what this one used since then stays used.
                self.core.ledger.save(&self.core.opts.home, &to);
                self.origin.undone = true;
                self.save();
                // Unless somebody went on there all the same.
                let was = load_session(&self.core.opts.home, &to);
                if was.is_some_and(|s| s.used <= self.created) {
                    self.hand_over(&to);
                }
                self.tell(Event::Moved {
                    to,
                    how: BACK.to_owned(),
                    text: String::new(),
                });
            }
            return;
        }
        self.files.done = files;
        self.branch(at, true).await;
    }

    /// Asks the runtime for a copy of the conversation up to the message `at`, or all of it.
    async fn branch(&mut self, at: &str, rewind: bool) {
        if self.files.unsettled() {
            self.files.branch = Some((at.to_owned(), rewind));
            return;
        }
        let title = if rewind {
            self.core.title.clone()
        } else {
            let taken: Vec<_> = list_sessions(&self.core.opts.home)
                .into_iter()
                .map(|s| s.title)
                .collect();
            free_title(&self.core.title, &taken)
        };
        let mut fx = Fx::default();
        self.core.branch(at, &title, rewind, &mut fx);
        for c in fx.calls {
            let main = self.core.session.clone();
            self.call(&main, c).await;
        }
    }

    /// What its owner keeps about the session, its reviews and the comments on them are those of the
    /// one that goes on in its place.
    fn hand_over(&self, to: &str) {
        let home = &self.core.opts.home;
        let about = About {
            unread: 0,
            turns: 0,
            ..load_about(home, &self.core.session)
        };
        if !about.is_empty() {
            let _ = save_about(home, to, &about);
        }
        let (from, to) = (session_dir(home, &self.core.session), session_dir(home, to));
        let _ = std::fs::copy(from.join("notes.json"), to.join("notes.json"));
        let (from, to) = (from.join("reviews"), to.join("reviews"));
        for f in std::fs::read_dir(from).into_iter().flatten().flatten() {
            let _ = std::fs::create_dir_all(&to);
            let _ = std::fs::copy(f.path(), to.join(f.file_name()));
        }
    }

    /// The instructions for this session hold for a copy of it as well.
    fn instruct_too(&self, to: &str) {
        let home = &self.core.opts.home;
        let prompt = load_about(home, &self.core.session).prompt;
        if !prompt.is_none() {
            let about = About {
                prompt,
                ..load_about(home, to)
            };
            let _ = save_about(home, to, &about);
        }
    }

    /// The copy is made: it gets what cheaphand knows of the conversation.
    pub(super) fn branched(&mut self, b: Branched) {
        let core = &self.core;
        let at = core
            .all_points()
            .iter()
            .find(|p| p.id == b.at)
            .map(|p| first_line(&p.text, 60))
            .unwrap_or_default();
        let using = core.own_model();
        let info = SessionInfo {
            id: b.id.clone(),
            cwd: core.ground.cwd.clone(),
            about: core.ground.about.clone().unwrap_or_default(),
            title: b.title,
            model: using.model,
            effort: using.effort,
            mode: core.mode,
            permissions: Some(core.permissions),
            rules: core.own_rules(),
            goal: String::new(),
            used: now_ms(),
            created: now_ms(),
            named: !b.rewind || core.named,
            hears: String::new(),
            came: core.came.clone(),
            agent: self.agent.clone(),
            profile: core.profile_name().to_owned(),
            origin: self.origin.copied(&core.session, b.rewind, at),
            owed: Owed {
                notices: if b.at.is_empty() {
                    core.parts_owed()
                } else {
                    Vec::new()
                },
                ..Owed::default()
            },
            // A turn that runs goes on there, and isn't one to be tried again here.
            unfinished: Some(b.at.is_empty() && !core.busy && core.is_unfinished()),
            damaged: None,
        };
        let _ = save_session(&core.opts.home, &info);
        // What is put aside goes along: the copy may outlive this one.
        let pills = |id: &str| session_dir(&core.opts.home, id).join("pills");
        let (from, to) = (pills(&core.session), pills(&b.id));
        for f in std::fs::read_dir(from).into_iter().flatten().flatten() {
            // What this one still has to put in place is no beginning for the other.
            if f.file_name() == START {
                continue;
            }
            let _ = std::fs::create_dir_all(&to);
            let _ = std::fs::copy(f.path(), to.join(f.file_name()));
        }
        let pastes = |id: &str| session_dir(&core.opts.home, id).join("pastes");
        let (from, into) = (pastes(&core.session), pastes(&b.id));
        for f in std::fs::read_dir(from).into_iter().flatten().flatten() {
            let _ = std::fs::create_dir_all(&into);
            let _ = std::fs::copy(f.path(), into.join(f.file_name()));
        }
        let intent = |id: &str| session_dir(&core.opts.home, id).join("intent.json");
        let _ = std::fs::copy(intent(&core.session), intent(&b.id));
        if b.rewind {
            self.hand_over(&b.id);
        } else {
            self.instruct_too(&b.id);
        }
        if let Some(start) = &b.start {
            let _ = std::fs::create_dir_all(&to);
            let start = serde_json::json!(start).to_string();
            let _ = crate::config::write_whole(&to.join(START), &start);
        }
        // What the turns took that are taken back was used all the same. A fork begins at zero.
        let ledger = if b.rewind {
            core.ledger.clone()
        } else {
            Ledger::default()
        };
        ledger.save(&core.opts.home, &b.id);
        let turns = self.files.turns.until(&b.at);
        let before = |after: &str| {
            b.at.is_empty() || after.is_empty() || turns.iter().any(|t| t.event == after)
        };
        let own = core.own.iter().filter(|o| before(&o.after));
        let own: Vec<_> = own.cloned().collect();
        if !own.is_empty() {
            save_own(&core.opts.home, &b.id, &own);
        }
        let back = b.rewind.then(|| Back {
            session: core.session.clone(),
            files: self.files.done.take(),
        });
        Turns { turns, back }.save(&core.opts.home, &b.id);
    }

    /// The commands that look at or change where the session stands.
    pub(super) async fn travel(&mut self, c: Command) {
        match c {
            Command::Points => {
                let t = &self.files.turns;
                let files = |id: &str| {
                    t.find(id)
                        .map(|i| t.turns[i].files.clone())
                        .unwrap_or_default()
                };
                let list = self
                    .core
                    .all_points()
                    .iter()
                    .map(|p| Point {
                        files: files(&p.id),
                        ..p.clone()
                    })
                    .collect();
                return self.tell(Event::Points {
                    list,
                    back: t.back_kind().to_owned(),
                    why: [&self.files.off, &self.files.missed]
                        .into_iter()
                        .find(|w| !w.is_empty())
                        .cloned()
                        .unwrap_or_default(),
                });
            }
            Command::Diff { turn, since } => return self.copy(What::Diff { turn, since }),
            _ => {}
        }
        // A copy takes nothing away from the one that it is made of, which goes on.
        let copies = matches!(c, Command::Fork { .. });
        let why = if copies && self.core.compacting {
            "The conversation is being summarized. Try again in a moment."
        } else if copies {
            ""
        } else if self.core.busy {
            "The model is working. Stop it first, with Esc."
        } else if self.subs.iter().any(Sub::works) {
            "An agent still works on something that was handed off here. Stop it first, or wait until it is done."
        } else {
            ""
        };
        if !why.is_empty() {
            let text = why.to_owned();
            return self.tell(Event::Note { text });
        }
        if !self.core.ready {
            return self.tell(Event::Note {
                text: "The session isn't open yet. Try again in a moment.".to_owned(),
            });
        }
        let known = match &c {
            Command::Fork { at } => at.is_empty() || self.core.has_point(at),
            Command::Plan { at } | Command::Rewind { at, .. } => {
                (at == BACK && self.files.turns.back.is_some()) || self.core.has_point(at)
            }
            _ => true,
        };
        if !known {
            return self.tell(Event::error(
                "There is no such message to go back to.".to_owned(),
            ));
        }
        match c {
            Command::Fork { at } => self.branch(&at, false).await,
            Command::Plan { at } => self.copy(What::Plan { at }),
            Command::Rewind {
                at,
                talk,
                files: false,
                ..
            } if talk => self.go_back(&at, None).await,
            Command::Rewind {
                at,
                talk,
                files: true,
                mine,
            } => {
                let Some(p) = self.files.planned.clone().filter(|p| p.at == at) else {
                    return self.tell(Event::error(
                        "Look first at what would change in the files.".to_owned(),
                    ));
                };
                let paths: Vec<_> = p
                    .files
                    .into_iter()
                    .filter(|f| mine || !f.mine)
                    .map(|f| f.path)
                    .collect();
                if !paths.is_empty() {
                    self.copy(What::Restore {
                        at,
                        talk,
                        to: p.to,
                        seen: p.seen,
                        paths,
                    });
                } else if talk {
                    self.go_back(&at, None).await;
                } else {
                    self.tell(Event::Note {
                        text: "There is nothing to put back.".to_owned(),
                    });
                }
            }
            _ => {}
        }
    }
}

/// `TITLE (fork)`, with a number when there is one already.
fn free_title(title: &str, taken: &[String]) -> String {
    let base = title.split(" (fork").next().unwrap_or(title);
    let names = std::iter::once(format!("{base} (fork)"))
        .chain((2..).map(|n| format!("{base} (fork {n})")));
    names
        .into_iter()
        .find(|n| !taken.contains(n))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_gets_a_title_of_its_own() {
        assert_eq!(free_title("T", &[]), "T (fork)");
        assert_eq!(free_title("T (fork)", &["T (fork)".into()]), "T (fork 2)");
        assert_eq!(
            free_title("T", &["T (fork)".into(), "T (fork 2)".into()]),
            "T (fork 3)"
        );
    }
}
