//! The sessions as a tree. There is nothing else in it: each stands at the top or under another.

use std::collections::{HashMap, HashSet};

use cheaphand_client::Need;
use cheaphand_protocol::{About, Intent, SessionEntry, Standing};
use cheaphand_text::one_line;
use cheaphand_view::has_words;
use cheaphand_view::intents::{Mark, is_through};

use crate::aside::is_space;
use crate::desk::{Action, Desk, Talk};
use crate::subs::{Of, Sub};

/// How a session stands: what goes on in it, or else what its owner says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Asks,
    Works,
    Failed,
    Open,
    Shelved,
    Done,
    Archived,
}

impl Group {
    pub const ALL: [Self; 7] = [
        Self::Asks,
        Self::Works,
        Self::Failed,
        Self::Open,
        Self::Shelved,
        Self::Done,
        Self::Archived,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Asks => "Waiting for you",
            Self::Works => "Working",
            Self::Failed => "Failed",
            Self::Open => "Open",
            Self::Shelved => "Shelved",
            Self::Done => "Done",
            Self::Archived => "Archive",
        }
    }

    /// Whether it has something to say to its owner.
    pub const fn calls(self) -> bool {
        matches!(self, Self::Asks | Self::Works | Self::Failed)
    }

    const fn of(standing: Standing) -> Self {
        match standing {
            Standing::Open => Self::Open,
            Standing::Shelved => Self::Shelved,
            Standing::Done => Self::Done,
            Standing::Archived => Self::Archived,
        }
    }

    /// Of a session as the server and, where it is open here, its conversation tell.
    pub fn now(s: Option<&SessionEntry>, t: Option<&Talk>) -> Self {
        let live = t.map(|t| (!t.chat.questions.is_empty(), t.chat.busy));
        let (asks, works) =
            live.unwrap_or_else(|| s.map_or((false, false), |s| (s.asks, s.working)));
        let standing = s.map(|s| s.about.standing).unwrap_or_default();
        match () {
            () if asks => Self::Asks,
            () if works => Self::Works,
            () if standing == Standing::Open && s.is_some_and(|s| s.failed) => Self::Failed,
            () => Self::of(standing),
        }
    }
}

/// Another computer whose sessions show here too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    /// As `ssh` takes it.
    pub name: String,
    pub state: Reach,
    /// Why it is away, and what it takes to change that.
    pub why: String,
    pub need: Option<Need>,
    /// The connection is only taken up again once the user signs in.
    pub door: bool,
    /// The user's home directory there.
    pub home: String,
    /// There is a connection. It takes requests also while its wire is cut, and they arrive later.
    pub linked: bool,
    /// The user wants to hear when it is there.
    pub wanted: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Reach {
    #[default]
    Up,
    Joining,
    Away,
}

impl Machine {
    const fn words(&self) -> &'static str {
        match (self.state, self.need) {
            (Reach::Up, _) => "",
            (Reach::Joining, _) => "connecting",
            (Reach::Away, _) if self.door => "sign in",
            (Reach::Away, None) => "away",
            (Reach::Away, Some(Need::SignIn)) => "sign in",
            (Reach::Away, Some(Need::Program | Need::Runtime)) => "needs setup",
            (Reach::Away, Some(Need::Name)) => "not found",
            (Reach::Away, Some(Need::Other)) => "stopped",
        }
    }
}

/// A line of the tree. All are as high.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// The name of a part, which folds.
    Head {
        key: &'static str,
        name: &'static str,
        open: bool,
        /// Those that call for the user, the most pressing first. They stand beside the name, so
        /// that the lines under it stay where they are when there is one more or none any more.
        calls: Vec<Calls>,
    },
    /// A machine that sessions are on; the empty name is this one.
    Machine {
        name: String,
        about: &'static str,
        up: bool,
        count: usize,
        on: bool,
    },
    Session(Node),
    /// Something that belongs to the session over it.
    Sub(Sub),
    /// Those that were handed something by this session, and are through with it.
    Through {
        session: String,
        count: usize,
        /// Others stand above it that go on.
        others: bool,
        depth: usize,
        open: bool,
    },
    /// Room between two parts.
    Gap,
}

