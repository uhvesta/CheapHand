//! Picking the model, and the settings.

use cheaphand_protocol::{Command, LONG, ModelInfo, Permissions, SettingKind, SettingsView};
use cheaphand_text::count;

use super::{Ask, Chat};
use crate::intent::SIDE_MODEL;
use crate::menu::{Item, Menu, Pick};

/// What a model that is being picked is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Aim {
    #[default]
    Session,
    /// This session and new ones.
    Both,
    /// New sessions alone, as picked in the settings.
    Default,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Choosing {
    aim: Aim,
    model: String,
    effort: String,
    /// The list shows from what was known before, and the answer only corrects it.
    known: bool,
}

/// What a model does by itself, where it doesn't say what that is.
const OWN: &str = "own";

fn with_effort(id: &str, effort: &str) -> String {
    if effort.is_empty() {
        id.to_owned()
    } else {
        format!("{id} with {effort} effort")
    }
}

fn levels_of(m: &ModelInfo) -> Vec<String> {
    let own = m.effort.is_empty().then(|| OWN.to_owned());
    own.into_iter().chain(m.efforts.iter().cloned()).collect()
}

impl Chat {
    // ------------------------------------------------------------ models

    /// Shows the models: at once those that are known, and the account's as soon as they are here.
    pub(super) fn ask_models(&mut self) {
        if self.models.is_empty() {
            self.flash("Asking which models your account has.");
        } else {
            let list = self.models.clone();
            self.offer_models(list);
            self.choosing.known = true;
        }
        self.send(Command::Models);
    }

    /// The server's answer to that.
    pub(super) fn models_are(&mut self, list: Vec<ModelInfo>, failed: &str) {
        self.unflash();
        let shows = self.menu.as_ref().filter(|m| m.has_model()).cloned();
        if std::mem::take(&mut self.choosing.known) {
            // It was left, or something was picked by now. A list that can't be had again is no news.
            if shows.is_none() || !failed.is_empty() {
                if failed.is_empty() {
                    self.models = list;
                }
                return;
            }
        }
        if !failed.is_empty() && !self.setting("provider").is_empty() {
            // A provider of one's own has no list, so asking again wouldn't help.
            let mut items = vec![Item::new(
                "Name one",
                "/model NAME",
                Pick::Say("/model ".into()),
            )];
            if !self.is_beside() {
                items.extend(self.beside_models());
            }
            self.menu = Some(Menu::new("Model", items).about(vec![failed.to_owned()]));
            return;
        }
        if !failed.is_empty() {
            let mut items = vec![Item::new("Try again", "", Pick::Models)];
            if failed.contains("/login") {
                let sign_in = Item::new(
                    "Sign in",
                    "to GitHub Copilot",
                    Pick::Command("login".into()),
                );
                items.insert(0, sign_in);
            }
            let title = "The models can't be had right now";
            self.menu = Some(Menu::new(title, items).about(vec![failed.to_owned()]));
            return;
        }
        self.offer_models(list);
        if let (Some(old), Some(m)) = (shows, &mut self.menu) {
            m.like(&old);
        }
    }

