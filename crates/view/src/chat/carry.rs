//! `/move`: a session goes to another machine. What goes and where to is shown first, with what
//! stays and what would be missing there. The front end has the connections and does the work.

use cheaphand_protocol::{Going, GoingFile, Haul, How, Leg, Queued, RoomRoot, Take, Waits};
use cheaphand_text::{bytes, plural, tilde};

use super::{Chat, Effect};
use crate::chat::ask::Ask;
use crate::entry::Body;
use crate::menu::{HERE, Item, Menu, Pick};

/// Names of files or the like in a line before the rest are only counted.
const FEW: usize = 4;

/// A machine that a session can go to, as the front end knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    /// Nothing for the one that the window runs on.
    pub name: String,
    /// What a person calls it.
    pub short: String,
    /// Why it isn't there now, or nothing.
    pub why: Option<String>,
}

/// What the front end is to do for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarryWish {
    /// Say which machines there are to [`Chat::targets_are`], for this session and these words.
    Where {
        session: String,
        words: String,
    },
    /// Ask both machines, and give what they say to [`Chat::weighed`].
    Weigh {
        take: Take,
        to: String,
    },
    /// Move it. [`Chat::leg`] and [`Chat::carried`] hear of it.
    Go(Box<Haul>),
    Stop,
}

/// What is picked on the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarryPick {
    To {
        session: String,
        name: String,
    },
    Go {
        halt: bool,
    },
    /// The files that stay by themselves, and one of them, to be turned.
    Files,
    File(usize),
    /// Back from there.
    Back,
    Alone,
    Bare,
    /// What can be done with one that went.
    Gone {
        session: String,
        title: String,
        to: String,
    },
}

/// A session on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Trek {
    session: String,
    title: String,
    from: String,
    to: String,
    /// The entry that tells of it.
    entry: u64,
    settles: bool,
}

/// What a person calls a machine by its name for `ssh`.
pub(super) fn plain(name: &str) -> &str {
    if name.is_empty() {
        return "this computer";
    }
    let name = name.strip_prefix("ssh://").unwrap_or(name);
    let name = name.rsplit_once('@').map_or(name, |x| x.1);
    name.split([':', '/']).next().unwrap_or(name)
}

fn some(names: &[String]) -> String {
    match names.len().saturating_sub(FEW) {
        // One more is as good as a word that says so.
        0 | 1 => names.join(", "),
        n => format!("{} and {n} more", names[..FEW].join(", ")),
    }
}

/// The first letter is a capital one.
fn capital(text: &str) -> String {
    let mut c = text.chars();
    let first = c.next().map(|f| f.to_uppercase().to_string());
    first.unwrap_or_default() + c.as_str()
}

/// What of a repository goes that is nowhere else.
fn work_of(g: &Going, n: usize) -> String {
    let all = g.roots[n].plots.iter().filter_map(|p| p.git.as_ref());
    let (mut ahead, mut changed) = (0, 0);
    let mut branch = "";
    for (i, c) in all.enumerate() {
        ahead += c.ahead;
        changed += c.changed;
        if i == 0 {
            branch = &c.branch;
        }
    }
    let mut out = Vec::new();
    if !branch.is_empty() {
        out.push(format!("the branch {branch}"));
    }
    if ahead > 0 {
        out.push(format!("{} that no remote has", plural(ahead, "commit")));
    }
    if changed > 0 {
        out.push(plural(changed, "changed file"));
    }
    let files: usize = g.roots[n].plots.iter().map(|p| p.files).sum();
    if files > 0 {
        let word = if out.is_empty() { "file" } else { "other file" };
        out.push(plural(files, word));
    }
    out.join(", ")
}

