//! What stands beside the conversation: what its owner keeps about a session, the box that asks for
//! more of it, and the page with a diff.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use cheaphand_protocol::{
    About, AboutChange, Attachment, AttachmentKind, Commit, FileChange, NewIntent, Review,
    Reviewed, SessionEntry, Standing, pull_of,
};
use cheaphand_text::{first_line, one_line};
use cheaphand_view::intents::IntentAsk;
use cheaphand_view::{Body, Chat, Entry, has_words, is_id};
use serde_json::Value;

use crate::beside::Stands;
use crate::carry::Carrying;
use crate::changes::Changes;
use crate::desk::{Action, Desk, Do, Talk};
use crate::intents::Deed;
use crate::machines::short;
use crate::subs::Of;
use crate::tree::{Group, name_of, parents};

/// What the box over the window is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Go,
    Stand,
    Move,
    Link,
    Tag,
    Attach,
    New,
    /// The folder that the session in view works in, and what to do with that.
    Folder,
    Place,
    /// The other machines, adding one, and what to do with one.
    Machines,
    Machine,
    OfMachine,
    /// The sub-agents of the session in view.
    Agents,
    /// What to add to the panel.
    Add,
    /// The checkout whose changes to show.
    Checkout,
    /// What to do with a session of the tree.
    Row,
    Rename,
}

impl Purpose {
    /// The word before what is typed, what the box says while it is empty, and at the bottom.
    pub const fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Go => (
                "",
                "Search sessions, reviews, commands and settings",
                "Go to a session, or paste the link of a pull request",
            ),
            Self::Stand => ("Status", "Pick one", "Where this session stands"),
            Self::Move => (
                "Move under",
                "A session",
                "Pick the session to put this one under",
            ),
            Self::Link => ("Link to", "A session", "Pick the session to link to"),
            Self::Tag => ("Tag", "A word", "Pick a tag, or write a new one"),
            Self::Row => ("Session", "What to do", "Do something with this session"),
            Self::Checkout => (
                "All changes of",
                "A checkout",
                "Pick the checkout whose changes to see",
            ),
            Self::Rename => ("Rename", "A new name", "Write the name it should have"),
            Self::Agents => (
                "Sub-agents",
                "Its task",
                "Open one, to see what it does and talk to it",
            ),
            Self::Add => ("Add", "What", "Kept for you: the agent doesn't see it"),
            Self::Machines => (
                "Machines",
                "A machine",
                "Their sessions show in the tree, beside yours here",
            ),
            Self::Machine => (
                "Add a machine",
                "Its name, or user@box",
                "It is reached with your own ssh",
            ),
            Self::OfMachine => ("Machine", "What to do", "Do something with this machine"),
            Self::Folder => (
                "Work in",
                "A folder, or its path",
                "Pick the folder that this session works in",
            ),
            Self::Place => ("Folder", "What to do", "Where this session works"),
            Self::New => ("New session on", "A machine", "Pick where the session runs"),
            Self::Attach => (
                "Attach",
                "A pull request, a link or a file's path",
                "Paste a link, like a pull request",
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub purpose: Purpose,
    /// The session that it is about; empty for the one in view.
    pub of: String,
    pub text: String,
    pub at: usize,
    /// The one that it was opened from, for Escape.
    pub before: Option<Box<Palette>>,
}

impl Palette {
    /// Comes after `was`, or goes back to where the same stood already.
    pub(crate) fn follows(&mut self, was: Self) {
        let same = |p: &Self| p.purpose == self.purpose && p.of == self.of;
        let mut up = Some(&was);
        while let Some(p) = up {
            if same(p) {
                self.before.clone_from(&p.before);
                return;
            }
            up = p.before.as_deref();
        }
        self.before = Some(Box::new(was));
    }
}

/// A line of the box.
#[derive(Debug, Clone)]
pub struct Offer {
    pub label: String,
    pub hint: String,
    pub icon: &'static str,
    pub group: Option<Group>,
    pub go: Vec<Action>,
}

/// A page in place of the conversation.
pub struct Page {
    pub title: String,
    pub about: String,
    pub label: &'static str,
    /// The attachment or the entry that it shows, and where it can be opened.
    pub of: PageOf,
    pub url: String,
    pub state: Reading,
    /// The checkout that it is of, if that is known.
    pub root: String,
    /// What a pull request's page says at its top.
    pub head: Head,
    /// Which reading of it this is.
    pub read: u64,
    /// It goes on to show what came after its turn, and what it was read after.
    pub follows: bool,
    pub seen: (u64, bool),
}

/// Who wants to merge what into what.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub number: u64,
    /// `open`, `draft`, `merged` or `closed`, or nothing for what is no request.
    pub status: String,
    pub by: String,
    /// When it was opened or sent last, in milliseconds of Unix time.
    pub at: u64,
    pub body: String,
    pub branch: String,
    pub base: String,
    pub commits: Vec<Commit>,
    /// `owner/repo#142` for one on GitHub, and the commit that it was read at.
    pub pull: String,
    pub commit: String,
}

