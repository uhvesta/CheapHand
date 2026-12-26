//! The other computers whose sessions show here: which there are, how each can be reached, and what
//! `ssh` asks on the way.

use cheaphand_client::{Asking, Host, Hush, Need, News, Question};
use cheaphand_protocol::{SessionEntry, SessionList};
use cheaphand_view::{HERE, MachineWish};
use serde_json::{Value, json};
use tca::Effect;

use crate::aside::{Offer, Purpose};
use crate::desk::{Action, Desk, Desking, Linked};
use crate::tree::{Machine, Reach};
use crate::world::Link;

/// The setting that names them.
const KEY: &str = "machines";

/// What the person wants done with one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fleet {
    /// Adds it to the list.
    Add(String),
    /// Takes it off the list. Nothing on it changes.
    Remove(String),
    /// The same, to write its name anew.
    Rename(String),
    /// Tries to reach it now; `ssh` may ask.
    Reach(String),
    /// Puts there what it lacks.
    Mend(String),
    /// What can be done with it.
    Menu(String),
    /// What `ssh` is told, or nothing to give up.
    Answer(u64, Option<Hush>),
}

/// The names in the setting.
fn names_in(setting: &str) -> Vec<String> {
    let all = setting.split(',').map(str::trim);
    all.filter(|n| !n.is_empty()).map(str::to_owned).collect()
}

/// What a person calls a machine that `ssh` knows by this.
pub fn short(name: &str) -> String {
    let host = name.parse::<Host>();
    host.map_or_else(|_| name.to_owned(), |h| h.name().to_owned())
}

