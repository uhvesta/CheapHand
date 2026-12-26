//! What each kind of chat goes by: its model, its tools and its prompt, to see and to change.

use cheaphand_protocol::{KindView, KindsView};
use cheaphand_text::{count, plural, tilde};

use super::{Ask, Chat, Effect};
use crate::menu::{Item, Menu, Pick};

/// What is to be done to the kinds of chats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindWish {
    See,
    Set {
        name: String,
        key: String,
        /// Without one the user's word on it is taken back.
        value: Option<String>,
    },
    Add {
        name: String,
        of: String,
        models: String,
    },
    Remove(String),
}

/// A step in the lists for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KindPick {
    All,
    One(String),
    /// Changes this about it, or asks what to.
    Key(String, &'static str),
    /// Everything that the model is told.
    Sent(String),
    /// It has these tools from now on, and the list stays, at this line.
    Tools {
        name: String,
        tools: String,
        at: usize,
    },
    Do(KindWish),
}

/// What makes up its tokens, the most of it first: what comes with it, and what of the user's goes
/// along.
pub fn kind_sizes(k: &KindView) -> String {
    let tool = |n: &str| n.starts_with("the tool ");
    let (tools, rest): (Vec<_>, Vec<_>) = k.sizes.iter().partition(|(n, _)| tool(n));
    let mut parts: Vec<(&str, u64)> = rest.iter().map(|(n, s)| (n.as_str(), *s)).collect();
    parts.push(("tools", tools.iter().map(|t| t.1).sum()));
    if let Some(prompt) = parts.first_mut() {
        prompt.0 = "prompt";
    }
    parts.retain(|p| p.1 > 0);
    parts.sort_by_key(|p| std::cmp::Reverse(p.1));
    let parts = parts.iter().map(|(n, s)| format!("{n} ~{}", count(*s)));
    parts.collect::<Vec<_>>().join(", ")
}

/// What people call a kind of chat.
pub fn kind_called(k: &KindView) -> String {
    let what = match k.kind.as_str() {
        "full" => "Sessions".to_owned(),
        "side" => "Side chats".to_owned(),
        "intent" => "Intent chats".to_owned(),
        name => format!("@{name}"),
    };
    match &k.models[..] {
        _ if k.leads() => what,
        [one] if one == "small" => format!("{what} with small models"),
        all => format!("{what} with {}", all.join(", ")),
    }
}

/// How many tools it is told of. That it takes what servers and the user add is none by itself.
pub fn kind_tools(k: &KindView) -> String {
    let named = k.tools.iter().filter(|t| *t != "custom" && *t != "mcp");
    let told = k.sizes.iter().filter(|s| s.0.starts_with("the tool "));
    plural(named.count().max(told.count()), "tool")
}

/// Where it is there to be picked, in a word or two.
pub fn kind_where(k: &KindView) -> &'static str {
    match k.offered.as_str() {
        "review" => "in reviews",
        "both" => "in reviews and as a chat",
        _ => "as a chat",
    }
}

impl Chat {
    /// Asks for the kinds of chats, or changes one. `show` is the one to show then, or with an empty
    /// name the list.
    pub fn with_kinds(&mut self, wish: KindWish, show: Option<&str>) {
        self.ask(Ask::Kinds {
            cwd: self.cwd.clone(),
            wish,
            show: show.map(str::to_owned),
        });
    }

    pub fn set_kind(&mut self, name: &str, key: &str, value: Option<&str>, show: Option<&str>) {
        let wish = KindWish::Set {
            name: name.to_owned(),
            key: key.to_owned(),
            value: value.map(str::to_owned),
        };
        self.with_kinds(wish, show);
    }

    pub fn kind(&self, name: &str) -> Option<&KindView> {
        self.kinds.kinds.iter().find(|k| k.name == name)
    }

