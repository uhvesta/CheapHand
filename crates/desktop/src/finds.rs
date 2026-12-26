//! What the box over the window finds beside sessions: things to do in the window, settings and
//! commands. It says nothing of them until something is typed that they answer to.

use cheaphand_view::builtins;

use crate::aside::{Offer, Purpose};
use crate::desk::{Action, Desk};
use crate::keys::named;
use crate::pair::Pairing;
use crate::settings::{How, Line, parts};
use crate::todo::{Form, Shows, Todoing};

/// Things to do, by words that people look for them with, and the keys that do them as well.
fn deeds() -> Vec<(&'static str, &'static str, &'static str, Action)> {
    vec![
        ("New session", "start begin", "Ctrl-N", Action::Add),
        (
            "New session in another folder",
            "open directory project",
            "Ctrl-O",
            Action::Browse(true),
        ),
        (
            "Settings",
            "preferences options",
            "Ctrl-,",
            Action::Settings,
        ),
        (
            "Archive",
            "put away unarchive",
            "Ctrl-Shift-X",
            Action::Archive,
        ),
        (
            "Show or hide the sessions",
            "sidebar tree list",
            "Ctrl-B",
            Action::Sidebar,
        ),
        (
            "Show or hide the panel of this session",
            "attachments links tags files right side",
            "Ctrl-Shift-I",
            Action::Panel,
        ),
        (
            "Todo",
            "tree plan queue items work run",
            "",
            Action::Todo(Todoing::Show(Shows::Tree)),
        ),
        (
            "Add a todo",
            "new item task write",
            "",
            Action::Todo(Todoing::Form(Some(Form::default()))),
        ),
        (
            "Propose items for the todo tree",
            "break up plan intent",
            "",
            Action::Todo(Todoing::Propose(String::new())),
        ),
        ("Terminal", "shell pane", "Ctrl-`", Action::Terminals),
        (
            "All changes of the checkout",
            "diff review git",
            "Ctrl-Shift-R",
            Action::AllChanges,
        ),
        (
            "Follow what the agent writes",
            "pair editor code",
            "Ctrl-Shift-E",
            Action::Pair(Pairing::Toggle),
        ),
        (
            "Sub-agents",
            "agents tasks",
            "Ctrl-Shift-A",
            Action::Palette(Some(Purpose::Agents)),
        ),
        (
            "The folder of this session",
            "path copy open directory",
            "",
            Action::Palette(Some(Purpose::Place)),
        ),
        (
            "Machines",
            "ssh remote computers",
            "",
            Action::Palette(Some(Purpose::Machines)),
        ),
    ]
}

/// Whether some word of `text` begins with what is looked for.
fn begins(text: &str, want: &str) -> bool {
    let text = text.to_lowercase();
    let mut from = text.match_indices(want).map(|(at, _)| at);
    from.any(|at| !text[..at].ends_with(char::is_alphanumeric))
}

impl Desk {
    /// What fits `want` that isn't a session.
    pub(crate) fn finds(&self, want: &str) -> Vec<Offer> {
        let slash = want.strip_prefix('/');
        let word = slash.unwrap_or(want);
        if word.len() < 2 && slash.is_none() {
            return Vec::new();
        }
        let offer = |label: String, hint: String, icon, go| Offer {
            label,
            hint,
            icon,
            group: None,
            go,
        };
        let mut out = Vec::new();
        if slash.is_none() {
            for (name, also, key, go) in deeds() {
                if begins(name, word) || begins(also, word) {
                    out.push(offer(name.to_owned(), named(key), "", vec![go]));
                }
            }
            let mut told = Vec::new();
            for part in parts(&self.in_view().chat, &self.own) {
                for line in part.lines {
                    // One that is among the few stands under more settings as well.
                    if told.contains(&line.key) {
                        continue;
                    }
                    told.push(line.key.clone());
                    let mut go = Vec::new();
                    if self.settings.is_none() {
                        go.push(Action::Settings);
                    }
                    if part.more && self.settings.as_ref().is_none_or(|s| !s.more) {
                        go.push(Action::MoreSettings);
                    }
                    out.extend(setting(&line, go, word));
                }
            }
        }
        for b in builtins() {
            if b.name.starts_with(word) || slash.is_none() && begins(b.about, word) {
                let go = Action::Command {
                    name: b.name.to_owned(),
                    // What has to be said with it is still to be written.
                    asks: !b.takes.is_empty() && !b.takes.starts_with('['),
                };
                let label = format!("/{}", b.name);
                out.push(offer(label, b.about.to_owned(), "", vec![go]));
            }
        }
        // What is called like that comes before what only has to do with it.
        out.sort_by_key(|o| {
            let name = o.label.trim_start_matches('/').to_lowercase();
            (!name.starts_with(word), !begins(&name, word))
        });
        out
    }
}

/// A setting that fits by its name, and those of its values that do.
fn setting(line: &Line, go: Vec<Action>, want: &str) -> Vec<Offer> {
    let offer = |label: String, hint: String, go| Offer {
        label,
        hint,
        icon: "gear",
        group: None,
        go,
    };
    let choices = match &line.how {
        // What runs without asking for good isn't changed by one word and Enter.
        How::Pick(all) if line.key != "permissions" => all.as_slice(),
        _ => &[],
    };
    let mut out = Vec::new();
    if begins(&line.name, want) || begins(&line.key.replace('_', " "), want) {
        let now = choices.iter().find(|c| c.0 == line.value);
        let now = match (&line.how, now) {
            (How::Flag(on), _) => if *on { "On" } else { "Off" }.to_owned(),
            (_, Some(c)) => c.1.clone(),
            _ => line.value.clone(),
        };
        out.push(offer(line.name.clone(), now, go));
    }
    for (value, name) in choices {
        if *value != line.value && begins(name, want) {
            let go = Action::SetSetting {
                key: line.key.clone(),
                value: value.clone(),
            };
            let label = format!("{}: {name}", line.name);
            out.push(offer(label, "from now on".to_owned(), vec![go]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_by_how_they_begin() {
        assert!(begins("Show or hide the sessions", "sess"));
        assert!(begins("Blue and orange", "blue and"));
        assert!(!begins("Everything", "thing"));
        assert!(begins("bash(npm test:*)", "npm"));
    }
}