/// Where a folder goes, and what of it, in a line or two.
fn folder_line(h: &Haul, n: usize, r: &RoomRoot) -> Vec<String> {
    let (g, to) = (&h.going, plain(&h.to));
    let (from, there) = (
        tilde(&g.roots[n].path, &g.home),
        tilde(&r.path, &h.room.home),
    );
    if !g.roots[n].bare.is_empty() {
        let why = &g.roots[n].bare;
        if h.take.bare {
            return Vec::new();
        }
        return vec![format!("{why}. Only the conversation goes.")];
    }
    let work = work_of(g, n);
    let with = if work.is_empty() {
        String::new()
    } else {
        format!(", with {work}")
    };
    let from = if g.roots[n].space {
        "Its own folder".to_owned()
    } else {
        from
    };
    let mut out = vec![match r.how {
        How::There => format!("{from} goes into {there} on {to}, which has it already{with}."),
        _ if r.path.is_empty() => format!("{from} goes along{with}."),
        _ if g.roots[n].space => format!("{from} goes along{with}."),
        _ => format!("{from} goes to {there} on {to}{with}."),
    }];
    if r.how == How::Beside && !r.why.is_empty() {
        out.push(format!("{}, and stays as it is.", capital(&r.why)));
    }
    out
}

/// What goes along by the wish of the user is marked in the list of the rest.
fn stays(h: &Haul) -> Vec<&GoingFile> {
    let picked = |f: &&GoingFile| !h.take.files.contains(&f.path);
    h.going.asks.iter().filter(picked).collect()
}

/// A file as it is written from the folder that goes.
fn short_path(g: &Going, path: &str) -> String {
    let within = |r: &str| Some(path.strip_prefix(r)?.strip_prefix('/')?.to_owned());
    let all = g.roots.iter().filter_map(|r| within(&r.path));
    all.min_by_key(String::len)
        .unwrap_or_else(|| tilde(path, &g.home))
}

/// How many more sessions go that are in the lists.
fn under(g: &Going) -> usize {
    let more = g.sessions.iter().skip(1);
    more.filter(|s| !s.beside && !s.left).count()
}

fn about(h: &Haul) -> Vec<String> {
    let (g, to) = (&h.going, plain(&h.to));
    let mut out = Vec::new();
    match under(g) {
        0 => {}
        1 => out.push("The session under it goes along.".to_owned()),
        n => out.push(format!("The {n} sessions under it go along.")),
    }
    for (n, r) in h.room.roots.iter().enumerate() {
        out.extend(folder_line(h, n, r));
    }
    let names: Vec<_> = stays(h).iter().map(|f| short_path(g, &f.path)).collect();
    if !names.is_empty() {
        let why = if names.len() == 1 {
            "as Git ignores it or a key may be in it"
        } else {
            "as Git ignores them or keys may be in them"
        };
        out.push(format!("Stays here, {why}: {}.", some(&names)));
    }
    if !g.stays.is_empty() {
        out.push(format!("Also stays here: {}.", some(&g.stays)));
    }
    if !g.ends.is_empty() {
        let ends: Vec<_> = g
            .ends
            .iter()
            .map(|e| cheaphand_text::first_line(e, 60))
            .collect();
        out.push(format!("Ends here: {}.", some(&ends)));
    }
    if !h.room.misses.is_empty() {
        out.push(format!("Not on {to}:"));
        out.extend(h.room.misses.iter().map(|m| format!("  {m}")));
    }
    out
}

impl Chat {
    /// Whether the user has turned it on.
    pub fn can_move(&self) -> bool {
        self.setting("move_sessions") == "true"
    }

    /// The machine that the session is on, as [`Haul`] has it, is only known to the front end. So
    /// is which one a word means.
    pub(super) fn wants_to_move(&mut self, words: &str) {
        if !self.can_move() && self.trek.is_none() {
            return self.flash("Moving sessions is off. /settings move_sessions on turns it on.");
        }
        if words == "stop" {
            return self.stop_move();
        }
        if let Some(w) = &self.trek {
            let to = plain(&w.to);
            return self.flash(format!(
                "It is on its way to {to}. /move stop keeps it here."
            ));
        }
        if !self.has_talk() || self.session.is_empty() {
            return self.flash("There is nothing in this session to move yet.");
        }
        self.effects.push(Effect::Carry(CarryWish::Where {
            session: self.session.clone(),
            words: words.to_owned(),
        }));
    }

    fn stop_move(&mut self) {
        match &self.trek {
            None => self.flash("Nothing is on its way."),
            Some(w) if w.settles => self.flash("It is there already."),
            Some(_) => self.effects.push(Effect::Carry(CarryWish::Stop)),
        }
    }

