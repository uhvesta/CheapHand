//! Picking the model, and the settings.

use cheaphand_protocol::{
    Command, LONG, Listing, ModelInfo, Permissions, SettingKind, SettingsView,
};
use cheaphand_text::count;

use super::kinds::{KindPick, KindWish, kind_called};
use super::{Ask, Chat};
use crate::menu::{Item, Menu, Pick};
use crate::settings::{CONTEXT, How, Line, MODELS, parts, real, toggled};

/// A model that is being picked.
#[derive(Debug, Clone, Default)]
pub(super) struct Choosing {
    /// The setting that it is for, a kind of chat with an @ in front, or nothing for this session.
    key: String,
    model: String,
    effort: String,
}

/// What the answer to a question for the models is for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Awaits {
    /// To show them.
    #[default]
    List,
    /// To correct the list that was shown from what was known.
    News,
    /// The user wants them asked for anew, and sees them only then.
    Anew,
}

/// What asks for the list anew, in place of a model's name.
const REFRESH: &str = "refresh";
/// It is told how long that takes at most.
const LONGEST: u64 = 90_000;

/// What a model does by itself, where it doesn't say what that is.
const OWN: &str = "own";

/// Whether a word stands for what the model does by itself.
fn is_own(effort: &str) -> bool {
    matches!(effort, "none" | "default" | OWN)
}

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
            self.awaits = Awaits::List;
            self.waits_for_models("Asking which models your account has.");
        } else {
            let list = self.models.clone();
            self.offer_models(list);
            self.awaits = Awaits::News;
        }
        self.send(Command::Models {
            listing: Listing::Twice,
        });
    }

    /// `/model refresh`: shows them once Copilot has said which there are now.
    fn refresh_models(&mut self) {
        self.awaits = Awaits::Anew;
        self.waits_for_models("Asking Copilot which models there are now.");
        self.send(Command::Models {
            listing: Listing::New,
        });
    }

    fn waits_for_models(&mut self, says: &str) {
        self.flash = Some((says.to_owned(), self.now + LONGEST));
    }

    /// The server's answer to that. With `more` it is what was known before, and another one follows.
    pub(super) fn models_are(&mut self, list: Vec<ModelInfo>, failed: &str, more: bool) {
        let shows = self.menu.as_ref().filter(|m| m.has_model()).cloned();
        if more {
            // Without any it only says that they are being asked for.
            if list.is_empty() || self.awaits == Awaits::Anew {
                return;
            }
            self.unflash();
            if self.awaits == Awaits::List || shows.is_some() {
                self.show_models(list, shows.as_ref());
            } else {
                self.models = list;
            }
            self.awaits = Awaits::News;
            return;
        }
        self.unflash();
        match std::mem::take(&mut self.awaits) {
            // It was left, or something was picked by now. A list that can't be had again is no news.
            Awaits::News if !failed.is_empty() => return,
            Awaits::News if shows.is_none() => {
                self.models = list;
                return;
            }
            Awaits::Anew if !failed.is_empty() && !self.models.is_empty() => {
                return self.error(format!(
                    "Which models there are now can't be had: {failed}\n/model has those from before."
                ));
            }
            _ => {}
        }
        if !failed.is_empty() && !self.setting("provider").is_empty() {
            // A provider of one's own has no list, so asking again wouldn't help.
            let items = vec![Item::new(
                "Name one",
                "/model NAME",
                Pick::Say("/model ".into()),
            )];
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
        self.show_models(list, shows.as_ref());
    }

    /// Shows these in place of the list that is there, with the same line chosen.
    fn show_models(&mut self, list: Vec<ModelInfo>, there: Option<&Menu>) {
        self.offer_models(list);
        if let (Some(old), Some(m)) = (there, &mut self.menu) {
            m.like(old);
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
        let key = self.choosing.key.clone();
        let (now, effort) = self.model_for(&key);
        let base = now.strip_suffix(LONG).unwrap_or(&now).to_owned();
        let sizes: Vec<_> = list.iter().map(size_of).collect();
        let wide = sizes.iter().map(String::len).max().unwrap_or(0);
        let mut items = Vec::new();
        let kind = key.strip_prefix('@').and_then(|k| self.kind(k)).cloned();
        if let Some(k) = &kind {
            let own = Pick::Kind(KindPick::Do(KindWish::Set {
                name: k.name.clone(),
                key: "model".to_owned(),
                value: None,
            }));
            let mut item = Item::new("The session's own", "", own);
            "Or the one that it comes with.".clone_into(&mut item.about);
            items.push(item);
        } else if !key.is_empty() {
            let (label, about) = if key == "model" {
                ("Copilot's choice", "Whichever Copilot takes by itself.")
            } else {
                ("The session's own", "The same as in the session it is for.")
            };
            let none = Pick::Value {
                key: key.clone(),
                value: String::new(),
            };
            let mut item = Item::new(label, "", none);
            about.clone_into(&mut item.about);
            items.push(item);
        }
        for (m, size) in list.iter().zip(sizes) {
            let mut i = model_line(m, format!("{size:wide$}"), m.id == base);
            if matches!(key.as_str(), "plan_model" | "judge_model") {
                i.levels.clear();
            }
            if m.id == base {
                i.size = usize::from(now.ends_with(LONG) && !i.sizes.is_empty());
                if !effort.is_empty() {
                    i.level = i.levels.iter().position(|l| *l == effort).unwrap_or(0);
                }
            }
            items.push(i);
        }
        self.models = list;
        let gone = !base.is_empty() && !self.models.iter().any(|m| m.id == base);
        let of_kind = kind.map(|k| format!("Model: {}", kind_called(&k)));
        let title = match key.as_str() {
            "" if self.is_beside() => "Model of this chat",
            "" => "Model of this session",
            "side_model" => "Model of new side chats",
            "plan_model" => "Model for plans",
            "judge_model" => "Model that checks commands",
            _ => "Model of new sessions",
        };
        let title = of_kind.unwrap_or_else(|| title.to_owned());
        let mut menu = Menu::new(title, items);
        if gone {
            let text = format!("{now} isn't among them any more. Pick another to go on.");
            menu.about.push(text);
        }
        if self.has_talk() && key.is_empty() {
            // The runtime sends all of it to the other model, whose cache has none of it.
            menu.about.push(
                "Another model reads the whole conversation anew once, which costs more.".into(),
            );
        }
        let now = Pick::Model(base);
        self.menu = Some(menu.searched().starting(|p| *p == now));
    }

    /// Shows the models to pick that of a kind of chat from.
    pub(super) fn models_for(&mut self, kind: &str) {
        self.choosing = Choosing {
            key: format!("@{kind}"),
            ..Choosing::default()
        };
        self.ask_models();
    }

    /// The models that are known by now.
    pub fn known_models(&self) -> &[ModelInfo] {
        &self.models
    }

    /// The model of this session, or in a setting, and how hard it thinks.
    fn model_for(&self, key: &str) -> (String, String) {
        match key {
            "" => (self.model.clone(), self.effort.clone()),
            key if key.starts_with('@') => {
                let k = self.kind(&key[1..]);
                k.map(|k| (k.model.clone(), k.effort.clone()))
                    .unwrap_or_default()
            }
            "model" => {
                let of = |key| self.setting(key).to_owned();
                (of("model"), of("effort"))
            }
            key => {
                let set = self.setting(key).trim();
                let (model, effort) = set.split_once(' ').unwrap_or((set, ""));
                (model.to_owned(), effort.trim().to_owned())
            }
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
    pub(super) fn chosen_with(&mut self, i: &Item) {
        let level = i.level();
        self.choosing.effort = if let Pick::Model(id) = &i.pick {
            let own = self.models.iter().find(|m| m.id == *id);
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

    pub(super) fn pick_model(&mut self, id: String, long: bool) {
        if self.models.iter().any(|m| m.id == id && m.off) {
            self.choosing = Choosing::default();
            return self.error(format!("{id} is turned off for your account. It can be turned on in your Copilot settings on github.com."));
        }
        self.choosing.model = if long { id + LONG } else { id };
        self.use_model();
    }

    fn offer_efforts(&mut self, m: &ModelInfo) {
        let own = format!("what {} does by itself", m.id);
        let hint = if m.effort.is_empty() {
            own
        } else {
            format!("{}, {own}", m.effort)
        };
        let mut items = vec![Item::new(OWN, hint, Pick::Effort(String::new()))];
        for e in &m.efforts {
            let now = *e == self.effort && m.id == self.model;
            let hint = if now { "in use" } else { "" };
            items.push(Item::new(e, hint, Pick::Effort(e.clone())));
        }
        let now = Pick::Effort(self.effort.clone());
        let title = format!("How hard {} thinks", self.short_name(&m.id));
        self.menu = Some(Menu::new(title, items).starting(|p| *p == now));
    }

    pub(super) fn pick_effort(&mut self, effort: String) {
        self.choosing.effort = effort;
        self.choosing.model.clone_from(&self.model);
        self.use_model();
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

    /// Does what was picked, once all of it is known.
    fn use_model(&mut self) {
        let Choosing {
            key, model, effort, ..
        } = std::mem::take(&mut self.choosing);
        match key.as_str() {
            "" => self.send(Command::Model { id: model, effort }),
            "model" => {
                self.change("effort", &effort, false);
                self.change_setting("model", &model);
            }
            key if key.starts_with('@') => self.kind_gets(&key[1..], &model, &effort),
            key => {
                let both = format!("{model} {effort}");
                self.change_setting(key, both.trim());
            }
        }
    }

    /// The session has another model. The bottom line shows it, so it only says it for a moment;
    /// but where that `waited`, the conversation says from where on it holds.
    pub(super) fn model_is(&mut self, id: String, effort: String, waited: bool) {
        self.lent.retain(|l| l != "model");
        let name = with_effort(&self.short_name(&id), &effort);
        self.model = id;
        self.effort = effort;
        self.choosing = Choosing::default();
        let text = format!("The model is {name} now.");
        if waited {
            self.note(text);
        } else {
            self.flash(text);
        }
    }

    /// `/model NAME EFFORT`, with `long` for more context, each but the name left out at will.
    pub(super) fn name_model(&mut self, rest: &str) {
        self.choosing = Choosing::default();
        let mut words: Vec<_> = rest.split_whitespace().collect();
        if words.is_empty() {
            return self.ask_models();
        }
        if words == [REFRESH] {
            return self.refresh_models();
        }
        let n = words.len();
        words.retain(|w| *w != "long");
        let long = words.len() < n;
        if words.is_empty() || words.len() > 2 {
            return self.error("/model takes a name, an effort, and long for more context. Without any it lists the models. What new sessions begin with is in /settings.");
        }
        words[0].clone_into(&mut self.choosing.model);
        if long && !words[0].ends_with(LONG) {
            self.choosing.model.push_str(LONG);
        }
        if let Some(e) = words.get(1).filter(|e| !is_own(e)) {
            (*e).clone_into(&mut self.choosing.effort);
        }
        self.use_model();
    }

    /// `/effort LEVEL`.
    pub(super) fn name_effort(&mut self, rest: &str) {
        self.choosing = Choosing::default();
        self.choosing.model.clone_from(&self.model);
        if !rest.is_empty() {
            if !is_own(rest) {
                rest.clone_into(&mut self.choosing.effort);
            }
            return self.use_model();
        }
        let m = self.model_now();
        if m.efforts.is_empty() {
            return self.note(format!("{} has no levels of effort.", m.id));
        }
        self.offer_efforts(&m);
    }

    /// The model of this session, with what is known of it.
    fn model_now(&self) -> ModelInfo {
        let base = self.model.strip_suffix(LONG).unwrap_or(&self.model);
        let known = self.models.iter().find(|m| m.id == base).cloned();
        known.unwrap_or_else(|| ModelInfo {
            id: self.model.clone(),
            efforts: ["low", "medium", "high"].map(str::to_owned).to_vec(),
            ..ModelInfo::default()
        })
    }

    /// How hard the model of this session can be made to think.
    pub(super) fn efforts(&self) -> Vec<String> {
        let own = [OWN.to_owned()].into_iter();
        own.chain(self.model_now().efforts).collect()
    }

    // ------------------------------------------------------------ settings

    /// Asks the server to change a setting. With `show` the list comes back afterwards.
    fn change(&mut self, key: &str, value: &str, show: bool) {
        let (key, value) = real(self, key, value);
        self.ask(Ask::Set { key, value, show });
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

    /// The settings, each once, with the ones that people change first.
    fn setting_lines(&self) -> Vec<(&'static str, Line)> {
        let mut out: Vec<(&'static str, Line)> = Vec::new();
        for p in parts(self, &self.settings.settings) {
            for l in p.lines {
                if !out.iter().any(|o| o.1.key == l.key) {
                    out.push((p.name, l));
                }
            }
        }
        out
    }

    pub(super) fn offer_settings(&mut self) {
        if self.has_page {
            return;
        }
        let items = self.setting_lines().into_iter().map(|(group, l)| {
            let mut i = Item::new(&l.name, l.shown(), Pick::Setting(l.key.clone()));
            i.group = group;
            i.plain = !l.set;
            i.about = format!("{} In the file: {}.", l.about, l.key)
                .trim()
                .to_owned();
            i.also = l.key;
            i
        });
        let mut items: Vec<_> = items.collect();
        let mut kinds = Item::new(
            "Prompt, tools and model of each",
            "/kinds",
            Pick::Command("kinds".into()),
        );
        kinds.group = "Kinds of chats";
        "Sessions, side and intent chats, @ask in a review, and your own."
            .clone_into(&mut kinds.about);
        // They stand where they do on the page: after what people change first.
        let few = parts(self, &self.settings.settings);
        let few = few.iter().filter(|p| !p.more).map(|p| p.lines.len()).sum();
        items.insert(items.len().min(few), kinds);
        let at = Pick::Setting(self.setting.clone());
        let menu = Menu::new("Settings", items).searched();
        self.menu = Some(menu.starting(|p| *p == at));
    }

    /// What the server says of the settings after one was changed in their list.
    pub(super) fn setting_changed(&mut self) {
        let lines = self.setting_lines();
        let some = |l: &&(&str, Line)| l.1.key == self.setting && matches!(l.1.how, How::Some(_));
        // Of one that takes several more may follow.
        match lines.iter().find(some) {
            Some((_, l)) if !self.has_page => {
                let key = l.key.clone();
                self.pick_setting(&key);
            }
            _ => self.offer_settings(),
        }
    }

    /// What the chosen line of the list does, for the lines under it.
    pub fn about_chosen(&self) -> Option<&str> {
        let about = &self.menu.as_ref()?.chosen()?.about;
        Some(about.as_str()).filter(|a| !a.is_empty())
    }

    /// A line of the settings was chosen: changes it, or asks what to.
    pub(super) fn pick_setting(&mut self, key: &str) {
        let Some((_, l)) = self.setting_lines().into_iter().find(|l| l.1.key == key) else {
            return self.error(format!(
                "There is no setting {key:?}. /settings lists them."
            ));
        };
        key.clone_into(&mut self.setting);
        let value = |label: &str, hint: &str, value: String| {
            let key = key.to_owned();
            Item::new(label, hint, Pick::Value { key, value })
        };
        let mut menu = match l.how {
            How::Flag(on) => return self.change(key, if on { "false" } else { "true" }, true),
            How::Pick(all) => {
                let mode = |v: &str| v.parse().map_or("", Permissions::about);
                let items = all.iter().map(|(v, says)| {
                    let hint = if key == "permissions" { mode(v) } else { "" };
                    value(says, hint, v.clone())
                });
                let mut items: Vec<_> = items.collect();
                if matches!(key, "compact_at" | "paste_pill") {
                    let own = Pick::Write(key.to_owned());
                    items.push(Item::new("Something else", "to write", own));
                }
                Menu::new(l.name, items)
                    .starting(|p| matches!(p, Pick::Value { value, .. } if *value == l.value))
            }
            How::Some(all) => {
                let has: Vec<_> = l.value.split(',').map(str::trim).collect();
                let items = all.iter().map(|(v, says)| {
                    let on = has.contains(&v.as_str());
                    value(says, if on { "On" } else { "Off" }, toggled(&l.value, v))
                });
                Menu::new(l.name, items.collect())
            }
            How::Open if MODELS.contains(&key) => {
                self.choosing = Choosing {
                    key: key.to_owned(),
                    ..Choosing::default()
                };
                return self.ask_models();
            }
            How::Open => {
                return self.command(match key {
                    "machines" => "machine",
                    "skills_off" => "skills",
                    "mcp_off" => "mcp",
                    "use_config" => "use-config",
                    _ => "plugins",
                });
            }
            How::File => {
                let has = if l.value.is_empty() { "none" } else { &l.value };
                let path = &self.settings.path;
                let how = if key == "trusted" {
                    "/trust adds this folder; take one out in"
                } else {
                    "It has several values inside, so it is changed in"
                };
                return self.note(format!("{}: {has}. {how} {path}.", l.name));
            }
            How::Write => Menu::writing(l.name, key, &l.value),
        };
        if !l.about.is_empty() {
            menu.about = vec![l.about];
        }
        self.menu = Some(menu);
    }

    /// Writes a setting that also has a few values to pick from.
    pub(super) fn write_setting(&mut self, key: &str) {
        let Some((_, l)) = self.setting_lines().into_iter().find(|l| l.1.key == key) else {
            return;
        };
        let mut menu = Menu::writing(l.name, key, &l.value);
        let known = self.settings.settings.iter().find(|s| s.key == key);
        menu.about = known.map(|s| s.about.clone()).into_iter().collect();
        self.menu = Some(menu);
    }

    /// `/settings KEY VALUE`, or the list.
    pub(super) fn name_setting(&mut self, rest: &str) {
        if rest.is_empty() {
            return self.ask(Ask::Settings { show: true });
        }
        let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
        let known = self.settings.settings.iter().find(|s| s.key == key);
        let flag = known.is_some_and(|s| s.kind == SettingKind::Flag);
        let value = match value.trim() {
            "on" if flag => "true",
            "off" if flag => "false",
            v => v,
        };
        if (known.is_some() || key == CONTEXT) && !value.is_empty() {
            key.clone_into(&mut self.setting);
            self.change(key, value, false);
        } else if flag {
            // Naming one shows it; only a key or a click on it turns it.
            key.clone_into(&mut self.setting);
            self.ask(Ask::Settings { show: true });
        } else if known.is_some() || key == CONTEXT || !self.seek_setting(rest) {
            self.pick_setting(key);
        }
    }

    /// Shows the settings that have these words in them. `false` where there is none.
    fn seek_setting(&mut self, words: &str) -> bool {
        self.setting.clear();
        self.offer_settings();
        let Some(m) = &mut self.menu else {
            return false;
        };
        for c in words.chars() {
            m.seek(Some(c));
        }
        let some = !m.shown().is_empty();
        if !some {
            self.menu = None;
        }
        some
    }
}

/// The two sizes of context that a model has a choice of. Two that read the same are none.
pub(crate) fn sizes_of(m: &ModelInfo) -> Option<[String; 2]> {
    let both = [count(m.context), count(m.long)];
    (m.context > 0 && m.long > m.context && both[0] != both[1]).then_some(both)
}

/// What a model holds, and where it can hold more, both.
fn size_of(m: &ModelInfo) -> String {
    match sizes_of(m) {
        Some(both) => both.join(" or "),
        None if m.context == 0 => String::new(),
        None => count(m.context),
    }
}

/// What more context costs.
fn cost_of_more(m: &ModelInfo, more: &str) -> String {
    match (m.long_in.as_str(), m.long_out.as_str()) {
        ("", _) | (_, "") => format!("With {more} it costs more."),
        ("1x", "1x") => format!("With {more} it costs the same."),
        (i, o) if i == o => format!("With {more} it costs {i} as much."),
        (i, o) => format!("With {more}, input costs {i} and output {o}."),
    }
}

fn model_line(m: &ModelInfo, size: String, is: bool) -> Item {
    let mut facts = vec![size, m.cost.clone()];
    if is {
        facts.push("in use".to_owned());
    }
    if m.off {
        facts.push("off in your Copilot settings".to_owned());
    }
    facts.retain(|f| !f.is_empty());
    let label = if m.name.is_empty() { &m.id } else { &m.name };
    let mut item = Item::new(
        label,
        facts.join("  ").trim_end(),
        Pick::Model(m.id.clone()),
    );
    if !m.name.is_empty() {
        item.also.clone_from(&m.id);
    }
    if m.off {
        return item;
    }
    if !m.efforts.is_empty() {
        item.levels = levels_of(m);
        item.level = item.levels.iter().position(|l| *l == m.effort).unwrap_or(0);
    }
    if let Some(both) = sizes_of(m) {
        item.about = cost_of_more(m, &both[1]);
        item.sizes = both.into();
    }
    item
}
