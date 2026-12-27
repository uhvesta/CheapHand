//! The middle of the server: one task that owns every connection and every open session.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::iter::{from_fn, once};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cheaphand_core::{
    Agent, CantStart, Config, Env, Errand, HANDED, Runtimes, ServersOff, Start, Want, Word,
    copy_foreign, delete_sessions, drop_empty_space, find_runtime, is_foreign, list_sessions,
    load_about, load_session, losses, make_space, now_ms, remove_space, save_about, settle_all,
    space_of,
};
use cheaphand_protocol::link::{BEGIN, Begin, END, Got, MADE, Made, PING, link_line};
use cheaphand_protocol::{
    About, AboutChange, Archived, BadCommand, Command, Earlier, Event, Frame, Happened,
    OpenSession, Opened, OwnPrompt, PROTOCOL, PullOf, RpcError, ServerInfo, Standing, VERSION,
    event_line, fault_line, pull_of, read_frame, reply_line, reply_text,
};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream, UnixListener};
use tokio::signal::unix::Signal;
use tokio::sync::mpsc;
use tokio::time::{Instant, interval, sleep_until, timeout_at};

use crate::Serving;
use crate::beside::beside_of;
use crate::carry::{Moving, Packing};
use crate::folder::{KindChange, Task, folder_of, put_file, work};
use crate::intents::{Keeper, Wait};
use crate::live::Live;
use crate::names::Names;
use crate::notes::Notes;
use crate::notes::rb::{FromRb, InRb};
use crate::pages::Wants;
use crate::peer::{Peer, Sender};
use crate::pulls::{self, Pull, Pulls};
use crate::questions::Question;
use crate::shells::Shells;
use crate::tree::{self, lost_with};

/// How long a server that may leave waits for a client.
const LINGER: Duration = Duration::from_secs(5);
/// How long sessions may take to end when the server does.
const GOODBYE: Duration = Duration::from_secs(10);

/// How long a session has nothing to do before it leaves its Copilot runtime, and how many times as
/// long a runtime stays without one. The first is `$CHEAPHAND_RESTS_AFTER` if that is set, in seconds.
const RESTS: Duration = Duration::from_secs(60);
const STAYS: u32 = 5;

fn rests_after(env: &Env) -> Duration {
    let set = env
        .get("CHEAPHAND_RESTS_AFTER")
        .and_then(|s| s.parse().ok());
    set.and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or(RESTS)
}

/// How long after something happened it is looked who has nothing left to do. That looks at all.
const SOON: Duration = Duration::from_millis(50);

/// How often those are let go of who never came back.
const ROUNDS: Duration = Duration::from_secs(5);

/// How many may be at the port at once who haven't shown the token.
const MOST_STRANGERS: usize = 16;

/// How long clients may take to read what was sent to them.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Folders that go once their sessions are deleted.
pub(crate) struct Clear {
    folders: Vec<PathBuf>,
    force: bool,
    /// Who waits for the answer to the call `id`.
    to: Sender,
    id: Value,
}

/// What reaches the hub.
pub(crate) enum Note {
    Line {
        peer: u64,
        text: String,
    },
    Left {
        peer: u64,
    },
    Happened {
        session: String,
        h: Happened,
    },
    Wants {
        session: String,
        want: Want,
    },
    /// The session is over, and its files are written.
    Ended {
        session: String,
    },
    /// Sessions are deleted, and nobody else worked in their folders.
    Clear(Clear),
    /// What goes to another machine is in that parcel, or isn't in any.
    Packed {
        asked: (u64, Value),
        ids: Vec<String>,
        parcel: Option<String>,
    },
    Pull(Pull),
    /// Those whose turn was over were tidied up after.
    Tidied,
    /// These comments of a session are on GitHub.
    Posted {
        session: String,
        ids: Vec<u64>,
    },
    /// Changes that a session's agent sent for review were looked at: whether one is new, and what
    /// its user is to know.
    Took {
        session: String,
        any: bool,
        says: Vec<String>,
    },
    Rb(FromRb),
    /// Work elsewhere changed what the list of sessions says.
    Changed,
    /// And this where sessions stand in the tree, or whether they are still there.
    Moved,
    /// These sessions were put away though something was at work there.
    PutAway(Vec<String>),
    /// And this what a setting is.
    Set,
    /// A shell of the user's wrote something, or is over.
    Shell {
        id: String,
    },
}

pub(crate) struct Hub {
    pub(crate) s: Serving,
    pub(crate) env: Env,
    /// What the open sessions run on, and how long one does nothing before it leaves that.
    runtimes: Runtimes,
    rests: Duration,
    /// The MCP servers that were off when that was last looked up.
    servers_off: Option<ServersOff>,
    /// How many AI credits may be used after the user's last word, by what they were told of last.
    pub(crate) most_credits: u64,
    keep_warm: bool,
    copilot_list: bool,
    pub(crate) peers: HashMap<u64, Peer>,
    pub(crate) live: HashMap<String, Live>,
    /// Requests to open a session that is just closing.
    later: Vec<(u64, Value, OpenSession)>,
    /// Sessions to delete once those of them that are closing have closed.
    leaving: Vec<(u64, Value, Vec<String>, bool)>,
    /// The same for those that go to another machine, and what is on its way there.
    pub(crate) packing: Vec<Packing>,
    pub(crate) moving: Vec<Moving>,
    /// What sessions want of others that are just closing.
    pub(crate) held: Vec<(String, Errand)>,
    /// Questions that wait, each with the session that asks.
    pub(crate) asks: HashMap<String, String>,
    /// The intents of sessions, and all that is asked in any session.
    pub(crate) intents: Keeper,
    pub(crate) waits: Vec<Wait>,
    /// Whose turn is over, with when it began, to be tidied up after, and whether that is at work.
    pub(crate) untidy: Vec<(String, u64)>,
    pub(crate) tidies: bool,
    pub(crate) shells: Shells,
    pub(crate) pulls: Pulls,
    pub(crate) names: Arc<Names>,
    /// The commands at work that send a review with review-base.
    pub(crate) submits: HashSet<String>,
    /// The chats that answer comments.
    pub(crate) questions: HashMap<String, Question>,
    /// Comments whose chat is just closing.
    pub(crate) questions_later: Vec<(String, u64)>,
    /// The comments of the sessions that were asked for them.
    pub(crate) reviews: HashMap<String, Notes>,
    /// The open sessions with a review in review-base.
    pub(crate) in_rb: HashMap<String, InRb>,
    last_peer: u64,
    /// What whoever comes by the port has to say.
    token: String,
    pub(crate) notes: mpsc::UnboundedSender<Note>,
    stopping: bool,
}

