//! Connections to several machines at once, each kept up by itself. The servers know nothing of
//! each other: a front end asks each for what is there, by the machine's name. The one that the
//! window runs on has none.

use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cheaphand_protocol::{Happened, RpcError, SessionEntry, SettingsView};
use cheaphand_text::one_line;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

use crate::asks::{Asker, Asking, Hush};
use crate::far::Asks;
use crate::{Client, Events, Host, NoServer, Own, Place, join_with, known};

/// How often a server may end within a minute before that is said.
const TRIES: usize = 3;
/// The pause before this machine's server is started again, and the shortest and the longest one
/// before another machine is tried again.
const PAUSE: Duration = Duration::from_secs(3);
const FIRST: Duration = Duration::from_secs(1);
const LONGEST: Duration = Duration::from_mins(1);

/// What only a person can do something about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Sign in, or say that it is the right machine.
    SignIn,
    /// Another name: nothing answers to this one, and nothing ever did.
    Name,
    /// cheaphand isn't there, or one that is too old.
    Program,
    /// The Copilot runtime isn't there.
    Runtime,
    /// Something else, which the text says.
    Other,
}

#[derive(Debug, Clone)]
pub enum News {
    /// What is known of it from the last time.
    Known(Vec<SessionEntry>),
    Joining,
    /// It is there, and this is the user's home directory on it.
    Up(String),
    /// Something to know about its server.
    Says(String),
    /// In a session of it.
    Happened(String, Happened),
    /// The wire is cut, and why, or is there again. Nothing is lost by that. With `true` the user
    /// has to sign in once more.
    Cut(Option<String>, bool),
    /// The server ended, or has forgotten this window. A new connection is made.
    Lost,
    /// It isn't there, and is tried again after a while.
    Away(String),
    /// It isn't tried again before somebody does something about it.
    Stuck(Need, String),
    /// What is being done there.
    Doing(String),
    /// `ssh` has a question.
    Asks(Asking),
}

/// Something about a machine.
#[derive(Debug, Clone)]
pub struct Told {
    pub machine: String,
    pub news: News,
}

/// What a person wants done with a machine that isn't there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    Again,
    /// Puts there what it needs.
    Mend,
}

#[derive(Debug, Default)]
struct Member {
    client: Option<Client>,
    wish: Option<(Wish, Option<Arc<Asker>>)>,
    /// What it lacked the last time.
    need: Option<Need>,
    asker: Option<Arc<Asker>>,
    task: Option<JoinHandle<()>>,
    knock: Arc<Notify>,
}

struct Inner {
    home: PathBuf,
    program: PathBuf,
    own: Option<Arc<dyn Own>>,
    log: Option<File>,
    /// What the connections run on. Whoever asks for one need not be on it.
    runtime: Handle,
    tell: mpsc::UnboundedSender<Told>,
    all: Mutex<HashMap<String, Member>>,
    /// The settings of this machine as they were read last.
    settings: Mutex<Option<SettingsView>>,
}

/// The connections. Copies share them.
#[derive(Clone)]
pub struct Fleet(Arc<Inner>);

fn whole<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The settings of this machine, through its own server.
struct Mine(Fleet);

impl Own for Mine {
    fn get(&self) -> Result<SettingsView, String> {
        let known = whole(&self.0.0.settings).clone();
        known.ok_or_else(|| "The settings of this machine aren't known yet.".to_owned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let mut known = whole(&self.0.0.settings);
        let all = known.iter_mut().flat_map(|v| &mut v.settings);
        for s in all.filter(|s| s.key == key) {
            value.clone_into(&mut s.value);
        }
        drop(known);
        drop(
            self.0
                .call("", "settings.set", json!({"key": key, "value": value})),
        );
        Ok(())
    }
}

impl Fleet {
    /// `home` is cheaphand's folder here, and `program` its program. Without `own` the settings of
    /// the window are asked of this machine's server.
    pub fn new(
        home: PathBuf,
        program: PathBuf,
        own: Option<Arc<dyn Own>>,
        log: Option<File>,
        runtime: Handle,
    ) -> (Self, mpsc::UnboundedReceiver<Told>) {
        let (tell, told) = mpsc::unbounded_channel();
        let inner = Inner {
            home,
            program,
            own,
            log,
            runtime,
            tell,
            all: Mutex::default(),
            settings: Mutex::default(),
        };
        (Self(Arc::new(inner)), told)
    }