/// How many sessions stand like this, and whether only those show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calls {
    pub group: Group,
    pub count: usize,
    pub on: bool,
    /// The one, where there is only one.
    pub one: Option<Box<Node>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub talk: Option<u64>,
    pub session: String,
    pub cwd: String,
    pub title: String,
    /// What tells it from another of the same title: its folder, or how long ago it was used.
    pub apart: String,
    /// It was forked from another.
    pub forked: bool,
    /// An agent started it.
    pub made: bool,
    /// The machine that it is on, or nothing for this one, and whether that isn't there now.
    pub host: String,
    pub away: bool,
    pub group: Group,
    /// How its intent stands, if it has one, and whether that has to be found out first.
    pub mark: Option<Mark>,
    pub needs: bool,
    /// It is the draft that is to be settled next in its tree.
    pub settle: bool,
    /// Some have an intent, whose signs need more room than those of the others.
    pub wide: bool,
    /// It was handed something by the session above it, and is through with that.
    pub through: bool,
    pub depth: usize,
    /// It is the one in view.
    pub front: bool,
    /// What shows of it has a line of its own.
    pub inside: bool,
    pub unseen: bool,
    /// Whether there is something under it, and whether that shows.
    pub under: bool,
    pub open: bool,
}

/// Which line of the tree is meant: a session, or something of it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct At {
    pub session: String,
    pub of: Of,
}

impl Row {
    pub fn at(&self) -> Option<At> {
        let (session, of) = match self {
            Self::Session(n) => (&n.session, Of::Talk),
            Self::Sub(s) => (&s.session, s.of.clone()),
            _ => return None,
        };
        let session = session.clone();
        Some(At { session, of })
    }

    pub const fn depth(&self) -> usize {
        match self {
            Self::Session(n) => n.depth,
            Self::Sub(s) => s.depth,
            Self::Through { depth, .. } => *depth,
            _ => 0,
        }
    }

    /// What goes there. A session that is in view has more to show than its conversation, which
    /// this puts away.
    pub fn go(&self) -> Option<Action> {
        match self {
            Self::Session(n) if n.front => Some(Action::Alone),
            Self::Session(n) => Some(n.go()),
            Self::Sub(s) => Some(s.go()),
            Self::Through { session, .. } => Some(Action::Fold(through(session))),
            _ => None,
        }
    }
}

impl Node {
    /// What goes there.
    pub fn go(&self) -> Action {
        match self.talk {
            Some(id) => Action::Front(id),
            None => Action::Go {
                session: self.session.clone(),
                cwd: self.cwd.clone(),
            },
        }
    }
}

/// How long ago something was, in as few letters as say it.
pub fn ago(ms: u64) -> String {
    let m = ms / 60_000;
    match m {
        0 => "now".to_owned(),
        1..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        1440..10_080 => format!("{}d", m / 1440),
        _ => format!("{}w", m / 10_080),
    }
}

/// The last part of a folder's path.
pub fn name_of(cwd: &str) -> &str {
    cwd.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(cwd)
}

/// Which session each stands under, without those that aren't there, and without circles.
pub fn parents(sessions: &[SessionEntry]) -> HashMap<&str, &str> {
    let known: HashSet<&str> = sessions.iter().map(|s| s.id.as_str()).collect();
    let mut up: HashMap<&str, &str> = HashMap::new();
    for s in sessions {
        let parent = match s.about.parent.as_str() {
            "" => s.from.as_str(),
            "-" => continue,
            p => p,
        };
        if !known.contains(parent) || parent == s.id {
            continue;
        }
        let mut at = parent;
        let round = loop {
            match up.get(at) {
                Some(p) if *p == s.id => break true,
                Some(p) => at = p,
                None => break false,
            }
        };
        if !round {
            up.insert(&s.id, parent);
        }
    }
    up
}

/// The name by which those under a session fold that are through. They are folded unless somebody
/// unfolds them.
fn through(session: &str) -> String {
    format!("through:{session}")
}

