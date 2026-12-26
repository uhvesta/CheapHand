//! Other machines: which there are and how each can be reached, what their sessions are, and what
//! `ssh` asks on the way. The window is on one machine at a time, and goes to another with the
//! session that is picked there.

use std::collections::HashMap;
use std::path::Path;

use cheaphand_client::{Asked, Asking, Fleet, Host, Hush, Need, News, Place, Question, ssh_names};
use cheaphand_protocol::{SessionEntry, SessionList};
use cheaphand_view::{HERE, Item, MachineWish, Menu, Pick, Target};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};
use serde_json::{Value, json};
use tokio::time::{Duration, timeout};

use crate::line::{FAINT, Ink, Line, Look, TEXT, fit, wrap};
use crate::sheet;
use crate::theme::Theme;

const ACCENT: Look = Look::of(Ink::Accent);
const WARN: Look = Look::of(Ink::Warn);

/// The setting that names them.
const KEY: &str = "machines";
/// How long the list of sessions waits for a machine that is slow. After that what is known of it
/// has to do.
const PATIENCE: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Default)]
struct Machine {
    name: String,
    up: bool,
    /// Why it isn't there, or nothing while it is being reached.
    why: String,
    need: Option<Need>,
    door: bool,
    home: String,
    /// The user asked for it here, and hears what comes of it.
    pub wanted: bool,
}

/// What a person calls a machine that `ssh` knows by this.
pub(crate) fn short(name: &str) -> String {
    let host = name.parse::<Host>();
    host.map_or_else(|_| name.to_owned(), |h| h.name().to_owned())
}

#[derive(Default)]
pub(crate) struct Machines {
    all: Vec<Machine>,
    known: HashMap<String, Vec<SessionEntry>>,
    questions: Vec<(String, Question)>,
    typed: String,
    /// What is done at the moment, to be said.
    pub says: Option<String>,
    /// What came of what the user asked for, to be read.
    pub came: Option<String>,
}

impl Machines {
    /// The user's home directory there.
    pub fn home(&self, name: &str) -> Option<&str> {
        let m = self.all.iter().find(|m| m.name == name)?;
        Some(&m.home)
    }

    pub fn why(&self, name: &str) -> Option<&str> {
        let m = self.all.iter().find(|m| m.name == name)?;
        (!m.up).then_some(m.why.as_str())
    }

    /// Takes in what is told of a machine.
    pub fn news(&mut self, name: &str, n: &News) {
        if let News::Asks(a) = n {
            match a {
                Asking::Asks(q) => self.questions.push((name.to_owned(), q.clone())),
                Asking::Settled(id) => {
                    if self.questions.first().is_some_and(|q| q.1.id == *id) {
                        self.typed.clear();
                    }
                    self.questions.retain(|q| q.1.id != *id);
                }
            }
            return;
        }
        if let News::Known(list) = n {
            self.known.insert(name.to_owned(), list.clone());
        }
        let Some(m) = self.all.iter_mut().find(|m| m.name == name) else {
            return;
        };
        if let News::Up(_) | News::Away(_) | News::Stuck(..) = n
            && std::mem::take(&mut m.wanted)
        {
            self.came = Some(match n {
                News::Away(why) | News::Stuck(_, why) => {
                    format!("{why} /machine {name} shows what can be done.")
                }
                _ => format!(
                    "{} is connected. /resume lists its sessions too, and /machine {name} begins one there.",
                    short(name)
                ),
            });
        }
        match n {
            News::Up(home) => {
                *m = Machine {
                    name: name.to_owned(),
                    up: true,
                    home: home.clone(),
                    ..Machine::default()
                }
            }
            News::Cut(why, door) => {
                m.up = why.is_none();
                m.why = why.clone().unwrap_or_default();
                m.door = *door;
            }
            News::Lost => m.up = false,
            News::Away(why) => (m.up, m.need, m.why) = (false, None, why.clone()),
            News::Stuck(need, why) => {
                (m.up, m.need, m.why) = (false, Some(*need), why.clone());
                if self.came.is_none() {
                    self.says = Some(why.clone());
                }
            }
            News::Doing(what) => self.says = Some(what.clone()),
            _ => {}
        }
    }

    /// Keeps up connections to the machines in the settings and no others.
    pub fn follow(&mut self, f: &Fleet, settings: &Value, new: Option<&str>) {
        let all = settings["settings"].as_array().into_iter().flatten();
        let Some(s) = { all }.find(|s| s["key"] == KEY) else {
            return;
        };
        let names = s["value"].as_str().unwrap_or_default().split(',');
        let names: Vec<_> = names.map(str::trim).filter(|n| !n.is_empty()).collect();
        self.all.retain(|m| {
            let stays = names.contains(&m.name.as_str());
            if !stays {
                f.part(&m.name, true);
            }
            stays
        });
        for n in names {
            let Ok(host) = n.parse::<Host>() else {
                continue;
            };
            if !self.all.iter().any(|m| m.name == n) {
                self.all.push(Machine {
                    name: n.to_owned(),
                    wanted: new == Some(n),
                    ..Machine::default()
                });
                f.join(n, Place::Host(host), None, new == Some(n));
            }
        }
    }