    /// Keeps up a connection to `place` under this name, beginning with `first` if there is one.
    /// `asks` lets `ssh` ask the user at once.
    pub fn join(&self, name: &str, place: Place, first: Option<(Client, Events)>, asks: bool) {
        self.part(name, false);
        let old = known::read(&self.0.home, name);
        if !name.is_empty() && !old.is_empty() {
            self.tell(name, News::Known(old));
        }
        let mut m = Member::default();
        if asks {
            m.wish = Some((Wish::Again, self.asker(name)));
        }
        let knock = m.knock.clone();
        let task = keep(self.clone(), name.to_owned(), place, knock, first);
        let mut all = whole(&self.0.all);
        all.insert(name.to_owned(), m);
        let task = self.0.runtime.spawn(task);
        if let Some(m) = all.get_mut(name) {
            m.task = Some(task);
        }
    }

    /// Lets a machine go. With `forget` nothing of it stays here.
    pub fn part(&self, name: &str, forget: bool) {
        let gone = whole(&self.0.all).remove(name);
        if let Some(t) = gone.and_then(|m| m.task) {
            t.abort();
        }
        if forget {
            known::forget(&self.0.home, name);
        }
    }

    pub(crate) fn home(&self) -> &Path {
        &self.0.home
    }

    pub fn has(&self, name: &str) -> bool {
        whole(&self.0.all).contains_key(name)
    }

    pub fn names(&self) -> Vec<String> {
        whole(&self.0.all).keys().cloned().collect()
    }

    /// Tries a machine again now; `ssh` may ask the user.
    pub fn again(&self, name: &str) {
        self.wish(name, Wish::Again);
    }

    /// Puts there what it needs: this machine's own program, or the runtime.
    pub fn mend(&self, name: &str) {
        self.wish(name, Wish::Mend);
    }

    fn wish(&self, name: &str, w: Wish) {
        let asker = self.asker(name);
        let mut all = whole(&self.0.all);
        let Some(m) = all.get_mut(name) else { return };
        if let Some(c) = &m.client {
            m.asker.clone_from(&asker);
            c.knock(asker);
        } else {
            m.wish = Some((w, asker));
            m.knock.notify_one();
        }
    }

    /// Gives `ssh` the answer to a question, or none.
    pub fn answer(&self, id: u64, says: Option<Hush>) {
        for m in whole(&self.0.all).values() {
            if m.asker.as_ref().is_some_and(|a| a.answer(id, says.clone())) {
                return;
            }
        }
    }

    fn asker(&self, name: &str) -> Option<Arc<Asker>> {
        let (tell, name) = (self.0.tell.clone(), name.to_owned());
        let _on = self.0.runtime.enter();
        let asker = Asker::new(&self.0.program, move |a| {
            let machine = name.clone();
            let _ = tell.send(Told {
                machine,
                news: News::Asks(a),
            });
        });
        asker.ok().map(Arc::new)
    }

    fn tell(&self, name: &str, news: News) {
        let machine = name.to_owned();
        let _ = self.0.tell.send(Told { machine, news });
    }

    /// Changes what is known of a machine, unless it was let go.
    fn with<T>(&self, name: &str, f: impl FnOnce(&mut Member) -> T) -> Option<T> {
        whole(&self.0.all).get_mut(name).map(f)
    }

    /// The machine that a session was last begun on.
    pub fn last(&self) -> String {
        known::last(&self.0.home)
    }