    pub(super) fn kinds_are(&mut self, now: KindsView, show: Option<&str>) {
        // What can be written with an @ may be another list now.
        for k in &now.kinds {
            let known = self.kind(&k.name).is_some();
            if !known && !self.kinds.kinds.is_empty() {
                let cwd = self.cwd.clone();
                self.ask(Ask::Folder { cwd, says: None });
                break;
            }
        }
        let gone = show.is_some_and(|name| self.kind(name).is_some());
        self.kinds = now;
        if self.has_page {
            let show = show.map(|name| Effect::KindPrompt(name.to_owned()));
            return self.effects.extend(show);
        }
        let tool = std::mem::take(&mut self.kind_tool);
        match show {
            None => {}
            Some(name) if tool.is_some() && self.kind(name).is_some() => {
                self.offer_kind_key(name, "tools");
                if let (Some(m), Some(at)) = (&mut self.menu, tool) {
                    m.at = at;
                }
            }
            Some(name) if self.kind(name).is_some() => self.offer_kind(name),
            // The one that was there is gone, or there never was one.
            Some(name) if name.is_empty() || gone => self.offer_kinds(),
            Some(name) => self.error(format!(
                "There is no kind of chat called {name}. /kinds lists them."
            )),
        }
    }

    /// The model that new ones begin with, in words.
    pub fn kind_model(&self, k: &KindView) -> String {
        let of = |k: &KindView| match (k.model.as_str(), k.effort.as_str()) {
            ("", "") => String::new(),
            ("", e) => format!("the session's model, {e}"),
            (m, "") => self.short_name(m),
            (m, e) => format!("{}, {e}", self.short_name(m)),
        };
        match of(k) {
            m if !m.is_empty() => m,
            _ if k.kind == "full" => "as you pick it".to_owned(),
            _ => "the session's model".to_owned(),
        }
    }

    pub(super) fn offer_kinds(&mut self) {
        let line = |k: &KindView| {
            let hint = if k.wrong.is_empty() {
                let mut all = vec![self.kind_model(k), kind_tools(k)];
                all.push(format!("~{} tokens", count(k.tokens())));
                if !matches!(k.kind.as_str(), "full" | "side" | "intent") {
                    all.push(kind_where(k).to_owned());
                }
                if k.given && !k.own.is_empty() {
                    all.push("changed".to_owned());
                }
                all.join("  ")
            } else {
                "can't be used".to_owned()
            };
            Item::new(
                kind_called(k),
                hint,
                Pick::Kind(KindPick::One(k.name.clone())),
            )
        };
        let mut items: Vec<_> = self.kinds.kinds.iter().map(line).collect();
        items.push(Item::new(
            "Add one of your own",
            "/kinds add NAME",
            Pick::Say("/kinds add ".to_owned()),
        ));
        let about = "Each has its own model, tools and prompt. They count for new chats. In a comment on a change, a name with @ in front asks that kind.";
        let at = Pick::Kind(KindPick::One(self.kind_at.clone()));
        self.menu = Some(
            Menu::new("Kinds of chats", items)
                .about(vec![about.to_owned()])
                .starting(|p| *p == at),
        );
    }

