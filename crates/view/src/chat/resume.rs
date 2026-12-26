//! `/resume`: every session in one table, those of cheaphand on all machines and those of Copilot CLI
//! and others that keep theirs where it does.

use cheaphand_protocol::{SessionEntry, Standing};
use cheaphand_text::{one_line, tilde};

use super::ask::{Ask, host_name, origin_of};
use super::{Chat, Effect};
use crate::intents::is_through;
use crate::menu::{Item, Menu, OURS, Row, THIS_FOLDER, is_id};
use crate::settings::capital;

/// How much of an id is told where there is no room for all of it.
const TOLD: usize = 8;

/// How long ago something was, in one unit.
pub fn since(ms: u64) -> String {
    let m = ms / 60_000;
    match m {
        0 => "just now".to_owned(),
        1..60 => format!("{m}m ago"),
        60..1440 => format!("{}h ago", m / 60),
        1440..43_200 => format!("{}d ago", m / 1440),
        43_200..525_600 => format!("{}mo ago", m / 43_200),
        _ => format!("{}y ago", m / 525_600),
    }
}

impl Chat {
    /// Shows all sessions, as `/resume` does.
    pub fn list_sessions(&mut self) {
        self.ask_sessions();
    }

    /// Puts the id of the session that is chosen in the table on the clipboard. `false` where there
    /// is no such table.
    pub fn copy_id(&mut self) -> bool {
        let id = self.menu.as_ref().and_then(Menu::session_id);
        let Some(id) = id.map(str::to_owned) else {
            return false;
        };
        self.copy(id, "the session's ID");
        true
    }

    pub(super) fn ask_sessions(&mut self) {
        let near = self.cwd.clone();
        self.ask(Ask::Sessions { near });
    }

    pub(super) fn offer_sessions(&mut self, all: &[SessionEntry]) {
        let fits = |s: &&SessionEntry| {
            s.id != self.session
                && s.about.standing != Standing::Archived
                // What is through with what it was handed shows under the one that did.
                && !is_through(s)
        };
        let items: Vec<_> = { all.iter().filter(fits) }
            .map(|s| {
                let mut item = self.session_item(s).in_table(self.row(s));
                item.about = self.about_session(s);
                item
            })
            .collect();
        if items.is_empty() {
            return self.note("There are no other sessions.");
        }
        // As much of an id as cheaphand tells says which one, so there is nothing to pick.
        let id = self.seeks.trim().to_lowercase();
        let is = |i: &&Item| i.row.as_deref().is_some_and(|r| is_id(&id, &r.id));
        let sure = id.len() >= TOLD && items.iter().filter(is).count() == 1;
        let has = |f: &dyn Fn(&Row) -> bool| items.iter().any(|i| i.row.as_deref().is_some_and(f));
        let mut sources = vec!["All".to_owned()];
        if has(&|r| r.near == 2) {
            sources.push(THIS_FOLDER.to_owned());
        }
        if has(&|r| r.from.is_empty()) {
            sources.push(OURS.to_owned());
        }
        for i in &items {
            if let Some(r) = &i.row
                && !r.from.is_empty()
                && !sources.contains(&r.from)
            {
                sources.push(r.from.clone());
            }
        }
        // The CLI's come before what else there is.
        sources[1..].sort_by_key(|s| match s.as_str() {
            THIS_FOLDER => 0,
            OURS => 1,
            "Copilot CLI" => 2,
            _ => 3,
        });
        let mut menu = Menu::new("Sessions", items).searched().tabled(sources);
        for c in std::mem::take(&mut self.seeks).chars() {
            menu.seek(Some(c));
        }
        menu.sure = sure;
        self.menu = Some(menu);
    }

    fn row(&self, s: &SessionEntry) -> Row {
        let from = match s.host.as_str() {
            "" => s.kept_by.clone(),
            host => host_name(host).to_owned(),
        };
        let now = s.used.saturating_add(s.ago);
        Row {
            id: s.id.clone(),
            used: s.used,
            created: s.created,
            used_said: if s.working {
                "at work".to_owned()
            } else {
                since(s.ago)
            },
            created_said: match s.created {
                0 => String::new(),
                c => since(now.saturating_sub(c)),
            },
            from,
            place: tilde(&one_line(&s.cwd), &self.home),
            // An older server doesn't say.
            near: if s.host.is_empty() && s.cwd == self.cwd {
                2
            } else {
                s.near
            },
            ..Row::default()
        }
    }

    /// Looks for what is typed over the table in what was said, too.
    pub(super) fn look_up(&mut self) {
        if let Some(text) = self.menu.as_mut().and_then(Menu::look_up) {
            self.effects.push(Effect::Ask(Ask::Said { text }));
        }
    }

    /// What there is to say of the chosen session under the table.
    pub(super) fn about_session(&self, s: &SessionEntry) -> String {
        let mut said = Vec::new();
        if !s.cant.is_empty() {
            said.push(s.cant.clone());
        } else if !s.kept_by.is_empty() {
            said.push(format!(
                "Goes on in a copy: what {} has of it stays as it is.",
                s.kept_by
            ));
        } else if !s.how.is_empty() {
            let from = capital(&origin_of(s));
            said.push(format!("{}.", from.trim_end_matches([' ', '…', '.'])));
        }
        if !s.host.is_empty() && s.cant.is_empty() {
            said.push(format!(
                "It is on {}, and the window goes over there.",
                host_name(&s.host)
            ));
        }
        said.join(" ")
    }
}
