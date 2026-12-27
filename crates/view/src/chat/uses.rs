//! `/use-config`: another program's setup in use here, with all that would come along shown first.

use cheaphand_protocol::{UseEntry, UseKind, UseList, UsePart};
use cheaphand_text::{cut, plural};

use super::{Ask, Chat};
use crate::menu::{Item, Menu, Pick};

/// What is in it, in a few words.
fn sum_up(e: &UseEntry) -> String {
    let n = |k: UseKind| e.parts.iter().filter(|p| p.kind == k).count();
    let all = [
        (n(UseKind::Runs), "program"),
        (n(UseKind::Allows) + n(UseKind::Holds), "rule"),
    ];
    let said: Vec<_> = { all.iter() }
        .filter(|(n, _)| *n > 0)
        .map(|(n, what)| plural(*n, what))
        .collect();
    said.join(", ")
}

impl Chat {
    /// `/use-config` with what is behind it.
    pub(super) fn use_config(&mut self, rest: &str) {
        let (name, how) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let on = match how.trim() {
            "" | "show" => None,
            "on" => Some(true),
            "off" => Some(false),
            _ => {
                return self.error(
                    "/use-config takes copilot, claude or agy, with off behind it to use nothing of that any more.",
                );
            }
        };
        self.ask(Ask::Uses {
            name: name.to_lowercase(),
            to: on,
        });
    }

    pub(super) fn uses_are(&mut self, list: UseList, name: &str, to: Option<bool>) {
        self.uses = list.programs;
        if name.is_empty() {
            return self.offer_uses();
        }
        // The server knows other names for them.
        let is = |e: &&UseEntry| e.name == name || e.title.to_lowercase().starts_with(name);
        let Some(e) = self.uses.iter().find(is) else {
            return self.error(format!(
                "cheaphand can't use the setup of {name}. /use-config takes copilot, claude or agy."
            ));
        };
        let (name, title) = (e.name.clone(), e.title.clone());
        match to {
            Some(false) if !e.on => self.note(format!("Nothing of {title} is used here.")),
            Some(false) => self.ask(Ask::Use {
                name,
                on: false,
                seen: String::new(),
            }),
            _ if e.at.is_empty() && !e.on => self.note(format!(
                "{title} isn't set up on this machine, so there is nothing of it to use."
            )),
            _ => self.offer_use(&name),
        }
    }

    /// The programs, and which are in use.
    fn offer_uses(&mut self) {
        let items = self.uses.iter().map(|e| {
            let hint = match (e.on, e.at.is_empty()) {
                (true, _) if e.waits > 0 => format!("in use, with {} new there", e.waits),
                (true, _) => "in use".to_owned(),
                (_, true) => "isn't set up here".to_owned(),
                _ => format!("off  {}", sum_up(e)),
            };
            let line = Pick::Line(format!("use-config {}", e.name));
            Item::new(&e.title, hint.trim_end(), line)
        });
        let about = "Its servers, plugins, hooks, rules and instructions are used here too, as they are there at the time. Its files are only read. You see all of it before you say yes.";
        self.menu = Some(
            Menu::new("Use the setup of another program", items.collect())
                .about(vec![about.to_owned()]),
        );
    }

    /// All that would come along with one, or does, and the choice.
    fn offer_use(&mut self, name: &str) {
        let Some(e) = self.uses.iter().find(|e| e.name == name) else {
            return;
        };
        let act = |on: bool| {
            Pick::Act(Box::new(Ask::Use {
                name: e.name.clone(),
                on,
                seen: if on { e.seen.clone() } else { String::new() },
            }))
        };
        let mut items = Vec::new();
        let waits = e.waits > 0;
        let title = match (e.on, waits) {
            (false, _) => format!("Use the setup of {}, which is in {}?", e.title, e.at),
            (_, true) => format!(
                "{} has {} that you haven't said yes to",
                e.title,
                plural(e.waits, "thing")
            ),
            _ => format!("The setup of {} is used here", e.title),
        };
        if !e.on {
            items.push(Item::new("Use all of this", "", act(true)));
            items.push(Item::new("Not now", "", Pick::Nothing));
        } else {
            if waits {
                items.push(Item::new("Use what is new, too", "", act(true)));
            }
            items.push(Item::new("Leave it as it is", "", Pick::Nothing));
            items.push(Item::new("Use nothing of it any more", "", act(false)));
        }
        let line = |p: &UsePart| {
            let hint = if e.on && p.new {
                format!("new  {}", p.about)
            } else {
                p.about.clone()
            };
            Item {
                group: p.kind.title(),
                plain: true,
                about: format!("{}: {}", p.name, p.about),
                ..Item::new(cut(&p.name, 60), cut(&hint, 200), Pick::Nothing)
            }
        };
        // What the user should look at first comes first.
        for k in UseKind::ALL {
            let some = || e.parts.iter().filter(move |p| p.kind == k);
            items.extend(some().filter(|p| p.new).map(line));
            items.extend(some().filter(|p| !p.new).map(line));
        }
        if e.parts.is_empty() {
            items.push(Item {
                plain: true,
                ..Item::new(
                    "There is nothing in it that could be used here",
                    "",
                    Pick::Nothing,
                )
            });
        }
        let about = "It stays in step with that program, whose files are only read. Something new there that starts a program or runs without asking waits until you say yes here. /deny holds in any case.";
        self.menu = Some(Menu::new(title, items).about(vec![about.to_owned()]));
    }

    pub(super) fn use_is_set(&mut self, list: UseList, name: &str, on: bool) {
        self.uses = list.programs;
        let e = self.uses.iter().find(|e| e.name == name);
        let title = e.map_or(name, |e| &e.title);
        let said = if on {
            format!("The setup of {title} is used from now on. /use-config {name} off ends that.")
        } else {
            format!(
                "Nothing of {title} is used any more, but for the skills and commands that were there before."
            )
        };
        if self.busy {
            return self.changed(&said);
        }
        self.start_over(&said);
    }
}
