//! Profiles: how a chat treats its model. Each is a Markdown file whose text is the system prompt
//! and whose front matter names the tools, who looks after the context and the models it is for.
//!
//! There is one for each kind of chat: a session, a chat beside it, one that works out an intent, one
//! that answers questions, and those that the user adds. A profile with `models` is what its kind
//! goes by with those. A file of the user's can add one, take the place of another, or say only what
//! is different in it.
//!
//! The model that a chat starts with picks among those of its kind, and the chat keeps it, so that a
//! switch of models doesn't change what the conversation rests on.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::core::tier_of;
use crate::glob::fits;
use crate::json::Json;
use crate::prompt::names_context;
use crate::skills::{names_in, split_front};
use crate::text::one_line;

/// The profile of sessions from before there were any. It also names the kind of chat that a session
/// is.
pub const FIRST: &str = "full";
/// What users call that kind.
const MAIN: &str = "main";
/// Stands for every model that is small, in a profile's `models`.
const SMALL: &str = "small";

const BUILT_IN: [(&str, &str); 5] = [
    ("lean", include_str!("../profiles/lean.md")),
    ("full", include_str!("../profiles/full.md")),
    ("side", include_str!("../profiles/side.md")),
    ("intent", include_str!("../profiles/intent.md")),
    ("ask", include_str!("../profiles/ask.md")),
];

/// How many profiles may start from one another in a row.
const DEEP: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub description: String,
    /// The models it is picked for: patterns, or `small`.
    pub models: Vec<String>,
    /// cheaphand's own tools and the runtime's by name, `custom` and `mcp` for all of those, and
    /// `SERVER/*` or `SERVER/TOOL`.
    pub tools: Vec<String>,
    /// The model may edit its context, which is written to a file before each command.
    pub edited: bool,
    /// Each command's result ends with the time, the size of the context and the model calls.
    pub meter: bool,
    /// The system prompt, with `{context}` and `{tools}` still in it.
    pub prompt: String,
    /// The kind of chat that it is for: the name of another one, or its own.
    pub kind: String,
    /// The one that it only changes, or nothing for one that stands by itself.
    pub of: String,
    /// The model that a new chat of this kind begins with, and how hard it thinks.
    pub model: String,
    pub effort: String,
    /// What it isn't told of.
    pub without: Vec<Told>,
    /// Whether all tools of MCP servers are told with every request, where it says so itself.
    pub mcp_listed: Option<bool>,
    /// Where one can start a chat of this kind.
    pub offered: Offered,
    /// Which of the places it is from decides, the first being the user's own.
    pub(crate) place: usize,
    /// Where it is from; nowhere for one that is built in.
    pub path: Option<PathBuf>,
    /// The whole file, to copy.
    pub source: String,
}

/// What a system prompt goes on with after the text of its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Told {
    /// The list of skills.
    Skills,
    /// What `AGENTS.md` and the like say.
    Instructions,
}

/// Where a kind of chat is there to be picked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Offered {
    /// Beside a session.
    Chat,
    /// For a comment on a change, to answer it.
    Review,
    #[default]
    Both,
}

impl Offered {
    pub fn in_chats(self) -> bool {
        self != Self::Review
    }

    pub fn in_reviews(self) -> bool {
        self != Self::Chat
    }
}

/// A profile or a tool whose file can't be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{}: {why}", path.display())]
pub struct Broken {
    pub name: String,
    pub path: PathBuf,
    pub why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    of: Option<String>,
    description: Option<String>,
    models: Option<Words>,
    tools: Option<Words>,
    context: Option<Context>,
    meter: Option<bool>,
    model: Option<String>,
    effort: Option<String>,
    without: Option<Tolds>,
    mcp_listed: Option<bool>,
    offered: Option<Offered>,
}

/// A profile as its file has it.
#[derive(Debug, Clone)]
pub struct Draft {
    pub name: String,
    head: Head,
    /// Empty where the file leaves it out.
    prompt: String,
    path: Option<PathBuf>,
    source: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum Tolds {
    One(Told),
    List(Vec<Told>),
}

impl Tolds {
    fn list(&self) -> Vec<Told> {
        match self {
            Self::One(t) => vec![*t],
            Self::List(l) => l.clone(),
        }
    }
}

/// One text with commas, or a list.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum Words {
    One(String),
    List(Vec<String>),
}