    /// These are the machines that the session `session` can go to, for the words behind `/move`.
    pub fn targets_are(&mut self, session: &str, words: &str, all: &[Target]) {
        if all.is_empty() {
            return self.note(
                "There is no other machine to move it to. /machine user@box adds one; it is reached with your own ssh.",
            );
        }
        let words = words.trim();
        let to = |t: &Target| CarryPick::To {
            session: session.to_owned(),
            name: t.name.clone(),
        };
        if words.is_empty() {
            let items = all.iter().map(|t| {
                let hint = match &t.why {
                    None => "",
                    Some(w) if w.is_empty() => "connecting",
                    Some(w) => w,
                };
                Item::new(called(t), hint, Pick::Carry(to(t)))
            });
            let menu = Menu::new("Move this session to", items.collect());
            self.menu = Some(menu.searched());
            return;
        }
        let here = matches!(words, HERE | "here" | "this computer");
        let is = |t: &&Target| t.name == words || t.short == words || here && t.name.is_empty();
        let part = |t: &&Target| t.name.contains(words) || t.short.contains(words);
        let mut some = all.iter().filter(part);
        let one = all
            .iter()
            .find(is)
            .or_else(|| some.next().filter(|_| some.next().is_none()));
        match one {
            None => {
                let names: Vec<_> = all.iter().map(called).collect();
                self.error(format!(
                    "{words:?} is none of the machines that it can go to: {}. /machine user@box adds one.",
                    names.join(", ")
                ));
            }
            Some(t) => match &t.why {
                None => self.pick_carry(to(t)),
                Some(why) => self.error(format!(
                    "{} isn't there now, and the session stays here. {why} /machine {} shows what can be done.",
                    called(t),
                    t.name
                ).replace("  ", " ")),
            },
        }
    }

    /// Asks both machines about moving a session to the one of that name.
    pub fn weigh(&mut self, take: Take, to: &str) {
        self.flash(format!("Looking at what goes to {}…", plain(to)));
        let to = to.to_owned();
        let wish = CarryWish::Weigh { take, to };
        self.effects.push(Effect::Carry(wish));
    }

    /// Both machines said what they had to.
    pub fn weighed(&mut self, h: Result<Haul, String>) {
        self.flash = None;
        match h {
            Ok(h) => {
                self.haul = Some(h);
                self.offer_move();
            }
            Err(why) => self.error(why),
        }
    }

    fn offer_move(&mut self) {
        let Some(h) = &self.haul else { return };
        let (g, to) = (&h.going, plain(&h.to));
        let go = |label: &str, hint: String, halt| {
            Item::new(label, hint, Pick::Carry(CarryPick::Go { halt }))
        };
        let mut items = if g.busy.is_empty() {
            vec![go(
                "Move it",
                "the whole conversation and what is named here".to_owned(),
                false,
            )]
        } else {
            let whose = if g.busy == [g.session.clone()] {
                "it is at work or waits for you"
            } else {
                "some of it is at work or waits for you"
            };
            vec![
                go("Move it when its turn is over", whose.to_owned(), false),
                go("Stop it now and move it", String::new(), true),
            ]
        };
        if !g.asks.is_empty() {
            let hint = match (h.take.files.len(), g.asks.len()) {
                (0, 1) => "1 file or folder stays here".to_owned(),
                (0, all) => format!("{all} files or folders stay here"),
                (n, all) => format!("{n} of {all} go along"),
            };
            let pick = Pick::Carry(CarryPick::Files);
            items.push(Item::new("Choose what else goes along", hint, pick));
        }
        if !h.take.alone && under(g) > 0 {
            let hint = "what is under it stays";
            items.push(Item::new(
                "Only this session",
                hint,
                Pick::Carry(CarryPick::Alone),
            ));
        }
        if g.roots.iter().any(|r| r.bare.is_empty()) {
            let hint = "all files stay";
            items.push(Item::new(
                "Only the conversation",
                hint,
                Pick::Carry(CarryPick::Bare),
            ));
        }
        items.push(Item::new("Leave it here", "", Pick::Nothing));
        let title = format!("Move {} to {to}?", quoted(&g.title));
        self.menu = Some(Menu::new(title, items).about(about(h)));
    }