    fn offer_models(&mut self, list: Vec<ModelInfo>) {
        if list.is_empty() {
            let items = vec![Item::new("Ask again", "", Pick::Models)];
            let about = "Copilot has no models for you. Your plan, or your organization on github.com, says which there are.";
            self.menu = Some(
                Menu::new("Your account offers no models", items).about(vec![about.to_owned()]),
            );
            return;
        }
        let (default, own_effort) = self.default_model();
        let mut items: Vec<_> = list
            .iter()
            .flat_map(|m| {
                let long = ModelInfo {
                    id: format!("{}{LONG}", m.id),
                    name: format!(
                        "{}, long context",
                        if m.name.is_empty() { &m.id } else { &m.name }
                    ),
                    context: m.long,
                    cost: "costs more".to_owned(),
                    ..m.clone()
                };
                [Some(m.clone()), Some(long).filter(|m| m.long > 0)]
            })
            .flatten()
            .map(|m| self.model_line(&m, &default))
            .collect();
        self.models = list;
        let now = Pick::Model(self.model.clone());
        let gone = !self.model.is_empty() && !items.iter().any(|i| i.pick == now);
        let mut menu = if self.choosing.aim == Aim::Default {
            Menu::new("The model of new sessions", items)
        } else {
            let others = match default.as_str() {
                "" if self.is_side_chat() => "now the session's".to_owned(),
                "" => "now Copilot's own choice".to_owned(),
                m => format!("now {}", with_effort(&self.short_name(m), &own_effort)),
            };
            let others = others + &self.whose();
            if self.is_side_chat() {
                Menu::new("Model of this chat", items)
                    .for_all(others)
                    .of_side_chats()
            } else if self.is_beside() {
                Menu::new("Model of this chat", items)
            } else {
                items.extend(self.beside_models());
                Menu::new("Model", items).for_all(others)
            }
        };
        if gone {
            menu.about.push(format!(
                "{} isn't among them any more. Pick another to go on.",
                self.model
            ));
        }
        if self.has_talk() && self.choosing.aim != Aim::Default {
            // The runtime sends all of it to the other model, whose cache has none of it.
            menu.about.push("Another model reads the whole conversation anew once, which costs more. The prompt style stays as it is.".to_owned());
        }
        self.menu = Some(menu.searched().starting(|p| *p == now));
    }

    /// What new ones of its kind begin with, and how hard that thinks.
    fn default_model(&self) -> (String, String) {
        if self.is_side_chat() {
            let set = self.setting(SIDE_MODEL).trim();
            let (model, effort) = set.split_once(' ').unwrap_or((set, ""));
            return (model.to_owned(), effort.trim().to_owned());
        }
        let of = |key| self.setting(key).to_owned();
        (of("model"), of("effort"))
    }

    /// What else decides how a model works, which the settings hold.
    fn beside_models(&self) -> [Item; 2] {
        [("Context size", "compact_at"), ("Prompt style", "profile")].map(|(label, key)| {
            let hint = match self.setting(key) {
                "" => "for new sessions".to_owned(),
                v => format!("{v}, for new sessions"),
            };
            Item::new(label, hint, Pick::Setting(key.to_owned()))
        })
    }

    fn model_line(&self, m: &ModelInfo, default: &str) -> Item {
        let mut facts = Vec::new();
        if m.id == self.model {
            facts.push("in use".to_owned());
        }
        if m.id == default {
            facts.push("default".to_owned());
        }
        if m.off {
            facts.push("off in your Copilot settings".to_owned());
        }
        if !m.name.is_empty() {
            facts.push(m.id.clone());
        }
        if m.context > 0 {
            facts.push(format!("{} tokens", count(m.context)));
        }
        if !m.cost.is_empty() {
            facts.push(m.cost.clone());
        }
        let label = if m.name.is_empty() { &m.id } else { &m.name };
        let mut item = Item::new(label, facts.join("  "), Pick::Model(m.id.clone()));
        if !m.off && !m.efforts.is_empty() {
            item.levels = levels_of(m);
            let now = if m.id == self.model && !self.effort.is_empty() {
                &self.effort
            } else {
                &m.effort
            };
            item.level = item.levels.iter().position(|l| l == now).unwrap_or(0);
        }
        item
    }

    /// The other machine that the settings are kept on, if this session is on one.
    fn whose(&self) -> String {
        if self.host.is_empty() {
            String::new()
        } else {
            format!(", on {}", self.host)
        }
    }