impl Words {
    fn list(&self) -> Vec<String> {
        let list = match self {
            Self::One(t) => t.split(',').map(str::to_owned).collect(),
            Self::List(l) => l.clone(),
        };
        list.iter()
            .map(|w| w.trim().to_owned())
            .filter(|w| !w.is_empty())
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Context {
    Kept,
    Edited,
}

impl Draft {
    fn read(name: &str, text: &str, path: Option<PathBuf>) -> Result<Self, String> {
        let (front, prompt) = split_front(text).ok_or(
            "it has to begin with --- and lines such as \"tools: bash, edit\", closed by another ---",
        )?;
        let mut head: Head = if front.text().trim().is_empty() {
            Head::default()
        } else {
            serde_yaml_ng::from_str(front.text()).map_err(|e| e.to_string())?
        };
        if head.of.as_deref() == Some(MAIN) {
            head.of = Some(FIRST.to_owned());
        }
        Ok(Self {
            name: name.to_owned(),
            head,
            prompt,
            path,
            source: text.to_owned(),
        })
    }

    /// The one that it only changes.
    fn base(&self) -> Option<&str> {
        let part = self.head.tools.is_none() || self.prompt.is_empty();
        let named = self.head.of.as_deref();
        named.or(part.then_some(self.name.as_str()))
    }

    /// The whole of it, with what `base` has where it says nothing itself. `place` is its own.
    fn over(&self, base: Option<Profile>, place: usize) -> Result<Profile, String> {
        let h = &self.head;
        let again = base.as_ref().is_some_and(|b| b.name == self.name);
        let b = base.unwrap_or_default();
        let edited = h.context.map_or(b.edited, |c| c == Context::Edited);
        let or = |own: &Option<String>, b: &String| own.clone().unwrap_or_else(|| b.clone());
        let prompt = Some(&self.prompt)
            .filter(|p| !p.is_empty())
            .unwrap_or(&b.prompt);
        if edited != names_context(prompt) {
            return Err(if edited {
                "with \"context: edited\" the prompt has to tell the model of its file, as $CHEAPHAND_CONTEXT"
            } else {
                "the prompt speaks of the file with its context, which there is only with \"context: edited\""
            }
            .to_owned());
        }
        let models = h.models.as_ref().map(Words::list);
        let kind = if again || (!b.kind.is_empty() && models.is_some()) {
            b.kind.clone()
        } else if models.is_some() {
            FIRST.to_owned()
        } else {
            self.name.clone()
        };
        if models.is_some() && again && kind == self.name && kind != FIRST {
            return Err(format!(
                "it is for every model. For some of them write another file, with \"of: {kind}\" and \"models\""
            ));
        }
        Ok(Profile {
            name: self.name.clone(),
            description: match &h.description {
                Some(d) => one_line(d),
                None => b.description.clone(),
            },
            // One that is only changed stays where it was among the others.
            place: if again && models.is_none() {
                b.place
            } else {
                place
            },
            models: match models {
                Some(m) => m,
                None if again => b.models.clone(),
                None => Vec::new(),
            },
            tools: h.tools.as_ref().map_or(b.tools, Words::list),
            meter: h.meter.unwrap_or(match h.context {
                None if !b.name.is_empty() => b.meter,
                _ => edited,
            }),
            edited,
            prompt: prompt.clone(),
            kind,
            of: self.base().unwrap_or_default().to_owned(),
            model: or(&h.model, &b.model).trim().to_owned(),
            effort: or(&h.effort, &b.effort).trim().to_owned(),
            without: h.without.as_ref().map_or(b.without, Tolds::list),
            mcp_listed: h.mcp_listed.or(b.mcp_listed),
            offered: h.offered.unwrap_or(b.offered),
            path: self.path.clone(),
            source: self.source.clone(),
        })
    }
}

impl Profile {
    /// Whether it is the one that its kind of chat goes by with any model that has none of its own.
    pub fn leads(&self) -> bool {
        self.kind == self.name
    }

    /// Whether it is what sessions go by.
    pub fn is_main(&self) -> bool {
        self.kind == FIRST
    }

    pub fn tells(&self, what: Told) -> bool {
        !self.without.contains(&what)
    }
}

/// A tool that runs a command of the user's. Its file is JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomTool {
    pub name: String,
    pub description: String,
    /// The JSON schema of its arguments.
    pub parameters: Value,
    pub command: String,
    /// Seconds it may run; `None` takes the setting.
    pub timeout: Option<u64>,
    pub path: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolFile {
    description: String,
    #[serde(default)]
    parameters: Map<String, Value>,
    command: String,
    timeout: Option<u64>,
}

impl CustomTool {
    fn read(name: &str, text: &str, path: &Path) -> Result<Self, String> {
        let f: ToolFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !name.chars().all(plain) || name.len() > 64 {
            return Err(
                "a tool's name, which is that of its file, has only letters, digits, - and _"
                    .to_owned(),
            );
        }
        if matches!(name, "custom" | "mcp") {
            return Err(format!(
                "a tool can't be called {name}, which stands for many"
            ));
        }
        for (key, v) in [("description", &f.description), ("command", &f.command)] {
            if v.trim().is_empty() {
                return Err(format!("\"{key}\" is empty"));
            }
        }
        let mut parameters = f.parameters;
        if parameters.get("type").is_some_and(|t| t != "object") {
            return Err("\"parameters\" has to be a JSON schema of the type object".to_owned());
        }
        let props = parameters.entry("properties").or_insert_with(|| json!({}));
        if !props.is_object() {
            return Err("\"properties\" of the parameters has to be an object".to_owned());
        }
        parameters.insert("type".to_owned(), json!("object"));
        Ok(Self {
            name: name.to_owned(),
            description: f.description.trim().to_owned(),
            parameters: Value::Object(parameters),
            command: f.command,
            timeout: f.timeout,
            path: path.to_owned(),
        })
    }

    /// The arguments as the command finds them in its environment. They stand on its standard
    /// input too, where any name and any length will do.
    pub(crate) fn vars(&self, args: &Value) -> Vec<(String, String)> {
        const MOST: usize = 65_536;
        let plain = |n: &str| n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        let mut out: Vec<_> = args
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(n, v)| plain(n) && !v.is_null())
            .map(|(n, v)| (format!("arg_{n}"), text(v)))
            .filter(|(_, v)| v.len() <= MOST && !v.contains('\0'))
            .collect();
        if let Some(dir) = self.path.parent() {
            out.push(("CHEAPHAND_TOOLS".to_owned(), dir.display().to_string()));
        }
        out
    }
}

/// The files of `dir` that end so, each with its name without that.
fn files_in(dir: &Path, end: &str) -> Vec<(String, PathBuf)> {
    names_in(dir)
        .into_iter()
        .filter_map(|n| Some((n.strip_suffix(end)?.to_owned(), dir.join(&n))))
        .filter(|(stem, _)| !stem.is_empty())
        .collect()
}

fn text_of(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("it can't be read: {e}"))
}

