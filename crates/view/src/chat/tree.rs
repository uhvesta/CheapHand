//! A session among the others: starting one under it, putting it away, deleting it, and what its
//! owner keeps about it.

use cheaphand_protocol::{Archived, Losses, OpenSession, SessionEntry, Standing};
use cheaphand_text::{ago, cut, plural};

use super::Chat;
use crate::chat::ask::Ask;
use crate::chat::carry::{CarryPick, plain};
use crate::menu::{Item, Menu, Pick};

fn title_of(s: &SessionEntry) -> &str {
    if s.title.is_empty() {
        "(no title)"
    } else {
        &s.title
    }
}

impl Chat {
    /// The next session that is opened here with an empty conversation stands under this one.
    pub fn stand_under(&mut self, parent: &str) {
        parent.clone_into(&mut self.under);
    }

    /// What a session begins with that takes over from this one: how this one works by now,
    /// whatever the settings say.
    pub fn as_here(&self) -> OpenSession {
        let mut o = self.opening.clone();
        if self.ready && !self.is_beside() {
            o.model.clone_from(&self.model);
            o.effort.clone_from(&self.effort);
            o.mode = Some(self.mode);
            o.permissions = Some(self.permissions);
        }
        o
    }

    /// Begins a session, the first one here, that works as another one does.
    pub fn open_as(&mut self, o: OpenSession) {
        self.first = Some(o);
        self.open("");
    }

    /// A new session at the top: in this folder, or in one of its own where this one has one. It
    /// works as this one does, which stays among the earlier ones.
    pub(super) fn open_new(&mut self) {
        // Of one that goes on something else is said.
        let ends = self.has_talk() && !self.does_something();
        let as_here = self.as_here();
        self.under.clear();
        if self.folder.space {
            self.cwd.clear();
            self.folder = Default::default();
            self.files_since = None;
        }
        self.open_as(as_here);
        if ends {
            self.flash("A fresh start. /resume has the session before it.");
        }
    }

    /// Asks for something about a session, this one or another; what comes of it shows here.
    pub fn ask_about(&mut self, ask: Ask) {
        self.ask(ask);
    }

    fn own_title(&self) -> String {
        if self.title.is_empty() {
            "this session".to_owned()
        } else {
            format!("\"{}\"", self.title)
        }
    }

    pub(super) fn archive(&mut self) {
        if !self.has_talk() {
            return self.flash("There is nothing in this session to put away.");
        }
        self.ask(Ask::Archive {
            session: self.session.clone(),
            title: self.own_title(),
            on: true,
            force: false,
        });
    }

    pub(super) fn archived(&mut self, session: String, title: String, on: bool, a: &Archived) {
        if !a.busy.is_empty() {
            let still = match &a.busy[..] {
                [one] => format!("\"{one}\" is still at work or waits for you."),
                all => format!(
                    "{} are still at work or wait for you.",
                    plural(all.len(), "session")
                ),
            };
            let force = Ask::Archive {
                session,
                title,
                on,
                force: true,
            };
            let items = vec![
                Item::new("Leave it", "", Pick::Nothing),
                Item::new(
                    "Archive all the same",
                    "it goes on, out of sight",
                    Pick::Act(Box::new(force)),
                ),
            ];
            self.menu = Some(Menu::new(still, items));
            return;
        }
        let more = match a.sessions.len() {
            0 | 1 => String::new(),
            n => format!(" and {} under it", plural(n - 1, "session")),
        };
        if on {
            let said = format!("Archived {title}{more}. /archived brings it back.");
            if session == self.session {
                self.open_new();
                self.later = Some(said);
            } else {
                self.flash(said);
            }
        } else {
            self.flash(format!("Brought back {title}{more}."));
        }
    }