impl Desk {
    pub fn machine_of(&self, name: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.name == name)
    }

    fn machine_mut(&mut self, name: &str) -> Option<&mut Machine> {
        self.folds += 1;
        self.machines.iter_mut().find(|m| m.name == name)
    }

    /// Whether requests to a machine get there now.
    pub fn is_up(&self, machine: &str) -> bool {
        if machine.is_empty() {
            return self.linked == Linked::Up;
        }
        self.machine_of(machine)
            .is_some_and(|m| m.state == Reach::Up)
    }

    /// Why the machine that the box is about isn't there.
    pub fn why_of_palette(&self) -> String {
        let p = self.palette.as_ref();
        let of = p.filter(|p| p.purpose == Purpose::OfMachine);
        let m = of.and_then(|p| self.machine_of(&p.of));
        m.filter(|m| m.state != Reach::Up)
            .map(|m| m.why.clone())
            .unwrap_or_default()
    }

    /// Whether requests to a machine get there, now or as soon as its wire is mended.
    pub fn takes(&self, machine: &str) -> bool {
        if machine.is_empty() {
            return self.linked == Linked::Up;
        }
        self.machine_of(machine).is_some_and(|m| m.linked)
    }

    /// The machine that a session runs on.
    pub fn host_of(&self, session: &str) -> String {
        let open = |t: &&crate::desk::Talk| !session.is_empty() && t.chat.session == session;
        let open = self.talks.iter().find(open).map(|t| t.chat.host.clone());
        let known = || self.entry_of(session).map(|s| s.host.clone());
        let other = || self.everywhere.iter().find(|s| s.id == session);
        open.or_else(known)
            .or_else(|| other().map(|s| s.host.clone()))
            .unwrap_or_default()
    }

    /// The machine of the conversation in view.
    pub fn host_in_view(&self) -> &str {
        &self.in_view().chat.host
    }

    pub(crate) fn home_on(&self, machine: &str) -> String {
        match self.machine_of(machine) {
            Some(m) => m.home.clone(),
            None => self.home.clone(),
        }
    }

    /// Puts the list of one machine among the others: the ones used last come first, by the clock
    /// here.
    pub(crate) fn listed_on(&mut self, machine: &str, new: Vec<SessionEntry>, now: u64) {
        // Of one that was moved the live one counts, and what stayed only where that isn't known.
        let live = |s: &&SessionEntry| s.about.went.is_none();
        let came: Vec<_> = new.iter().filter(live).map(|s| s.id.clone()).collect();
        let stayed =
            |s: &SessionEntry| s.host != machine && s.about.went.is_some() && came.contains(&s.id);
        self.sessions.retain(|s| !stayed(s));
        let taken = |id: &str| {
            let other = |s: &&SessionEntry| s.host != machine && s.id == id;
            self.sessions.iter().any(|s| other(&s))
        };
        let mut new: Vec<_> = new
            .into_iter()
            // The same folder reached in two ways has the same sessions.
            .filter(|s| {
                let first = machine.is_empty() && s.about.went.is_none();
                !s.left && (first || !taken(&s.id))
            })
            .collect();
        for s in &mut new {
            machine.clone_into(&mut s.host);
        }
        let old = self.sessions.iter().filter(|s| s.host == machine);
        if old.eq(new.iter()) {
            return;
        }
        self.listed += 1;
        if self.machines.is_empty() {
            self.sessions = new;
            return;
        }
        let since = |at: Option<&u64>| now.saturating_sub(at.copied().unwrap_or(now));
        let mut all: Vec<(u64, SessionEntry)> = std::mem::take(&mut self.sessions)
            .into_iter()
            .filter(|s| s.host != machine)
            .map(|s| (s.ago + since(self.heard.get(&s.host)), s))
            .collect();
        all.extend(new.into_iter().map(|s| (s.ago, s)));
        all.sort_by_key(|s| s.0);
        self.sessions = all.into_iter().map(|s| s.1).collect();
    }

    /// The lines of the box about machines.
    pub(crate) fn machine_offers(&self, p: Purpose, text: &str) -> Vec<Offer> {
        let want = text.trim().to_lowercase();
        let offer = |label: &str, hint: &str, go: Action| Offer {
            label: label.to_owned(),
            hint: hint.to_owned(),
            icon: "machine",
            group: None,
            go: vec![go],
        };
        let fits = |o: &Offer| o.label.to_lowercase().contains(&want);
        match p {
            Purpose::New => {
                let mut out = vec![offer("This computer", "", Action::New(None))];
                for m in &self.machines {
                    let hint = match m.state {
                        Reach::Up => "over ssh",
                        Reach::Joining => "over ssh, connecting",
                        Reach::Away => "over ssh, away right now",
                    };
                    out.push(offer(&short(&m.name), hint, Action::On(m.name.clone())));
                }
                // Where the last one was begun comes first.
                let last = self.machines.iter().position(|m| m.name == self.last_on);
                if let Some(at) = last {
                    let last = out.remove(at + 1);
                    out.insert(0, last);
                }
                out.retain(fits);
                out
            }
            Purpose::Machines => {
                let mut out: Vec<_> = self
                    .machines
                    .iter()
                    .map(|m| {
                        let hint = match (m.state, m.why.as_str()) {
                            (Reach::Up, _) => "connected",
                            (Reach::Joining, _) => "connecting",
                            (Reach::Away, "") => "away",
                            (Reach::Away, why) => why,
                        };
                        offer(&m.name, hint, Action::Fleet(Fleet::Menu(m.name.clone())))
                    })
                    .collect();
                out.push(offer(
                    "Add a machine",
                    "over ssh",
                    Action::Palette(Some(Purpose::Machine)),
                ));
                out.retain(fits);
                out
            }
            Purpose::Machine => {
                let has = |n: &str| self.machines.iter().any(|m| m.name == n);
                let names = self.ssh_names.iter().filter(|n| !has(n));
                let add =
                    |n: &str, hint: &str| offer(n, hint, Action::Fleet(Fleet::Add(n.to_owned())));
                let mut out: Vec<_> = names.map(|n| add(n, "from ~/.ssh/config")).collect();
                out.retain(fits);
                let typed = text.trim();
                let whole = out.iter().any(|o| o.label == typed) || has(typed);
                if !whole
                    && !typed.contains(',')
                    && typed.parse::<Host>().is_ok_and(|h| h.folder.is_empty())
                {
                    out.push(add(typed, "as ssh takes it"));
                }
                out
            }
            Purpose::OfMachine => {
                let name = self.palette.as_ref().map_or("", |p| p.of.as_str());
                let Some(m) = self.machine_of(name) else {
                    return Vec::new();
                };
                let name = || m.name.clone();
                let mut out = Vec::new();
                if m.state == Reach::Up {
                    let go = Action::On(name());
                    out.push(offer("New session there", "", go));
                }
                if m.state != Reach::Up || m.door {
                    let (label, hint, go) = match m.need {
                        _ if m.door => (
                            "Sign in",
                            "ssh asks you here for what it needs",
                            Fleet::Reach(name()),
                        ),
                        Some(Need::SignIn) => (
                            "Sign in",
                            "ssh asks you here for what it needs",
                            Fleet::Reach(name()),
                        ),
                        Some(Need::Program) => (
                            "Put cheaphand there",
                            "a copy of this one, into ~/.local/bin",
                            Fleet::Mend(name()),
                        ),
                        Some(Need::Runtime) => (
                            "Install the Copilot runtime there",
                            "from npm, about 250 MB",
                            Fleet::Mend(name()),
                        ),
                        _ => ("Try again", "", Fleet::Reach(name())),
                    };
                    if m.need == Some(Need::Name) {
                        let go = Action::Fleet(Fleet::Rename(name()));
                        out.push(offer("Correct its name", "", go));
                    }
                    out.push(offer(label, hint, Action::Fleet(go)));
                }
                let (label, hint) = if self.machine.as_ref() == Some(&m.name) {
                    ("Show all sessions", "")
                } else {
                    ("Show only its sessions", "")
                };
                out.push(offer(label, hint, Action::OnlyOn(name())));
                out.push(offer(
                    "Take it off the list",
                    "nothing on it changes",
                    Action::Fleet(Fleet::Remove(name())),
                ));
                out.retain(fits);
                out
            }
            // At the end of the way to a session, where whoever looks for it finds it.
            _ => {
                let (label, purpose) = if self.machines.is_empty() {
                    ("Add a machine", Purpose::Machine)
                } else {
                    ("Machines", Purpose::Machines)
                };
                let hint = "sessions on other computers, over ssh";
                let mut o = offer(label, hint, Action::Palette(Some(purpose)));
                o.icon = "machine";
                vec![o].into_iter().filter(fits).collect()
            }
        }
    }
}

