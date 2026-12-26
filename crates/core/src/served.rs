//! What each MCP server offers, as it said when it last ran. So the model can know of a server's
//! tools while nothing of that server runs, and is told a line of each until it asks for more.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use copilot_sdk::types::McpServerConfig;
use serde_json::{Map, Value, json};

use crate::config::{Env, write_whole};
use crate::json::Json;
use crate::mcp::{OWN_PART, Runs};
use crate::runtime::with_own;
use crate::skills::OWN;
use crate::text::{cut, one_line};

/// Most of the line of one server, in bytes.
const LINE: usize = 240;
/// Most that is told at once of the tools of a server, about 2,000 tokens. Of more the model gets a
/// line each, and looks at those that it needs.
const LIST: usize = 8000;

/// A server that a session has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Served {
    pub name: String,
    /// As the runtime takes it.
    pub setup: Value,
    pub runs: Runs,
    /// What its settings say of it.
    about: String,
    /// Where its tools are written down.
    file: PathBuf,
    /// Those of its tools that this session gets, `*` for all.
    gets: Vec<String>,
    /// Its tools as it told them last. Without them it never ran.
    tools: Option<Arc<Vec<Value>>>,
}

/// By what a server is known, whatever its variables stand for in some folder.
pub(crate) fn key_of(name: &str, v: &Value) -> String {
    let mut h = DefaultHasher::new();
    (name, v.to_string()).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The MCP server that the runtime may bring by itself.
pub(crate) const RUNTIMES_OWN: &str = "github-mcp-server";

fn known_in(home: &Path, key: &str) -> (PathBuf, Option<Vec<Value>>) {
    let dir = home.join(OWN).join("servers");
    let file = dir.join(format!("{key}.json"));
    let tools = fs::read_to_string(&file).ok();
    let tools = tools.and_then(|t| serde_json::from_str(&t).ok());
    (file, tools)
}

/// The servers in `all`, which are as [`crate::mcp::mcp_servers`] gives them, for a session with this
/// environment.
pub(crate) fn served(home: &Path, all: Map<String, Value>, env: &Env) -> Vec<Arc<Served>> {
    let one = |(name, mut setup): (String, Value)| {
        let own = setup.as_object_mut()?.shift_remove(OWN_PART)?;
        let (file, tools) = known_in(home, own.text("key"));
        let gets = setup.texts("tools");
        // What it has is written down for all, whatever a profile gives this session of it.
        setup["tools"] = own.at("tools").clone();
        let runs = Runs::of(own.text("runs")).unwrap_or_default();
        // One that is shared is on no terminal, and gives each session what that may have.
        with_own(&mut setup, env, runs != Runs::Shared);
        // As the runtime names what it is made of.
        let setup = serde_json::from_value::<McpServerConfig>(setup).ok()?;
        Some(Arc::new(Served {
            runs,
            about: one_line(own.text("about")),
            name,
            setup: json!(setup),
            file,
            gets,
            tools: tools.map(Arc::new),
        }))
    };
    all.into_iter().filter_map(one).collect()
}

/// The runtime's own, which it starts by itself. It isn't known before it was there once.
pub(crate) fn runtimes_own(home: &Path) -> Served {
    let (file, tools) = known_in(home, RUNTIMES_OWN);
    Served {
        name: RUNTIMES_OWN.to_owned(),
        setup: Value::Null,
        runs: Runs::OnUse,
        about: String::new(),
        file,
        gets: vec!["*".to_owned()],
        tools: tools.map(Arc::new),
    }
}

impl Served {
    pub fn file(&self) -> &Path {
        &self.file
    }

    pub fn is_known(&self) -> bool {
        self.tools.is_some()
    }

    /// The same with these tools, which are written down if they are other ones.
    pub fn with(&self, tools: &Arc<Vec<Value>>) -> Self {
        if !self.has(tools) {
            let dir = self.file.parent().map(fs::create_dir_all);
            if dir.is_some_and(|d| d.is_ok()) {
                let _ = write_whole(&self.file, &json!(**tools).to_string());
            }
        }
        Self {
            tools: Some(tools.clone()),
            ..self.clone()
        }
    }

    pub fn has(&self, tools: &Arc<Vec<Value>>) -> bool {
        self.tools.as_ref() == Some(tools)
    }

    /// One of it does for several sessions. One that is somewhere else is no program here, and knows
    /// each session by its sign-in.
    pub fn is_shared(&self) -> bool {
        self.runs == Runs::Shared && !self.setup.text("command").is_empty()
    }

    /// The same with only those of its tools that are in `list` too, which names servers with a tool
    /// or `*` each. `None` if none of it is there.
    pub fn among(&self, list: &[(String, String)]) -> Option<Self> {
        let named = list.iter().filter(|(server, _)| *server == self.name);
        let named: Vec<_> = named.map(|(_, tool)| tool.clone()).collect();
        let gets = if named.iter().any(|t| t == "*") {
            self.gets.clone()
        } else {
            named.into_iter().filter(|t| self.may(t)).collect()
        };
        let gets = Some(gets).filter(|g| !g.is_empty())?;
        Some(Self {
            gets,
            ..self.clone()
        })
    }

    pub fn may(&self, tool: &str) -> bool {
        self.gets.iter().any(|g| g == "*" || g == tool)
    }

    pub fn tools(&self) -> impl Iterator<Item = &Value> {
        let all = self.tools.iter().flat_map(|t| t.iter());
        all.filter(|t| self.may(t.text("name")))
    }

    pub fn tool(&self, name: &str) -> Option<&Value> {
        self.tools().find(|t| t.text("name") == name)
    }

    pub fn names(&self) -> Vec<String> {
        self.tools().map(|t| t.text("name").to_owned()).collect()
    }

    /// As the model may write the name of a tool.
    pub fn plain<'a>(&self, tool: &'a str) -> &'a str {
        let of = |t: &'a str| {
            let t = t.strip_prefix("mcp__").unwrap_or(t);
            let t = t.strip_prefix(&self.name)?;
            ["__", "-", "/", ".", "_"]
                .iter()
                .find_map(|s| t.strip_prefix(s))
        };
        let known = self.tool(tool).is_some();
        of(tool).filter(|_| !known).unwrap_or(tool)
    }

    /// The line that every request has of it, or a message where it came later: its tools and what they take where that is short, and
    /// their names otherwise, or as many as there is room for.
    pub fn line(&self) -> String {
        let about = match self.about.as_str() {
            "" => String::new(),
            a => format!("{}. ", cut(a, 80).trim_end_matches('.')),
        };
        if self.tools.is_none() {
            return format!("- {}: {about}not looked at yet", self.name);
        }
        let all = |f: fn(&Value) -> String| self.tools().map(f).collect::<Vec<_>>();
        let calls = all(|t| format!("{}{}", t.text("name"), takes(t.at("inputSchema"))));
        let names = all(|t| t.text("name").to_owned());
        let long = |l: &[String]| l.iter().map(|x| x.len() + 2).sum::<usize>() > LINE;
        let told = if !long(&calls) {
            calls.join(", ")
        } else if !long(&names) {
            names.join(", ")
        } else {
            let mut room = LINE;
            let fits = names.iter().take_while(|n| {
                let left = room.checked_sub(n.len() + 2);
                room = left.unwrap_or(0);
                left.is_some()
            });
            let fits = fits.count();
            format!(
                "{} and {} more",
                names[..fits].join(", "),
                names.len() - fits
            )
        };
        format!("- {}: {about}{told}", self.name)
    }

    /// What the model hears that asks for its tools: all of each where that isn't too much.
    pub fn told(&self) -> String {
        let all: Vec<_> = self.tools().collect();
        if all.is_empty() {
            return format!("{} has no tools.", self.name);
        }
        let whole: Vec<_> = all.iter().map(|t| describe(t)).collect();
        if all.len() == 1 || whole.iter().map(String::len).sum::<usize>() <= LIST {
            return whole.join("\n\n");
        }
        let width = (LIST / all.len()).clamp(60, 160);
        let mut out = "Give one as tool, without args, to see what it takes.".to_owned();
        for t in all {
            let about = cut(&one_line(t.text("description")), width);
            out.push_str(&format!("\n- {}: {about}", t.text("name")));
        }
        out
    }
}