/// Which models are small, by name, as Copilot's list last said.
pub(crate) type Sizes = BTreeMap<String, bool>;

/// Profiles and tools from the files of one place.
#[derive(Debug, Clone, Default)]
pub struct Ways {
    pub drafts: Vec<Draft>,
    pub tools: Vec<Arc<CustomTool>>,
    pub(crate) broken: Vec<Broken>,
    pub(crate) broken_tools: Vec<Broken>,
}

impl Ways {
    /// Adds the profiles in a folder. With `others`, it is one that other programs may have files
    /// in, and what doesn't look like a profile is none.
    pub(crate) fn add_profiles(&mut self, dir: &Path, others: bool) {
        for (name, path) in files_in(dir, ".md") {
            let text = text_of(&path);
            let meant = |t: &String| {
                split_front(t).is_some_and(|(h, _)| {
                    let has = |k| h.text().lines().any(|l| l.starts_with(k));
                    has("tools:") || has("of:")
                })
            };
            if self.knows(&name) || (others && !text.as_ref().is_ok_and(meant)) {
                continue;
            }
            match text.and_then(|t| Draft::read(&name, &t, Some(path.clone()))) {
                Ok(x) => self.drafts.push(x),
                Err(why) => self.broken.push(Broken { name, path, why }),
            }
        }
    }