impl Desking {
    /// Asks a machine for something.
    pub(crate) fn call(
        &self,
        machine: &str,
        method: &str,
        params: Value,
    ) -> tca::BoxFuture<Result<Value, String>> {
        self.world.server.call(machine, method, params)
    }

    pub(crate) fn with_fleet(&self, d: &mut Desk, it: Fleet) -> Effect<Action> {
        let server = &self.world.server;
        match it {
            Fleet::Add(name) => {
                if d.machine_of(&name).is_none() {
                    let mut all = d.names_on_list();
                    all.push(name.clone());
                    let more = self.keep_list(&all);
                    self.take_list(d, &all, Some(&name));
                    return more;
                }
            }
            Fleet::Remove(name) => {
                let open = |t: &crate::desk::Talk| t.chat.host == name;
                let shut: Vec<_> = d.talks.iter().filter(|t| open(t)).map(|t| t.id).collect();
                for id in shut {
                    self.shut(d, id);
                }
                let all: Vec<_> = { d.names_on_list().into_iter() }
                    .filter(|n| *n != name)
                    .collect();
                let more = self.keep_list(&all);
                self.take_list(d, &all, None);
                // Of one that was moved there, what stayed counts again.
                return Effect::merge([more, self.list_all(d)]);
            }
            Fleet::Rename(name) => {
                let more = self.with_fleet(d, Fleet::Remove(name.clone()));
                d.palette = Some(crate::aside::Palette {
                    purpose: Purpose::Machine,
                    of: String::new(),
                    text: name,
                    at: 0,
                    before: None,
                });
                return more;
            }
            Fleet::Reach(name) => {
                if let Some(m) = d.machine_mut(&name).filter(|m| m.state != Reach::Up) {
                    m.state = Reach::Joining;
                    m.wanted = true;
                }
                server.reach(&name, false);
            }
            Fleet::Mend(name) => {
                if let Some(m) = d.machine_mut(&name) {
                    m.state = Reach::Joining;
                    m.wanted = true;
                }
                server.reach(&name, true);
            }
            Fleet::Menu(name) => {
                d.palette = Some(crate::aside::Palette {
                    purpose: Purpose::OfMachine,
                    of: name,
                    text: String::new(),
                    at: 0,
                    before: None,
                });
            }
            Fleet::Answer(id, says) => {
                d.questions.retain(|q| q.1.id != id);
                server.answer(id, says);
            }
        }
        Effect::none()
    }

    fn keep_list(&self, all: &[String]) -> Effect<Action> {
        // The list is of this computer, wherever the session in view runs.
        let params = json!({"key": KEY, "value": all.join(", ")});
        let answer = self.call("", "settings.set", params);
        Effect::future(async move {
            match answer.await {
                Ok(_) => Action::Tick,
                Err(why) => Action::Say(why),
            }
        })
    }

    /// Takes on the list as the settings have it. `new` was added just now, by the person here.
    fn take_list(&self, d: &mut Desk, all: &[String], new: Option<&str>) {
        let mut machines: Vec<Machine> = Vec::new();
        for name in all {
            if machines.iter().any(|m| m.name == *name) || name.parse::<Host>().is_err() {
                continue;
            }
            let had = d.machines.iter().position(|m| m.name == *name);
            machines.push(match had {
                Some(at) => d.machines.swap_remove(at),
                None => Machine {
                    name: name.clone(),
                    state: Reach::Joining,
                    wanted: new == Some(name.as_str()),
                    ..Machine::default()
                },
            });
        }
        d.folds += 1;
        d.listed += 1;
        let gone = std::mem::replace(&mut d.machines, machines);
        for m in &gone {
            d.sessions.retain(|s| s.host != m.name);
            if d.machine.as_ref() == Some(&m.name) {
                d.machine = None;
            }
        }
        self.world.server.machines(all, new);
    }

