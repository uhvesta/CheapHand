//! Picking the model, and the settings.

use cheaphand_protocol::{Command, LONG, ModelInfo, SettingKind};
use cheaphand_text::count;

use super::{Ask, Chat};
use crate::menu::{Item, Menu, Pick};

/// What a model that is being picked is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Aim {
    /// This session. The last list asks whether it is for new ones too.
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
}

fn with_effort(id: &str, effort: &str) -> String {
    if effort.is_empty() {
        id.to_owned()
    } else {
        format!("{id} with {effort} effort")
    }
}

impl Chat {
    // ------------------------------------------------------------ models

    pub(super) fn offer_models(&mut self, list: Vec<ModelInfo>) {
        if list.is_empty() {
            return self.note("Your account offers no models.");
        }
        let default = self.setting("model").to_owned();
        let items = list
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
            .map(|m| {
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
                Item::new(label, facts.join("  "), Pick::Model(m.id.clone()))
            })
            .collect();
        self.models = list;
        let now = Pick::Model(self.model.clone());
        self.menu = Some(
            Menu::new("Models", items)
                .searched()
                .starting(|p| *p == now),
        );
    }

    pub(super) fn pick_model(&mut self, id: String) {
        let name = id.strip_suffix(LONG).unwrap_or(&id);
        let m = self.models.iter().find(|m| m.id == name).cloned();
        let m = m.map(|m| ModelInfo {
            id: id.clone(),
            ..m
        });
        self.choosing.model = id;
        match m {
            Some(m) if m.off => {
                self.choosing = Choosing::default();
                self.error(format!("{} is turned off for your account. It can be turned on in your Copilot settings on github.com.", m.id));
            }
            Some(m) if !m.efforts.is_empty() => self.offer_efforts(&m),
            _ => self.pick_effort(String::new()),
        }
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
        self.menu = Some(Menu::new(format!("How hard {} thinks", m.id), items));
    }

    pub(super) fn pick_effort(&mut self, effort: String) {
        self.choosing.effort = effort;
        if self.choosing.aim != Aim::Session {
            return self.use_model();
        }
        let kept = match self.setting("model") {
            "" => "Copilot's own choice",
            m => m,
        };
        let items = vec![
            Item::new(
                "This session",
                format!("new sessions keep {kept}"),
                Pick::Scope(false),
            ),
            Item::new(
                "New sessions too",
                "makes it the default in the settings",
                Pick::Scope(true),
            ),
        ];
        let title = with_effort(&self.choosing.model, &self.choosing.effort);
        self.menu = Some(Menu::new(format!("Use {title} for"), items));
    }

    pub(super) fn pick_scope(&mut self, both: bool) {
        self.choosing.aim = if both { Aim::Both } else { Aim::Session };
        self.use_model();
    }

    /// Does what was picked, once all of it is known.
    fn use_model(&mut self) {
        let Choosing { aim, model, effort } = self.choosing.clone();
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
            self.note(format!(
                "The model is now {name}, here and in new sessions."
            ));
        } else {
            self.note(format!("The model is now {name}, in this session."));
        }
    }

    /// `/model NAME EFFORT default`, each but the name left out at will.
    pub(super) fn name_model(&mut self, rest: &str) {
        self.choosing = Choosing::default();
        let mut words: Vec<_> = rest.split_whitespace().collect();
        if words.is_empty() {
            return self.send(Command::Models);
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
                return self.send(Command::Models);
            }
            "permissions" => {
                let items = cheaphand_protocol::Permissions::ALL
                    .map(|p| value(p.name(), p.about(), p.name()))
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