    /// What the setting is to be with this machine, or without it.
    pub fn list_with(&self, name: &str, on: bool) -> Value {
        let mut all: Vec<_> = self.all.iter().map(|m| m.name.as_str()).collect();
        all.retain(|n| *n != name);
        if on {
            all.push(name);
        }
        json!({"key": KEY, "value": all.join(", ")})
    }

    /// Where a session of the machine `on` can be moved to.
    pub fn targets(&self, on: &str) -> Vec<Target> {
        let of = |m: &Machine| Target {
            name: m.name.clone(),
            short: short(&m.name),
            why: (!m.up).then(|| m.why.clone()),
        };
        let own = (!on.is_empty()).then(Target::default);
        let all = self.all.iter().filter(|m| m.name != on);
        all.map(of).chain(own).collect()
    }

    /// The user wants it to be reached now.
    pub fn want(&mut self, name: &str) {
        if let Some(m) = self.all.iter_mut().find(|m| m.name == name) {
            m.wanted = true;
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.all.iter().any(|m| m.name == name)
    }

    /// Asks all machines but the one that the window is on for their sessions, and puts them among
    /// those of that one, `here`, the last used first.
    pub fn sessions(
        &self,
        f: &Fleet,
        on: &str,
        here: impl Future<Output = Result<Value, String>> + Send + 'static,
    ) -> impl Future<Output = Result<Value, String>> + Send + 'static {
        let mut others: Vec<(String, _, Vec<SessionEntry>)> = Vec::new();
        for name in std::iter::once("").chain(self.all.iter().map(|m| m.name.as_str())) {
            if name == on || !f.has(name) {
                continue;
            }
            let up = name.is_empty() || self.all.iter().any(|m| m.name == name && m.up);
            let asked =
                up.then(|| f.call(name, "session.list", json!({"cwd": "", "elsewhere": true})));
            let known = self.known.get(name).cloned().unwrap_or_default();
            let asked = asked.map(|a| tokio::spawn(timeout(PATIENCE, a)));
            others.push((name.to_owned(), asked, known));
        }
        async move {
            let v = here.await?;
            if others.is_empty() {
                return Ok(v);
            }
            let list = |v: Value| serde_json::from_value::<SessionList>(v).ok();
            let mut l = list(v).unwrap_or_default();
            let mut all = std::mem::take(&mut l.sessions);
            for (name, asked, known) in others {
                let answer = match asked {
                    Some(a) => a.await.ok().and_then(Result::ok).and_then(Result::ok),
                    None => None,
                };
                let theirs = answer.and_then(list).map_or(known, |l| l.sessions);
                for mut s in theirs {
                    // Of one that was moved the live one counts.
                    let stayed = |o: &SessionEntry| o.id == s.id && o.about.went.is_some();
                    if s.about.went.is_none() {
                        all.retain(|o| !stayed(o));
                    }
                    if !s.left && !all.iter().any(|o| o.id == s.id) {
                        s.host = if name.is_empty() { HERE } else { &name }.to_owned();
                        all.push(s);
                    }
                }
            }
            all.sort_by_key(|s| s.ago);
            l.sessions = all;
            serde_json::to_value(l).map_err(|e| e.to_string())
        }
    }

    // ------------------------------------------------------------ the lists

    /// The list of all machines; `on` is the one that the window is on.
    pub fn menu(&self, on: &str, user_home: &Path) -> Menu {
        let mut items = Vec::new();
        for m in &self.all {
            let hint = match m {
                m if m.name == on => "you are on it".to_owned(),
                m if m.up => "connected".to_owned(),
                m if m.why.is_empty() => "connecting".to_owned(),
                m => m.why.clone(),
            };
            let pick = Pick::Machine(MachineWish::Show(m.name.clone()));
            items.push(Item::new(m.name.clone(), hint, pick));
        }
        if !on.is_empty() {
            let pick = Pick::Machine(MachineWish::Begin(HERE.to_owned()));
            items.push(Item::new("This computer", "a new session here", pick));
        }
        for n in ssh_names(user_home) {
            if !self.has(&n) {
                let pick = Pick::Machine(MachineWish::Add(n.clone()));
                items.push(Item::new(
                    format!("Add {n}"),
                    "from your ssh configuration",
                    pick,
                ));
            }
        }
        let mut menu = Menu::new("Machines", items);
        menu.sought = Some(String::new());
        menu.about = vec![
            "Their sessions show in /resume beside those here. /machine user@box adds one; it is reached with your own ssh."
                .to_owned(),
        ];
        menu
    }

