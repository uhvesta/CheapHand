//! `/plugins` and `/skills`: what is there, and adding, updating, switching and removing it.

use cheaphand_protocol::{PluginAdded, PluginEntry, PluginsUpdated, SkillEntry};
use cheaphand_text::{cut, plural, tilde};

use super::{Ask, Chat};
use crate::menu::{Item, Menu, Pick};

/// How long it may take to fetch a plugin, in milliseconds, before the word on it goes away.
const FETCH: u64 = 300_000;

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// What needs a name or a source after it.
const VERBS: [&str; 10] = [
    "add",
    "install",
    "marketplace",
    "remove",
    "uninstall",
    "rm",
    "on",
    "enable",
    "off",
    "disable",
];

impl Chat {
    /// `/plugins` and, with `skills`, `/skills`.
    pub(super) fn manage(&mut self, skills: bool, rest: &str) {
        let (what, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let more = more.trim();
        let command = if skills { "skills" } else { "plugins" };
        match what {
            "" | "list" | "manage" => self.look_at(skills, "", None),
            "reload" => self.reload(),
            "update" | "upgrade" if more.is_empty() || !skills => {
                self.fetch(Ask::UpdatePlugins {
                    name: more.to_owned(),
                });
            }
            _ if more.is_empty() && !VERBS.contains(&what) => {
                self.look_at(skills, what, None);
            }
            "add" | "install" | "marketplace" => {
                // A marketplace isn't kept: it is looked at when something of it is wanted.
                let from = ["add ", "browse "].iter().find_map(|w| more.strip_prefix(w));
                let source = from.filter(|_| what == "marketplace").unwrap_or(more);
                if source.is_empty() {
                    return self.error(format!(
                        "Say what: /{command} add SOURCE, which is a folder, OWNER/REPO on GitHub, a Git address, or NAME@ and a marketplace."
                    ));
                }
                let source = source.to_owned();
                self.fetch(Ask::AddPlugin {
 cwd: self.cwd.clone(), source });
            }
            _ if more.is_empty() => self.error(format!("Say which one: /{command} {what} NAME.")),
            "remove" | "uninstall" | "rm" if !skills => self.ask(Ask::RemovePlugin {
                name: more.to_owned(),
            }),
            // A skill is removed or updated with its plugin, which its own list leads to.
            "remove" | "uninstall" | "rm" | "update" | "upgrade" => self.look_at(true, more, None),
            "on" | "enable" => self.look_at(skills, more, Some(true)),
            "off" | "disable" => self.look_at(skills, more, Some(false)),
            _ => self.error(format!(
                "/{command} takes add SOURCE, update, remove NAME, on NAME, off NAME or reload, and nothing for the list."
            )),
        }
    }

    /// Asks for the list, to show it, or one of it, or to switch that one.
    fn look_at(&mut self, skills: bool, name: &str, to: Option<bool>) {
        self.ask(Ask::Extras {
            cwd: self.cwd.clone(),
            skills,
            name: name.to_owned(),
            to,
        });
    }

    /// Asks for something that comes over the network.
    fn fetch(&mut self, ask: Ask) {
        self.flash(if matches!(ask, Ask::Runtime { .. }) {
            "Fetching the Copilot runtime. The session opens once it is here."
        } else {
            "Fetching it. You can go on meanwhile."
        });
        if let Some((_, until)) = &mut self.flash {
            *until = self.now + FETCH;
        }
        self.ask(ask);
    }

    /// There is no Copilot runtime, so no session opens. Nothing is fetched before the user says so.
    pub(super) fn offer_runtime(&mut self, resume: &str) {
        let resume = resume.to_owned();
        let hint = "about 250 MB from npm's registry, into ~/.cheaphand";
        let install = Pick::Act(Box::new(Ask::Runtime { resume }));
        self.menu = Some(Menu::new(
            "cheaphand runs on GitHub's Copilot runtime, which isn't here yet",
            vec![Item::new("Install it", hint, install)],
        ));
    }

    /// Does what a line of these lists asks for.
    pub(super) fn act_on(&mut self, ask: Ask) {
        if matches!(
            ask,
            Ask::AddPlugin { .. } | Ask::UpdatePlugins { .. } | Ask::Runtime { .. }
        ) {
            self.fetch(ask);
        } else {
            self.ask(ask);
        }
    }

    /// Opens the session again, so that it has what is there now.
    pub(super) fn reload(&mut self) {
        if self.busy {
            return self.note("The model is working; stop it first.");
        }
        self.start_over("This session has the plugins and skills as they are now.");
    }

    /// Something of what a session loads has changed. One in which nothing was said yet is opened
    /// again; any other goes on as it began. `why` is told, unless there is none.
    pub(super) fn changed(&mut self, why: &str) {
        if self.ready && !self.busy && !self.has_talk() {
            return self.start_over(why);
        }
        self.stale = true;
        let cwd = self.cwd.clone();
        self.ask(Ask::Folder { cwd, says: None });
        if !why.is_empty() {
            self.note(format!(
                "{why} That holds for new sessions, and for this one after /plugins reload."
            ));
        }
    }

    // ------------------------------------------------------------ what the server answers

    pub(super) fn take_plugins(&mut self, all: Vec<PluginEntry>, name: &str, to: Option<bool>) {
        self.plugins = all;
        let found = self.plugins.iter().find(|p| p.name == name);
        match (name, found, to) {
            ("", ..) => self.offer_plugins(""),
            (_, None, _) => self.error(format!(
                "There is no plugin {name} here. /plugins lists them, and /plugins add SOURCE adds one."
            )),
            (_, Some(p), Some(on)) if p.on == on => {
                self.flash(format!("{name} is {} already.", on_off(on)));
            }
            (_, _, Some(on)) => self.switch(false, name, on, false),
            (_, _, None) => self.offer_plugin(name),
        }
    }

    pub(super) fn take_skills(&mut self, all: Vec<SkillEntry>, name: &str, to: Option<bool>) {
        self.skills = all;
        let found = self.skills.iter().find(|s| s.name == name);
        match (name, found, to) {
            ("", ..) => self.offer_skills(""),
            (_, None, _) => self.error(format!(
                "There is no skill {name} here. /skills lists them, and /skills add SOURCE adds some."
            )),
            (_, Some(s), Some(on)) if s.on == on => {
                self.flash(format!("{name} is {} already.", on_off(on)));
            }
            (_, _, Some(on)) => self.switch(true, name, on, false),
            (_, _, None) => self.offer_skill(name),
        }
    }

    /// With `again`, the list is shown once more, for the next one.
    fn switch(&mut self, skill: bool, name: &str, on: bool, again: bool) {
        self.ask(Ask::Switch {
            skill,
            name: name.to_owned(),
            on,
            again,
        });
    }

    pub(super) fn switched(&mut self, skill: bool, name: &str, on: bool, again: bool) {
        let now = format!("{name} is {}.", on_off(on));
        if !again {
            return self.changed(&now);
        }
        self.changed("");
        self.flash(now);
        if skill {
            if let Some(s) = self.skills.iter_mut().find(|s| s.name == name) {
                s.on = on;
            }
            self.offer_skills(name);
        } else {
            if let Some(p) = self.plugins.iter_mut().find(|p| p.name == name) {
                p.on = on;
            }
            self.offer_plugins(name);
        }
    }

    pub(super) fn plugin_added(&mut self, a: PluginAdded, source: &str) {
        let Some(p) = a.plugin else {
            let items = a.offers.iter().map(|o| {
                let source = format!("{}@{source}", o.name);
                let pick = Pick::Act(Box::new(Ask::AddPlugin {
                    cwd: self.cwd.clone(),
                    source,
                }));
                Item::new(&o.name, cut(&o.description, 100), pick)
            });
            let title = format!(
                "{source} offers {}. Which one?",
                plural(a.offers.len(), "plugin")
            );
            self.menu = Some(Menu::new(title, items.collect()).searched());
            return;
        };
        let mut why = format!("Added {}: {}.", p.name, p.brings);
        for n in &a.notes {
            why.push(' ');
            why.push_str(n);
        }
        self.changed(&why);
    }

    pub(super) fn plugins_updated(&mut self, u: &PluginsUpdated) {
        for (name, why) in &u.failed {
            self.error(format!("{name} is as it was: {why}"));
        }
        if u.updated.is_empty() {
            if u.failed.is_empty() {
                self.note(match u.same.as_slice() {
                    [] => "There are no plugins to update.".to_owned(),
                    [one] => format!("{one} is up to date."),
                    all => format!("All {} plugins are up to date.", all.len()),
                });
            }
            return;
        }
        self.changed(&format!("Updated {}.", u.updated.join(", ")));
    }

    pub(super) fn plugin_removed(&mut self, name: &str) {
        self.changed(&format!("Removed {name}."));
    }

    // ------------------------------------------------------------ lists

    /// The line that lets an open session have what was changed.
    fn catch_up(&self, items: &mut Vec<Item>) {
        if self.stale {
            let about = "opens this session again";
            items.push(Item::new("Use the changes here too", about, Pick::Reload));
        }
    }

    /// The plugins there are, beginning at one.
    fn offer_plugins(&mut self, at: &str) {
        let mut items: Vec<_> = self
            .plugins
            .iter()
            .map(|p| {
                let label = format!("{} {}", p.name, p.version);
                let whose = match p.theirs.as_str() {
                    "" if p.project => ", this project's".to_owned(),
                    "" => String::new(),
                    other => format!(", from {other}"),
                };
                let hint = format!("{}{whose}  {}", on_off(p.on), p.brings);
                Item::new(label.trim_end(), hint, Pick::Plugin(p.name.clone()))
            })
            .collect();
        let title = if items.is_empty() {
            "There are no plugins here".to_owned()
        } else {
            plural(items.len(), "plugin")
        };
        self.catch_up(&mut items);
        let known = self.plugins.iter().any(|p| !p.source.is_empty());
        items.push(Item::new(
            "Add one",
            "a folder, OWNER/REPO, or NAME@MARKETPLACE",
            Pick::Say("/plugins add ".to_owned()),
        ));
        if known {
            let all = Ask::UpdatePlugins {
                name: String::new(),
            };
            items.push(Item::new(
                "Update them all",
                "from where they came",
                Pick::Act(Box::new(all)),
            ));
        }
        let first = |p: &Pick| matches!(p, Pick::Plugin(n) if n == at);
        self.menu = Some(Menu::new(title, items).searched().starting(first));
    }

    pub(super) fn offer_plugin(&mut self, name: &str) {
        let Some(p) = self.plugins.iter().find(|p| p.name == name) else {
            return self.flash("It isn't there any more.");
        };
        let act = |a: Ask| Pick::Act(Box::new(a));
        let name = || p.name.clone();
        let mut items = vec![Item::new(
            if p.on { "Turn it off" } else { "Turn it on" },
            if p.on { "it stays here" } else { "" },
            act(Ask::Switch {
                skill: false,
                name: name(),
                on: !p.on,
                again: true,
            }),
        )];
        if !p.source.is_empty() {
            items.push(Item::new(
                "Update it",
                format!("from {}", tilde(&p.source, &self.home)),
                act(Ask::UpdatePlugins { name: name() }),
            ));
        }
        if p.own {
            items.push(Item::new(
                "Remove it",
                "",
                act(Ask::RemovePlugin { name: name() }),
            ));
        }
        let mut about = Vec::new();
        if !p.description.is_empty() {
            about.push(cut(&p.description, 300));
        }
        for (what, names) in [
            ("Skills", &p.skills),
            ("Agents", &p.agents),
            ("Commands", &p.commands),
            ("Profiles", &p.profiles),
            ("Tools", &p.tools),
            ("MCP servers", &p.mcp_servers),
        ] {
            if !names.is_empty() {
                about.push(format!("{what}: {}", cut(&names.join(", "), 300)));
            }
        }
        if p.hooks > 0 {
            about.push("Hooks: programs that run as you, without asking".to_owned());
        }
        if !p.unused.is_empty() {
            about.push(format!("Not used here: {}", p.unused.join(", ")));
        }
        about.push(format!("It is in {}", tilde(&p.root, &self.home)));
        let title = format!("{} {}", p.name, p.version);
        self.menu = Some(Menu::new(title.trim_end(), items).about(about));
    }

    /// The skills there are, beginning at one.
    fn offer_skills(&mut self, at: &str) {
        let mut items: Vec<_> = self
            .skills
            .iter()
            .map(|s| {
                let whose = match s.from.as_str() {
                    "plugin" => format!(", of {}", s.plugin),
                    "project" => ", this project's".to_owned(),
                    "cheaphand" => ", comes with cheaphand".to_owned(),
                    "" | "user" => String::new(),
                    other => format!(", from {other}"),
                };
                let only = match (s.told, s.named) {
                    (false, _) => ", only when you run it",
                    (_, false) => ", for the model alone",
                    _ => "",
                };
                let about = cut(&s.description, 100);
                let hint = format!("{}{whose}{only}  {about}", on_off(s.on));
                Item::new(format!("/{}", s.name), hint, Pick::Skill(s.name.clone()))
            })
            .collect();
        let title = if items.is_empty() {
            "There are no skills here".to_owned()
        } else {
            format!(
                "{}. The model uses them by itself, or run one with /NAME",
                plural(items.len(), "skill")
            )
        };
        self.catch_up(&mut items);
        items.push(Item::new(
            "Add some",
            "a folder, OWNER/REPO:PATH, or NAME@MARKETPLACE",
            Pick::Say("/skills add ".to_owned()),
        ));
        let first = |p: &Pick| matches!(p, Pick::Skill(n) if n == at);
        self.menu = Some(Menu::new(title, items).searched().starting(first));
    }

    pub(super) fn offer_skill(&mut self, name: &str) {
        let Some(s) = self.skills.iter().find(|s| s.name == name) else {
            return self.flash("It isn't there any more.");
        };
        let mut items = Vec::new();
        if s.on && s.named {
            let run = Pick::Say(format!("/{} ", s.name));
            items.push(Item::new("Run it", "", run));
        }
        items.push(Item::new(
            if s.on { "Turn it off" } else { "Turn it on" },
            if s.on { "it stays here" } else { "" },
            Pick::Act(Box::new(Ask::Switch {
                skill: true,
                name: s.name.clone(),
                on: !s.on,
                again: true,
            })),
        ));
        if !s.plugin.is_empty() {
            let plugin = Ask::Extras {
                cwd: self.cwd.clone(),
                skills: false,
                name: s.plugin.clone(),
                to: None,
            };
            items.push(Item::new(
                format!("See the plugin {}", s.plugin),
                "to update or remove it",
                Pick::Act(Box::new(plugin)),
            ));
        }
        let about = vec![
            cut(&s.description, 400),
            match s.path.as_str() {
                "" => "It comes with cheaphand. The model hears of it only when you run it."
                    .to_owned(),
                path => format!("Its text is in {}", tilde(path, &self.home)),
            },
        ];
        self.menu = Some(Menu::new(format!("/{}", s.name), items).about(about));
    }
}