    /// What people call this model, as far as that is known.
    pub fn short_name(&self, id: &str) -> String {
        let name = id.strip_suffix(LONG).unwrap_or(id);
        let known = self.models.iter().find(|m| m.id == name);
        match known.filter(|m| !m.name.is_empty()) {
            Some(m) if name != id => format!("{}, long context", m.name),
            Some(m) => m.name.clone(),
            None => id.to_owned(),
        }
    }

    /// The line of a list that is chosen now, with what is set on it.
    pub(super) fn chosen_with(&mut self, both: bool, i: &Item) {
        if self.choosing.aim != Aim::Default {
            self.choosing.aim = if both { Aim::Both } else { Aim::Session };
        }
        let level = i.level();
        self.choosing.effort = if let Pick::Model(id) = &i.pick {
            let name = id.strip_suffix(LONG).unwrap_or(id);
            let own = self.models.iter().find(|m| m.id == name);
            // What it does by itself needs no word.
            if level == OWN || own.is_some_and(|m| m.effort == level) {
                String::new()
            } else {
                level.to_owned()
            }
        } else {
            String::new()
        };
    }

    pub(super) fn pick_model(&mut self, id: String) {
        let name = id.strip_suffix(LONG).unwrap_or(&id);
        if self.models.iter().any(|m| m.id == name && m.off) {
            self.choosing = Choosing::default();
            return self.error(format!("{id} is turned off for your account. It can be turned on in your Copilot settings on github.com."));
        }
        self.choosing.model = id;
        self.use_model();
    }

    fn offer_efforts(&mut self, m: &ModelInfo) {
        let own = format!("what {} does by itself", m.id);
        let hint = if m.effort.is_empty() {
            own
        } else {
            format!("{}, {own}", m.effort)
        };
        let mut items = vec![Item::new("default", hint, Pick::Effort(String::new()))];
        for e in &m.efforts {
            let now = *e == self.effort && m.id == self.model;
            let hint = if now { "in use" } else { "" };
            items.push(Item::new(e, hint, Pick::Effort(e.clone())));
        }
        let now = Pick::Effort(self.effort.clone());
        let mut others = match self.setting("effort") {
            "" => "now what each model does by itself".to_owned(),
            e => format!("now {e}"),
        };
        others += &self.whose();
        self.menu = Some(
            Menu::new(format!("How hard {} thinks", self.short_name(&m.id)), items)
                .for_all(others)
                .starting(|p| *p == now),
        );
    }

    pub(super) fn pick_effort(&mut self, effort: String) {
        self.choosing.effort = effort;
        self.choosing.model.clone_from(&self.model);
        self.use_model();
    }

    /// What runs without asking, picked from its list.
    pub(super) fn pick_permissions(&mut self, mode: Permissions) {
        let both = std::mem::take(&mut self.choosing).aim == Aim::Both;
        self.send(Command::Permissions { mode });
        if both {
            self.change("permissions", mode.name(), false);
            self.note(format!(
                "New sessions start with \"{}\" too{}.",
                mode.label(),
                self.whose()
            ));
        }
    }

    /// The settings were read. A session in which nothing was said yet is a new one, so what they say
    /// of those holds here too, unless something else was picked for it.
    pub(super) fn settings_are(&mut self, now: SettingsView) {
        let was: Permissions = self.setting("permissions").parse().unwrap_or_default();
        let known = !self.settings.settings.is_empty();
        self.settings = now;
        let now = self.setting("permissions").parse().unwrap_or_default();
        let new = known && self.ready && !self.has_talk() && !self.is_beside();
        if new && now != was && self.permissions == was {
            self.tell(Command::Permissions { mode: now });
        }
    }

    /// The end of the list of permission modes: what new sessions have now.
    pub(super) fn permissions_of_others(&self) -> String {
        let now: Permissions = self.setting("permissions").parse().unwrap_or_default();
        format!("now {}{}", now.label(), self.whose())
    }