    /// What can be done with one.
    pub fn menu_of(&self, name: &str) -> Option<Menu> {
        let m = self.all.iter().find(|m| m.name == name)?;
        let wish = |w: fn(String) -> MachineWish| Pick::Machine(w(m.name.clone()));
        let mut items = Vec::new();
        if m.up {
            items.push(Item::new("New session there", "", wish(MachineWish::Begin)));
            let all = Pick::AllSessions;
            items.push(Item::new("Its sessions", "among all others", all));
        }
        if !m.up || m.door {
            let (label, hint, w): (_, _, fn(String) -> MachineWish) = match m.need {
                Some(Need::Program) => (
                    "Put cheaphand there",
                    "a copy of this one, into ~/.local/bin",
                    MachineWish::Mend,
                ),
                Some(Need::Runtime) => (
                    "Install the Copilot runtime there",
                    "from npm, about 250 MB",
                    MachineWish::Mend,
                ),
                Some(Need::SignIn) => ("Sign in", "ssh asks you here", MachineWish::Reach),
                _ if m.door => ("Sign in", "ssh asks you here", MachineWish::Reach),
                _ => ("Try again now", "", MachineWish::Reach),
            };
            if m.need == Some(Need::Name) {
                let hint = "it goes back into the message box";
                items.push(Item::new(
                    "Correct its name",
                    hint,
                    wish(MachineWish::Rename),
                ));
            }
            items.push(Item::new(label, hint, wish(w)));
        }
        items.push(Item::new(
            "Take it off the list",
            "nothing on it changes",
            wish(MachineWish::Remove),
        ));
        let mut menu = Menu::new(m.name.clone(), items);
        if !m.up && !m.why.is_empty() {
            menu.about = vec![m.why.clone()];
        }
        Some(menu)
    }

    // ------------------------------------------------------------ what `ssh` asks

    pub fn asks(&self) -> bool {
        !self.questions.is_empty()
    }

    /// Gives the keys to the question that is in view.
    pub fn key(&mut self, f: &Fleet, k: KeyEvent) {
        let Some((_, q)) = self.questions.first() else {
            return;
        };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let says = match k.code {
            KeyCode::Esc => None,
            KeyCode::Char('c') if ctrl => None,
            KeyCode::Char('u') if ctrl => return self.typed.clear(),
            KeyCode::Char(c) if !ctrl => return self.typed.push(c),
            KeyCode::Backspace => {
                self.typed.pop();
                return;
            }
            // Only the whole word means it.
            KeyCode::Enter if q.kind == Asked::YesOrNo && self.typed.trim() != "yes" => return,
            KeyCode::Enter => Some(Hush(std::mem::take(&mut self.typed))),
            _ => return,
        };
        let id = q.id;
        self.typed.clear();
        self.questions.remove(0);
        f.answer(id, says);
    }

    pub fn paste(&mut self, text: &str) {
        self.typed.push_str(text.trim_end_matches(['\r', '\n']));
    }