/// The lines of the tree. Those among `held` stay, in that order, whatever happens meanwhile.
pub fn rows(d: &Desk, held: &[At]) -> Vec<Row> {
    let mut nodes: Vec<(Node, usize)> = Vec::new();
    // What isn't saved yet is the newest.
    for t in d.talks.iter().rev() {
        let c = &t.chat;
        let known = d.sessions.iter().any(|s| s.id == c.session);
        // What is written in one has nowhere else to be found again.
        if known || !(c.has_talk() || t.id == d.front || !c.draft().is_empty()) {
            continue;
        }
        nodes.push((node(d, None, Some(t)), usize::MAX));
    }
    for (i, s) in d.sessions.iter().enumerate() {
        let t = d.talks.iter().find(|t| t.chat.session == s.id);
        nodes.push((node(d, Some(s), t), i));
    }
    tell_apart(d, &mut nodes);
    with_intents(d, &mut nodes);
    let places: HashMap<&str, usize> = {
        let all = held.iter().enumerate().rev();
        all.map(|(i, h)| (h.session.as_str(), i)).collect()
    };
    if !held.is_empty() {
        // One that came meanwhile goes to the end, where it moves nothing.
        nodes.sort_by_key(|n| places.get(n.0.session.as_str()).map_or(usize::MAX, |i| *i));
    }
    let mut out = Vec::new();
    let mut calls = Vec::new();
    for group in Group::ALL {
        let mut all = nodes.iter().filter(|n| n.0.group == group);
        let first = all.next();
        let count = usize::from(first.is_some()) + all.count();
        let on = d.only == Some(group);
        // The line of the inbox says so already.
        let said = group == Group::Asks && {
            let asks = |n: &&(Node, usize)| n.0.group == group;
            let waits = |id: &str| d.plan.all.inbox.iter().any(|w| w.session == id);
            nodes
                .iter()
                .filter(asks)
                .all(|n| n.0.front || waits(&n.0.session))
        };
        if (group.calls() && count > 0 && !said) || on {
            let one = first.filter(|_| count == 1);
            let one = one.map(|n| Box::new(n.0.clone()));
            calls.push(Calls {
                group,
                count,
                on,
                one,
            });
        }
    }
    let here = Machine::default();
    for m in std::iter::once(&here).chain(&d.machines) {
        let there = |n: &&(Node, usize)| n.0.host == m.name && n.0.group != Group::Archived;
        let on = d.machine.as_ref() == Some(&m.name);
        if on || m.state != Reach::Up {
            out.push(Row::Machine {
                count: nodes.iter().filter(there).count(),
                on,
                name: m.name.clone(),
                about: m.words(),
                up: m.state == Reach::Up,
            });
        }
    }
    if !out.is_empty() {
        out.push(Row::Gap);
    }
    out.push(Row::Head {
        key: "sessions",
        name: "Sessions",
        open: d.shows("sessions"),
        calls,
    });
    if d.shows("sessions") {
        sessions(d, nodes, held, &mut out);
    }
    out
}

/// Those with an intent stand first and in the order that these have, and say how they stand.
fn with_intents(d: &Desk, nodes: &mut [(Node, usize)]) {
    let all = d.plan.all.intents.iter().enumerate();
    let all: HashMap<&str, (usize, &Intent)> = all.map(|(n, i)| (i.id.as_str(), (n, i))).collect();
    if all.is_empty() {
        return;
    }
    let of = |n: &Node| {
        let here = n.host.is_empty();
        all.get(n.session.as_str()).filter(|_| here)
    };
    nodes.sort_by_key(|(n, at)| match of(n) {
        _ if *at == usize::MAX => (0, 0),
        Some((n, _)) => (1, *n),
        None => (2, 0),
    });
    let settle = d.plan.all.to_settle();
    for (n, _) in nodes {
        let own = of(n).map(|i| i.1).filter(|i| !i.plain);
        n.wide = true;
        (n.mark, n.needs) = (own.map(Mark::of), own.is_some_and(Intent::needs_intent));
        n.settle = own.is_some_and(|i| settle.contains(&i.id.as_str()));
    }
}