    /// Adds the tools in a folder, in the same way.
    pub(crate) fn add_tools(&mut self, dir: &Path, others: bool) {
        for (name, path) in files_in(dir, ".json") {
            let text = text_of(&path);
            let meant = |t: &String| {
                let v: Value = serde_json::from_str(t).unwrap_or_default();
                !v.text("command").is_empty() && !v.text("description").is_empty()
            };
            if self.knows_tool(&name) || (others && !text.as_ref().is_ok_and(meant)) {
                continue;
            }
            match text.and_then(|t| CustomTool::read(&name, &t, &path)) {
                Ok(x) => self.tools.push(Arc::new(x)),
                Err(why) => self.broken_tools.push(Broken { name, path, why }),
            }
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        let good = self.drafts.iter().map(|d| d.name.as_str());
        good.chain(self.broken.iter().map(|b| b.name.as_str()))
    }

    fn knows(&self, name: &str) -> bool {
        self.names().any(|n| n == name)
    }

    fn knows_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
            || self.broken_tools.iter().any(|b| b.name == name)
    }

    /// Adds the tools of `more` whose name isn't taken.
    fn add_tools_of(&mut self, more: &Self) {
        for t in &more.tools {
            if !self.knows_tool(&t.name) {
                self.tools.push(t.clone());
            }
        }
        for b in &more.broken_tools {
            if !self.knows_tool(&b.name) {
                self.broken_tools.push(b.clone());
            }
        }
    }
}

/// The whole of the profile `name`, from the place `from` on, or `None` where there is none.
fn whole(
    places: &[&Ways],
    name: &str,
    from: usize,
    deep: usize,
) -> Option<Result<Profile, Broken>> {
    let (at, w) = { places.iter().enumerate().skip(from) }.find(|(_, w)| w.knows(name))?;
    if let Some(b) = w.broken.iter().find(|b| b.name == name) {
        return Some(Err(b.clone()));
    }
    let d = w.drafts.iter().find(|d| d.name == name)?;
    let base = match d.base() {
        Some(b) if b == name => {
            let under = whole(places, name, at + 1, deep + 1);
            under.ok_or(if d.head.of.is_some() {
                format!("there is no other {name} that it could change")
            } else if d.head.tools.is_none() {
                "missing field `tools`".to_owned()
            } else {
                "the system prompt is missing after the second ---".to_owned()
            })
        }
        Some(b) if deep >= DEEP => Err(format!("it goes round in circles by way of {b}")),
        Some(b) => {
            let under = whole(places, b, 0, deep + 1);
            under.ok_or_else(|| format!("there is no profile {b} that it could start from"))
        }
        None => return Some(d.over(None, at).map_err(|why| broken(d, why))),
    };
    let base = base.and_then(|b| b.map_err(|e| format!("it starts from another. {e}")));
    let all = base.and_then(|b| d.over(Some(b), at));
    Some(all.map_err(|why| broken(d, why)))
}

fn broken(d: &Draft, why: String) -> Broken {
    Broken {
        name: d.name.clone(),
        path: d.path.clone().unwrap_or_default(),
        why,
    }
}

/// The profiles and tools there are, and how a new session comes to its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    /// The first of a name wins, also where it can't be used.
    pub list: Vec<Profile>,
    pub tools: Vec<Arc<CustomTool>>,
    pub broken: Vec<Broken>,
    /// The names that others than the user have files for, so that there is something under theirs.
    pub given: Vec<String>,
    /// The one for every model that no rule names; empty goes by the model.
    fixed: String,
    rules: Vec<(String, String)>,
}

impl Default for Profiles {
    fn default() -> Self {
        Self::gather(&[], std::iter::empty(), "", Vec::new())
    }
}

fn built_in() -> Ways {
    let read = |(name, text): (&str, &str)| Draft::read(name, text, None).ok();
    Ways {
        drafts: BUILT_IN.into_iter().filter_map(read).collect(),
        ..Ways::default()
    }
}

/// Why no profile can be picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unpicked {
    /// It depends on whether the model is a small one, which Copilot's list may say.
    Unsure,
    Bad(String),
}

/// Reads the setting `profile_rules`.
pub(crate) fn read_rules(rules: &[String]) -> Result<Vec<(String, String)>, String> {
    let one = |r: &String| {
        let (model, name) = r.rsplit_once(':')?;
        let (model, name) = (model.trim(), name.trim());
        (!model.is_empty() && !name.is_empty()).then(|| (model.to_owned(), name.to_owned()))
    };
    rules
        .iter()
        .map(|r| one(r).ok_or_else(|| format!("{r:?} is no rule; write one like 'MODEL*: lean'")))
        .collect()
}

