//! The Copilot runtimes at work. A process of it takes ten times what a session in it does, so one
//! does for many sessions, and ends some time after the last of them has left it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use copilot_sdk::Client;
use tokio::sync::{Notify, OnceCell, watch};
use tokio::time::{sleep, timeout};

use crate::config::Env;
use crate::engine::give_back_soon;
use crate::models::Models;
use crate::runtime::{Runtime, RuntimeError};
use crate::serving::Shared;
use crate::store::open_log;

/// Most sessions on one runtime, with their sub-agents. What it takes by itself is little for so
/// many, and if it ends no more are hurt.
const MOST: usize = 16;
/// It keeps a little of each session that it had, so it takes no more after so many.
const WORN: usize = 1000;
/// How often a session was at work on one that ended by itself, until it gets one of its own.
const ALONE: u8 = 2;
/// How long all of them may take to end.
const GOODBYE: Duration = Duration::from_secs(8);
/// How long it may take until it is known that one ended.
const HEARD: Duration = Duration::from_secs(3);

/// What a terminal, or what runs in it, says of itself to the programs in it. Sessions from two
/// terminals can share a runtime though these differ, since it has no use for them. What it starts
/// may have, see [`of_terminal`].
const TERMINAL: [&str; 34] = [
    "_",
    "COLORTERM",
    "COLUMNS",
    "GPG_TTY",
    "INSIDE_EMACS",
    "LINES",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "NVIM",
    "OLDPWD",
    "P9K_TTY",
    "PWD",
    "SECURITYSESSIONID",
    "SHELL_SESSION_ID",
    "SHLVL",
    "SSH_CLIENT",
    "SSH_CONNECTION",
    "SSH_TTY",
    "STARSHIP_SESSION_KEY",
    "STY",
    "TERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "TERMINFO",
    "TMUX",
    "TMUX_PANE",
    "VTE_VERSION",
    "WINDOW",
    "WINDOWID",
    "WINDOWPATH",
    "WT_SESSION",
    "_P9K_SSH_TTY",
    "_P9K_TTY",
];
const TERMINALS: [&str; 12] = [
    "ALACRITTY_",
    "ATUIN_",
    "CMUX_",
    "GHOSTTY_",
    "GNOME_TERMINAL_",
    "ITERM_",
    "KITTY_",
    "KONSOLE_",
    "MCFLY_",
    "WARP_",
    "WEZTERM_",
    "ZELLIJ",
];

/// Whether this variable is about the terminal, and says nothing to the runtime itself.
pub(crate) fn of_terminal(name: &str) -> bool {
    TERMINAL.contains(&name) || TERMINALS.iter().any(|t| name.starts_with(t))
}

/// What has to be the same for two sessions to share a runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kind {
    program: PathBuf,
    env: Env,
    signs_in: bool,
    /// When the program was installed, and when the GitHub CLI's sign-in was changed last: a new
    /// session is to have the new one.
    since: [Option<SystemTime>; 2],
}

impl Kind {
    fn of(n: &Needs) -> Self {
        let mut env = n.env.clone();
        if !n.whole {
            env.retain(|k, _| !of_terminal(k));
        }
        Self {
            since: [changed(&n.program), gh_changed(&env, n.signs_in)],
            program: n.program.clone(),
            signs_in: n.signs_in,
            env: env.shared(),
        }
    }
}

fn changed(p: &Path) -> Option<SystemTime> {
    p.metadata().and_then(|m| m.modified()).ok()
}

/// When the GitHub CLI's sign-in was changed last, where the runtime takes it.
pub(crate) fn gh_changed(env: &Env, signs_in: bool) -> Option<SystemTime> {
    let dir = |name: &str| env.get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let gh = dir("GH_CONFIG_DIR")
        .or_else(|| Some(dir("XDG_CONFIG_HOME")?.join("gh")))
        .or_else(|| Some(dir("HOME")?.join(".config/gh")));
    changed(&gh.filter(|_| signs_in)?.join("hosts.yml"))
}