    /// Follows the setting, which another window may have changed too.
    pub(crate) fn mind_list(&self, d: &mut Desk, settings: &Value) {
        let all = settings["settings"].as_array().into_iter().flatten();
        let Some(s) = { all }.find(|s| s["key"] == KEY) else {
            return;
        };
        let all = names_in(s["value"].as_str().unwrap_or_default());
        if all != d.names_on_list() {
            self.take_list(d, &all, None);
        }
    }

    /// What came from another machine, or about it.
    pub(crate) fn news(&self, d: &mut Desk, name: &str, news: News) -> Effect<Action> {
        if d.machine_of(name).is_none() {
            return Effect::none();
        }
        match news {
            News::Known(list) => {
                let now = self.world.desktop.now();
                d.listed_on(name, list, now);
                d.heard.insert(name.to_owned(), now);
            }
            News::Joining => {
                if let Some(m) = d.machine_mut(name).filter(|m| m.state != Reach::Away) {
                    m.state = Reach::Joining;
                }
            }
            News::Up(home) => {
                if d.machine_of(name).is_some_and(|m| m.wanted) {
                    let said = format!("{} is connected. + starts a session there.", short(name));
                    d.in_view_mut().chat.flash(said);
                }
                if let Some(m) = d.machine_mut(name) {
                    *m = Machine {
                        name: name.to_owned(),
                        state: Reach::Up,
                        linked: true,
                        home,
                        ..Machine::default()
                    };
                }
                return self.link(d, name, Link::Up);
            }
            News::Says(what) => return self.link(d, name, Link::Says(what)),
            News::Happened(session, h) => {
                return self.link(d, name, Link::Happened(session, h));
            }
            News::Cut(why, door) => {
                if let Some(m) = d.machine_mut(name) {
                    m.state = if why.is_some() {
                        Reach::Away
                    } else {
                        Reach::Up
                    };
                    m.why = why.clone().unwrap_or_default();
                    m.door = door;
                }
                return self.link(d, name, Link::Cut(why));
            }
            News::Lost => {
                if let Some(m) = d.machine_mut(name) {
                    m.linked = false;
                    m.state = Reach::Joining;
                }
                return self.link(d, name, Link::Lost);
            }
            News::Away(why) => self.is_away(d, name, why, None),
            News::Stuck(need, why) => self.is_away(d, name, why, Some(need)),
            News::Doing(what) => {
                d.in_view_mut().chat.flash(what);
            }
            News::Asks(Asking::Asks(q)) => d.questions.push((name.to_owned(), q)),
            News::Asks(Asking::Settled(id)) => d.questions.retain(|q| q.1.id != id),
        }
        Effect::none()
    }

    fn is_away(&self, d: &mut Desk, name: &str, why: String, need: Option<Need>) {
        for t in d.talks.iter_mut().filter(|t| t.chat.host == name) {
            t.chat.cut = Some(why.clone());
        }
        let Some(m) = d.machine_mut(name) else { return };
        m.state = Reach::Away;
        m.need = need;
        m.why.clone_from(&why);
        // Whoever has just asked for it doesn't have to look for the reason.
        if std::mem::take(&mut m.wanted) {
            d.in_view_mut().chat.note(why);
        }
    }
}

impl Desk {
    fn names_on_list(&self) -> Vec<String> {
        self.machines.iter().map(|m| m.name.clone()).collect()
    }

    /// What `/machine` and what follows it means here.
    pub(crate) fn of_wish(&self, w: MachineWish) -> Action {
        Action::Fleet(match w {
            MachineWish::Show(n) if n.is_empty() => {
                return Action::Palette(Some(if self.machines.is_empty() {
                    Purpose::Machine
                } else {
                    Purpose::Machines
                }));
            }
            MachineWish::Show(n) if self.machine_of(&n).is_some() => Fleet::Menu(n),
            MachineWish::Show(n) | MachineWish::Add(n) => {
                if n.contains([',', ' ']) || n.parse::<Host>().is_err() {
                    return Action::Say(format!(
                        "{n:?} names no machine. Write it as ssh takes it, such as user@box."
                    ));
                }
                Fleet::Add(n)
            }
            MachineWish::Remove(n) => Fleet::Remove(n),
            MachineWish::Rename(n) => Fleet::Rename(n),
            MachineWish::Reach(n) => Fleet::Reach(n),
            MachineWish::Mend(n) => Fleet::Mend(n),
            MachineWish::Begin(n) if n == HERE => return Action::New(None),
            MachineWish::Begin(n) => return Action::On(n),
        })
    }

    /// What `ssh` wants to know now, and for which machine.
    pub fn asked(&self) -> Option<&(String, Question)> {
        self.questions.first()
    }
}

/// The list of a machine, as its server gives it.
pub(crate) fn read_list(v: Value) -> Option<Vec<SessionEntry>> {
    let list: SessionList = serde_json::from_value(v).ok()?;
    Some(list.sessions)
}