    /// Does what was picked, once all of it is known.
    fn use_model(&mut self) {
        let Choosing {
            aim, model, effort, ..
        } = self.choosing.clone();
        if aim == Aim::Default {
            self.choosing = Choosing::default();
            self.save_model(&model, &effort);
            let now = self.model.clone();
            return self.note(format!(
                "New sessions use {}. This one keeps {now}.",
                with_effort(&model, &effort)
            ));
        }
        self.send(Command::Model { id: model, effort });
    }

    fn save_model(&mut self, id: &str, effort: &str) {
        if self.is_side_chat() {
            let both = format!("{id} {effort}");
            return self.change(SIDE_MODEL, both.trim(), false);
        }
        self.change("model", id, false);
        self.change("effort", effort, false);
    }

    /// The session has another model.
    pub(super) fn model_is(&mut self, id: String, effort: String) {
        let name = with_effort(&id, &effort);
        self.model = id;
        self.effort = effort;
        if std::mem::take(&mut self.choosing).aim == Aim::Both {
            let (id, effort) = (self.model.clone(), self.effort.clone());
            self.save_model(&id, &effort);
            let whom = if self.is_side_chat() {
                "side chats"
            } else {
                "sessions"
            };
            self.note(format!("The model is now {name}, here and in new {whom}."));
        } else {
            let whom = if self.is_beside() { "chat" } else { "session" };
            self.note(format!("The model is now {name}, in this {whom}."));
        }
    }

    /// `/model NAME EFFORT default`, each but the name left out at will.
    pub(super) fn name_model(&mut self, rest: &str) {
        self.choosing = Choosing::default();
        let mut words: Vec<_> = rest.split_whitespace().collect();
        if words.is_empty() {
            return self.ask_models();
        }
        if words.len() > 1 && words.last() == Some(&"default") {
            self.choosing.aim = Aim::Both;
            words.pop();
        }
        if words.len() > 2 {
            return self.error("/model takes a name, an effort, and default to use it in new sessions too. Without any it lists the models.");
        }
        words[0].clone_into(&mut self.choosing.model);
        if let Some(e) = words.get(1) {
            (*e).clone_into(&mut self.choosing.effort);
        }
        self.use_model();
    }

    /// `/effort LEVEL default`.
    pub(super) fn name_effort(&mut self, rest: &str) {
        self.choosing = Choosing::default();
        self.choosing.model.clone_from(&self.model);
        let mut words = rest.split_whitespace();
        let level = words.next();
        if words.next() == Some("default") {
            self.choosing.aim = Aim::Both;
        }
        if let Some(l) = level {
            // `none` stands for what the model does by itself.
            if l != "none" {
                l.clone_into(&mut self.choosing.effort);
            }
            return self.use_model();
        }
        let known = self.models.iter().find(|m| m.id == self.model).cloned();
        let m = known.unwrap_or_else(|| ModelInfo {
            id: self.model.clone(),
            efforts: ["low", "medium", "high"].map(str::to_owned).to_vec(),
            ..ModelInfo::default()
        });
        if m.efforts.is_empty() {
            return self.note(format!("{} has no levels of effort.", m.id));
        }
        self.offer_efforts(&m);
    }

    // ------------------------------------------------------------ settings

    /// Asks the server to change a setting. With `show` the list comes back afterwards.
    fn change(&mut self, key: &str, value: &str, show: bool) {
        self.ask(Ask::Set {
            key: key.to_owned(),
            value: value.to_owned(),
            show,
        });
    }

    /// Changes a setting on a page that shows it, where nothing more has to be said of it.
    pub fn set(&mut self, key: &str, value: &str) {
        self.setting.clear();
        self.change(key, value, false);
    }

    pub(super) fn change_setting(&mut self, key: &str, value: &str) {
        key.clone_into(&mut self.setting);
        self.change(key, value, true);
    }