/// What a session needs of the runtime that it is on.
#[derive(Debug, Clone)]
pub(crate) struct Needs {
    pub program: PathBuf,
    /// Cheaphand's folder, for the log.
    pub home: PathBuf,
    pub env: Env,
    pub signs_in: bool,
    /// The runtime starts programs for it that get the environment as the runtime has it.
    pub whole: bool,
}

struct One {
    kind: Kind,
    client: OnceCell<Client>,
    /// How many sessions are on it, and how many ever were.
    on: watch::Sender<usize>,
    had: Mutex<usize>,
    /// How often the sessions on it were hurt before, up to [`ALONE`].
    hurt: u8,
    /// It takes no more.
    full: watch::Sender<bool>,
    /// It ended, or is about to; and nothing is left of it.
    over: watch::Sender<bool>,
    gone: watch::Sender<bool>,
    ends: Notify,
}

impl One {
    fn new(kind: Kind, hurt: u8) -> Self {
        Self {
            kind,
            hurt,
            client: OnceCell::new(),
            on: watch::channel(0).0,
            had: Mutex::new(0),
            full: watch::channel(false).0,
            over: watch::channel(false).0,
            gone: watch::channel(false).0,
            ends: Notify::new(),
        }
    }

    fn takes(&self, kind: &Kind, hurt: u8) -> bool {
        let is = |w: &watch::Sender<bool>| *w.borrow();
        self.kind == *kind
            && self.hurt == hurt
            && hurt < ALONE
            && !is(&self.full)
            && !is(&self.over)
            && *self.on.borrow() < MOST
    }
}

/// Counts for one session on it.
struct Hold(Arc<One>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.on.send_modify(|n| *n -= 1);
    }
}

#[derive(Default)]
struct All {
    list: Vec<Arc<One>>,
    /// Sessions that were at work when a runtime ended, and how often. It may have been for one of
    /// them, so they are on others among themselves, and the next time each is on one of its own.
    hurt: HashMap<String, u8>,
}

/// The runtimes that sessions share. Copies are the same ones. By itself each ends with the last
/// session on it.
#[derive(Clone, Default)]
pub struct Runtimes {
    all: Arc<Mutex<All>>,
    stays: Duration,
    /// The MCP servers that sessions on them share.
    pub(crate) shared: Shared,
    /// The models of the accounts that they work for.
    pub(crate) models: Models,
}

impl std::fmt::Debug for Runtimes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Runtimes")
    }
}

/// A session's place on a runtime, for as long as it is there.
pub(crate) struct Lease {
    pub client: Client,
    hold: Hold,
    stays: Duration,
}

impl Runtimes {
    /// Each stays so long without a session.
    pub fn staying(stays: Duration) -> Self {
        Self {
            stays,
            ..Self::default()
        }
    }