    /// The connection to a machine, if there is one now.
    pub fn client(&self, name: &str) -> Option<Client> {
        self.with(name, |m| m.client.clone()).flatten()
    }

    /// Sends a request to a machine before it returns, so that requests keep their order. The
    /// answer comes with what is returned.
    pub fn call(
        &self,
        name: &str,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        let lists = method == "session.list" && params["cwd"] == "";
        let sets = name.is_empty() && method.starts_with("settings.");
        let begins = method == "session.open"
            && ["resume", "parent", "beside"]
                .iter()
                .all(|k| params[*k].as_str().unwrap_or_default().is_empty());
        if begins {
            known::keep_last(&self.0.home, name);
        }
        let answer = self.client(name).map(|c| c.call(method, params));
        let (me, name) = (self.clone(), name.to_owned());
        async move {
            let Some(answer) = answer else {
                let why = if name.is_empty() {
                    "The server is gone.".to_owned()
                } else {
                    format!("{name} is away. Nothing was done.")
                };
                return Err(RpcError {
                    code: RpcError::GONE,
                    message: why,
                });
            };
            let v = answer.await?;
            if lists && !name.is_empty() {
                known::keep(&me.0.home, &name, &v);
            } else if sets {
                *whole(&me.0.settings) = serde_json::from_value(v.clone()).ok();
            }
            Ok(v)
        }
    }

    /// Leaves all, once everything that was asked for is said.
    pub async fn end(&self) {
        let all = std::mem::take(&mut *whole(&self.0.all));
        let mut ends = Vec::new();
        for m in all.into_values() {
            if let Some(t) = m.task {
                t.abort();
            }
            if let Some(c) = m.client {
                ends.push(self.0.runtime.spawn(c.end()));
            }
        }
        for e in ends {
            let _ = e.await;
        }
    }