    pub(super) fn offer_settings(&mut self) {
        let items = self
            .settings
            .settings
            .iter()
            .map(|s| {
                let value = if s.value.is_empty() {
                    "(empty)"
                } else {
                    &s.value
                };
                let hint = if s.set {
                    value.to_owned()
                } else {
                    format!("{value}  (default)")
                };
                Item::new(&s.key, hint, Pick::Setting(s.key.clone()))
            })
            .collect();
        let at = Pick::Setting(self.setting.clone());
        self.menu = Some(
            Menu::new("Settings", items)
                .searched()
                .starting(|p| *p == at),
        );
    }

    /// What the chosen line of the settings is, for the lines under the list.
    pub fn about_chosen(&self) -> Option<&str> {
        let Pick::Setting(key) = &self.menu.as_ref()?.chosen()?.pick else {
            return None;
        };
        let all = &self.settings.settings;
        all.iter().find(|s| s.key == *key).map(|s| s.about.as_str())
    }

    /// A line of the settings was chosen: changes it, or asks what to.
    pub(super) fn pick_setting(&mut self, key: &str) {
        let Some(s) = self.settings.settings.iter().find(|s| s.key == key) else {
            return self.error(format!(
                "There is no setting {key:?}. /settings lists them."
            ));
        };
        let s = s.clone();
        key.clone_into(&mut self.setting);
        let value = |label: &str, hint: &str, value: &str| {
            Item::new(
                label,
                hint,
                Pick::Value {
                    key: key.to_owned(),
                    value: value.to_owned(),
                },
            )
        };
        match key {
            "model" => {
                self.choosing = Choosing {
                    aim: Aim::Default,
                    ..Choosing::default()
                };
                return self.ask_models();
            }
            "permissions" => {
                let items = Permissions::ALL
                    .map(|p| value(p.label(), p.about(), p.name()))
                    .to_vec();
                let title = "What new sessions run without asking";
                self.menu = Some(
                    Menu::new(title, items)
                        .starting(|p| matches!(p, Pick::Value { value, .. } if *value == s.value)),
                );
                return;
            }
            "trusted" => {
                let list = if s.value.is_empty() { "none" } else { &s.value };
                let path = self.settings.path.clone();
                return self.note(format!(
                    "Trusted folders: {list}. /trust adds this one; take one out in {path}."
                ));
            }
            _ => {}
        }
        if s.kind == SettingKind::Flag {
            let turned = if s.value == "true" { "false" } else { "true" };
            self.change(key, turned, true);
        } else if s.kind == SettingKind::Object {
            let has = if s.value.is_empty() { "none" } else { &s.value };
            let path = &self.settings.path;
            self.note(format!(
                "{key}: {has}. It has several values inside, so edit it in {path}."
            ));
        } else if s.choices.is_empty() {
            self.write(&format!("/settings {key} {}", s.value));
            self.flash("Change it and press Enter; default takes it back.");
        } else {
            let mut items: Vec<_> = s
                .choices
                .iter()
                .map(|c| value(c, if *c == s.value { "now" } else { "" }, c))
                .collect();
            if s.default.is_empty() {
                items.push(value("none", "the default", ""));
            }
            let about = vec![
                s.about.clone(),
                format!("For another value: /settings {key} VALUE"),
            ];
            self.menu = Some(Menu::new(key, items).about(about));
        }
    }

    /// `/settings KEY VALUE`, or the list.
    pub(super) fn name_setting(&mut self, rest: &str) {
        if rest.is_empty() {
            return self.ask(Ask::Settings { show: true });
        }
        let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
        let known = self.settings.settings.iter().find(|s| s.key == key);
        if known.is_some() && !value.trim().is_empty() {
            key.clone_into(&mut self.setting);
            self.change(key, value.trim(), false);
        } else if known.is_some_and(|s| s.kind == SettingKind::Flag) {
            // Naming one shows it; only a key or a click on it turns it.
            key.clone_into(&mut self.setting);
            self.ask(Ask::Settings { show: true });
        } else {
            self.pick_setting(key);
        }
    }
}