impl Page {
    pub fn new(of: PageOf, title: &str, about: &str) -> Self {
        Self {
            root: match &of {
                PageOf::Checkout(root) => root.clone(),
                _ => String::new(),
            },
            head: Head::default(),
            title: title.to_owned(),
            about: about.to_owned(),
            label: "DIFF",
            of,
            url: String::new(),
            state: Reading::Waits,
            read: 0,
            follows: false,
            seen: (0, false),
        }
    }

    /// Takes over a diff.
    pub fn show(&mut self, diff: &str) {
        let c = Changes::read(diff);
        self.read += 1;
        // What came may say why there is none.
        self.state = if c.files.is_empty() && !diff.trim().is_empty() {
            Reading::Failed(first_line(diff, 200))
        } else {
            Reading::There(c)
        };
    }

    /// Takes over what was read of a checkout.
    pub fn show_checkout(&mut self, r: Reviewed) {
        self.show(&r.diff);
        (self.head.branch, self.head.base) = (r.branch, r.base);
        self.head.commits = r.commits;
        if r.kept {
            "as it was sent: its branch isn't there any more".clone_into(&mut self.about);
        }
    }

    /// The checkout that it shows, or nothing for the folder of the session.
    pub fn root(&self) -> &str {
        match self.of {
            PageOf::Pull(_) => "",
            _ => &self.root,
        }
    }

    /// Takes over the answer to a reading of a checkout. What is there already is still good to read
    /// when that fails, and why is `said`.
    pub fn read_or(&mut self, answer: Result<Value, String>, said: &mut Vec<String>) {
        let read = answer.and_then(|v| {
            serde_json::from_value::<Reviewed>(v)
                .map_err(|e| format!("The changes can't be read: {e}"))
        });
        match read {
            Ok(r) => self.show_checkout(r),
            Err(why) if matches!(self.state, Reading::There(_)) => said.push(why),
            Err(why) => self.state = Reading::Failed(why),
        }
    }