    /// Draws the question over the lower part of the window.
    pub fn draw(&self, buf: &mut Buffer, theme: &Theme) -> Option<Position> {
        let (name, q) = self.questions.first()?;
        let area = buf.area;
        let inner = (area.width as usize).saturating_sub(4);
        let mut lines = vec![
            Line::of(format!("ssh asks, for {}", short(name)), WARN.bold()),
            Line::default(),
        ];
        for l in q.text.lines() {
            lines.extend(wrap(l, inner, TEXT));
        }
        lines.push(Line::default());
        let shown = match q.kind {
            Asked::YesOrNo => self.typed.clone(),
            Asked::Secret => "•".repeat(self.typed.chars().count()),
            Asked::Notice => String::new(),
        };
        let mut at = None;
        if q.kind != Asked::Notice {
            at = Some(lines.len());
            let mut l = Line::of("> ", ACCENT);
            l.add(fit(&shown, inner.saturating_sub(3)), TEXT);
            lines.push(l);
            lines.push(Line::default());
        }
        let help = match q.kind {
            Asked::YesOrNo => {
                "Type yes and Enter if the fingerprint is the one of this machine; Esc leaves it."
            }
            Asked::Secret => "Enter gives it to ssh, and it is kept nowhere; Esc leaves it.",
            Asked::Notice => "Esc leaves it.",
        };
        lines.extend(wrap(help, inner, FAINT));
        let height = (lines.len() as u16 + 2).min(area.height);
        let top = area.bottom() - height;
        let own = Rect::new(area.x, top, area.width, height);
        sheet::draw(buf, own, theme, WARN, true);
        // The end counts, where not all fits.
        let skip = lines
            .len()
            .saturating_sub((height as usize).saturating_sub(2));
        for (i, l) in lines.iter().skip(skip).enumerate() {
            let row = Rect::new(area.x + 2, top + 1 + i as u16, area.width - 2, 1);
            let mut x = row.x;
            for s in &l.spans {
                let left = area.right().saturating_sub(x) as usize;
                (x, _) = buf.set_stringn(x, row.y, &s.text, left, theme.style(s.look));
            }
        }
        let at = at?.checked_sub(skip)?;
        let width = 2 + shown.chars().count().min(inner.saturating_sub(3));
        Some(Position {
            x: area.x + 2 + width as u16,
            y: top + 1 + at as u16,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn up(m: &mut Machines, name: &str) {
        m.all.push(Machine {
            name: name.into(),
            ..Machine::default()
        });
    }

    fn rows(buf: &Buffer) -> Vec<String> {
        let cells = buf.content.chunks(buf.area.width as usize);
        let row = |r: &[ratatui_core::buffer::Cell]| {
            let text: String = r.iter().map(ratatui_core::buffer::Cell::symbol).collect();
            text.trim_end().to_owned()
        };
        cells.map(row).collect()
    }

    #[test]
    fn a_question_of_ssh_stands_over_the_window() {
        let mut m = Machines::default();
        up(&mut m, "me@box");
        let ask = |id, text: &str, kind| {
            News::Asks(Asking::Asks(Question {
                id,
                text: text.into(),
                kind,
            }))
        };
        m.news("me@box", &ask(1, "me@box's password:", Asked::Secret));
        m.paste("hunter2\n");
        let mut buf = Buffer::filled(
            Rect::new(0, 0, 50, 14),
            ratatui_core::buffer::Cell::new("x"),
        );
        let at = m.draw(&mut buf, &Theme::plain()).unwrap();
        let all = rows(&buf);
        assert_eq!(
            all[4..],
            [
                "╻",
                "┃ ssh asks, for box",
                "┃",
                "┃ me@box's password:",
                "┃",
                "┃ > •••••••",
                "┃",
                "┃ Enter gives it to ssh, and it is kept nowhere;",
                "┃ Esc leaves it.",
                "╹",
            ],
            "{all:#?}"
        );
        assert_eq!((at.x, at.y), (11, 9));
        m.news("me@box", &News::Asks(Asking::Settled(1)));
        assert!(!m.asks() && m.typed.is_empty());
    }

    #[test]
    fn what_can_be_done_goes_by_what_is_wrong() {
        let mut m = Machines::default();
        let none = m.menu("", Path::new("/nowhere"));
        assert_eq!(
            (none.says_empty(), none.keys()),
            ("There are none yet.", vec![("Esc", "closes")])
        );
        up(&mut m, "box");
        let labels = |m: &Machines| {
            let menu = m.menu_of("box").unwrap();
            let all = menu.shown();
            all.iter().map(|i| i.label.clone()).collect::<Vec<_>>()
        };
        let off = "Take it off the list";
        assert_eq!(labels(&m), ["Try again now", off]);
        let stuck = |need| News::Stuck(need, "It isn't there.".into());
        m.news("box", &stuck(Need::Program));
        assert_eq!(labels(&m), ["Put cheaphand there", off]);
        assert_eq!(m.menu_of("box").unwrap().about, ["It isn't there."]);
        m.news("box", &stuck(Need::SignIn));
        assert_eq!(labels(&m), ["Sign in", off]);
        m.news("box", &stuck(Need::Name));
        assert_eq!(labels(&m), ["Correct its name", "Try again now", off]);
        // Only who asked for it is told, and only once.
        assert_eq!(m.came, None);
        m.want("box");
        m.news("box", &News::Joining);
        m.news("box", &News::Away("It isn't there.".into()));
        assert_eq!(
            m.came.take().unwrap(),
            "It isn't there. /machine box shows what can be done."
        );
        m.news("box", &News::Away("It isn't there.".into()));
        assert_eq!(m.came, None);
        m.news("box", &News::Up("/home/you".into()));
        assert_eq!(labels(&m), ["New session there", "Its sessions", off]);
        assert_eq!(m.home("box"), Some("/home/you"));
        // Its wire is cut, and it wants its key again.
        m.news("box", &News::Cut(Some("No.".into()), true));
        assert_eq!(
            (labels(&m)[0].as_str(), m.why("box")),
            ("Sign in", Some("No."))
        );
        assert!(m.menu_of("nowhere").is_none());
        let with = m.list_with("gpu", true);
        assert_eq!(with, json!({"key": "machines", "value": "box, gpu"}));
    }
}