impl Profiles {
    /// The profiles in `profiles/` and the tools in `tools/` of each folder, then those of
    /// plugins, and after them the built-in ones.
    pub(crate) fn gather<'a>(
        dirs: &[PathBuf],
        plugins: impl Iterator<Item = &'a Ways>,
        fixed: &str,
        rules: Vec<(String, String)>,
    ) -> Self {
        let own = dirs.iter().map(|d| {
            let mut w = Ways::default();
            w.add_profiles(&d.join("profiles"), false);
            w.add_tools(&d.join("tools"), false);
            w
        });
        let own: Vec<Ways> = own.collect();
        let last = built_in();
        let mut places: Vec<&Ways> = own.iter().collect();
        for w in plugins {
            places.push(w);
        }
        places.push(&last);
        let mut out = Self {
            list: Vec::new(),
            tools: Vec::new(),
            broken: Vec::new(),
            given: { places.iter().skip(1) }
                .flat_map(|w| w.names().map(str::to_owned))
                .collect(),
            fixed: Some(fixed)
                .filter(|f| *f != "auto")
                .unwrap_or_default()
                .to_owned(),
            rules,
        };
        let mut tools = Ways::default();
        let mut known: Vec<&str> = Vec::new();
        for w in &places {
            tools.add_tools_of(w);
            for name in w.names() {
                if known.contains(&name) {
                    continue;
                }
                known.push(name);
                match whole(&places, name, 0, 0) {
                    Some(Ok(p)) => out.list.push(p),
                    Some(Err(b)) => out.broken.push(b),
                    None => {}
                }
            }
        }
        out.broken.append(&mut tools.broken_tools);
        out.tools = tools.tools;
        out
    }

    /// The profile of this name, or what is wrong with it.
    pub fn get(&self, name: &str) -> Result<&Profile, String> {
        let name = if name == MAIN { FIRST } else { name };
        let mine = |b: &&Broken| b.name == name && b.path.extension().is_none_or(|e| e == "md");
        if let Some(b) = self.broken.iter().find(mine) {
            return Err(format!("The profile {name} can't be used. {b}."));
        }
        self.list.iter().find(|p| p.name == name).ok_or_else(|| {
            let names: Vec<_> = self.list.iter().map(|p| p.name.as_str()).collect();
            format!(
                "There is no profile {name} here. There are: {}.",
                names.join(", ")
            )
        })
    }

    /// The kinds of chats: those that others are only the change of for some models.
    pub fn kinds(&self) -> impl Iterator<Item = &Profile> {
        self.list.iter().filter(|p| p.leads())
    }

    /// Lets every session and sub-agent go by this one, whatever the settings say.
    pub(crate) fn fix(&mut self, name: &str) {
        name.clone_into(&mut self.fixed);
        self.rules.clear();
    }

    /// Whether the settings name only profiles that there are.
    pub(crate) fn check(&self) -> Result<(), String> {
        let fixed = Some(&self.fixed).filter(|f| !f.is_empty());
        fixed
            .into_iter()
            .chain(self.rules.iter().map(|r| &r.1))
            .try_for_each(|n| self.get(n).map(drop))
    }

    /// The profile for a chat of this kind that starts with `model`; no kind is a session. `sizes`
    /// says which models are small, and with `ask` what it doesn't know is worth asking for.
    pub(crate) fn pick(
        &self,
        kind: &str,
        model: &str,
        sizes: &Sizes,
        ask: bool,
    ) -> Result<&Profile, Unpicked> {
        let kind = if kind.is_empty() { FIRST } else { kind };
        let bare = tier_of(model).0;
        let fits = |p: &str| fits(p, model) || fits(p, bare);
        if kind == FIRST {
            let rule = self.rules.iter().find(|(p, _)| fits(p)).map(|r| &r.1);
            if let Some(name) = rule.or(Some(&self.fixed)).filter(|n| !n.is_empty()) {
                return self.get(name).map_err(Unpicked::Bad);
            }
        }
        let of: Vec<_> = self.list.iter().filter(|p| p.kind == kind).collect();
        let mut places: Vec<_> = of.iter().map(|p| p.place).collect();
        places.sort_unstable();
        places.dedup();
        for place in places {
            // In one place the narrowest goes first: a name before a pattern, and that before all
            // that are small and all there are.
            let mut best: Option<(usize, &Profile)> = None;
            let here = of.iter().filter(|p| p.place == place);
            for (p, m) in here.flat_map(|p| p.models.iter().map(move |m| (*p, m))) {
                let wide = match m.as_str() {
                    SMALL => 2,
                    "*" => 3,
                    m if m.contains('*') => 1,
                    _ => 0,
                };
                if best.is_some_and(|(b, _)| b <= wide) {
                    continue;
                }
                if m != SMALL {
                    if fits(m) {
                        best = Some((wide, p));
                    }
                    continue;
                }
                let small = match sizes.get(bare) {
                    Some(s) => *s,
                    None if ask && !model.is_empty() => {
                        // One of the others may be narrower.
                        let narrow = |p: &&&Profile| {
                            let all = p.models.iter().filter(|m| *m != SMALL && *m != "*");
                            p.place == place && { all }.any(|m| fits(m))
                        };
                        if of.iter().any(|p| narrow(&p)) {
                            continue;
                        }
                        return Err(Unpicked::Unsure);
                    }
                    None => sounds_small(bare),
                };
                if small {
                    best = Some((wide, p));
                }
            }
            if let Some((_, p)) = best {
                return Ok(p);
            }
        }
        if kind != FIRST {
            return self.get(kind).map_err(Unpicked::Bad);
        }
        Err(Unpicked::Bad(format!(
            "No profile is for the model {model}. Name one with --profile or the setting \"profile\"."
        )))
    }
}