/// Two with the same title get a word beside it: the folder where that says it, and else the time.
fn tell_apart(d: &Desk, nodes: &mut [(Node, usize)]) {
    let mut by: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (n, at)) in nodes.iter().enumerate() {
        if n.group != Group::Archived && *at != usize::MAX {
            by.entry(n.title.clone()).or_default().push(i);
        }
    }
    for same in by.into_values().filter(|s| s.len() > 1) {
        let folders: HashSet<&str> = same.iter().map(|i| name_of(&nodes[*i].0.cwd)).collect();
        let named = folders.len() == same.len();
        for i in same {
            let (n, at) = &mut nodes[i];
            n.apart = if named && !is_space(&n.cwd) {
                name_of(&n.cwd).to_owned()
            } else {
                ago(d.sessions[*at].ago)
            };
        }
    }
}

fn node(d: &Desk, s: Option<&SessionEntry>, t: Option<&Talk>) -> Node {
    let title = t.map_or("", |t| t.chat.title.as_str());
    let title = if title.is_empty() {
        s.map_or("New session", |s| s.title.as_str())
    } else {
        title
    };
    let chat = t.map(|t| &t.chat);
    let session = s.map_or_else(|| chat.map(|c| c.session.clone()), |s| Some(s.id.clone()));
    let cwd = s.map_or_else(|| chat.map(|c| c.cwd.clone()), |s| Some(s.cwd.clone()));
    let session = session.unwrap_or_default();
    let title = one_line(title);
    let title = if title.is_empty() {
        d.no_title(&session).to_owned()
    } else {
        title
    };
    // That it is a fork shows beside its title, which has no room to lose.
    let bare = title.rsplit_once(" (fork").map(|x| x.0.to_owned());
    let forked = bare.is_some() && s.is_some_and(|s| s.how == "fork");
    let mut group = Group::now(s, t);
    let made = s.is_some_and(|s| s.how == "agent");
    let host = s.map(|s| s.host.clone());
    let host = host.or_else(|| t.map(|t| t.chat.host.clone()));
    let host = host.unwrap_or_default();
    let away = !host.is_empty() && !d.is_up(&host);
    if away && group.calls() {
        // What goes on there now, nobody knows.
        group = Group::of(s.map(|s| s.about.standing).unwrap_or_default());
    }
    Node {
        made,
        away,
        host,
        open: d.shows(&session),
        talk: t.map(|t| t.id),
        cwd: cwd.unwrap_or_default(),
        title: bare.filter(|_| forked).unwrap_or(title),
        apart: String::new(),
        forked,
        group,
        mark: None,
        needs: false,
        settle: false,
        wide: false,
        through: s.is_some_and(is_through),
        depth: 0,
        front: d.archive.is_none() && !d.plan.inbox && t.is_some_and(|t| t.id == d.front),
        inside: false,
        unseen: about_of(d, s, t).is_some_and(|a| a.unread > 0),
        under: false,
        session,
    }
}

/// What is kept about a session, as far as it is known.
fn about_of<'a>(d: &'a Desk, s: Option<&'a SessionEntry>, t: Option<&Talk>) -> Option<&'a About> {
    let fresh = || {
        let id = &t?.chat.session;
        d.fresh.iter().find(|f| f.0 == *id).map(|f| &f.1)
    };
    s.map(|s| &s.about).or_else(fresh)
}