    /// Whether it is a request to look at, and not only what is changed.
    pub fn asks(&self) -> bool {
        matches!(self.of, PageOf::Pull(_) | PageOf::Review(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PageOf {
    Pull(u64),
    /// What the turn changed whose entry has this key.
    Turn(u64),
    /// All that this checkout changed.
    Checkout(String),
    /// All that the session in view changed.
    Session,
    /// The change that the agent sent, by its attachment.
    Review(u64),
}

pub enum Reading {
    Waits,
    There(Changes),
    Failed(String),
}

/// Whether cheaphand made this folder for a session.
pub fn is_space(cwd: &str) -> bool {
    // One for a piece of another stands in that.
    cwd.contains("/spaces/")
}

impl Desk {
    /// What is kept about a session.
    pub fn about(&self, session: &str) -> &About {
        static NOTHING: std::sync::LazyLock<About> = std::sync::LazyLock::new(About::default);
        let saved = self.sessions.iter().find(|s| s.id == session);
        let saved = saved.map(|s| &s.about);
        saved
            .or_else(|| self.fresh.iter().find(|f| f.0 == session).map(|f| &f.1))
            .unwrap_or(&NOTHING)
    }

    pub fn entry_of(&self, session: &str) -> Option<&SessionEntry> {
        self.sessions.iter().find(|s| s.id == session)
    }

    /// The title of a session, as it shows.
    pub fn title_of(&self, session: &str) -> String {
        let name = self.name_of(session);
        if name.is_empty() {
            return self.no_title(session).to_owned();
        }
        name
    }

    /// The same, or nothing where it has none.
    pub(crate) fn name_of(&self, session: &str) -> String {
        let saved = || self.entry_of(session).map_or("", |s| s.title.as_str());
        one_line(self.open_title(session).unwrap_or_else(saved).trim())
    }

    /// The title that the conversation of a session says, where that is open and has one.
    fn open_title(&self, session: &str) -> Option<&str> {
        let open = self.talks.iter().find(|t| t.chat.session == session);
        let title = open.map(|t| t.chat.title.as_str());
        title.filter(|t| !t.is_empty())
    }

    /// The title of one from the list, without looking for it there: there may be thousands.
    fn title_in<'a>(&'a self, s: &'a SessionEntry) -> &'a str {
        self.open_title(&s.id).unwrap_or(&s.title)
    }

    /// What a session is called before it has a title.
    pub(crate) fn no_title(&self, session: &str) -> &'static str {
        if self.plan.of(session).is_some() {
            "New intent"
        } else {
            "New session"
        }
    }

    /// The session that this one stands under.
    pub fn parent_of(&self, session: &str) -> Option<&str> {
        parents(&self.sessions).get(session).copied()
    }

    /// The sessions over this one, the top one first.
    pub fn path_of(&self, session: &str) -> Vec<String> {
        self.path_in(&parents(&self.sessions), session)
    }

    /// The same, for more than one.
    pub(crate) fn path_in(&self, up: &HashMap<&str, &str>, session: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut at = up.get(session).copied();
        while let Some(p) = at {
            out.push(self.title_of(p));
            at = up.get(p).copied();
        }
        out.reverse();
        out
    }

    /// The archived sessions that fit what is looked for, each with how many went along with it.
    /// One that went along with another only shows by itself when it is looked for.
    pub fn put_away(&self) -> Vec<(&SessionEntry, usize)> {
        let sought = self.archive.as_deref().unwrap_or_default();
        let sought = sought.trim();
        let up = parents(&self.sessions);
        let away = |s: &&SessionEntry| s.about.standing == Standing::Archived;
        let gone = self.sessions.iter().filter(away);
        let gone: HashSet<&str> = gone.map(|s| s.id.as_str()).collect();
        let mut kids: HashMap<&str, Vec<&str>> = HashMap::new();
        for (kid, parent) in up.iter().filter(|(kid, _)| gone.contains(*kid)) {
            kids.entry(parent).or_default().push(kid);
        }
        let along = |s: &str| {
            let mut n = 0;
            let mut above = vec![s];
            while let Some(p) = above.pop() {
                let all = kids.get(p).map_or(&[][..], Vec::as_slice);
                n += all.len();
                above.extend(all);
            }
            n
        };
        let shows = |s: &&SessionEntry| {
            let with_other = up.get(s.id.as_str()).is_some_and(|p| gone.contains(p));
            gone.contains(s.id.as_str())
                && if sought.is_empty() {
                    !with_other
                } else {
                    has_words(sought, &[self.title_in(s)])
                }
        };
        let all = self.sessions.iter().filter(shows);
        all.map(|s| (s, along(&s.id))).collect()
    }

    /// What links here: the session, its title and what it calls this one.
    pub fn links_to(&self, session: &str) -> Vec<(String, String, String)> {
        let with = |s: &SessionEntry| {
            let l = s.about.links.iter().find(|l| l.session == session)?;
            Some((s.id.clone(), self.title_of(&s.id), l.label.clone()))
        };
        self.sessions.iter().filter_map(with).collect()
    }

    pub fn group_of(&self, session: &str) -> Group {
        let open = self.talks.iter().find(|t| t.chat.session == session);
        Group::now(self.entry_of(session), open)
    }

    /// The session that the box is about.
    pub fn meant(&self) -> &str {
        let of = self.palette.as_ref().map_or("", |p| p.of.as_str());
        if of.is_empty() {
            &self.in_view().chat.session
        } else {
            of
        }
    }

    fn change(&self, change: AboutChange) -> Action {
        Action::Change {
            session: self.meant().to_owned(),
            change,
        }
    }

    /// The folders that sessions here worked in, the last one first, and the one that is typed.
    fn folder_offers(&self, typed: &str) -> Vec<Offer> {
        let c = &self.in_view().chat;
        let offer = |label: String, hint: &str, go: Action| Offer {
            label,
            hint: hint.to_owned(),
            icon: "folder",
            group: None,
            go: vec![go],
        };
        let mut out = Vec::new();
        if typed.starts_with(['/', '~']) {
            let go = Action::InFolder(Some(typed.to_owned()));
            out.push(offer(typed.to_owned(), "", go));
        }
        let mut seen: Vec<&str> = vec![&c.cwd];
        let want = typed.to_lowercase();
        for s in self.sessions.iter().filter(|s| s.host == c.host) {
            let own = cheaphand_text::tilde(&s.cwd, &c.home);
            if seen.contains(&s.cwd.as_str()) || is_space(&s.cwd) || out.len() > 6 {
                continue;
            }
            seen.push(&s.cwd);
            if own.to_lowercase().contains(&want) && own != typed {
                out.push(offer(own, "", Action::InFolder(Some(s.cwd.clone()))));
            }
        }
        if typed.is_empty() {
            if c.host.is_empty() {
                let label = "Choose a folder…".to_owned();
                out.push(offer(label, "", Action::Browse(true)));
            }
            if !c.folder.space {
                let hint = "cheaphand makes one for this session";
                let go = Action::InFolder(None);
                out.push(offer("A new folder of its own".to_owned(), hint, go));
            }
        }
        out
    }

    /// What can be done with the folder of the session in view.
    fn place_offers(&self, want: &str) -> Vec<Offer> {
        let c = &self.in_view().chat;
        let path = Do::Copy(c.cwd.clone(), "the path".to_owned());
        let shown = cheaphand_text::tilde(&c.cwd, &c.home);
        let change = if c.has_talk() {
            "in a new session, for this one stays where it is"
        } else {
            ""
        };
        let mut all = vec![
            ("Copy the path", shown.as_str(), Action::Do(path)),
            (
                "Open the folder",
                "",
                Action::OpenFolder(Some(c.cwd.clone())),
            ),
            ("Open a terminal in it", "", Action::Terminals),
            (
                "Work in another folder",
                change,
                Action::Palette(Some(Purpose::Folder)),
            ),
        ];
        // What is on another machine, no program here can open.
        all.retain(|a| c.host.is_empty() || !matches!(a.2, Action::OpenFolder(_)));
        listed(all, want)
    }

    /// What tells a session from others of the same name that show: its folder, or else how long
    /// ago it was used. Nothing where its name does.
    pub fn apart(&self, s: &SessionEntry) -> String {
        let title = self.title_in(s);
        let same = |o: &&SessionEntry| {
            let words = self.title_in(o).split_whitespace();
            o.id != s.id
                && o.about.standing != Standing::Archived
                && words.eq(title.split_whitespace())
        };
        let others: Vec<_> = self.sessions.iter().filter(same).collect();
        if others.is_empty() {
            return String::new();
        }
        let folder = name_of(&s.cwd);
        if !is_space(&s.cwd) && others.iter().all(|o| name_of(&o.cwd) != folder) {
            return folder.to_owned();
        }
        crate::tree::ago(s.ago)
    }

    /// Says of a title whether several sessions that show have it, so that [`Self::apart`] needn't
    /// look through thousands for each of those that have a title of their own.
    fn shared_titles(&self) -> impl Fn(&SessionEntry) -> bool {
        let title = |s: &SessionEntry| {
            let words = self.title_in(s).split_whitespace();
            words.collect::<Vec<_>>().join(" ")
        };
        let shown = |s: &&SessionEntry| s.about.standing != Standing::Archived;
        let mut often: HashMap<String, usize> = HashMap::new();
        for s in self.sessions.iter().filter(shown) {
            *often.entry(title(s)).or_default() += 1;
        }
        move |s| often.get(&title(s)).is_some_and(|n| *n > 1)
    }

    /// The changes that agents sent for review, by their titles: without one those that aren't done
    /// with.
    fn review_offers(&self, want: &str) -> Vec<Offer> {
        let open = self.sessions.iter();
        let open = open.filter(|s| s.about.standing != Standing::Archived);
        let all = open.flat_map(|s| {
            let all = s.about.attachments.iter();
            all.filter_map(move |a| Some((s, a, a.review.as_deref()?)))
        });
        let fits = all.filter(|(_, a, r)| match want {
            "" => !r.done,
            _ => a.name.to_lowercase().contains(want),
        });
        let offer = |(s, a, r): (&SessionEntry, &Attachment, &Review)| Offer {
            label: a.name.clone(),
            hint: match self.title_of(&s.id) {
                of if r.done => format!("done, of {of}"),
                of => format!("review of {of}"),
            },
            icon: "pull",
            group: None,
            go: vec![Action::Into {
                session: s.id.clone(),
                cwd: s.cwd.clone(),
                of: Of::Review(a.id),
            }],
        };
        fits.take(20).map(offer).collect()
    }

    /// Gives 2 for a session of the folder that is worked in, and 1 for one of its repository.
    fn nearness(&self) -> impl Fn(&SessionEntry) -> u8 {
        let c = &self.in_view().chat;
        let all = self.everywhere.iter().map(|o| (o.id.as_str(), o.near));
        let known: HashMap<&str, u8> = all.collect();
        move |s| {
            if s.host == c.host && s.cwd == c.cwd {
                2
            } else {
                known.get(s.id.as_str()).copied().unwrap_or(0)
            }
        }
    }

    /// Those that Copilot CLI and other programs keep, which are in no list but this.
    fn of_others(&self, want: &str) -> impl Iterator<Item = &SessionEntry> {
        let fits = move |s: &&SessionEntry| {
            !s.kept_by.is_empty()
                && s.cant.is_empty()
                && (is_id(want, &s.id)
                    || [&s.title, &s.cwd, &s.kept_by]
                        .iter()
                        .any(|t| t.to_lowercase().contains(want)))
        };
        self.everywhere.iter().filter(fits)
    }

    fn offer_of_other(&self, s: &SessionEntry) -> Offer {
        let mut hint = format!("{}, {}", s.kept_by, cheaphand_view::since(s.ago));
        if !s.cwd.is_empty() {
            let folder = cheaphand_text::tilde(&s.cwd, self.home_on(&s.host).as_str());
            hint = format!("{hint}  {folder}");
        }
        Offer {
            label: one_line(&s.title),
            hint,
            icon: "session",
            group: None,
            go: vec![Action::Go {
                session: s.id.clone(),
                cwd: s.cwd.clone(),
            }],
        }
    }

    /// What the box offers for what is typed.
    pub fn offers(&self) -> Vec<Offer> {
        let Some(p) = &self.palette else {
            return Vec::new();
        };
        let want = p.text.trim().to_lowercase();
        let here = &self.meant().to_owned();
        let on = &self.host_of(here);
        let sessions = |go: &dyn Fn(&SessionEntry) -> Vec<Action>, but: &[&str]| -> Vec<Offer> {
            let fits = |s: &&SessionEntry| {
                !but.contains(&s.id.as_str())
                    && s.about.standing != Standing::Archived
                    // What is kept about a session can only name others on its own machine.
                    && (p.purpose == Purpose::Go || s.host == *on)
                    && (is_id(&want, &s.id)
                        || has_words(&want, &[self.title_in(s), name_of(&s.cwd), &s.host]))
            };
            let (up, shared) = (parents(&self.sessions), self.shared_titles());
            let all = self.sessions.iter().filter(fits);
            let offer = |s: &SessionEntry| Offer {
                label: self.title_of(&s.id),
                hint: {
                    let mut path = self.path_in(&up, &s.id);
                    if !s.host.is_empty() {
                        path.insert(0, format!("on {}", short(&s.host)));
                    }
                    let apart = shared(s).then(|| self.apart(s));
                    path.extend(apart.filter(|a| !a.is_empty()));
                    path.join(" / ")
                },
                icon: "",
                group: Some(self.group_of(&s.id)),
                go: go(s),
            };
            if p.purpose != Purpose::Go {
                return all.take(50).map(offer).collect();
            }
            // As in /resume: those of this folder first, then those of its repository.
            let near = self.nearness();
            let others = self.of_others(&want).map(|s| (s.near, s, true));
            let mut all: Vec<_> = all.map(|s| (near(s), s, false)).chain(others).collect();
            all.sort_by_key(|(near, s, _)| (Reverse(*near), s.ago));
            // Only those that show are worth saying more of.
            let say = |(_, s, other)| match other {
                true => self.offer_of_other(s),
                false => offer(s),
            };
            all.into_iter().take(50).map(say).collect()
        };
        match p.purpose {
            Purpose::Checkout => {
                let all = self.checkouts.iter();
                let all = all.filter(|c| c.to_lowercase().contains(&want));
                all.map(|c| Offer {
                    label: name_of(c).to_owned(),
                    hint: cheaphand_text::tilde(c, &self.home),
                    icon: "",
                    group: None,
                    go: vec![Action::Checkout(c.clone())],
                })
                .collect()
            }
            Purpose::Go => {
                let go = |s: &SessionEntry| {
                    vec![Action::Go {
                        session: s.id.clone(),
                        cwd: s.cwd.clone(),
                    }]
                };
                let mut out = sessions(&go, &[]);
                out.extend(self.review_offers(&want));
                out.extend(self.machine_offers(Purpose::Go, &p.text));
                let offer = |label: String, hint: &str, group, go| Offer {
                    label,
                    hint: hint.to_owned(),
                    icon: "pull",
                    group,
                    go,
                };
                if let Some((repo, n)) = pull_of(p.text.trim()) {
                    let name = format!("{repo}#{n}");
                    let is = |s: &&SessionEntry| {
                        let of = s.about.pull.as_ref();
                        of.is_some_and(|p| p.name.eq_ignore_ascii_case(&name))
                            && s.about.standing != Standing::Archived
                    };
                    for s in self.sessions.iter().filter(is) {
                        let title = self.title_of(&s.id);
                        out.push(offer(
                            title,
                            &format!("is about {name}"),
                            Some(self.group_of(&s.id)),
                            go(s),
                        ));
                    }
                    out.push(offer(
                        format!("New session about {name}"),
                        "checks it out for the session",
                        None,
                        vec![Action::OpenPull(name)],
                    ));
                } else if want.len() > 1 && "pull requests".contains(&want) {
                    out.push(offer(
                        "Pull requests".to_owned(),
                        "yours, and those that wait for your review",
                        None,
                        vec![Action::Do(Do::Slash("pr list".to_owned()))],
                    ));
                }
                out.extend(self.finds(&want));
                out
            }
            Purpose::Stand => Standing::ALL
                .into_iter()
                .filter(|s| s.name().to_lowercase().contains(&want))
                .map(|standing| Offer {
                    label: standing.name().to_owned(),
                    hint: String::new(),
                    icon: "",
                    group: Some(match standing {
                        Standing::Open => Group::Open,
                        Standing::Shelved => Group::Shelved,
                        Standing::Done => Group::Done,
                        Standing::Archived => Group::Archived,
                    }),
                    go: vec![self.change(AboutChange::Stand { standing })],
                })
                .collect(),
            Purpose::Move => {
                let up = parents(&self.sessions);
                // Not under itself or what stands under it.
                let mut but = vec![here.as_str()];
                loop {
                    let more = up.iter().find(|(s, p)| but.contains(p) && !but.contains(s));
                    let Some((s, _)) = more else { break };
                    but.push(s);
                }
                let to = |parent: &str| {
                    let parent = parent.to_owned();
                    vec![self.change(AboutChange::Move { parent })]
                };
                let mut out = sessions(&|s| to(&s.id), &but);
                if up.contains_key(here.as_str()) && "the top".contains(&want) {
                    out.insert(
                        0,
                        Offer {
                            label: "The top".to_owned(),
                            hint: "under no other session".to_owned(),
                            icon: "",
                            group: None,
                            go: to("-"),
                        },
                    );
                }
                out
            }
            Purpose::Link => {
                let mut but = vec![here.as_str()];
                but.extend(self.about(here).links.iter().map(|l| l.session.as_str()));
                sessions(
                    &|s| {
                        vec![self.change(AboutChange::Link {
                            session: s.id.clone(),
                            label: String::new(),
                        })]
                    },
                    &but,
                )
            }
            Purpose::Tag => {
                let has = &self.about(here).tags;
                let mut all: Vec<&String> =
                    self.sessions.iter().flat_map(|s| &s.about.tags).collect();
                all.sort();
                all.dedup();
                let tag = |t: &str, hint: &str| Offer {
                    label: format!("#{t}"),
                    hint: hint.to_owned(),
                    icon: "",
                    group: None,
                    go: vec![self.change(AboutChange::Tag {
                        tag: t.to_owned(),
                        on: true,
                    })],
                };
                let word = want
                    .trim_start_matches('#')
                    .replace(char::is_whitespace, "-");
                let fits = |t: &&&String| !has.contains(t) && t.contains(&word);
                let mut out: Vec<_> = all.iter().filter(fits).map(|t| tag(t, "")).collect();
                if !word.is_empty() && !all.iter().any(|t| **t == word) {
                    out.push(tag(&word, "a new tag"));
                }
                out
            }
            Purpose::Row => {
                let (id, cwd) = (here.clone(), self.entry_of(here).map(|s| s.cwd.clone()));
                let unread = self.entry_of(here).is_some_and(|s| s.about.unread > 0);
                let all = vec![
                    (
                        "Open",
                        "",
                        Action::Go {
                            session: id.clone(),
                            cwd: cwd.unwrap_or_default(),
                        },
                    ),
                    (
                        "New session under it",
                        "with an empty conversation",
                        Action::Under(id.clone()),
                    ),
                    (
                        if unread {
                            "Mark as read"
                        } else {
                            "Mark as unread"
                        },
                        "",
                        Action::Unread {
                            session: id.clone(),
                            on: !unread,
                        },
                    ),
                    ("Rename", "", Action::Palette(Some(Purpose::Rename))),
                    (
                        "Copy the ID",
                        "for /resume, or cheaphand -r in a terminal",
                        Action::Do(Do::Copy(id.clone(), "the session's ID".to_owned())),
                    ),
                    (
                        "Move",
                        "under another session, or to the top",
                        Action::Palette(Some(Purpose::Move)),
                    ),
                    (
                        "Move to another machine",
                        "with its conversation and its code",
                        Action::Carry(Carrying::Where(id.clone())),
                    ),
                    (
                        "Open in the GitHub Copilot app",
                        "",
                        Action::App(id.clone()),
                    ),
                    (
                        "Status",
                        "open, shelved or done",
                        Action::Palette(Some(Purpose::Stand)),
                    ),
                    (
                        "Archive",
                        "with those under it; nothing is deleted",
                        Action::Away {
                            session: id.clone(),
                            on: true,
                        },
                    ),
                    ("Delete", "asks first", Action::Remove(id)),
                ];
                // What there is to do with its intent stands right after opening it.
                let own = if on.is_empty() {
                    self.intent_offers(here)
                } else {
                    Vec::new()
                };
                let own = own
                    .iter()
                    .map(|(name, hint, go)| (*name, &**hint, go.clone()));
                let went = self.entry_of(here).is_some_and(|s| s.about.went.is_some());
                let mut out: Vec<_> = all;
                // The app here sees no session of another machine, but every pull request.
                if !on.is_empty() && self.about(here).pull.is_none() {
                    out.retain(|a| !matches!(a.2, Action::App(_)));
                }
                if went || !self.can_move() {
                    out.retain(|a| !matches!(a.2, Action::Carry(_)));
                }
                out.splice(1..1, own);
                listed(out, &want)
            }
            Purpose::Rename => {
                let title = one_line(p.text.trim());
                if title.is_empty() {
                    return Vec::new();
                }
                let was = self.title_of(here);
                let (hint, go) = if title == was {
                    ("the name it has".to_owned(), Vec::new())
                } else {
                    let session = here.clone();
                    let title = title.clone();
                    let go = Action::Rename { session, title };
                    (format!("in place of {was}"), vec![go])
                };
                vec![Offer {
                    label: title,
                    hint,
                    icon: "",
                    group: None,
                    go,
                }]
            }
            Purpose::Agents => {
                let t = self.in_view();
                let all = t.family().into_iter();
                all.filter(|(_, k)| k.task.to_lowercase().contains(&want))
                    .map(|(depth, k)| {
                        let (group, hint) = match t.stands(k) {
                            Stands::Asks => (Group::Asks, "waits for you"),
                            Stands::Works => (Group::Works, "working"),
                            Stands::Done => (Group::Archived, "done"),
                        };
                        Offer {
                            // Those of a sub-agent stand further in.
                            label: format!(
                                "{}{}",
                                "\u{2003}".repeat(depth),
                                first_line(&k.task, 90)
                            ),
                            hint: hint.to_owned(),
                            icon: "",
                            group: Some(group),
                            go: vec![self.to_handed(&k.call)],
                        }
                    })
                    .collect()
            }
            Purpose::Add => {
                let all = [
                    (
                        "Attachment",
                        "a pull request, a link or a file",
                        Purpose::Attach,
                    ),
                    ("Link", "to another session", Purpose::Link),
                    ("Tag", "", Purpose::Tag),
                    ("Status", "open, shelved, done or archived", Purpose::Stand),
                    (
                        "Parent",
                        "the session that this one stands under",
                        Purpose::Move,
                    ),
                ];
                let fits = |a: &(&str, &str, Purpose)| a.0.to_lowercase().contains(&want);
                all.into_iter()
                    .filter(fits)
                    .map(|(label, hint, p)| Offer {
                        label: label.to_owned(),
                        hint: hint.to_owned(),
                        icon: "",
                        group: None,
                        go: vec![Action::Palette(Some(p))],
                    })
                    .collect()
            }
            Purpose::New | Purpose::Machines | Purpose::Machine | Purpose::OfMachine => {
                let mut out = self.machine_offers(p.purpose, &p.text);
                if p.purpose == Purpose::New && "new intent".contains(&want) {
                    out.push(Offer {
                        label: "New intent".to_owned(),
                        hint: "find out what is wanted, and have its agent do it".to_owned(),
                        icon: "session",
                        group: None,
                        go: vec![Action::Intents(Deed::Ask(IntentAsk::Add(
                            NewIntent::default(),
                        )))],
                    });
                }
                if p.purpose == Purpose::New && "a pull request".contains(&want) {
                    out.push(Offer {
                        label: "A pull request".to_owned(),
                        hint: "yours, or one that waits for your review".to_owned(),
                        icon: "pull",
                        group: None,
                        go: vec![Action::Do(Do::Slash("pr list".to_owned()))],
                    });
                }
                out
            }
            Purpose::Folder => self.folder_offers(p.text.trim()),
            Purpose::Place => self.place_offers(&want),
            Purpose::Attach => {
                let read = Attachment::read(&p.text);
                read.into_iter()
                    .map(|a| Offer {
                        label: a.name.clone(),
                        hint: match a.kind {
                            AttachmentKind::Pull => a.about,
                            AttachmentKind::Web => "Link".to_owned(),
                            AttachmentKind::File => "File".to_owned(),
                            AttachmentKind::Review => String::new(),
                        },
                        icon: "",
                        group: None,
                        go: vec![self.change(AboutChange::Attach { target: a.target })],
                    })
                    .collect()
            }
        }
    }
}

/// Things to do as lines of the box: those whose name has `want` in it.
fn listed(all: Vec<(&str, &str, Action)>, want: &str) -> Vec<Offer> {
    let fits = |a: &(&str, &str, Action)| a.0.to_lowercase().contains(want);
    let one = |(label, hint, go): (&str, &str, Action)| Offer {
        label: label.to_owned(),
        hint: hint.to_owned(),
        icon: "",
        group: None,
        go: vec![go],
    };
    all.into_iter().filter(fits).map(one).collect()
}

/// What a session changed as the files are now, whatever was taken back or put aside since.
#[derive(Default)]
pub struct Changed {
    /// The last entry there was when it was asked for.
    asked: Option<u64>,
    read: u64,
    pub text: String,
    /// Nothing until it is known.
    pub files: Option<Vec<FileChange>>,
}

impl Changed {
    /// Whether it is to be asked for: the conversation came to rest with something new in it.
    pub(crate) fn wants(&mut self, c: &Chat) -> bool {
        let last = c.entries.last().map(|e| e.key);
        let may = |e: &Entry| e.changed() || matches!(e.body, Body::Compacted(_));
        let wants = c.ready && !c.busy && self.asked != last && c.entries.iter().any(may);
        if wants {
            self.asked = last;
        }
        wants
    }

    /// Takes over what came of that. Whether there is something new to read.
    pub(crate) fn take(&mut self, c: &Chat) -> bool {
        let Some((of, text, n)) = &c.since_turn else {
            return false;
        };
        if !of.is_empty() || *n == self.read {
            return false;
        }
        self.read = *n;
        let now = Changes::read(text);
        if now.files.is_empty() && !text.trim().is_empty() {
            // It says why there is none.
            return false;
        }
        self.text.clone_from(text);
        let one = |f: crate::changes::File| FileChange {
            path: f.name,
            add: f.add as u64,
            del: f.del as u64,
            ..FileChange::default()
        };
        self.files = Some(now.files.into_iter().map(one).collect());
        true
    }
}

/// The files that a session changed: as they are, or as its turns tell until that is known.
pub fn files_changed(t: &Talk) -> Vec<FileChange> {
    let known = t.changed.files.clone();
    known.unwrap_or_else(|| files_of(&t.chat))
}

/// The files that a conversation changed, each with all that was added and taken away.
fn files_of(c: &Chat) -> Vec<FileChange> {
    let mut out: Vec<FileChange> = Vec::new();
    for e in &c.entries {
        let Body::Changed { files, .. } = &e.body else {
            continue;
        };
        for f in files {
            if let Some(o) = out.iter_mut().find(|o| o.path == f.path) {
                o.add += f.add;
                o.del += f.del;
                if o.kind != "added" || f.kind == "deleted" {
                    o.kind.clone_from(&f.kind);
                }
            } else {
                out.push(f.clone());
            }
        }
    }
    out
}

/// The entry of the last turn that changed `path`.
pub fn last_change<'a>(c: &'a Chat, path: &str) -> Option<&'a Entry> {
    c.entries.iter().rev().find(|e| match &e.body {
        Body::Changed { files, .. } => files.iter().any(|f| f.path == path),
        _ => false,
    })
}

/// How much of one text is looked through for pull requests.
const MOST_SAID: usize = 100_000;

/// Pull requests that came up in the conversation and aren't attached.
pub fn pulls_said(c: &Chat, about: &About) -> Vec<Attachment> {
    let mut out: Vec<Attachment> = Vec::new();
    let texts = c
        .entries
        .iter()
        .rev()
        .take(400)
        .filter_map(|e| match &e.body {
            Body::Answer(t) | Body::User(t) => Some(t.as_str()),
            Body::Call(c) => Some(c.output.as_str()),
            _ => None,
        });
    for t in texts {
        // This is looked through whenever it is drawn, and somebody may have pasted a day's log.
        let t = &t[..t.floor_char_boundary(MOST_SAID)];
        for (at, _) in t.match_indices("https://github.com/") {
            let rest = &t[at..];
            let ends = |c: char| c.is_whitespace() || "()[]<>\"'`,".contains(c);
            let word = &rest[..rest.find(ends).unwrap_or(rest.len())];
            let Some(a) = Attachment::read(word.trim_end_matches(['.', ':', ';'])) else {
                continue;
            };
            let same = |o: &Attachment| o.target == a.target;
            if a.kind == AttachmentKind::Pull
                && !about.attachments.iter().any(same)
                && !out.iter().any(same)
            {
                out.push(a);
            }
        }
        if out.len() >= 3 {
            break;
        }
    }
    out.truncate(3);
    out
}