    pub(super) fn offer_kind(&mut self, name: &str) {
        let Some(k) = self.kind(name).cloned() else {
            return self.offer_kinds();
        };
        name.clone_into(&mut self.kind_at);
        let own = |key: &str, hint: String| match k.says(key) {
            true if k.given => format!("{hint}  (changed)"),
            _ => hint,
        };
        let key = |label: &str, key: &'static str, hint: String| {
            Item::new(
                label,
                own(key, hint),
                Pick::Kind(KindPick::Key(k.name.clone(), key)),
            )
        };
        let mut items = Vec::new();
        if k.wrong.is_empty() {
            if k.kind != "full" {
                items.push(key("Model", "model", self.kind_model(&k)));
            }
            items.push(key("Tools", "tools", k.tools.join(", ")));
            let words = k.sizes.first().map_or(0, |s| s.1);
            items.push(key("Prompt", "prompt", format!("~{} tokens", count(words))));
            if !k.given && k.leads() {
                items.push(key("Where it is offered", "offered", kind_where(&k).into()));
            }
            if !k.leads() {
                items.push(key("For these models", "models", k.models.join(", ")));
            }
            items.push(Item::new(
                "See all that is sent",
                format!("~{} tokens with every request", count(k.tokens())),
                Pick::Kind(KindPick::Sent(k.name.clone())),
            ));
            if k.leads() {
                items.push(Item::new(
                    "Have it differ for some models",
                    format!("/kinds {} for MODEL*", k.name),
                    Pick::Say(format!("/kinds {} for ", k.name)),
                ));
            }
        }
        let remove = Pick::Kind(KindPick::Do(KindWish::Remove(k.name.clone())));
        if !k.given {
            items.push(Item::new("Delete it", "", remove));
        } else if !k.own.is_empty() || !k.wrong.is_empty() {
            items.push(Item::new("Back to how it comes", "", remove));
        }
        items.push(Item::new("All kinds", "", Pick::Kind(KindPick::All)));
        let mut about = vec![k.description.clone()];
        if !k.wrong.is_empty() {
            about.push(k.wrong.clone());
        }
        if !k.path.is_empty() {
            about.push(format!("Its file is {}", tilde(&k.path, &self.home)));
        }
        if k.wrong.is_empty() {
            let mut sizes = format!("Tokens: {}", kind_sizes(&k));
            let servers = |t: &cheaphand_protocol::ToolView| t.name.ends_with("/*");
            if k.tools.iter().any(|t| t == "mcp") && self.kinds.tools.iter().any(servers) {
                sizes.push_str(". The tools of your MCP servers come on top");
            }
            about.push(sizes);
        }
        about.retain(|a| !a.is_empty());
        self.menu = Some(Menu::new(kind_called(&k), items).about(about));
    }

    pub(super) fn pick_kind(&mut self, pick: KindPick) {
        match pick {
            KindPick::All => self.offer_kinds(),
            KindPick::One(name) => self.offer_kind(&name),
            KindPick::Key(name, key) => self.offer_kind_key(&name, key),
            KindPick::Sent(name) => {
                let Some(k) = self.kind(&name).cloned() else {
                    return;
                };
                let sizes = k.sizes.iter().map(|(n, s)| format!("{n} ~{}", count(*s)));
                let sizes = sizes.collect::<Vec<_>>().join(", ");
                self.note(format!(
                    "What {} are told, but for the runtime's own part. In tokens: {sizes}.\n\n{}",
                    kind_called(&k),
                    k.sent.trim()
                ));
            }
            KindPick::Tools { name, tools, at } => {
                self.kind_tool = Some(at);
                self.set_kind(&name, "tools", Some(&tools), Some(&name));
            }
            KindPick::Do(wish) => {
                let show = match &wish {
                    KindWish::Set { name, .. } | KindWish::Add { name, .. } => name.clone(),
                    KindWish::Remove(name) => name.clone(),
                    KindWish::See => String::new(),
                };
                self.with_kinds(wish, Some(&show));
            }
        }
    }

    fn offer_kind_key(&mut self, name: &str, key: &'static str) {
        let Some(k) = self.kind(name).cloned() else {
            return;
        };
        let set = |value: Option<String>| {
            Pick::Kind(KindPick::Do(KindWish::Set {
                name: k.name.clone(),
                key: key.to_owned(),
                value,
            }))
        };
        let title = kind_called(&k);
        match key {
            "model" => self.models_for(name),
            "tools" => {
                let has = |t: &str| k.tools.iter().any(|o| o == t);
                let known = self.kinds.tools.iter();
                let known = known.map(|t| (t.name.clone(), t.about.clone()));
                let mut all: Vec<_> = known.collect();
                for t in &k.tools {
                    if !all.iter().any(|a| a.0 == *t) {
                        all.push((t.clone(), "a tool by name".to_owned()));
                    }
                }
                let one = |(at, (t, about)): (usize, (String, String))| {
                    let mut now = k.tools.clone();
                    let mark = if has(&t) { "✓" } else { " " };
                    match has(&t) {
                        true => now.retain(|o| *o != t),
                        false => now.push(t.clone()),
                    }
                    let pick = Pick::Kind(KindPick::Tools {
                        name: k.name.clone(),
                        tools: now.join(", "),
                        at,
                    });
                    Item::new(format!("{mark} {t}"), about, pick)
                };
                let mut items: Vec<_> = all.into_iter().enumerate().map(one).collect();
                items.push(Item::new(
                    "Done",
                    "",
                    Pick::Kind(KindPick::One(name.to_owned())),
                ));
                let about = format!(
                    "Others by name: /kinds {name} tools {}, SERVER/TOOL",
                    k.tools.join(", ")
                );
                self.menu = Some(Menu::new(format!("Tools: {title}"), items).about(vec![about]));
            }
            "prompt" => self.effects.push(Effect::KindPrompt(name.to_owned())),
            "offered" => {
                let items = [
                    ("In reviews", "review"),
                    ("As a chat", "chat"),
                    ("In both", "both"),
                ]
                .map(|(label, v)| Item::new(label, "", set(Some(v.to_owned()))));
                self.menu = Some(Menu::new(title, items.to_vec()));
            }
            _ => {
                let now = if key == "models" {
                    k.models.join(", ")
                } else {
                    String::new()
                };
                self.write(&format!("/kinds {name} {key} {now}"));
            }
        }
    }

    /// `/kinds`, `/kinds NAME`, `/kinds NAME KEY VALUE`, `/kinds NAME for MODELS`, `/kinds add NAME
    /// of KIND` and `/kinds remove NAME`.
    pub(super) fn name_kind(&mut self, rest: &str) {
        let (first, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let first = first.trim_start_matches('@');
        let first = if first == "main" { "full" } else { first };
        let more = more.trim();
        let (key, value) = more.split_once(char::is_whitespace).unwrap_or((more, ""));
        let value = value.trim();
        let (wish, show) = match (first, key) {
            ("add", "") | ("remove", "") => {
                return self.flash("Name one, as in /kinds add security of ask.");
            }
            ("add", name) => {
                let name = name.trim_start_matches('@').to_owned();
                let of = value.strip_prefix("of ").unwrap_or(value);
                let wish = KindWish::Add {
                    name: name.clone(),
                    of: of.trim().trim_start_matches('@').to_owned(),
                    models: String::new(),
                };
                (wish, name)
            }
            ("remove", name) => (KindWish::Remove(name.to_owned()), String::new()),
            (name, "") => (KindWish::See, name.to_owned()),
            (name, "prompt") if value.is_empty() && self.kind(name).is_none() => {
                (KindWish::See, name.to_owned())
            }
            (name, "prompt") if value.is_empty() => {
                self.effects.push(Effect::KindPrompt(name.to_owned()));
                return;
            }
            (name, "tools") if value.is_empty() => {
                self.kind_tool = Some(0);
                (KindWish::See, name.to_owned())
            }
            (name, "model") if value.is_empty() && self.kind(name).is_some() => {
                return self.models_for(name);
            }
            (_, _) if value.is_empty() => {
                return self.flash(format!("Say what {key} is to be, or default."));
            }
            (of, "for") => {
                let plain = value.split([',', ' ', '*', '/', ':', '.', '-']);
                let plain: Vec<_> = plain.filter(|p| !p.is_empty()).take(3).collect();
                let name = format!("{of}-{}", plain.join("-").to_lowercase());
                let wish = KindWish::Add {
                    name: name.clone(),
                    of: of.to_owned(),
                    models: value.to_owned(),
                };
                (wish, name)
            }
            (name, key) => {
                let wish = KindWish::Set {
                    name: name.to_owned(),
                    key: key.to_owned(),
                    value: Some(value.to_owned()).filter(|v| v != "default"),
                };
                (wish, name.to_owned())
            }
        };
        self.with_kinds(wish, Some(&show));
    }

    /// The model that was picked for a kind of chat.
    pub(super) fn kind_gets(&mut self, name: &str, model: &str, effort: &str) {
        let some = |v: &str| Some(v.to_owned()).filter(|v| !v.is_empty());
        // The effort first: once the model is there, all of it shows.
        for (key, value) in [("effort", some(effort)), ("model", some(model))] {
            let show = (key == "model").then_some(name);
            self.set_kind(name, key, value.as_deref(), show);
        }
    }
}
