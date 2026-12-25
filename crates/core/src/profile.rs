//! Profiles: how a session treats its model. Each is a Markdown file whose text is the system
//! prompt and whose front matter names the tools, who looks after the context and the models it is
//! for. Two are built in, and a file of the user's can add one or take the place of either.
//!
//! The model that a session starts with picks the profile, and the session keeps it, so that a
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
use crate::skills::{names_in, split_front};
use crate::text::one_line;

/// The profile of sessions from before there were any.
pub(crate) const FIRST: &str = "full";
/// Stands for every model that is small, in a profile's `models`.
const SMALL: &str = "small";

const BUILT_IN: [(&str, &str); 2] = [
    ("lean", include_str!("../profiles/lean.md")),
    ("full", include_str!("../profiles/full.md")),
];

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
    /// Where it is from; nowhere for one that is built in.
    pub path: Option<PathBuf>,
    /// The whole file, to copy.
    pub source: String,
}

/// A profile or a tool whose file can't be used.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{}: {why}", path.display())]
pub struct Broken {
    pub name: String,
    pub path: PathBuf,
    pub why: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    #[serde(default)]
    description: String,
    #[serde(default)]
    models: Words,
    tools: Words,
    #[serde(default)]
    context: Context,
    meter: Option<bool>,
}

/// One text with commas, or a list.
#[derive(Deserialize)]
#[serde(untagged)]
enum Words {
    One(String),
    List(Vec<String>),
}

impl Default for Words {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl Words {
    fn list(self) -> Vec<String> {
        let list = match self {
            Self::One(t) => t.split(',').map(str::to_owned).collect(),
            Self::List(l) => l,
        };
        list.iter()
            .map(|w| w.trim().to_owned())
            .filter(|w| !w.is_empty())
            .collect()
    }
}

#[derive(Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Context {
    #[default]
    Kept,
    Edited,
}