    fn own(&self) -> Arc<dyn Own> {
        match &self.0.own {
            Some(o) => o.clone(),
            None => Arc::new(Mine(self.clone())),
        }
    }
}

/// Keeps up the connection to one machine until it is let go.
async fn keep(
    f: Fleet,
    name: String,
    place: Place,
    knock: Arc<Notify>,
    mut first: Option<(Client, Events)>,
) {
    let far = !matches!(place, Place::Here { .. });
    let mut ends: Vec<Instant> = Vec::new();
    let mut pause = FIRST;
    let mut again = false;
    loop {
        let wish = f.with(&name, |m| m.wish.take()).flatten();
        let asker = wish.as_ref().and_then(|w| w.1.clone());
        f.with(&name, |m| m.asker.clone_from(&asker));
        let asks = asker.map_or(Asks::Nobody, Asks::Window);
        let need = f.with(&name, |m| m.need.take()).flatten();
        if let (Some((Wish::Mend, _)), Place::Host(h), Some(need)) = (&wish, &place, need)
            && let Err(why) = mend(&f, &name, h, need, &asks).await
        {
            f.with(&name, |m| m.need = Some(need));
            f.tell(&name, News::Stuck(need, why));
            knock.notified().await;
            continue;
        }
        f.tell(&name, News::Joining);
        let log = f.0.log.as_ref().and_then(|l| l.try_clone().ok());
        let own = far.then(|| f.own());
        let there = match first.take() {
            Some(l) => Ok(l),
            None => join_with(&place, own, &asks, log, again).await,
        };
        drop(asks);
        f.with(&name, |m| m.asker = None);
        match there {
            Ok((client, events)) => {
                pause = FIRST;
                again = true;
                run(&f, &name, client, events).await;
                f.tell(&name, News::Lost);
                ends.retain(|t| t.elapsed() < Duration::from_mins(1));
                ends.push(Instant::now());
                if ends.len() <= TRIES {
                    continue;
                }
                let why = if far {
                    format!(
                        "The server of {name} keeps ending. Run `cheaphand serve` there to see why."
                    )
                } else {
                    "The server keeps ending. Run `cheaphand serve` to see why.".to_owned()
                };
                f.tell(&name, News::Away(why));
                pause = LONGEST / 4;
            }
            Err(e) => {
                let mut why = e.to_string();
                let met = !far || known::met(&f.0.home, &name);
                let need = match e {
                    _ if !far => None,
                    NoServer::Door(_) | NoServer::Changed(_) => Some(Need::SignIn),
                    NoServer::NoProgram(_) | NoServer::Version { older: true, .. } => {
                        Some(Need::Program)
                    }
                    NoServer::NoRuntime(_) => Some(Need::Runtime),
                    // One that was there before is so again once there is a network.
                    NoServer::NoName(_) if !met => Some(Need::Name),
                    NoServer::Far(_) | NoServer::Version { .. } => Some(Need::Other),
                    _ => None,
                };
                if let Some(need) = need {
                    f.with(&name, |m| m.need = Some(need));
                    f.tell(&name, News::Stuck(need, why));
                    // Where it was well before, such as while cheaphand is put there anew, it may
                    // be so again without anybody here. Only a door isn't knocked at for nothing.
                    let waits = again && need != Need::SignIn;
                    tokio::select! {
                        () = sleep(pause), if waits => pause = (pause * 2).min(LONGEST),
                        () = knock.notified() => pause = FIRST,
                    }
                    continue;
                }
                if !met {
                    why.push_str(" It was never reached from here.");
                }
                f.tell(&name, News::Away(why));
            }
        }
        tokio::select! {
            () = sleep(if far { pause } else { PAUSE }) => {}
            () = knock.notified() => {}
        }
        pause = (pause * 2).min(LONGEST);
    }
}

/// Passes on what happens on a connection until it ends.
async fn run(f: &Fleet, name: &str, client: Client, mut events: Events) {
    let mut cut = client.cut();
    let far = client.far().map(|x| x.made.home.clone());
    let is_far = far.is_some();
    if is_far {
        known::meet(&f.0.home, name);
    }
    f.with(name, |m| m.client = Some(client.clone()));
    if name.is_empty() && f.0.own.is_none() && !is_far {
        // What sessions elsewhere take of them has to be there before those are.
        let _ = f.call("", "settings.get", json!({})).await;
    }
    f.tell(name, News::Up(far.unwrap_or_default()));
    if let Some(what) = client.says() {
        f.tell(name, News::Says(what.to_owned()));
    }
    let through = f.clone();
    tokio::spawn(async move { through.carry_through().await });
    loop {
        tokio::select! {
            biased;
            Ok(()) = cut.changed(), if is_far => {
                let why = cut.borrow_and_update().clone();
                f.tell(name, News::Cut(why, client.at_the_door()));
            }
            e = events.recv() => {
                let Some((session, h)) = e else { break };
                f.tell(name, News::Happened(session, h));
            }
        }
    }
    f.with(name, |m| m.client = None);
}

/// Puts on a machine what it lacks.
async fn mend(f: &Fleet, name: &str, h: &Host, need: Need, asks: &Asks) -> Result<(), String> {
    match need {
        Need::SignIn | Need::Name | Need::Other => return Ok(()),
        Need::Program => {
            f.tell(name, News::Doing(format!("Putting cheaphand on {name}")));
            return h.put_program(&f.0.program, asks).await;
        }
        Need::Runtime => {}
    }
    let doing = format!("Installing the Copilot runtime on {name}");
    f.tell(name, News::Doing(doing));
    let mut c = h.run_there("exec cheaphand setup", asks);
    c.stdin(Stdio::null());
    let ran = c.output().await;
    let ran = ran.map_err(|e| format!("ssh can't be started: {e}."))?;
    if ran.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    let last = said.lines().rev().find(|l| !l.trim().is_empty());
    let last = one_line(last.unwrap_or("ssh ended"));
    Err(format!("The runtime can't be installed on {name}: {last}"))
}