    pub(super) fn offer_archived(&mut self, all: &[SessionEntry]) {
        let away = all
            .iter()
            .filter(|s| s.about.standing == Standing::Archived);
        let items: Vec<_> = away
            .map(|s| {
                if let Some(w) = &s.about.went {
                    let hint = format!("moved to {}", plain(&w.to));
                    let pick = CarryPick::Gone {
                        session: s.id.clone(),
                        title: s.title.clone(),
                        to: w.to.clone(),
                    };
                    return Item::new(title_of(s), hint, Pick::Carry(pick));
                }
                let back = Ask::Archive {
                    session: s.id.clone(),
                    title: format!("\"{}\"", title_of(s)),
                    on: false,
                    force: false,
                };
                let hint = ago(s.ago);
                Item::new(title_of(s), hint, Pick::Act(Box::new(back)))
            })
            .collect();
        if items.is_empty() {
            self.seeks.clear();
            return self.note("There is nothing in the archive.");
        }
        let title = format!(
            "Archive: {}, Enter brings one back",
            plural(items.len(), "session")
        );
        let mut menu = Menu::new(title, items).searched();
        for c in std::mem::take(&mut self.seeks).chars() {
            menu.seek(Some(c));
        }
        self.menu = Some(menu);
    }

    pub(super) fn delete(&mut self) {
        if self.busy {
            return self.flash("The model is working; stop it first.");
        }
        if !self.has_talk() {
            return self.flash("There is nothing in this session to delete.");
        }
        if self.is_beside() {
            return self.offer_delete(self.session.clone(), "this chat", &Losses::default());
        }
        self.ask(Ask::Losses {
            session: self.session.clone(),
            title: self.own_title(),
        });
    }

    pub(super) fn offer_delete(&mut self, session: String, title: &str, l: &Losses) {
        // What follows the title has to fit beside it.
        let title = match title.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
            Some(t) => format!("\"{}\"", cut(t, 40)),
            None => title.to_owned(),
        };
        let hint = match l.folders.len() {
            0 => "its conversation; files stay",
            _ => "its conversation and the folder made for it",
        };
        let items = vec![
            Item::new("Keep it", "", Pick::Nothing),
            Item::new(
                "Delete it for good",
                hint,
                Pick::Act(Box::new(Ask::Delete { session })),
            ),
        ];
        let mut menu = Menu::new(format!("Delete {title}? Nothing brings it back."), items);
        if !l.losses.is_empty() {
            menu.about = vec!["This is nowhere else:".to_owned()];
            menu.about.extend(l.losses.iter().map(|l| format!("  {l}")));
        }
        self.menu = Some(menu);
    }

    pub(super) fn deleted(&mut self, session: &str) {
        if session != self.session {
            return self.flash("The session is deleted.");
        }
        // There is nothing left to close.
        self.others.retain(|s| s.id != session);
        self.session.clear();
        if self.is_beside() {
            return self.chat_deleted();
        }
        self.open_new();
        self.later = Some("The session is deleted.".to_owned());
    }

    pub(super) fn tell_links(&mut self, all: &[SessionEntry]) {
        let Some(s) = all.iter().find(|s| s.id == self.session) else {
            return self.note("Nothing is kept about this session yet.");
        };
        let title = |id: &str| all.iter().find(|s| s.id == id).map_or("(gone)", title_of);
        let a = &s.about;
        let mut lines = vec![format!("Status: {}", a.standing.name())];
        let parent = if a.parent.is_empty() {
            &s.from
        } else {
            &a.parent
        };
        if !matches!(parent.as_str(), "" | "-") {
            lines.push(format!("Under: {}", title(parent)));
        }
        if !a.tags.is_empty() {
            let tags: Vec<_> = a.tags.iter().map(|t| format!("#{t}")).collect();
            lines.push(format!("Tags: {}", tags.join(" ")));
        }
        for p in &a.attachments {
            lines.push(format!("{}: {}  {}", p.label(), p.name, p.about));
            lines.push(format!("  {}", p.target));
        }
        for l in &a.links {
            lines.push(
                format!("Link: {}  {}", title(&l.session), l.label)
                    .trim_end()
                    .to_owned(),
            );
        }
        for o in all {
            if o.about.links.iter().any(|l| l.session == self.session) {
                lines.push(format!("Linked from: {}", title_of(o)));
            }
        }
        self.note(lines.join("\n"));
    }
}