impl Profile {
    fn read(name: &str, text: &str, path: Option<PathBuf>) -> Result<Self, String> {
        let (front, prompt) = split_front(text).ok_or(
            "it has to begin with --- and lines such as \"tools: bash, edit\", closed by another ---",
        )?;
        let head: Head = serde_yaml_ng::from_str(front.text()).map_err(|e| e.to_string())?;
        let edited = head.context == Context::Edited;
        if prompt.is_empty() {
            return Err("the system prompt is missing after the second ---".to_owned());
        }
        if edited != prompt.contains("{context}") {
            return Err(if edited {
                "with \"context: edited\" the prompt has to tell the model of its file, as {context}"
            } else {
                "the prompt speaks of {context}, which there is only with \"context: edited\""
            }
            .to_owned());
        }
        Ok(Self {
            name: name.to_owned(),
            description: one_line(&head.description),
            models: head.models.list(),
            tools: head.tools.list(),
            edited,
            meter: head.meter.unwrap_or(edited),
            prompt,
            path,
            source: text.to_owned(),
        })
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

/// Profiles and tools from files, the first of a name winning, also where it can't be used.
#[derive(Debug, Clone, Default)]
pub struct Ways {
    pub profiles: Vec<Profile>,
    pub tools: Vec<Arc<CustomTool>>,
    pub broken: Vec<Broken>,
    pub(crate) broken_tools: Vec<Broken>,
}

impl Ways {
    /// Adds the profiles in a folder. With `others`, it is one that other programs may have files
    /// in, and what doesn't look like a profile is none.
    pub(crate) fn add_profiles(&mut self, dir: &Path, others: bool) {
        for (name, path) in files_in(dir, ".md") {
            let text = text_of(&path);
            let meant = |t: &String| {
                split_front(t)
                    .is_some_and(|(h, _)| h.text().lines().any(|l| l.starts_with("tools:")))
            };
            if self.knows(&name) || (others && !text.as_ref().is_ok_and(meant)) {
                continue;
            }
            match text.and_then(|t| Profile::read(&name, &t, Some(path.clone()))) {
                Ok(x) => self.profiles.push(x),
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

    fn knows(&self, name: &str) -> bool {
        self.profiles.iter().any(|x| x.name == name) || self.broken.iter().any(|b| b.name == name)
    }

    fn knows_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
            || self.broken_tools.iter().any(|b| b.name == name)
    }

    /// Adds those of `more` whose name isn't taken.
    fn add(&mut self, more: &Self) {
        for p in &more.profiles {
            if !self.knows(&p.name) {
                self.profiles.push(p.clone());
            }
        }
        for b in &more.broken {
            if !self.knows(&b.name) {
                self.broken.push(b.clone());
            }
        }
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

/// The profiles and tools there are, and how a new session comes to its profile.
#[derive(Debug, Clone)]
pub struct Profiles {
    pub ways: Ways,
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
    let read = |(name, text): (&str, &str)| Profile::read(name, text, None).ok();
    Ways {
        profiles: BUILT_IN.into_iter().filter_map(read).collect(),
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
    /// plugins, and after them the built-in ones. The first of a name wins.
    pub(crate) fn gather<'a>(
        dirs: &[PathBuf],
        plugins: impl Iterator<Item = &'a Ways>,
        fixed: &str,
        rules: Vec<(String, String)>,
    ) -> Self {
        let mut ways = Ways::default();
        for d in dirs {
            ways.add_profiles(&d.join("profiles"), false);
            ways.add_tools(&d.join("tools"), false);
        }
        plugins.for_each(|w| ways.add(w));
        ways.add(&built_in());
        Self {
            ways,
            fixed: Some(fixed)
                .filter(|f| *f != "auto")
                .unwrap_or_default()
                .to_owned(),
            rules,
        }
    }

    /// The files that can't be used, tools too.
    pub fn all_broken(&self) -> impl Iterator<Item = &Broken> {
        self.ways.broken.iter().chain(&self.ways.broken_tools)
    }

    /// The profile of this name, or what is wrong with it.
    pub fn get(&self, name: &str) -> Result<&Profile, String> {
        if let Some(b) = self.ways.broken.iter().find(|b| b.name == name) {
            return Err(format!("The profile {name} can't be used. {b}."));
        }
        self.ways
            .profiles
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| {
                let names: Vec<_> = self.ways.profiles.iter().map(|p| p.name.as_str()).collect();
                format!(
                    "There is no profile {name} here. There are: {}.",
                    names.join(", ")
                )
            })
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

    /// The profile for a session that starts with `model`. `sizes` says which models are small, and
    /// with `ask` what it doesn't know is worth asking for.
    pub(crate) fn pick(&self, model: &str, sizes: &Sizes, ask: bool) -> Result<&Profile, Unpicked> {
        let bare = tier_of(model).0;
        let fits = |p: &str| fits(p, model) || fits(p, bare);
        let rule = self.rules.iter().find(|(p, _)| fits(p)).map(|r| &r.1);
        if let Some(name) = rule.or(Some(&self.fixed)).filter(|n| !n.is_empty()) {
            return self.get(name).map_err(Unpicked::Bad);
        }
        for p in &self.ways.profiles {
            for m in &p.models {
                if m != SMALL {
                    if fits(m) {
                        return Ok(p);
                    }
                    continue;
                }
                let small = match sizes.get(bare) {
                    Some(s) => *s,
                    None if ask && !model.is_empty() => return Err(Unpicked::Unsure),
                    None => sounds_small(bare),
                };
                if small {
                    return Ok(p);
                }
            }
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
        match p.pick(model, &sizes.into(), false) {
            Ok(p) => p.name.clone(),
            Err(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn without_a_setting_the_model_picks_one_that_is_built_in() {
        let p = Profiles::default();
        assert_eq!(p.ways.profiles.len(), 2, "both can be read");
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
        assert_eq!(p.pick("new", &Sizes::new(), true), Err(Unpicked::Unsure));
        assert_eq!(p.pick("", &Sizes::new(), true).unwrap().name, "full");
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
        assert_eq!(p.ways.profiles.len(), 4);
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
            Err("There is no profile none here. There are: mine, named, full, lean.".into())
        );
        assert!(read_rules(&["big".into()]).is_err() && read_rules(&[": x".into()]).is_err());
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
            ("---\ntools: bash\ncontext: edited\n---\nP", "as {context}"),
            (
                "---\ntools: bash\n---\nP {context}",
                "only with \"context: edited\"",
            ),
        ] {
            put(t.path(), &[("profiles/lean.md", text)]);
            let p = Profiles::gather(
                &[t.path().to_owned()],
                std::iter::empty(),
                "lean",
                Vec::new(),
            );
            let e = p.check().unwrap_err();
            assert!(
                e.starts_with("The profile lean can't be used. ") && e.contains(why),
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