/// What a call wants of a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wish {
    pub server: String,
    /// Empty for all of its tools.
    pub tool: String,
    /// `None` asks what the tool takes.
    pub args: Option<Value>,
}

impl Wish {
    /// Reads what the model wrote for the one tool. Some put a tool's arguments beside its name, or
    /// name server and tool in one.
    pub fn read(args: &Value, servers: &[Arc<Served>]) -> Self {
        let args = args.unpacked();
        let (mut name, mut tool) = (args.text("server").trim(), args.text("tool").trim());
        if let Some((s, t)) = name.split_once('/').filter(|_| tool.is_empty()) {
            (name, tool) = (s, t);
        }
        let is = |s: &&Arc<Served>| s.name == name || name.is_empty() && s.plain(tool) != tool;
        let server = servers.iter().find(is);
        let mut given = ["args", "arguments"].iter().find_map(|k| args.get(*k));
        let beside: Map<String, Value> = { args.as_object().into_iter().flatten() }
            .filter(|(k, _)| !["server", "tool"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let beside = Value::Object(beside);
        if given.is_none() && beside.as_object().is_some_and(|b| !b.is_empty()) {
            given = Some(&beside);
        }
        let known = server.and_then(|s| s.tool(s.plain(tool)));
        let takes_none = |t: &Value| t.at("inputSchema").members("properties").next().is_none();
        let none = json!({});
        if given.is_none() && known.is_some_and(takes_none) {
            given = Some(&none);
        }
        Self {
            server: server.map_or(name, |s| &s.name).to_owned(),
            tool: server.map_or(tool, |s| s.plain(tool)).to_owned(),
            args: given.filter(|_| !tool.is_empty()).cloned(),
        }
    }
}

/// What the one tool that stands for all of them says of itself.
pub(crate) fn about_all(servers: &[Arc<Served>]) -> String {
    let mut out = "Tools of these servers. Leave out args to see what a tool takes, and tool to see all that a server has.".to_owned();
    for s in servers {
        out.push('\n');
        out.push_str(&s.line());
    }
    out
}

/// A tool with all that is to be known to call it.
pub(crate) fn describe(tool: &Value) -> String {
    let takes_ = tool.at("inputSchema");
    let mut out = format!("{}{}", tool.text("name"), takes(takes_));
    let about = tool.text("description").trim();
    if !about.is_empty() {
        out.push('\n');
        out.push_str(about);
    }
    for (name, p) in takes_.members("properties") {
        let about = one_line(p.text("description"));
        // What has parts of its own is told as it is.
        let deep = p.to_string().contains("\"$ref\"")
            || p.at("properties").is_object()
            || p.at("items").at("properties").is_object();
        match (about.as_str(), deep) {
            ("", false) => {}
            (_, true) => out.push_str(&format!("\n  {name}: {p}")),
            (a, false) => out.push_str(&format!("\n  {name}: {a}")),
        }
    }
    let defs = ["$defs", "definitions"].map(|k| (k, takes_.at(k)));
    for (k, d) in defs.iter().filter(|(_, d)| d.is_object()) {
        out.push_str(&format!("\n  {k}: {d}"));
    }
    out
}

/// What a tool takes, in few words: `(id, state?: "open"|"closed", limit?: integer)`. Text is the
/// kind that isn't named.
fn takes(schema: &Value) -> String {
    let must = schema.texts("required");
    let one = |(name, p): (&String, &Value)| {
        let may = if must.contains(name) { "" } else { "?" };
        match kind_of(p).as_str() {
            "string" => format!("{name}{may}"),
            kind => format!("{name}{may}: {kind}"),
        }
    };
    let all: Vec<_> = schema.members("properties").map(one).collect();
    format!("({})", all.join(", "))
}

fn kind_of(p: &Value) -> String {
    if let Some(all) = p.at("enum").as_array().filter(|a| a.len() <= 8) {
        let all: Vec<_> = all.iter().map(Value::to_string).collect();
        return all.join("|");
    }
    let any = ["anyOf", "oneOf"].map(|k| p.list(k));
    if let Some(any) = any.into_iter().find(|a| !a.is_empty()) {
        let mut all: Vec<_> = any.iter().map(kind_of).collect();
        all.dedup();
        all.retain(|k| k != "null");
        return all.join("|");
    }
    match p.at("type") {
        Value::String(t) if t == "array" => format!("{}[]", kind_of(p.at("items"))),
        Value::String(t) => t.clone(),
        Value::Array(all) => {
            let all = all.iter().filter_map(Value::as_str);
            all.filter(|t| *t != "null").collect::<Vec<_>>().join("|")
        }
        _ => "any".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(tools: Option<Vec<Value>>, gets: &[&str]) -> Served {
        Served {
            name: "kb".into(),
            setup: Value::Null,
            runs: Runs::default(),
            about: String::new(),
            file: PathBuf::new(),
            gets: gets.iter().map(|g| (*g).to_owned()).collect(),
            tools: tools.map(Arc::new),
        }
    }

    fn tool(name: &str, takes: Value) -> Value {
        json!({"name": name, "description": "Does it.", "inputSchema": takes})
    }

    fn issue() -> Value {
        json!({"type": "object", "required": ["id"], "properties": {
            "id": {"type": "string", "description": "Such as ABC-1"},
            "state": {"enum": ["open", "closed"]},
            "tags": {"type": "array", "items": {"type": "string"}},
            "most": {"anyOf": [{"type": "integer"}, {"type": "null"}]},
            "who": {"type": "object", "properties": {"name": {"type": "string"}}},
        }})
    }

    #[test]
    fn a_tool_is_told_in_few_words_and_nothing_is_lost() {
        let all = describe(&tool("get", issue()));
        assert_eq!(
            all,
            "get(id, state?: \"open\"|\"closed\", tags?: string[], most?: integer, who?: object)\nDoes it.\n  id: Such as ABC-1\n  who: {\"type\":\"object\",\"properties\":{\"name\":{\"type\":\"string\"}}}"
        );
        assert_eq!(describe(&json!({"name": "now"})), "now()");
    }

    #[test]
    fn a_line_has_what_there_is_room_for() {
        let short = tool("add", json!({"properties": {"a": {"type": "number"}}}));
        assert_eq!(
            of(Some(vec![short.clone()]), &["*"]).line(),
            "- kb: add(a?: number)"
        );
        assert_eq!(of(None, &["*"]).line(), "- kb: not looked at yet");
        let some: Vec<_> = (0..5)
            .map(|n| tool(&format!("tool_{n}"), issue()))
            .collect();
        assert_eq!(
            of(Some(some.clone()), &["*"]).line(),
            "- kb: tool_0, tool_1, tool_2, tool_3, tool_4"
        );
        assert!(
            of(Some(some), &["tool_3"])
                .line()
                .starts_with("- kb: tool_3(id"),
            "no others are told of than those that the session gets"
        );
        let many: Vec<_> = (0..99)
            .map(|n| tool(&format!("tool_{n}"), issue()))
            .collect();
        let many = of(Some(many), &["*"]);
        assert!(many.line().len() < LINE + 30 && many.line().ends_with(" more"));
        assert!(many.told().len() < LIST + 1000 && many.told().contains("\n- tool_98: Does it."));
    }

    #[test]
    fn a_tool_is_found_by_the_names_that_others_have_for_it() {
        let s = of(
            Some(vec![tool("add", json!({})), tool("kb_x", json!({}))]),
            &["*"],
        );
        for name in ["add", "kb-add", "kb/add", "mcp__kb__add"] {
            assert_eq!(s.plain(name), "add");
        }
        assert_eq!(s.plain("kb_x"), "kb_x");
    }

    #[test]
    fn a_call_is_read_however_a_model_writes_it() {
        let takes = json!({"properties": {"a": {"type": "number"}}});
        let all = [Arc::new(of(
            Some(vec![tool("add", takes), tool("now", json!({}))]),
            &["*"],
        ))];
        let add = Wish {
            server: "kb".into(),
            tool: "add".into(),
            args: Some(json!({"a": 1})),
        };
        for args in [
            json!({"server": "kb", "tool": "add", "args": {"a": 1}}),
            json!({"server": "kb", "tool": "kb-add", "args": "{\"a\": 1}"}),
            json!({"server": "kb/add", "arguments": {"a": 1}}),
            json!({"server": "kb", "tool": "add", "a": 1}),
            json!({"tool": "kb/add", "args": {"a": 1}}),
        ] {
            assert_eq!(Wish::read(&args, &all), add, "{args}");
        }
        let looks = |args: Value| Wish::read(&args, &all).args.is_none();
        assert!(looks(json!({"server": "kb"})) && looks(json!({"server": "kb", "tool": "add"})));
        assert!(
            !looks(json!({"server": "kb", "tool": "now"})),
            "it takes none"
        );
    }
}