async fn any(signals: &mut [Signal]) {
    std::future::poll_fn(|cx| {
        if signals.iter_mut().any(|s| s.poll_recv(cx).is_ready()) {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
}

async fn guest(port: Option<&TcpListener>) -> Option<TcpStream> {
    match port {
        Some(p) => p.accept().await.ok().map(|(s, _)| s),
        None => std::future::pending().await,
    }
}

/// A port of this machine, and the word that opens it.
pub(crate) struct Port {
    pub listener: TcpListener,
    pub token: String,
}

pub(crate) async fn run(
    s: Serving,
    mut env: Env,
    listener: UnixListener,
    port: Option<Port>,
    mut signals: Vec<Signal>,
) {
    let (notes, mut inbox) = mpsc::unbounded_channel();
    // The folder it serves stays its own.
    env.insert("CHEAPHAND_HOME".to_owned(), s.home.display().to_string());
    let settings = Config::load(&env).ok();
    let most_credits = settings.as_ref().map_or(0, |c| c.most_credits);
    let keep_warm = settings.as_ref().is_some_and(|c| c.keep_warm);
    let copilot_list = settings.as_ref().is_none_or(|c| c.copilot_list);
    let servers_off = settings.map(|c| c.servers_off);
    let rests = rests_after(&env);
    let mut h = Hub {
        runtimes: Runtimes::staying(rests * STAYS),
        rests,
        intents: Keeper::load(&s.home, env.clone()),
        waits: Vec::new(),
        untidy: Vec::new(),
        tidies: false,
        servers_off,
        most_credits,
        keep_warm,
        copilot_list,
        env,
        s,
        peers: HashMap::new(),
        live: HashMap::new(),
        later: Vec::new(),
        leaving: Vec::new(),
        packing: Vec::new(),
        moving: Vec::new(),
        held: Vec::new(),
        asks: HashMap::new(),
        shells: Shells::default(),
        pulls: Pulls::default(),
        names: Arc::default(),
        submits: HashSet::new(),
        questions: HashMap::new(),
        questions_later: Vec::new(),
        reviews: HashMap::new(),
        in_rb: HashMap::new(),
        last_peer: 0,
        token: port.as_ref().map(|p| p.token.clone()).unwrap_or_default(),
        notes,
        stopping: false,
    };
    let port = port.map(|p| p.listener);
    let mut rounds = interval(ROUNDS);
    let mut alone = Instant::now();
    let mut sweeps = None;
    h.mind_tree();
    while !h.stopping {
        if !h.peers.is_empty() || !h.live.is_empty() {
            alone = Instant::now();
        }
        tokio::select! {
            Some(n) = inbox.recv() => {
                let mut asked = false;
                // What has come meanwhile is dealt with before anyone is let go of.
                for n in once(n).chain(from_fn(|| inbox.try_recv().ok())) {
                    asked |= !matches!(n, Note::Happened { .. });
                    h.take(n);
                }
                if asked {
                    sweeps = None;
                    h.sweep();
                } else {
                    sweeps.get_or_insert_with(|| Instant::now() + SOON);
                }
            }
            () = sleep_until(sweeps.unwrap_or(alone)), if sweeps.is_some() => {
                sweeps = None;
                h.sweep();
            }
            Ok((socket, _)) = listener.accept() => {
                let (from, to) = socket.into_split();
                h.welcome(from, to, false);
            }
            Some(socket) = guest(port.as_ref()) => {
                let _ = socket.set_nodelay(true);
                let (from, to) = socket.into_split();
                h.welcome(from, to, true);
            }
            _ = rounds.tick() => {
                let before = h.peers.len();
                h.peers.retain(|_, p| !p.overdue());
                if h.peers.len() < before {
                    h.sweep();
                }
                h.press();
                h.look_at_servers();
                h.look_at_pulls();
                h.look_at_rb();
            }
            () = any(&mut signals) => break,
            () = sleep_until(alone + LINGER), if h.s.leave && h.peers.is_empty() && h.live.is_empty() => break,
        }
        h.mind_tree();
    }
    // From here on nobody is taken in. One that knocks meanwhile, such as a client that was just let
    // go of, would wait for an answer, and not every system tells it when the door is taken away.
    drop((listener, port));
    h.stopping = true;
    h.intents.ends();
    h.live.values_mut().for_each(|l| l.commands = None);
    let until = Instant::now() + GOODBYE;
    while !h.live.is_empty() {
        let Ok(Some(n)) = timeout_at(until, inbox.recv()).await else {
            break;
        };
        if !matches!(
            n,
            Note::Line { .. } | Note::Left { .. } | Note::Shell { .. }
        ) {
            h.take(n);
        }
    }
    h.runtimes.end().await;
    let until = Instant::now() + LAST_WORDS;
    for (_, p) in h.peers {
        let _ = timeout_at(until, p.close()).await;
    }
}

impl Hub {
    fn welcome(
        &mut self,
        from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
        strange: bool,
    ) {
        let strangers = self.peers.values().filter(|p| p.is_strange()).count();
        if strange && strangers >= MOST_STRANGERS {
            return;
        }
        self.last_peer += 1;
        let p = Peer::new(self.last_peer, from, to, strange, self.notes.clone());
        self.peers.insert(self.last_peer, p);
    }

    pub(crate) fn take(&mut self, n: Note) {
        match n {
            Note::Line { peer, text } => self.answer(peer, &text),
            Note::Left { peer } => {
                // One whose connection outlives its wire may come back.
                if self.peers.get_mut(&peer).is_some_and(|p| !p.cut()) {
                    self.peers.remove(&peer);
                }
            }
            Note::Tidied => {
                self.tidies = false;
                self.tidy_up();
            }
            Note::Changed => {
                self.intents.news = true;
                self.announce();
            }
            Note::Moved => {
                self.intents.refresh();
                self.settle_intents();
                self.announce();
            }
            Note::PutAway(ids) => self.stop_away(&ids),
            Note::Took { session, any, says } => self.took(&session, any, says),
            Note::Rb(r) => self.heard_rb(r),
            Note::Set => {
                self.tell_all(Event::Settings);
                self.look_at_servers();
                self.look_at_list();
            }
            Note::Clear(c) => self.clear(c),
            Note::Packed { asked, ids, parcel } => self.packed(&asked, &ids, parcel),
            Note::Pull(p) => self.pulled(p),
            Note::Posted { session, ids } => self.posted(&session, &ids),
            // It changed one, which is for all of them.
            Note::Happened {
                h:
                    Happened {
                        event: Event::Settings,
                        ..
                    },
                ..
            } => {
                self.tell_all(Event::Settings);
                self.look_at_servers();
                self.look_at_list();
            }
            Note::Happened {
                session,
                h:
                    Happened {
                        event: Event::Past { events },
                        ..
                    },
            } => self.past_came(&session, events),
            Note::Happened { session, h } => {
                let (session, h) = self.sort_out(session, h);
                let shows = h.agent.is_none()
                    && matches!(
                        h.event,
                        Event::Busy | Event::Idle { .. } | Event::Title { .. } | Event::Stopped
                    )
                    || matches!(
                        h.event,
                        Event::Permission { .. }
                            | Event::Question { .. }
                            | Event::Settled { .. }
                            | Event::Answered { .. }
                    );
                let Some(l) = self.live.get_mut(&session) else {
                    return;
                };
                if let Event::Unheard { commands } = &h.event {
                    return l.missed(commands);
                }
                l.remember(&h);
                if l.halted && h.agent.is_none() && matches!(h.event, Event::Busy) {
                    // A command in the background ended, and woke the agent.
                    l.give(0, Command::Abort);
                }
                if let Event::Due { to, id, .. } | Event::TakenBack { to, id, .. } = &h.event {
                    return self.tell_one(&session, *to, *id, &h);
                }
                // One that is closed for everybody has said its last already.
                if l.open() || !matches!(h.event, Event::Stopped) {
                    self.publish(&session, &h);
                }
                if matches!(h.event, Event::Stopped)
                    && let Some(l) = self.live.get_mut(&session)
                {
                    l.commands = None;
                    let mut late: BTreeMap<u64, Vec<Command>> = BTreeMap::new();
                    for (peer, c) in std::mem::take(&mut l.late) {
                        late.entry(peer).or_default().push(c);
                    }
                    for (peer, commands) in late {
                        let e = Event::Unheard { commands }.into();
                        self.send(peer, event_line(&session, &e));
                    }
                }
                self.mind(&session, &h);
                if let Event::Moved { to, how, .. } = &h.event
                    && how == "back"
                {
                    self.went_back(to);
                }
                if h.agent.is_none() && matches!(h.event, Event::Idle { aborted: false }) {
                    self.over(&session);
                    self.tidy(&session);
                }
                self.mind_notes(&session, &h);
                self.mind_questions(&session, &h);
                self.mind_reviews(&session, &h);
                self.mind_intents(&session, &h);
                self.mind_away(&session, &h);
                if shows {
                    self.announce();
                }
            }
            Note::Wants { session, want } => match want {
                Want::Errand(e) => self.reach(&session, *e),
                Want::Gone { session } => self.is_let_go(&session),
                Want::Bounds(b) => {
                    let l = self.live.get_mut(&session);
                    let was = l.map(|l| std::mem::replace(&mut l.bounds, b));
                    self.hold_beside(&session);
                    let now = self.live.get(&session).map(|l| &l.bounds.rules);
                    if was.as_ref().map(|b| &b.rules) != now {
                        self.hold_handed(None);
                    }
                }
            },
            Note::Shell { id } => self.shell_wrote(&id),
            Note::Ended { session } => {
                self.all_let_go(&session);
                if let Some(l) = self.live.remove(&session) {
                    for (peer, id, ..) in &l.asks {
                        let why = "The session ended before all of it was read.";
                        self.reply(*peer, id, Err(RpcError::bad(why)));
                    }
                    let same = |o: &Live| o.cwd == l.cwd;
                    if !self.live.values().any(same) {
                        drop_empty_space(&self.s.home, Path::new(&l.cwd));
                    }
                }
                self.asks.retain(|_, s| *s != session);
                self.take_up_later();
                self.in_rb.remove(&session);
                self.answered(&session);
                for (main, id) in std::mem::take(&mut self.questions_later) {
                    self.put_question(&main, id);
                }
                if !self.questions.values().any(|q| q.main == session) {
                    self.reviews.remove(&session);
                }
                for (by, e) in std::mem::take(&mut self.held) {
                    self.reach(&by, e);
                }
                for (peer, id, o) in std::mem::take(&mut self.later) {
                    self.open(peer, id, o);
                }
                for (peer, id, ids, force) in std::mem::take(&mut self.leaving) {
                    if let Err(e) = self.delete(peer, &id, ids, force) {
                        self.reply(peer, &id, Err(e));
                    }
                }
                for p in std::mem::take(&mut self.packing) {
                    let (peer, id) = p.asked();
                    if let Err(e) = self.pack(p) {
                        self.reply(peer, &id, Err(e));
                    }
                }
                self.announce();
            }
        }
    }

    pub(crate) fn publish(&mut self, session: &str, h: &Happened) {
        // What only matters to those who look on goes to nobody else.
        let on = matches!(h.event, Event::Writing { .. } | Event::Wrote { .. });
        let to = |p: &Peer| {
            if on { &p.pairing } else { &p.watching }
                .iter()
                .any(|w| w == session)
        };
        if !self.peers.values().any(to) {
            return;
        }
        let line: Arc<str> = event_line(session, h).into();
        self.peers.retain(|_, p| !to(p) || p.send(&line));
    }

    /// Tells the one client that this is for.
    fn tell_one(&mut self, session: &str, to: u64, id: u64, h: &Happened) {
        let theirs = |p: &Peer| p.who == to && p.watching.iter().any(|w| w == session);
        let peer = self.peers.iter().find(|(_, p)| theirs(p)).map(|p| *p.0);
        match peer {
            Some(p) => self.send(p, event_line(session, h)),
            None if matches!(h.event, Event::Due { .. }) => {
                if let Some(l) = self.live.get_mut(session) {
                    l.give(0, Command::Done { id });
                }
            }
            None => {}
        }
    }

    /// Tells whoever watches a session something that the server has to say about it, also those that
    /// come later.
    pub(crate) fn say(&mut self, session: &str, e: Event) {
        let h = e.into();
        if let Some(l) = self.live.get_mut(session) {
            l.remember(&h);
            self.publish(session, &h);
        }
    }

    /// A turn is over. Unless somebody has its end before their eyes there is something unread now.
    fn over(&self, session: &str) {
        if !self.is_looked_at(session) && self.is_for_user(session) {
            tree::unread(&self.s.home, session);
        }
    }

    pub(crate) fn is_looked_at(&self, session: &str) -> bool {
        self.peers.values().any(|p| p.looks == session)
    }

    /// Goes on with the intents, and tells those who show them when they aren't what they were.
    fn mind_tree(&mut self) {
        if self.stopping {
            return;
        }
        self.drive_intents();
        if std::mem::take(&mut self.intents.news) {
            let line: Arc<str> = event_line("", &Event::Intents.into()).into();
            self.peers.retain(|_, p| !p.intents || p.send(&line));
        }
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping
    }

    /// Whoever asked for the intents hears when they are different.
    pub(crate) fn tell_of_intents(&mut self, peer: u64) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.intents = true;
        }
    }

    /// The person at `peer` has the end of this session before their eyes, or no more.
    fn looks(&mut self, peer: u64, session: &str, on: bool) {
        let Some(p) = self.peers.get_mut(&peer) else {
            return;
        };
        if on && p.looks != session {
            session.clone_into(&mut p.looks);
            if tree::read(&self.s.home, session) {
                self.announce();
            }
        } else if !on && p.looks == session {
            p.looks.clear();
        } else {
            return;
        }
        // What it waits for is only in the inbox of those who don't see it.
        self.intents.news = true;
    }

    /// Tells those who show the list of sessions that it isn't what it was.
    pub(crate) fn announce(&mut self) {
        self.tell_all(Event::Sessions);
    }

    fn tell_all(&mut self, e: Event) {
        let line: Arc<str> = event_line("", &e.into()).into();
        self.peers.retain(|_, p| !p.lists || p.send(&line));
    }

    pub(crate) fn send(&mut self, peer: u64, line: String) {
        if self.peers.get(&peer).is_some_and(|p| !p.send(&line.into())) {
            self.peers.remove(&peer);
        }
    }

    /// Has every open session look which MCP servers the user turned off, how many credits it may use
    /// and whether it keeps the cache warm, if that isn't what it was. They do so by themselves before
    /// each request to the model, and one that is only looked at would keep the servers running.
    pub(crate) fn look_at_servers(&mut self) {
        if self.live.is_empty() {
            return;
        }
        let Ok(c) = Config::load(&self.env) else {
            return;
        };
        let most = std::mem::replace(&mut self.most_credits, c.most_credits);
        let warm = std::mem::replace(&mut self.keep_warm, c.keep_warm);
        if self.live.is_empty() {
            return;
        }
        let before = self.servers_off.replace(c.servers_off.clone());
        if before.is_none_or(|b| b == c.servers_off)
            && most == c.most_credits
            && warm == c.keep_warm
        {
            return;
        }
        for l in self.live.values() {
            let _ = l.words.send(Word::Servers);
        }
    }

    /// The user may want their sessions in Copilot CLI's list from now on, or no more.
    fn look_at_list(&mut self) {
        let Ok(c) = Config::load(&self.env) else {
            return;
        };
        if std::mem::replace(&mut self.copilot_list, c.copilot_list) != c.copilot_list {
            let (env, home) = (self.env.clone(), self.s.home.clone());
            tokio::task::spawn_blocking(move || settle_all(&env, &home));
        }
    }

    /// One that was opened again has all that was said before, and no turn ends that would press it.
    fn press(&mut self) {
        let much = |(_, l): &(&String, &Live)| !l.working() && l.is_much();
        let all: Vec<_> = self.live.iter().filter(much).map(|l| l.0.clone()).collect();
        all.iter().for_each(|id| self.write_down(id));
    }

    /// Ends the sessions that nobody watches and that have nothing left to do.
    fn sweep(&mut self) {
        let watched: Vec<_> = self
            .peers
            .values()
            .flat_map(|p| p.watching.iter())
            .collect();
        let needed = self.needed();
        let pairs = |id: &String| {
            self.peers
                .values()
                .any(|p| self.has_under(id, p.pairing.iter()))
        };
        let paired: HashSet<String> = self.live.keys().filter(|id| pairs(id)).cloned().collect();
        for (id, l) in &mut self.live {
            let on = paired.contains(id);
            if on != std::mem::replace(&mut l.paired, on)
                && let Some(to) = &l.commands
            {
                let _ = to.send(Command::Pair { on });
            }
            let peers = &self.peers;
            l.let_go(|who| {
                let mut all = peers.values();
                all.any(|p| p.who == who && p.watching.contains(id))
            });
            if l.is_through() && !watched.contains(&id) && !needed.contains(id) {
                l.commands = None;
            }
        }
        let peers = &self.peers;
        self.shells.sweep(|p| peers.contains_key(&p));
        self.sweep_moving();
    }

    fn answer(&mut self, peer: u64, text: &str) {
        let frame = read_frame(text);
        let Some(p) = self.peers.get_mut(&peer) else {
            return;
        };
        if let Ok(Frame::Request { method, params, .. }) = &frame
            && method.starts_with("link.")
        {
            return self.linked(peer, method, params);
        }
        if p.is_strange() {
            // Such as a page in a browser that tries every port.
            self.peers.remove(&peer);
            return;
        }
        p.heard();
        p.taken += 1;
        let (id, method, params) = match frame {
            Ok(Frame::Request { id, method, params }) => (id, method, params),
            Ok(_) => return,
            Err(e) => return self.send(peer, fault_line(&Value::Null, &e)),
        };
        if let Err(e) = self.act(peer, &id, &method, params) {
            self.reply(peer, &id, Err(e));
        }
    }

    /// A line of the connection itself.
    fn linked(&mut self, peer: u64, method: &str, params: &Value) {
        match method {
            BEGIN => {
                let begin: Begin = serde_json::from_value(params.clone()).unwrap_or_default();
                let Some(mut p) = self.peers.remove(&peer) else {
                    return;
                };
                if begin.link.is_empty() || p.is_strange() && !same(&begin.token, &self.token) {
                    p.refuse(&fault_line(
                        &Value::Null,
                        &RpcError::failed("The token is wrong."),
                    ));
                    return;
                }
                let old = self.peers.iter().find(|(_, p)| p.is(&begin.link));
                let old = old.map(|(id, _)| *id);
                let before = old.and_then(|id| self.peers.remove(&id));
                for l in self.later.iter_mut().filter(|l| Some(l.0) == old) {
                    l.0 = peer;
                }
                for w in self.pulls.waiting.values_mut().filter(|w| Some(w.0) == old) {
                    w.0 = peer;
                }
                if let Some(old) = old {
                    self.shells.moved(old, peer);
                }
                let known = before.is_some();
                let there = p.link(&begin, before, |got| made(&self.env, &self.s, got, known));
                // Without all of its lines a client can't go on, and it is told by being let go.
                if there {
                    self.peers.insert(peer, p);
                }
            }
            PING => {
                let got: Got = serde_json::from_value(params.clone()).unwrap_or_default();
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.ping(got.got);
                }
            }
            END => drop(self.peers.remove(&peer)),
            _ => {}
        }
    }

    pub(crate) fn reply(&mut self, peer: u64, id: &Value, r: Result<Value, RpcError>) {
        // A request with no id wants no answer.
        if !id.is_null() {
            self.send(peer, reply_of(id, r));
        }
    }

    /// Does what a request asks for and answers it, unless it fails here.
    fn act(&mut self, peer: u64, id: &Value, method: &str, mut p: Value) -> Result<(), RpcError> {
        let text = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let working = |h: &Self| h.live.values().any(Live::working);
        let task = match method {
            "server.info" => {
                let info = ServerInfo {
                    version: VERSION.to_owned(),
                    build: self.s.build.clone(),
                    protocol: PROTOCOL,
                    pid: std::process::id(),
                    sessions: self.live.values().filter(|l| l.open()).count(),
                };
                let info = serde_json::to_value(info).unwrap_or_default();
                self.reply(peer, id, Ok(info));
                return Ok(());
            }
            "file.put" => {
                let (name, data) = (text("name"), text("data"));
                let at = put_file(&self.s.home, &name, &data)?;
                self.reply(peer, id, Ok(json!({"path": at})));
                return Ok(());
            }
            "server.stop" => {
                self.stopping = p["force"] == true || !working(self);
                self.reply(peer, id, Ok(json!({"stopped": self.stopping})));
                return Ok(());
            }
            "session.list" if !text("beside").is_empty() => {
                let main = text("beside");
                self.take_along(&main);
                let open = self.live.iter().filter(|(_, l)| l.open());
                Task::Beside {
                    open: open.map(|(i, l)| self.here(i, l)).collect(),
                    main,
                }
            }
            "session.list" => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.lists = true;
                }
                let open = self.live.iter().filter(|(_, l)| l.open());
                Task::List {
                    cwd: text("cwd"),
                    elsewhere: p["elsewhere"] == true,
                    near: text("near"),
                    open: open.map(|(i, l)| self.here(i, l)).collect(),
                }
            }
            "session.find" => Task::Find { text: text("text") },
            "session.delete" => {
                let ids: Vec<String> = serde_json::from_value(p["sessions"].take())
                    .map_err(|e| RpcError::bad(format!("session.delete: \"sessions\": {e}.")))?;
                return self.delete(peer, id, ids, p["force"] == true);
            }
            "session.archive" => {
                let busy = self.live.iter().filter(|(i, l)| {
                    let h = self.here(i, l);
                    h.working || h.asks
                });
                Task::Archive {
                    session: text("session"),
                    on: p["on"] != false,
                    force: p["force"] == true,
                    busy: busy.map(|(i, _)| i.clone()).collect(),
                }
            }
            "session.losses" => {
                let sessions: Vec<String> = serde_json::from_value(p["sessions"].take())
                    .map_err(|e| RpcError::bad(format!("session.losses: \"sessions\": {e}.")))?;
                let sessions = self.with_all(sessions);
                let open = self.open_beside(&sessions);
                Task::Losses { sessions, open }
            }
            "about.change" => {
                let session = text("session");
                self.is_minded(&session);
                Task::About {
                    live: self.live.contains_key(&session),
                    session,
                    change: serde_json::from_value(p["change"].take())
                        .map_err(|e| RpcError::bad(format!("about.change: \"change\": {e}.")))?,
                }
            }
            "session.look" => {
                self.looks(peer, &text("session"), p["on"] == true);
                self.reply(peer, id, Ok(json!({})));
                return Ok(());
            }
            "pull.read" => Task::Pull {
                url: text("url"),
                again: p["again"] == true,
            },
            "pull.list" => Task::Pulls,
            "pull.look" | "pull.update" | "pull.post" => {
                return self.with_pull(peer, id, &method["pull.".len()..], &p);
            }
            "folder.worktree" => Task::Worktree {
                cwd: text("cwd"),
                name: text("name"),
            },
            "file.read" => Task::Read {
                cwd: text("cwd"),
                path: text("path"),
            },
            "file.write" => Task::Write {
                cwd: text("cwd"),
                path: text("path"),
                text: text("text"),
                stamp: text("stamp"),
            },
            "settings.get" => Task::Settings,
            "settings.set" => Task::Set {
                key: text("key"),
                value: text("value"),
            },
            "kinds.get" | "kinds.set" | "kinds.add" | "kinds.remove" => {
                let name = text("name");
                let change = match method {
                    "kinds.set" => KindChange::Set {
                        name,
                        key: text("key"),
                        value: p["value"].as_str().map(str::to_owned),
                    },
                    "kinds.add" => KindChange::Add {
                        name,
                        of: text("of"),
                        models: text("models"),
                    },
                    "kinds.remove" => KindChange::Remove { name },
                    _ => KindChange::None,
                };
                Task::Kinds {
                    cwd: text("cwd"),
                    change,
                }
            }
            "folder.files" => Task::Files { cwd: text("cwd") },
            "folder.github" => Task::GitHub { cwd: text("cwd") },
            "folder.info" => Task::Folder {
                cwd: text("cwd"),
                trust: false,
            },
            "folder.trust" => Task::Folder {
                cwd: text("cwd"),
                trust: true,
            },
            "runtime.install" => Task::Runtime,
            "plugin.list" => Task::Plugins { cwd: text("cwd") },
            "plugin.add" => Task::Add {
                cwd: text("cwd"),
                source: text("source"),
            },
            "plugin.update" => Task::Update { name: text("name") },
            "plugin.remove" => Task::Remove { name: text("name") },
            "skill.list" => Task::Skills { cwd: text("cwd") },
            "plugin.switch" | "skill.switch" => Task::Switch {
                skill: method == "skill.switch",
                name: text("name"),
                on: p["on"]
                    .as_bool()
                    .ok_or_else(|| RpcError::bad(format!("{method}: \"on\" is true or false.")))?,
            },
            "session.open" => {
                // An older way to say it.
                if p["yolo"] == true && p["permissions"].is_null() {
                    p["permissions"] = json!("all");
                }
                let o = serde_json::from_value(p)
                    .map_err(|e| RpcError::bad(format!("session.open: {e}.")))?;
                self.open(peer, id.clone(), o);
                return Ok(());
            }
            "review.list" => Task::Checkouts { cwd: text("cwd") },
            "review.diff" => {
                self.follow_notes();
                Task::Checkout { root: text("root") }
            }
            "code.names" => Task::Names {
                ask: p,
                names: self.names.clone(),
            },
            "review.read" => {
                self.follow_notes();
                Task::Review {
                    session: text("session"),
                    id: p["id"].as_u64().unwrap_or(0),
                }
            }
            _ if method.starts_with("notes.") => {
                let r = self.note(peer, &method["notes.".len()..], p)?;
                self.reply(peer, id, Ok(r));
                return Ok(());
            }
            _ if method.starts_with("intents.") => {
                return self.in_intents(peer, id, &method["intents.".len()..], p);
            }
            _ if method.starts_with("move.") => {
                return self.in_move(peer, id, &method["move.".len()..], p);
            }
            _ if method.starts_with("shell.") => {
                return self.in_shell(peer, id, &method["shell.".len()..], &p);
            }
            _ => {
                let Some(name) = method.strip_prefix("session.") else {
                    let message = format!("There is no method {method}.");
                    return Err(RpcError {
                        code: RpcError::NO_METHOD,
                        message,
                    });
                };
                return self.in_session(peer, id, name, &p);
            }
        };
        self.away(peer, id, task);
        Ok(())
    }

    /// Where the open sessions work that aren't among these.
    fn open_beside(&self, ids: &[String]) -> Vec<PathBuf> {
        let open = self.live.iter().filter(|(s, _)| !ids.contains(s));
        open.map(|(_, l)| PathBuf::from(&l.cwd)).collect()
    }

    /// Takes the folders of deleted sessions away. It was looked before whether anything would be
    /// lost, but that is a while ago: somebody may have begun to work there, or something is new.
    fn clear(&self, c: Clear) {
        let open = self.open_beside(&[]);
        let (home, notes) = (self.s.home.clone(), self.notes.clone());
        tokio::task::spawn_blocking(move || {
            let r = c.folders.iter().try_for_each(|f| {
                let within = |p: &Path| p.starts_with(f);
                if open.iter().any(|o| within(o))
                    || list_sessions(&home).iter().any(|s| within(&s.cwd))
                {
                    return Ok(());
                }
                let new = if c.force { Vec::new() } else { losses(f) };
                if !new.is_empty() {
                    let why = format!(
                        "The sessions are deleted, but {} stays. This would be lost: {}.",
                        f.display(),
                        new.join("; ")
                    );
                    return Err(RpcError::failed(why));
                }
                remove_space(f).map_err(|e| {
                    RpcError::failed(format!("{} can't be deleted: {e}.", f.display()))
                })
            });
            c.to.send(&reply_of(&c.id, r.map(|()| json!({}))).into());
            let _ = notes.send(Note::Moved);
        });
    }

    /// Deletes sessions, and the folders that were made for them once nobody else works there. What
    /// is nowhere else than in those only goes with `force`.
    fn delete(
        &mut self,
        peer: u64,
        id: &Value,
        ids: Vec<String>,
        force: bool,
    ) -> Result<(), RpcError> {
        let ids = self.with_all(ids);
        let closing = |h: &Self| ids.iter().any(|s| h.live.contains_key(s));
        for s in &ids {
            let watched = |p: &(&u64, &Peer)| *p.0 != peer && p.1.watching.contains(s);
            let Some(l) = self.live.get(s) else { continue };
            if l.beside.is_some() && l.open() && self.peers.iter().any(|p| watched(&p)) {
                return Err(RpcError::failed(
                    "This chat is open in another window. Close it there first.",
                ));
            }
            let why = match () {
                () if !l.open() => continue,
                () if l.working() => "is at work. Stop it first.",
                () if self.peers.iter().any(|p| watched(&p)) => {
                    "is open in another window. Close it there first."
                }
                () => continue,
            };
            let title = load_session(&self.s.home, s).map(|s| format!("\"{}\"", s.title));
            let title = title.filter(|t| t.len() > 2);
            let title = title.unwrap_or_else(|| "This session".to_owned());
            return Err(RpcError::failed(format!("{title} {why}")));
        }
        if closing(self) {
            for s in &ids {
                self.shut(s);
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.watching.retain(|w| w != s);
                }
            }
            self.leaving.push((peer, id.clone(), ids, force));
            return Ok(());
        }
        let Some(p) = self.peers.get(&peer).map(|p| p.sender()) else {
            return Ok(());
        };
        let open = self.open_beside(&ids);
        let (env, home, id, notes) = (
            self.env.clone(),
            self.s.home.clone(),
            id.clone(),
            self.notes.clone(),
        );
        tokio::spawn(async move {
            let of = (home.clone(), ids.clone());
            let lost = tokio::task::spawn_blocking(move || lost_with(&of.0, &of.1, &open)).await;
            let lost = lost.unwrap_or_default();
            if !force && !lost.losses.is_empty() {
                let why = format!("This would be lost: {}.", lost.losses.join("; "));
                p.send(&reply_of(&id, Err(RpcError::failed(why))).into());
                return;
            }
            // Those of chats about a change, where nothing lies but what they tried.
            let tried = ids.iter().filter_map(|id| load_session(&home, id));
            let tried = tried.filter(|s| !s.about.as_os_str().is_empty());
            let tried: Vec<_> = tried.filter_map(|s| space_of(&home, &s.cwd)).collect();
            let r = match Config::load(&env) {
                Ok(c) => delete_sessions(&c, &env, &ids).await.map_err(|e| e.0),
                Err(e) => Err(format!("{e}.")),
            };
            if r.is_ok() {
                for space in tried {
                    let _ = tokio::task::spawn_blocking(move || remove_space(&space)).await;
                }
            }
            let r = r
                .map_err(RpcError::failed)
                .and_then(|left| match left.first() {
                    Some((s, why)) => {
                        Err(RpcError::failed(format!("{s} can't be deleted: {why}.")))
                    }
                    None => Ok(json!({})),
                });
            if r.is_ok() && !lost.folders.is_empty() {
                let folders = lost.folders.iter().map(PathBuf::from).collect();
                let _ = notes.send(Note::Clear(Clear {
                    folders,
                    force,
                    to: p,
                    id,
                }));
                return;
            }
            p.send(&reply_of(&id, r).into());
            let _ = notes.send(Note::Moved);
        });
        Ok(())
    }

    /// Does work that reads files elsewhere, and answers when it is done.
    pub(crate) fn away(&self, peer: u64, id: &Value, t: Task) {
        let Some(p) = self.peers.get(&peer) else {
            return;
        };
        let (home, env, id, p) = (
            self.s.home.clone(),
            self.env.clone(),
            id.clone(),
            p.sender(),
        );
        let changes = matches!(
            t,
            Task::About { .. } | Task::Archive { .. } | Task::Pull { .. }
        );
        let moves = matches!(
            t,
            Task::About {
                change: AboutChange::Move { .. } | AboutChange::Stand { .. },
                ..
            } | Task::Archive { .. }
        );
        // How a pull request stands is asked for once it is attached.
        let attached = match &t {
            Task::About {
                change: AboutChange::Attach { target },
                ..
            } => pull_of(target).is_some().then(|| target.clone()),
            _ => None,
        };
        let sets = matches!(t, Task::Set { .. });
        let stops = matches!(
            t,
            Task::Archive {
                on: true,
                force: true,
                ..
            }
        );
        let notes = self.notes.clone();
        tokio::task::spawn_blocking(move || {
            let r = work(&home, &env, t);
            let done = r.is_ok();
            let away = r.as_ref().ok().filter(|_| stops);
            let away = away.and_then(|t| serde_json::from_str::<Archived>(t).ok());
            if !id.is_null() {
                let line = r.map_or_else(|e| fault_line(&id, &e), |t| reply_text(&id, &t));
                p.send(&line.into());
            }
            if let Some(a) = away {
                let _ = notes.send(Note::PutAway(a.sessions));
            }
            if moves && done {
                let _ = notes.send(Note::Moved);
            } else if changes && done {
                let _ = notes.send(Note::Changed);
            }
            if sets && done {
                let _ = notes.send(Note::Set);
            }
            if let Some(url) = attached.filter(|_| done) {
                let _ = pulls::read(&home, &env, &url, false);
                let _ = notes.send(Note::Changed);
            }
        });
    }

    fn in_session(&mut self, peer: u64, id: &Value, name: &str, p: &Value) -> Result<(), RpcError> {
        let session = p["session"].as_str().unwrap_or_default().to_owned();
        if session.is_empty() {
            return Err(RpcError::bad("\"session\" is missing."));
        }
        let call = p["agent"].as_str().unwrap_or_default();
        if name == "report"
            && let Some(done) = self.report(&session, call)
        {
            self.reply(peer, id, done.map(|()| json!({})));
            return Ok(());
        }
        let closed = || RpcError::failed(format!("The session {session} isn't open."));
        let l = self
            .live
            .get(&session)
            .filter(|l| l.open())
            .ok_or_else(closed)?;
        match name {
            "leave" | "close" => {
                // Where it is open in another window as well, one that closes only leaves.
                let elsewhere = { self.peers.iter() }
                    .any(|(id, p)| *id != peer && p.watching.contains(&session));
                if name == "close" && !elsewhere {
                    self.publish(&session, &Event::Stopped.into());
                    if let Some(l) = self.live.get_mut(&session) {
                        l.commands = None;
                    }
                }
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.watching.retain(|w| *w != session);
                    p.pairing.retain(|w| *w != session);
                }
                if let Some(l) = self.live.get_mut(&session) {
                    l.wait.retain(|p| *p != peer);
                    l.asks.retain(|a| a.0 != peer);
                }
                self.looks(peer, &session, false);
            }
            "pair" => {
                if let Some(q) = self.peers.get_mut(&peer) {
                    q.pairing.retain(|w| *w != session);
                    if p["on"] == true {
                        q.pairing.push(session);
                    }
                }
            }
            "earlier" => {
                let number = |k: &str| p[k].as_u64().map_or(0, |n| n as usize);
                self.earlier(peer, id, &session, number("before"), number("size"));
                return Ok(());
            }
            "export" => {
                let path = p["path"].as_str().unwrap_or_default().to_owned();
                let (title, log) = (l.title(), l.log());
                self.away(
                    peer,
                    id,
                    Task::Export {
                        cwd: l.cwd.clone(),
                        path,
                        title,
                        log,
                        inline: p["inline"] == true,
                    },
                );
                return Ok(());
            }
            _ => {
                let mut c = Command::from_params(name, p).map_err(|e| RpcError {
                    code: match e {
                        BadCommand::Unknown(_) => RpcError::NO_METHOD,
                        BadCommand::Fields(_) => RpcError::BAD_PARAMS,
                    },
                    message: e.to_string(),
                })?;
                if let Command::Intent { to, text } = &c
                    && self.takes_intent(&session, *to, text)
                {
                    self.reply(peer, id, Ok(json!({})));
                    return Ok(());
                }
                if matches!(
                    c,
                    Command::Prompt { .. } | Command::Run { .. } | Command::Later { .. }
                ) {
                    self.bring_back(&session);
                    self.write_said(&session);
                    self.before_message(&session);
                }
                let to = self.asker(&session, &c).unwrap_or_else(|| session.clone());
                let who = self.peers.get(&peer).map_or(0, |p| p.who);
                if let Some(l) = self.live.get_mut(&to) {
                    l.sign(&mut c, who);
                }
                self.give(peer, &to, c)?;
            }
        }
        self.reply(peer, id, Ok(json!({})));
        Ok(())
    }

    /// Its user writes in a session, so it is archived no longer.
    fn bring_back(&mut self, session: &str) {
        if load_about(&self.s.home, session).standing != Standing::Archived {
            return;
        }
        if tree::archive(&self.s.home, session, false, false, &[]).is_ok() {
            let text = "This session was archived. It is back, since you write in it.".to_owned();
            self.say(session, Event::Note { text });
            let _ = self.notes.send(Note::Moved);
        }
    }

    /// Has the client see a session that is open already, and tells it what happened there.
    fn join(&mut self, peer: u64, id: &Value, session: &str, last: Option<u64>, joined: bool) {
        let mut said = self.said_of(session, joined);
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let all: Vec<_> = match last {
            None => l.replay().collect(),
            Some(least) => {
                let (all, before) = l.last(wants(least, said.turns));
                said.glance = l.has_glance();
                if said.glance && !l.wait.contains(&peer) {
                    l.wait.push(peer);
                }
                if !(said.glance && all.is_empty()) {
                    said.before = before as u64;
                }
                all.into_iter().chain(l.states().cloned()).collect()
            }
        };
        said.past = all.len() as u64;
        // That is no part of what was said before, and stays where a glance turns out to be wrong.
        let since = if said.glance { l.since() } else { &[] };
        let since: Vec<_> = since.iter().map(|h| event_line(session, h)).collect();
        self.reply(peer, id, Ok(json!(said)));
        for h in all {
            self.send(peer, event_line(session, &h));
        }
        since.into_iter().for_each(|l| self.send(peer, l));
        self.send_notes(peer, session);
        self.watch(peer, session.to_owned());
    }

    /// Sends the page of about `size` bytes before the `end`th thing that was said, once that is known.
    fn earlier(&mut self, peer: u64, id: &Value, session: &str, end: usize, size: usize) {
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let wants = Wants {
            size,
            ..Wants::default()
        };
        match l.earlier(end, wants) {
            Some((page, before)) => {
                let line = reply_text(id, &Earlier::text(&page, before as u64));
                self.send(peer, line);
            }
            None => l.asks.push((peer, id.clone(), end, size)),
        }
    }

    /// Now it is known what was said in a session before it was opened.
    fn past_came(&mut self, session: &str, events: Vec<Event>) {
        let turns = load_about(&self.s.home, session).turns;
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let wait = std::mem::take(&mut l.wait);
        let watches = |p: &Peer| p.watching.iter().any(|w| w == session);
        let all = self
            .peers
            .iter()
            .filter(|(id, p)| watches(p) && !wait.contains(*id));
        let all: Vec<_> = all.map(|p| *p.0).collect();
        if !all.is_empty() {
            // They know nothing of pages.
            for e in &events {
                let line: Arc<str> = event_line(session, &e.clone().into()).into();
                all.iter().for_each(|p| self.send(*p, line.to_string()));
            }
        }
        let past: Vec<_> = events.iter().map(|e| Happened::from(e.clone())).collect();
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let (rest, before) = l.past_came(events, wants(0, turns));
        let asks = std::mem::take(&mut l.asks);
        for peer in wait {
            if let Some(before) = before {
                let before = before as u64;
                let e = Event::Earlier { before }.into();
                self.send(peer, event_line(session, &e));
            }
            for h in &rest {
                self.send(peer, event_line(session, h));
            }
        }
        for (peer, id, end, size) in asks {
            self.earlier(peer, &id, session, end, size);
        }
        let is = |h: &&Happened| matches!(h.event, Event::ToolEnd { .. });
        let end = past.iter().rfind(is);
        for h in &past {
            self.mind_notes(session, h);
            self.mind_questions(session, h);
            self.mind_reviews(session, h);
        }
        if let Some(end) = end {
            self.write_down(session);
            self.mind_away(session, end);
        }
    }

    /// What the server says of a session that is opened, but for what was said in it.
    fn said_of(&self, session: &str, joined: bool) -> Opened {
        Opened {
            session: session.to_owned(),
            joined,
            turns: load_about(&self.s.home, session).turns,
            intent: self.intents.all().of(session).is_some(),
            works: self.live.get(session).map_or(0, Live::works),
            ..Opened::default()
        }
    }

    /// Opens a session, or joins the client to one that is open already.
    fn open(&mut self, peer: u64, id: Value, o: OpenSession) {
        if !o.beside.is_empty() {
            self.take_along(&o.beside);
        }
        let o = match self.beside(o) {
            Ok(o) => o,
            Err(e) => return self.reply(peer, &id, Err(e)),
        };
        self.opens_handed(&o.resume);
        if let Some(l) = self.live.get(&o.resume) {
            if !l.open() {
                // It is on its way out, and still writes its files.
                return self.later.push((peer, id, o));
            }
            return self.join(peer, &id, &o.resume, o.last, true);
        }
        if !o.pull.is_empty() && o.resume.is_empty() {
            return self.open_pull(peer, id, o);
        }
        let o = match self.taken_over(o) {
            Ok(o) => o,
            Err(e) => return self.reply(peer, &id, Err(e)),
        };
        self.begin_with(peer, id, o, None);
    }

    /// What the session has of whoever opens it. Those from one place share it.
    pub(crate) fn env_of(&self, o: &OpenSession) -> Env {
        if o.env.is_empty() {
            return self.env.clone();
        }
        let mut env = Env::from(o.env.clone());
        let home = self.s.home.display().to_string();
        env.insert("CHEAPHAND_HOME".to_owned(), home);
        let mut others = self.live.values().map(|l| &l.env);
        others.find(|e| **e == env).cloned().unwrap_or(env)
    }

    /// Goes on in a copy where the session is one that Copilot CLI keeps.
    fn taken_over(&self, mut o: OpenSession) -> Result<OpenSession, RpcError> {
        let env = self.env_of(&o);
        if !o.resume.is_empty() && is_foreign(&env, &self.s.home, &o.resume) {
            let copy = copy_foreign(&env, &self.s.home, &o.resume);
            o.resume = copy.map_err(|e| RpcError::failed(e.to_string()))?;
        }
        Ok(o)
    }

    /// Opens a session that isn't open. A new one may be about a pull request, which is checked out.
    pub(crate) fn begin_with(
        &mut self,
        peer: u64,
        id: Value,
        o: OpenSession,
        pull: Option<PullOf>,
    ) {
        let made = pull.is_some();
        let started = self.start(&o).and_then(|mut s| {
            if let Some(p) = &pull {
                s.title.clone_from(&p.title);
                s.hears = pulls::line_of(p);
            }
            // A chat beside such a session is in the same checkout.
            let about = |id: &str| pulls::pull_for(&self.s.home, id).is_some();
            if pull.is_some() || about(&o.resume) || about(&o.beside) {
                s.ask.extend(pulls::asks());
            }
            self.launch(s)
        });
        match started {
            Ok(session) => {
                if o.resume.is_empty() && (pull.is_some() || !o.parent.is_empty()) {
                    let mut about = About {
                        parent: o.parent.clone(),
                        ..About::default()
                    };
                    if let Some(p) = pull {
                        let _ = about.apply(pulls::attached(&p), now_ms(), |_| String::new());
                        if let Some(a) = about.attachments.first_mut() {
                            a.about = format!("{} · {}", p.state, p.title);
                        }
                        about.pull = Some(p);
                    }
                    let _ = save_about(&self.s.home, &session, &about);
                }
                if o.last.is_some() {
                    self.join(peer, &id, &session, o.last, false);
                } else {
                    self.reply(peer, &id, Ok(json!(self.said_of(&session, false))));
                    self.send_notes(peer, &session);
                    self.watch(peer, session);
                }
                self.announce();
            }
            Err(e) => {
                // The code was only fetched for it.
                if let Some(space) = space_of(&self.s.home, Path::new(&o.cwd)).filter(|_| made) {
                    let _ = remove_space(&space);
                }
                self.reply(peer, &id, Err(e));
            }
        }
    }

    /// Starts a session and passes on what comes from it.
    pub(crate) fn launch(&mut self, mut s: Start) -> Result<String, RpcError> {
        if let Some(e) = self.is_gone(&s.resume) {
            return Err(e);
        }
        s.intent = self.has_intent(&s.resume);
        if !s.resume.is_empty() {
            s.glance = wants(0, load_about(&self.s.home, &s.resume).turns).messages;
        }
        let reports = s.intent;
        (s.runtimes, s.rests) = (self.runtimes.clone(), Some(self.rests));
        let (cwd, env) = (s.cwd.display().to_string(), s.env.clone());
        let beside = beside_of(&self.s.home, &s);
        let how = load_session(&self.s.home, &s.resume).map(|s| s.origin.how);
        let made = beside.is_none() && !s.maker.is_empty()
            || how.is_some_and(|h| h == HANDED || h == "agent");
        s.bounds = beside.as_ref().and_then(|b| self.bounds_of(&b.0).cloned());
        let agent = cheaphand_core::start(s).map_err(|CantStart(why)| RpcError::failed(why))?;
        let Agent {
            id: session,
            commands,
            mut events,
            mut wants,
            words,
            bounds,
            glance,
        } = agent;
        let mut l = Live::new(cwd, commands, words, env);
        l.beside = beside;
        l.made = made;
        l.reports = reports;
        l.bounds = bounds;
        if let Some(end) = glance {
            l.is_opening(end);
        }
        self.live.insert(session.clone(), l);
        self.hold_beside(&session);
        self.hold_handed(Some(&session));
        self.know_reviews(&session);
        self.look_for_reviews(&session, false, Vec::new());
        let (notes, id) = (self.notes.clone(), session.clone());
        tokio::spawn(async move {
            loop {
                let note = tokio::select! {
                    biased;
                    Some(want) = wants.recv() => Note::Wants { session: id.clone(), want },
                    h = events.recv() => match h {
                        Some(h) => Note::Happened { session: id.clone(), h },
                        None => break,
                    },
                };
                let _ = notes.send(note);
            }
            let _ = notes.send(Note::Ended { session: id });
        });
        Ok(session)
    }

    fn send_notes(&mut self, peer: u64, session: &str) {
        if let Some(e) = self.notes_for(session) {
            self.send(peer, event_line(session, &e.into()));
        }
        if let Some(pull) = pulls::pull_for(&self.s.home, session) {
            self.send(peer, event_line(session, &Event::Pull { pull }.into()));
            self.look_at_pull(session);
        }
    }

    pub(crate) fn has_peer(&self, peer: u64) -> bool {
        self.peers.contains_key(&peer)
    }

    pub(crate) fn sender_of(&self, peer: u64) -> Option<Sender> {
        self.peers.get(&peer).map(Peer::sender)
    }

    pub(crate) fn is_watched(&self, session: &str) -> bool {
        let watches = |p: &Peer| p.watching.iter().any(|w| w == session);
        self.peers.values().any(watches)
    }

    fn watch(&mut self, peer: u64, session: String) {
        if let Some(p) = self
            .peers
            .get_mut(&peer)
            .filter(|p| !p.watching.contains(&session))
        {
            p.watching.push(session);
        }
    }

    /// Where a new session works: in the folder that is named, where the session over it does, or
    /// in one that is made for it.
    pub(crate) fn folder_for(&self, o: &OpenSession) -> Result<PathBuf, RpcError> {
        let gone = || RpcError::failed(format!("There is no session {}.", o.parent));
        if !o.cwd.is_empty() {
            if !o.parent.is_empty()
                && !self.live.contains_key(&o.parent)
                && cheaphand_core::load_session(&self.s.home, &o.parent).is_none()
            {
                return Err(gone());
            }
            if space_of(&self.s.home, Path::new(&o.cwd)).is_some() {
                let _ = std::fs::create_dir_all(&o.cwd);
            }
            return folder_of(&o.cwd);
        }
        if o.parent.is_empty() {
            return make_space(&self.s.home)
                .map_err(|e| RpcError::failed(format!("There can't be a folder for it: {e}.")));
        }
        if let Some(l) = self.live.get(&o.parent) {
            return folder_of(&l.cwd);
        }
        let known = cheaphand_core::load_session(&self.s.home, &o.parent);
        let known = known.ok_or_else(gone)?;
        if space_of(&self.s.home, &known.cwd).is_some() {
            let _ = std::fs::create_dir_all(&known.cwd);
        }
        folder_of(&known.cwd.display().to_string())
    }

    pub(crate) fn start(&self, o: &OpenSession) -> Result<Start, RpcError> {
        let cwd = if o.resume.is_empty() {
            self.folder_for(o)?
        } else {
            self.house(&o.resume)?;
            let known = cheaphand_core::load_session(&self.s.home, &o.resume);
            let cwd = known
                .ok_or_else(|| RpcError::failed(format!("There is no session {}.", o.resume)))?
                .cwd;
            // Its record is damaged.
            let cwd = if cwd.as_os_str().is_empty() {
                self.folder_for(o)?
            } else {
                cwd
            };
            // One of its own that somebody took away is made again, empty.
            if space_of(&self.s.home, &cwd).is_some() {
                let _ = std::fs::create_dir_all(&cwd);
            }
            cwd
        };
        Ok(Start {
            env: self.env_of(o),
            cwd: cwd.clone(),
            sessions: true,
            maker: o.beside.clone(),
            title: String::new(),
            hears: String::new(),
            side: o.side.clone(),
            resume: o.resume.clone(),
            model: o.model.clone(),
            effort: o.effort.clone(),
            mode: o.mode,
            permissions: o.permissions,
            at_most: None,
            like: (o.like_model.clone(), o.like_effort.clone()),
            brief: false,
            about: PathBuf::new(),
            allow: o.allow.clone(),
            ask: o.ask.clone(),
            deny: o.deny.clone(),
            dirs: o.dirs.iter().map(|d| cwd.join(d)).collect(),
            agent: o.agent.clone(),
            profile: o.profile.clone(),
            most_turns: o.most_turns,
            most_credits: o.most_credits,
            unattended: o.unattended,
            copilot: false,
            intent: false,
            bounds: None,
            prompt: OwnPrompt::default(),
            ..Start::default()
        })
    }
}