fn sessions(d: &Desk, nodes: Vec<(Node, usize)>, held: &[At], out: &mut Vec<Row>) {
    let sought = d.sought.trim();
    let flat = !sought.is_empty() || d.only.is_some();
    let fits = |n: &Node| {
        d.only.map_or(n.group != Group::Archived, |g| n.group == g)
            && d.machine.as_ref().is_none_or(|m| n.host == *m)
            && has_words(sought, &[&n.title, &n.host, name_of(&n.cwd)])
    };
    let nodes: Vec<Node> = nodes.into_iter().map(|n| n.0).filter(fits).collect();
    let up = if flat {
        HashMap::new()
    } else {
        let mut up = parents(&d.sessions);
        // One that isn't saved yet stands where it was begun, unless it was moved since.
        for t in d.talks.iter().filter(|t| !t.parent.is_empty()) {
            let id = t.chat.session.as_str();
            let mut over = std::iter::successors(Some(t.parent.as_str()), |p| up.get(p).copied());
            if d.about(id).parent.is_empty() && !over.any(|p| p == id) {
                up.entry(id).or_insert(&t.parent);
            }
        }
        up
    };
    let here: HashSet<&str> = nodes.iter().map(|n| n.session.as_str()).collect();
    // One whose own is put away moves up to the next that shows.
    let above = |id: &str| {
        let mut at = up.get(id).copied()?;
        while !here.contains(at) {
            at = up.get(at).copied()?;
        }
        Some(at)
    };
    let mut under: Under<'_> = HashMap::new();
    let mut tops = Vec::new();
    for n in &nodes {
        match above(&n.session) {
            Some(p) => under.entry(p).or_default().push(n),
            None => tops.push(n),
        }
    }
    let subs = nodes.iter().filter(|_| !flat);
    let subs = subs.map(|n| (n.session.as_str(), d.subs(&n.session, &n.cwd, held)));
    // Those that are through stand in one line behind the others.
    let mut through_with: HashMap<&str, bool> = HashMap::new();
    let held: HashSet<&str> = held.iter().map(|h| h.session.as_str()).collect();
    let aside = |n: &&Node| n.through && !n.front && !held.contains(n.session.as_str());
    if !flat {
        for (p, kids) in &mut under {
            let (done, rest): (Vec<_>, _) = kids.iter().copied().partition(aside);
            if !done.is_empty() {
                *kids = rest.into_iter().chain(done).collect();
                through_with.insert(p, !d.shows(&through(p)));
            }
        }
    }
    let all = All {
        under,
        subs: subs.collect(),
        through: through_with,
        aside: &aside,
    };
    for n in tops {
        all.put(n, 0, out);
    }
}

type Under<'a> = HashMap<&'a str, Vec<&'a Node>>;

/// What stands under each session: what belongs to it, and other sessions.
struct All<'a> {
    under: Under<'a>,
    subs: HashMap<&'a str, Vec<Sub>>,
    /// Those with some under them that are through, and whether these show one by one.
    through: HashMap<&'a str, bool>,
    aside: &'a dyn Fn(&&Node) -> bool,
}

impl All<'_> {
    fn of(&self, n: &Node) -> (&[Sub], &[&Node]) {
        let id = n.session.as_str();
        let subs = self.subs.get(id).map_or(&[][..], Vec::as_slice);
        (subs, self.under.get(id).map_or(&[][..], Vec::as_slice))
    }

    fn unseen(&self, n: &Node) -> bool {
        let (subs, kids) = self.of(n);
        n.unseen || subs.iter().any(|s| s.new) || kids.iter().any(|k| self.unseen(k))
    }

    fn put(&self, n: &Node, depth: usize, out: &mut Vec<Row>) {
        let (subs, kids) = self.of(n);
        out.push(Row::Session(Node {
            depth,
            under: !kids.is_empty() || !subs.is_empty(),
            inside: n.open && subs.iter().any(|s| s.front),
            // One that is folded says so for those that don't show.
            unseen: if n.open { n.unseen } else { self.unseen(n) },
            ..n.clone()
        }));
        if !n.open {
            return;
        }
        out.extend(subs.iter().map(|s| {
            let depth = depth + s.depth;
            Row::Sub(Sub { depth, ..s.clone() })
        }));
        let Some(open) = self.through.get(n.session.as_str()).copied() else {
            return kids.iter().for_each(|k| self.put(k, depth + 1, out));
        };
        let at = kids.iter().position(self.aside).unwrap_or(kids.len());
        let (rest, done) = kids.split_at(at);
        rest.iter().for_each(|k| self.put(k, depth + 1, out));
        out.push(Row::Through {
            session: n.session.clone(),
            count: done.len(),
            others: !rest.is_empty(),
            depth: depth + 1,
            open,
        });
        if open {
            done.iter().for_each(|k| self.put(k, depth + 2, out));
        }
    }
}