    fn offer_files(&mut self, at: usize) {
        let Some(h) = &self.haul else { return };
        let one = |(i, f): (usize, &GoingFile)| {
            let on = h.take.files.contains(&f.path);
            let mut hint = bytes(f.bytes);
            if f.secret {
                hint.push_str(", keys may be in it");
            }
            let mark = if on { "[x]" } else { "[ ]" };
            let label = format!("{mark} {}", short_path(&h.going, &f.path));
            Item::new(label, hint, Pick::Carry(CarryPick::File(i)))
        };
        let mut items: Vec<_> = h.going.asks.iter().enumerate().map(one).collect();
        items.insert(
            0,
            Item::new(
                "Go on",
                "with those that are marked",
                Pick::Carry(CarryPick::Back),
            ),
        );
        let title = format!("What else goes to {}?", plain(&h.to));
        let mut menu = Menu::new(title, items);
        menu.at = at;
        self.menu = Some(menu);
    }

    pub(super) fn pick_carry(&mut self, p: CarryPick) {
        if let CarryPick::To { session, name } = p {
            let take = Take {
                session,
                ..Take::default()
            };
            return self.weigh(take, &name);
        }
        if let CarryPick::Gone { session, title, to } = p {
            return self.offer_gone(&session, &title, &to);
        }
        let Some(h) = &mut self.haul else { return };
        match p {
            CarryPick::To { .. } | CarryPick::Gone { .. } => {}
            CarryPick::Files => self.offer_files(1),
            CarryPick::File(i) => {
                if let Some(f) = h.going.asks.get(i) {
                    let had = h.take.files.len();
                    h.take.files.retain(|x| *x != f.path);
                    if h.take.files.len() == had {
                        h.take.files.push(f.path.clone());
                    }
                }
                self.offer_files(i + 1);
            }
            CarryPick::Back => self.offer_move(),
            CarryPick::Alone | CarryPick::Bare => {
                let mut take = h.take.clone();
                if p == CarryPick::Alone {
                    take.alone = true;
                } else {
                    take.bare = true;
                    take.files.clear();
                }
                let to = h.to.clone();
                self.weigh(take, &to);
            }
            CarryPick::Go { halt } => {
                let Some(mut h) = self.haul.take() else {
                    return;
                };
                h.halt = halt;
                self.begin_move(h);
            }
        }
    }

    fn begin_move(&mut self, h: Haul) {
        let g = &h.going;
        if (h.halt || self.stays) && g.session == self.session {
            self.take_queue_back();
        }
        self.note("");
        self.trek = Some(Trek {
            session: g.session.clone(),
            title: g.title.clone(),
            from: g.host.clone(),
            to: h.to.clone(),
            entry: self.keys,
            settles: false,
        });
        self.leg(&Leg::Packing);
        self.effects.push(Effect::Carry(CarryWish::Go(Box::new(h))));
    }

    /// The messages that wait go back into the message box, and so along.
    fn take_queue_back(&mut self) {
        let all = std::mem::take(&mut self.queue);
        for q in &all {
            self.tell(cheaphand_protocol::Command::Unqueue { id: q.id });
        }
        let says = |q: &Queued| !q.comes && matches!(q.what, Waits::Step | Waits::Message);
        let texts: Vec<_> = all.into_iter().filter(says).map(|q| q.text).collect();
        if !texts.is_empty() {
            self.write_before(&texts.join("\n\n"));
        }
    }

    /// Whether this session is on its way to another machine, and to which.
    pub fn moves_to(&self) -> Option<&str> {
        let w = self.trek.as_ref()?;
        (w.session == self.session).then(|| plain(&w.to))
    }