/// How much of what was said a client gets that has `turns` of it to read.
fn wants(things: u64, turns: u64) -> Wants {
    let messages = if turns > 0 { turns + 2 } else { 0 };
    Wants {
        things: usize::try_from(things).unwrap_or(usize::MAX),
        messages: usize::try_from(messages).unwrap_or(usize::MAX),
        ..Wants::default()
    }
}

pub(crate) fn reply_of(id: &Value, r: Result<Value, RpcError>) -> String {
    match r {
        Ok(v) => reply_line(id, v),
        Err(e) => fault_line(id, &e),
    }
}

/// Whether two words are the same, without telling by the time it takes how much of them is.
fn same(a: &str, b: &str) -> bool {
    let differ = a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b));
    !b.is_empty() && a.len() == b.len() && differ == 0
}

/// What the server says to a client that wants a connection which outlives its wire.
fn made(env: &Env, s: &Serving, got: u64, known: bool) -> String {
    let runtime = Config::load(env).map_or(true, |c| find_runtime(&c, env).is_some());
    let uname = rustix::system::uname();
    let host = uname.nodename().to_string_lossy();
    link_line(
        MADE,
        Made {
            got,
            known,
            version: VERSION.to_owned(),
            protocol: PROTOCOL,
            host: host.split('.').next().unwrap_or_default().to_owned(),
            home: env.get("HOME").cloned().unwrap_or_default(),
            folder: s.home.display().to_string(),
            runtime,
        },
    )
}