    fn lock(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// They are there for more than one session.
    pub(crate) fn stay(&self) -> bool {
        !self.stays.is_zero()
    }

    /// A place for the session `id`, on a runtime that is there or on a new one.
    pub(crate) async fn place(&self, id: &str, n: &Needs) -> Result<Lease, RuntimeError> {
        let kind = Kind::of(n);
        let hold = {
            let mut all = self.lock();
            // One that couldn't be started is nobody's.
            all.list
                .retain(|o| o.client.initialized() || *o.on.borrow() > 0);
            let hurt = all.hurt.get(id).copied().unwrap_or_default();
            // Where most are, so that others come to their end.
            let fits = all.list.iter().filter(|o| o.takes(&kind, hurt));
            let one = match fits.max_by_key(|o| *o.on.borrow()) {
                Some(o) => o.clone(),
                None => {
                    let o = Arc::new(One::new(kind, hurt));
                    all.list.push(o.clone());
                    o
                }
            };
            one.on.send_modify(|n| *n += 1);
            let mut had = one.had.lock().unwrap_or_else(PoisonError::into_inner);
            *had += 1;
            if *had >= WORN {
                one.full.send_replace(true);
            }
            drop(had);
            Hold(one)
        };
        let one = hold.0.clone();
        let start = async || {
            let log = open_log(&n.home, "runtime").ok();
            let r = Runtime::start(&n.program, &one.kind.env, log, n.signs_in).await?;
            let client = r.client.clone();
            tokio::spawn(self.clone().keep(one.clone(), r));
            Ok(client)
        };
        let client = one.client.get_or_try_init(start).await?.clone();
        Ok(Lease {
            client,
            hold,
            stays: self.stays,
        })
    }

    /// Looks after one until its end.
    async fn keep(self, one: Arc<One>, mut runtime: Runtime) {
        let mut on = one.on.subscribe();
        loop {
            let nobody = *on.borrow_and_update() == 0;
            // One that takes nobody has nobody to stay for, and those that were hurt are on others once
            // they have rested.
            let takes = one.hurt == 0 && !*one.full.borrow();
            let stays = if takes { self.stays } else { Duration::ZERO };
            tokio::select! {
                () = runtime.ended() => break,
                () = one.ends.notified() => break,
                _ = on.changed() => {}
                () = sleep(stays), if nobody => {
                    // Under the lock nobody comes meanwhile.
                    let _all = self.lock();
                    if *one.on.borrow() == 0 {
                        one.over.send_replace(true);
                        break;
                    }
                }
            }
        }
        one.over.send_replace(true);
        self.lock().list.retain(|o| !Arc::ptr_eq(o, &one));
        runtime.stop().await;
        one.gone.send_replace(true);
        give_back_soon();
    }

    /// This session was at work on one that ended by itself.
    pub(crate) fn hurt(&self, id: &str) {
        let mut all = self.lock();
        let n = all.hurt.entry(id.to_owned()).or_default();
        *n = (*n + 1).min(ALONE);
    }

    /// It did what it had to since.
    pub(crate) fn healed(&self, id: &str) {
        self.lock().hurt.remove(id);
    }

    /// Ends all of them, once they have written what they have to.
    pub async fn end(&self) {
        let all: Vec<_> = self.lock().list.clone();
        for o in &all {
            o.ends.notify_one();
        }
        let gone = async {
            for o in all.iter().filter(|o| o.client.initialized()) {
                let _ = o.gone.subscribe().wait_for(|g| *g).await;
            }
        };
        let _ = timeout(GOODBYE, gone).await;
    }
}

/// The end of a runtime, which takes a moment to be known after what it was asked is lost.
pub(crate) struct End(watch::Receiver<bool>);

impl End {
    pub async fn comes(mut self) -> bool {
        timeout(HEARD, self.0.wait_for(|o| *o)).await.is_ok()
    }
}

impl Lease {
    pub fn end(&self) -> End {
        End(self.hold.0.over.subscribe())
    }

    /// Waits for the runtime to end by itself.
    pub async fn ended(&self) {
        let _ = self.hold.0.over.subscribe().wait_for(|o| *o).await;
    }

    pub fn is_over(&self) -> bool {
        *self.hold.0.over.borrow()
    }

    /// Whether no other session was on it.
    pub fn is_alone(&self) -> bool {
        self.hold.0.hurt == ALONE
    }

    /// It didn't let go of a session, so that one can't be opened on it again.
    pub fn is_stuck(&self) {
        self.hold.0.full.send_replace(true);
    }

    /// Leaves it. Where it doesn't stay for others, this waits for its end.
    pub async fn leave(self) {
        let one = self.hold.0.clone();
        drop((self.client, self.hold));
        if self.stays.is_zero() && *one.on.borrow() == 0 {
            let _ = timeout(GOODBYE, one.gone.subscribe().wait_for(|g| *g)).await;
        }
    }
}