    /// How far the session on its way is.
    pub fn leg(&mut self, l: &Leg) {
        let Some(w) = &mut self.trek else { return };
        w.settles = *l == Leg::Settling;
        let to = plain(&w.to);
        let stop = "/move stop keeps it here.";
        let title = quoted(&w.title);
        let text = match l {
            Leg::Waiting => format!("{title} moves to {to} once its turn is over. {stop}"),
            Leg::Packing => format!("Moving {title} to {to}: looking up what goes. {stop}"),
            Leg::Sending(at, all) => {
                let part = at.saturating_mul(100) / (*all).max(1);
                format!("Moving {title} to {to}: {part}% of {}. {stop}", bytes(*all))
            }
            Leg::Placing => format!("Moving {title} to {to}: laying it out there. {stop}"),
            Leg::Away(m) => format!(
                "Moving {title} to {to}: it goes on once {} is there again. {stop}",
                plain(m)
            ),
            Leg::Settling => format!("Moving {title} to {to}: it is there."),
        };
        let entry = w.entry;
        if let Some(e) = self.entries.iter_mut().find(|e| e.key == entry) {
            let new = Body::Note(text);
            if e.body != new {
                e.body = new;
                e.rev += 1;
            }
        } else {
            // The conversation was drawn anew meanwhile.
            self.note(text);
            let key = self.keys;
            if let Some(w) = &mut self.trek {
                w.entry = key;
            }
        }
    }

    /// The session arrived, with what there is to know, or it came to nothing: with no reason
    /// because the user stopped it. What to say where it goes on comes back.
    pub fn carried(&mut self, r: Result<Vec<String>, Option<String>>) -> Option<String> {
        let w = self.trek.take()?;
        self.entries.retain(|e| e.key != w.entry);
        let title = quoted(&w.title);
        match r {
            Ok(notes) => {
                let more = if notes.is_empty() {
                    String::new()
                } else {
                    format!(" {}", notes.join(" "))
                };
                if w.session == self.session {
                    return Some(format!(
                        "Moved here from {}, with the whole conversation.{more}",
                        w.from
                    ));
                }
                self.note(format!("{title} is on {} now.{more}", plain(&w.to)));
            }
            Err(why) => {
                let own = w.session == self.session && self.ended;
                let said = why.map(|why| format!("{why} {title} stays where it was."));
                if own {
                    self.take_up_again();
                    self.later = Some(said.unwrap_or_else(|| "It stays here.".to_owned()));
                } else if let Some(said) = said {
                    self.error(said);
                } else {
                    self.flash("It stays here.");
                }
            }
        }
        None
    }

    /// Tells of the one that is on its way from now on, in the place of a chat that goes.
    pub fn go_on_telling(&mut self, old: &mut Self) {
        self.trek = old.trek.take();
        self.haul = old.haul.take();
    }

    /// Opens the session that is in view again, which had only been closed for a moment.
    fn take_up_again(&mut self) {
        let id = std::mem::take(&mut self.session);
        let shown = std::mem::take(&mut self.entries);
        let title = std::mem::take(&mut self.title);
        self.open(&id);
        (self.entries, self.title, self.stands_in) = (shown, title, Some(self.keys));
    }

    /// Says this once the session is open and its past is in view.
    pub fn say_later(&mut self, text: String) {
        self.later = Some(text);
    }

    /// What can be done with one that went to another machine.
    fn offer_gone(&mut self, id: &str, title: &str, to: &str) {
        let there = Pick::Session {
            id: id.to_owned(),
            cwd: String::new(),
            host: if to.is_empty() {
                HERE.to_owned()
            } else {
                to.to_owned()
            },
        };
        let back = Ask::Back {
            session: id.to_owned(),
        };
        let items = vec![
            Item::new(format!("Go to it on {}", plain(to)), "", there),
            Item::new(
                "Go on with the copy here all the same",
                "as it was when it went; the other one goes its own way",
                Pick::Act(Box::new(back)),
            ),
            Item::new("Leave it", "", Pick::Nothing),
        ];
        let title = format!("{} was moved to {}", quoted(title), plain(to));
        self.menu = Some(Menu::new(title, items));
    }
}

fn called(t: &Target) -> String {
    if t.name.is_empty() {
        "this computer".to_owned()
    } else {
        t.short.clone()
    }
}

fn quoted(title: &str) -> String {
    if title.is_empty() {
        "this session".to_owned()
    } else {
        format!("\"{title}\"")
    }
}