/// Whether Copilot calls a model a small one: by its category, else by what it costs. `None` where
/// the list says neither.
pub(crate) fn is_small(m: &Value) -> Option<bool> {
    match m.text("modelPickerCategory") {
        "lightweight" => return Some(true),
        "versatile" | "powerful" => return Some(false),
        _ => {}
    }
    match m.text("modelPickerPriceCategory") {
        "low" => return Some(true),
        "medium" | "high" | "very_high" => return Some(false),
        _ => {}
    }
    let cost = m.at("billing").at("multiplier").as_f64();
    cost.map(|c| c < 1.0)
}

/// Whether a model's name says that it is a small one, for models that no list knows: by a word in
/// it, or by a size such as `30b`.
fn sounds_small(model: &str) -> bool {
    const WORDS: [&str; 9] = [
        "fast", "flash", "haiku", "lite", "micro", "mini", "nano", "small", "tiny",
    ];
    let name = model.to_lowercase();
    name.split(|c: char| !c.is_alphanumeric()).any(|w| {
        let billions = w.strip_suffix('b').and_then(|n| n.parse::<u32>().ok());
        WORDS.contains(&w) || billions.is_some_and(|n| n < 100)
    })
}

/// What Copilot said of its models when they were last listed, so that a session needn't wait.
pub(crate) fn load_sizes(home: &Path) -> Sizes {
    fs::read_to_string(home.join("cache/models.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(crate) fn save_sizes(home: &Path, sizes: &Sizes) {
    // Without it they are asked for again.
    let dir = home.join("cache");
    let _ = fs::create_dir_all(&dir);
    let text = serde_json::to_string(sizes).unwrap_or_default();
    let _ = crate::config::write_whole(&dir.join("models.json"), &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "---\ntools: bash\n";

    #[test]
    fn a_models_place_in_the_list_decides() {
        for (m, small) in [
            (
                json!({"modelPickerCategory": "lightweight", "billing": {"multiplier": 3}}),
                Some(true),
            ),
            (
                json!({"modelPickerCategory": "powerful", "billing": {"multiplier": 0}}),
                Some(false),
            ),
            (json!({"modelPickerPriceCategory": "low"}), Some(true)),
            (json!({"modelPickerPriceCategory": "medium"}), Some(false)),
            (json!({"billing": {"multiplier": 0.33}}), Some(true)),
            (json!({"billing": {"multiplier": 0}}), Some(true)),
            (json!({"billing": {"multiplier": 1}}), Some(false)),
            (json!({"modelPickerCategory": "novel"}), None),
            (json!({}), None),
        ] {
            assert_eq!(is_small(&m), small, "{m}");
        }
    }

    fn picked(p: &Profiles, model: &str) -> String {
        let sizes = [("plain", true), ("x-mini", false)].map(|(m, b)| (m.to_owned(), b));
        match p.pick("", model, &sizes.into(), false) {
            Ok(p) => p.name.clone(),
            Err(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn without_a_setting_the_model_picks_one_that_is_built_in() {
        let p = Profiles::default();
        assert_eq!(p.list.len(), BUILT_IN.len(), "all can be read");
        for m in [
            "x-5-mini",
            "Y-Flash-2",
            "z:30b",
            "a-mini:long",
            "plain",
            "plain:long",
        ] {
            assert_eq!(picked(&p, m), "lean", "{m}");
        }
        for m in [
            "",
            "x-5",
            "gemini-3-pro",
            "minimal",
            "z:405b",
            "auto",
            "b",
            "x-mini",
        ] {
            assert_eq!(picked(&p, m), "full", "{m}");
        }
        // Copilot may know better than the name.
        assert_eq!(
            p.pick("", "new", &Sizes::new(), true),
            Err(Unpicked::Unsure)
        );
        assert_eq!(p.pick("", "", &Sizes::new(), true).unwrap().name, "full");
    }

    fn put(dir: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let at = dir.join(name);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
    }

    #[test]
    fn ones_own_come_first_and_rules_before_all() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        put(
            &a,
            &[
                (
                    "profiles/mine.md",
                    &format!("{HEAD}models: [big-*, small]\n---\nMine."),
                ),
                ("profiles/named.md", &format!("{HEAD}---\nNamed.")),
            ],
        );
        put(
            &b,
            &[
                ("profiles/mine.md", &format!("{HEAD}---\nTheirs.")),
                (
                    "profiles/full.md",
                    &format!("{HEAD}models: \"*\"\n---\nFull."),
                ),
            ],
        );
        let gather = |fixed: &str, rules: &[&str]| {
            let rules: Vec<_> = rules.iter().map(|r| (*r).to_owned()).collect();
            Profiles::gather(
                &[a.clone(), b.clone()],
                std::iter::empty(),
                fixed,
                read_rules(&rules).unwrap(),
            )
        };
        let p = gather("auto", &["local/z:30b: named"]);
        assert_eq!(p.get("mine").unwrap().prompt, "Mine.");
        assert_eq!(p.get("full").unwrap().prompt, "Full.");
        assert_eq!(p.list.len(), BUILT_IN.len() + 2);
        for (m, name) in [
            ("big-1", "mine"),
            ("x-nano", "mine"),
            ("other", "full"),
            ("local/z:30b", "named"),
        ] {
            assert_eq!(picked(&p, m), name, "{m}");
        }
        let mut p = gather("lean", &["big-*: named"]);
        assert_eq!(
            (picked(&p, "big-1"), picked(&p, "x")),
            ("named".into(), "lean".into())
        );
        assert_eq!(p.check(), Ok(()));
        p.fix("mine");
        assert_eq!(
            (picked(&p, "big-1"), picked(&p, "x")),
            ("mine".into(), "mine".into())
        );
        p.fix("none");
        assert_eq!(
            p.check(),
            Err(
                "There is no profile none here. There are: mine, named, full, lean, side, intent, ask."
                    .into()
            )
        );
        assert!(read_rules(&["big".into()]).is_err() && read_rules(&[": x".into()]).is_err());
    }

    #[test]
    fn a_file_changes_only_what_it_names() {
        let t = tempfile::tempdir().unwrap();
        let (own, theirs) = (t.path().join("a"), t.path().join("b"));
        put(
            &own,
            &[
                ("profiles/ask.md", "---\nmodel: quick\n---\n"),
                (
                    "profiles/side-gpt.md",
                    "---\nof: side\nmodels: gpt-*\ntools: [bash]\n---\n",
                ),
                (
                    "profiles/safe.md",
                    "---\nof: ask\noffered: both\nwithout: skills\n---\nIs it safe?\n{tools}",
                ),
                (
                    "profiles/big.md",
                    "---\nof: main\nmodels: big-*\nmodel: big-1\n---\n",
                ),
            ],
        );
        put(
            &theirs,
            &[
                (
                    "profiles/ask.md",
                    "---\neffort: low\nmodel: slow\n---\nTheirs. {tools}",
                ),
                ("profiles/side-1.md", "---\nof: side\nmodels: gpt-1\n---\n"),
            ],
        );
        let p = Profiles::gather(&[own, theirs], std::iter::empty(), "", Vec::new());
        assert_eq!(p.broken, []);
        // Each key from the first that has it, and the rest from the one that is built in.
        let first = Profiles::default();
        let ask = p.get("ask").unwrap();
        assert_eq!(
            (&*ask.model, &*ask.effort, &*ask.prompt),
            ("quick", "low", "Theirs. {tools}")
        );
        assert_eq!(ask.tools, first.get("ask").unwrap().tools);
        assert!(!ask.offered.in_chats() && ask.leads());

        // Another kind that starts from one, and what a kind goes by with some models.
        let safe = p.get("safe").unwrap();
        assert!(safe.leads() && safe.offered.in_chats() && !safe.tells(Told::Skills));
        assert_eq!(
            (&*safe.model, &*safe.prompt),
            ("quick", "Is it safe?\n{tools}")
        );
        let mut kinds: Vec<_> = p.kinds().map(|k| k.name.as_str()).collect();
        kinds.sort_unstable();
        assert_eq!(kinds, ["ask", "full", "intent", "safe", "side"]);
        let side = |m| p.pick("side", m, &Sizes::new(), false).unwrap();
        assert_eq!(side("gpt-1").name, "side-gpt", "one's own come first");
        assert_eq!((side("gpt-1").tools.len(), &*side("o").name), (1, "side"));
        assert_eq!(side("gpt-1").prompt, first.get("side").unwrap().prompt);
        // That is nothing for a session, and what is for one is nothing for them.
        assert_eq!(
            (picked(&p, "gpt-1"), picked(&p, "big-1")),
            ("full".into(), "big".into())
        );
        assert_eq!(side("big-1").name, "side");
    }

    #[test]
    fn a_broken_profile_says_what_is_wrong_and_nothing_takes_its_place() {
        let t = tempfile::tempdir().unwrap();
        for (text, why) in [
            ("Just text.", "it has to begin with ---"),
            ("---\nmodels: x\n---\nP", "missing field `tools`"),
            ("---\ntools: bash\ntool: x\n---\nP", "unknown field `tool`"),
            (
                "---\ntools: bash\ncontext: mine\n---\nP",
                "unknown variant `mine`",
            ),
            ("---\ntools: bash\n---\n", "the system prompt is missing"),
            (
                "---\ntools: bash\ncontext: edited\n---\nP",
                "as $CHEAPHAND_CONTEXT",
            ),
            (
                "---\ntools: bash\n---\nP {context}",
                "only with \"context: edited\"",
            ),
        ] {
            put(t.path(), &[("profiles/own.md", text)]);
            let p = Profiles::gather(
                &[t.path().to_owned()],
                std::iter::empty(),
                "own",
                Vec::new(),
            );
            let e = p.check().unwrap_err();
            assert!(
                e.starts_with("The profile own can't be used. ") && e.contains(why),
                "{e}"
            );
        }
    }

    #[test]
    fn a_tool_is_a_command_with_a_schema() {
        let read = |name: &str, v: Value| CustomTool::read(name, &v.to_string(), Path::new("/t/x"));
        let t = read("deploy", json!({"description": "d", "command": "c"})).unwrap();
        assert_eq!(t.parameters, json!({"type": "object", "properties": {}}));
        assert_eq!(
            t.vars(&json!({"to": "a b", "n": 3, "none": null, "a-b": 1, "l": ["x"]})),
            [
                ("arg_to", "a b"),
                ("arg_n", "3"),
                ("arg_l", "[\"x\"]"),
                ("CHEAPHAND_TOOLS", "/t")
            ]
            .map(|(n, v)| (n.to_owned(), v.to_owned()))
        );
        for (name, v, why) in [
            (
                "a b",
                json!({"description": "d", "command": "c"}),
                "a tool's name",
            ),
            (
                "mcp",
                json!({"description": "d", "command": "c"}),
                "stands for many",
            ),
            ("a", json!({"description": "d"}), "missing field `command`"),
            (
                "a",
                json!({"description": " ", "command": "c"}),
                "\"description\" is empty",
            ),
            (
                "a",
                json!({"description": "d", "command": "c", "x": 1}),
                "unknown field `x`",
            ),
            (
                "a",
                json!({"description": "d", "command": "c", "parameters": {"type": "array"}}),
                "type object",
            ),
        ] {
            let e = read(name, v).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }
}
