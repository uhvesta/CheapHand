//! The permission rules of other programs as cheaphand's. One that lets something run is only taken
//! where it is about the same here, and never where something that holds it back there is missing
//! here. What isn't taken is named, with the reason.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use cheaphand_protocol::Verdict;
use serde_json::Value;

use super::Tool;
use super::cover::covered;
use crate::glob::fits;
use crate::json::Json;
use crate::shell::{self, Script, Simple};
use crate::text::cut;

/// A rule as cheaphand writes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Taken {
    pub verdict: Verdict,
    pub rule: String,
    /// The project that it is for, or none for all.
    pub only: Option<PathBuf>,
    /// It is about this server, and only if that is the one from the same program.
    pub of: Option<Source>,
}

/// A server that a program has.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Source {
    pub server: String,
    /// The plugin that brings it, or an empty text where the user or the project set it up. `None`
    /// where the program's rules don't tell the two apart.
    pub plugin: Option<String>,
}

/// What of a program's setup isn't used here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Left {
    pub what: String,
    pub why: String,
}

impl Left {
    pub fn new(what: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            why: why.into(),
        }
    }
}

/// What holds rules back there and is missing here. As long as something is, the rules that let run
/// what it is about aren't used either. Each has the first reason for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Missing {
    /// It may be about any command.
    pub commands: Option<String>,
    /// It is about files, which some commands read or write.
    pub files: Option<String>,
    /// It is about the tools of these servers, or with `*` of all.
    pub servers: Vec<(String, String)>,
    pub web: Option<String>,
}

impl Missing {
    pub fn all(why: &str) -> Self {
        let why = || Some(why.to_owned());
        Self {
            commands: why(),
            files: why(),
            servers: vec![("*".to_owned(), why().unwrap_or_default())],
            web: why(),
        }
    }

    pub fn add(&mut self, o: Self) {
        self.commands = self.commands.take().or(o.commands);
        self.files = self.files.take().or(o.files);
        self.servers.extend(o.servers);
        self.web = self.web.take().or(o.web);
    }

    /// Why this rule, which lets something run, can't be used.
    pub fn holds(&self, r: &Taken) -> Option<&str> {
        if let Some(own) = &r.of {
            return self.of_server(&own.server);
        }
        let command = match r.rule.strip_prefix("bash") {
            Some("") => "*",
            Some(c) => c.trim_start_matches('('),
            None => return self.web.as_deref(),
        };
        let first = command.split([' ', ':', ')']).next().unwrap_or_default();
        let files = first.contains('*') || is_on_files(first);
        let of_files = || self.files.as_deref().filter(|_| files);
        self.commands.as_deref().or_else(of_files)
    }

    fn of_server(&self, name: &str) -> Option<&str> {
        let is = |s: &&(String, String)| s.0 == "*" || s.0 == name;
        self.servers.iter().find(is).map(|s| s.1.as_str())
    }

    /// Why nobody can say that this call isn't held back there. `tool` goes by its name here, and
    /// `script` is what a command says.
    pub fn may_hold(&self, tool: &str, script: Option<&Script>) -> Option<&str> {
        if let Some(s) = script {
            let files = || self.files.as_deref().filter(|_| on_files(s, |_| true));
            return self.commands.as_deref().or_else(files);
        }
        match tool.split_once('/') {
            Some((server, _)) => self.of_server(server),
            None if tool.starts_with("web_") => self.web.as_deref(),
            None => self.commands.as_deref().or(self.files.as_deref()),
        }
    }

    /// The same for a command that a rule of that program lets run. What a program opens by itself is
    /// looked at by no rule there either.
    pub fn may_hold_what_is_let(&self, s: &Script) -> Option<&str> {
        let looked_at = |name: &str| !OPEN_THEMSELVES.contains(&name);
        let files = || self.files.as_deref().filter(|_| on_files(s, looked_at));
        self.commands.as_deref().or_else(files)
    }
}

/// Whether a command may read or write a file that it says, or by one that it runs. `counts` picks
/// among the programs that run others.
fn on_files(s: &Script, counts: impl Fn(&str) -> bool) -> bool {
    let unseen = |c: &Simple| {
        let words = shell::bared(c);
        let runs = |name: &str| {
            let short = name.rsplit('/').next().unwrap_or(name);
            let bare = short.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
            shell::runs_anything(name) && counts(bare)
        };
        let first = words.first();
        first.is_some_and(|w| !w.plain() || is_on_files(&w.text) || runs(&w.text)) || {
            c.redirects.iter()
        }
        .any(|r| r.target.text != "/dev/null")
    };
    s.opaque || s.commands.iter().any(unseen)
}

/// Programs that run what they are told in a language of their own, or from a package.
const OPEN_THEMSELVES: [&str; 22] = [
    "bunx", "elixir", "esno", "iex", "ipython", "jiti", "julia", "lua", "luajit", "node", "nodejs",
    "nodemon", "perl", "php", "pipx", "pypy", "python", "rscript", "ruby", "ts-node", "tsx", "uvx",
];

fn is_on_files(program: &str) -> bool {
    program.contains('/') || ON_FILES.contains(&program)
}

/// Programs that read or write the files that they are told of.
const ON_FILES: [&str; 60] = [
    "awk", "base64", "bat", "cat", "chmod", "chown", "comm", "cp", "cut", "dd", "diff", "ed",
    "egrep", "ex", "expand", "fgrep", "file", "find", "fmt", "fold", "grep", "gunzip", "gzip",
    "head", "hexdump", "install", "join", "jq", "less", "ln", "ls", "mkdir", "more", "mv", "nano",
    "nl", "od", "paste", "patch", "rg", "rm", "rmdir", "rsync", "sed", "shred", "sort", "split",
    "stat", "strings", "tac", "tail", "tar", "tee", "touch", "tr", "truncate", "uniq", "vi", "vim",
    "wc",
];

const NO_FILES: &str = "cheaphand has no rules for single files";
const NO_EDITS: &str = "changes of files run without asking here after /allow edits";
const NO_NEED: &str = "that isn't asked about here";
const NO_ADDRESS: &str = "cheaphand has no rules for single addresses";
const NOT_ALIKE: &str = "it can't be said in the same way here";
const NO_SERVER: &str = "the server isn't one that is set up there";
const UNCLEAR: &str = "it can't be understood";
const RUNS_OTHERS: &str = "that also lets run what its options name, which is asked about there";

/// The rules of one program, as they are read.
#[derive(Debug, Default)]
pub(crate) struct Rules {
    pub taken: Vec<Taken>,
    /// Those that are among them.
    known: HashSet<Taken>,
    pub left: Vec<Left>,
    pub missing: Missing,
}

/// A server as rules name it, and which one it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub told: String,
    pub is: Source,
}

/// The servers that rules may be about.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Known<'a> {
    /// Those of the program itself.
    pub its: &'a [Named],
    /// Others that sessions have here. What holds back is about them as well, for the program would
    /// tell them by these names.
    pub others: &'a [Named],
}

impl Rules {
    fn take(&mut self, verdict: Verdict, rule: String, only: Option<&Path>) {
        self.put(verdict, rule, only, None);
    }

    fn put(&mut self, verdict: Verdict, rule: String, only: Option<&Path>, of: Option<Source>) {
        let t = Taken {
            verdict,
            rule,
            only: only.map(Path::to_owned),
            of: of.filter(|_| verdict == Verdict::Allow),
        };
        if crate::rules::RuleText::read(&t.rule, true).is_err() {
            let server = t.rule.rsplit_once('/').map(|r| r.0.to_owned());
            self.lack(verdict, &t.rule, NOT_ALIKE, |why| match &server {
                Some(s) => Missing {
                    servers: vec![(s.clone(), why)],
                    ..Missing::default()
                },
                None => Missing::all(&why),
            });
        } else if self.known.insert(t.clone()) {
            self.taken.push(t);
        }
    }

    fn leave(&mut self, verdict: Verdict, what: &str, why: &str) {
        let word = match verdict {
            Verdict::Allow => "allow",
            Verdict::Ask => "ask",
            Verdict::Deny => "deny",
        };
        self.left.push(Left::new(format!("{word} {what}"), why));
    }

    /// Leaves out a rule and, where it is one that holds back, what it would hold back.
    fn lack(&mut self, verdict: Verdict, what: &str, why: &str, of: impl Fn(String) -> Missing) {
        self.leave(verdict, what, why);
        if verdict != Verdict::Allow {
            let word = if verdict == Verdict::Deny {
                "forbids"
            } else {
                "asks about"
            };
            // The user reads it, and it may be told to the model.
            let what = covered(what);
            self.missing
                .add(of(format!("what {word} {what} there isn't here")));
        }
    }

    /// The lists `allow`, `ask` and `deny` in `v`. Whatever can't be understood in one that holds
    /// back may be about anything.
    fn each(&mut self, v: &Value, mut one: impl FnMut(&mut Self, Verdict, &str)) {
        if !(v.is_null() || v.is_object()) {
            return self.lack(Verdict::Deny, "permissions", UNCLEAR, |why| {
                Missing::all(&why)
            });
        }
        for (key, verdict) in [
            ("deny", Verdict::Deny),
            ("ask", Verdict::Ask),
            ("allow", Verdict::Allow),
        ] {
            let list = match v.at(key) {
                Value::Null => continue,
                Value::Array(l) => l.as_slice(),
                other => std::slice::from_ref(other),
            };
            for r in list {
                match r.as_str().filter(|_| v.at(key).is_array()) {
                    Some(r) => one(self, verdict, r.trim()),
                    None => self.unclear(verdict, &cut(&r.to_string(), 60)),
                }
            }
        }
    }

    fn unclear(&mut self, verdict: Verdict, what: &str) {
        self.lack(verdict, what, UNCLEAR, |why| Missing::all(&why));
    }

    // ------------------------------------------------------------ Claude Code

    /// `permissions` of its settings.
    pub fn claude(&mut self, v: &Value, servers: Known<'_>, only: Option<&Path>) {
        self.each(v, |out, verdict, r| {
            out.claudes(verdict, r, servers, only);
        });
    }

    fn claudes(&mut self, verdict: Verdict, r: &str, servers: Known<'_>, only: Option<&Path>) {
        let allows = verdict == Verdict::Allow;
        let Some((tool, inner)) = parts(r) else {
            return self.unclear(verdict, r);
        };
        if tool.contains('*') && !tool.starts_with("mcp__") {
            return self.claudes_many(verdict, r, tool, inner, servers, only);
        }
        let whole = inner.is_empty() || inner == "*";
        let commands = |why| Missing {
            commands: Some(why),
            ..Missing::default()
        };
        let files = |why| Missing {
            files: Some(why),
            ..Missing::default()
        };
        if tool.starts_with("mcp__") {
            return match allows {
                true => self.claude_lets(r, tool, inner, servers.its, only),
                false => self.claude_holds(verdict, r, tool, inner, servers, only),
            };
        }
        match tool {
            "Bash" if whole => self.take(verdict, "bash".to_owned(), only),
            "Bash" if is_parameter(inner) => self.lack(verdict, r, NOT_ALIKE, commands),
            "Bash" => match command(inner, allows) {
                Ok(_) if allows && runs_others(inner) => self.leave(verdict, r, RUNS_OTHERS),
                Ok(c) => self.take(verdict, c, only),
                Err(why) => self.lack(verdict, r, why, commands),
            },
            "WebFetch" | "WebSearch" if whole => {
                let own = if tool == "WebFetch" {
                    "web_fetch"
                } else {
                    "web_search"
                };
                self.take(verdict, own.to_owned(), only);
            }
            "WebFetch" | "WebSearch" => self.lack(verdict, r, NO_ADDRESS, |why| Missing {
                web: Some(why),
                ..Missing::default()
            }),
            "Agent" | "Task" if whole && !allows => {
                self.take(verdict, "agent".to_owned(), only);
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" if allows => {
                self.leave(verdict, r, NO_EDITS);
            }
            "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Glob" | "Grep" | "LS"
                if !allows =>
            {
                self.lack(verdict, r, NO_FILES, files);
            }
            "Read" | "Glob" | "Grep" | "LS" | "Agent" | "Task" | "Skill" | "TodoWrite"
                if allows =>
            {
                self.leave(verdict, r, NO_NEED);
            }
            "Agent" | "Task" => self.leave(verdict, r, NOT_ALIKE),
            _ if allows || CLAUDES_ALONE.contains(&tool) => {
                self.leave(verdict, r, "cheaphand has no such tool");
            }
            _ => self.unclear(verdict, r),
        }
    }

    /// A rule with a pattern for the name of the tool, which only holds back there.
    fn claudes_many(
        &mut self,
        verdict: Verdict,
        r: &str,
        tool: &str,
        inner: &str,
        servers: Known<'_>,
        only: Option<&Path>,
    ) {
        if verdict == Verdict::Allow {
            return self.leave(verdict, r, NOT_ALIKE);
        }
        let mut found = CLAUDES_ALONE.iter().any(|t| fits(tool, t));
        for t in ["Bash", "WebFetch", "WebSearch", "Agent"] {
            if fits(tool, t) {
                found = true;
                let one = if inner.is_empty() {
                    t.to_owned()
                } else {
                    format!("{t}({inner})")
                };
                self.claudes(verdict, &one, servers, only);
            }
        }
        const ON_FILES: [&str; 8] = [
            "Read",
            "Edit",
            "Write",
            "MultiEdit",
            "NotebookEdit",
            "Glob",
            "Grep",
            "LS",
        ];
        if ON_FILES.iter().any(|t| fits(tool, t)) {
            found = true;
            self.lack(verdict, r, NO_FILES, |why| Missing {
                files: Some(why),
                ..Missing::default()
            });
        }
        // It may be the beginning of `mcp__`, or `*wipe`.
        if "mcp__".starts_with(tool.split('*').next().unwrap_or_default()) {
            found = true;
            self.claude_holds(verdict, r, tool, inner, servers, only);
        }
        if !found {
            self.unclear(verdict, r);
        }
    }

    /// A rule that holds back tools of servers, as `mcp__SERVER__TOOL`, in which a star may stand
    /// anywhere. Each server that it may be about gets one of its own.
    fn claude_holds(
        &mut self,
        verdict: Verdict,
        r: &str,
        name: &str,
        inner: &str,
        servers: Known<'_>,
        only: Option<&Path>,
    ) {
        let mut some = Vec::new();
        for s in servers.its.iter().chain(servers.others) {
            for tools in tools_of(name, &s.told) {
                some.push((s.is.server.clone(), tools));
            }
        }
        // One that is set up later may have that name, too.
        if ["*", "mcp__*"].contains(&name) {
            some.push(("*".to_owned(), "*".to_owned()));
        }
        let open = name.contains('*');
        if !inner.is_empty() || (some.is_empty() && open) {
            // What it is about can't be said here.
            return self.lack(verdict, r, NOT_ALIKE, |why| {
                let of = |s: &(String, String)| (s.0.clone(), why.clone());
                let mut servers: Vec<_> = some.iter().map(of).collect();
                if servers.is_empty() {
                    servers.push(("*".to_owned(), why.clone()));
                }
                Missing {
                    servers,
                    ..Missing::default()
                }
            });
        }
        if !open {
            let bare = name.trim_start_matches("mcp__");
            let (s, t) = bare.split_once("__").unwrap_or((bare, ""));
            let t = if t.is_empty() { "*" } else { t };
            some.push((s.to_owned(), t.to_owned()));
        }
        for (server, tools) in some {
            self.put(verdict, format!("{server}/{tools}"), only, None);
        }
    }

    /// A rule that lets a server's tools run. It is about one server, by its whole name.
    fn claude_lets(
        &mut self,
        r: &str,
        name: &str,
        inner: &str,
        servers: &[Named],
        only: Option<&Path>,
    ) {
        let allow = Verdict::Allow;
        let of = |s: &Named| {
            let rest = name.strip_prefix("mcp__")?.strip_prefix(&*s.told)?;
            // It takes the first `__` for the end of the server's name, but where a star follows.
            let whole = !s.told.contains("__") && !s.told.ends_with('_');
            let tools = match rest {
                "" if !whole => return None,
                "" => "*",
                _ => rest.strip_prefix("__")?,
            };
            let tools = if tools.is_empty() { "*" } else { tools };
            Some((s.is.clone(), tools.to_owned()))
        };
        let mut found: Vec<_> = servers.iter().filter_map(of).collect();
        found.dedup();
        match (found.pop(), found.is_empty()) {
            _ if !inner.is_empty() => self.leave(allow, r, NOT_ALIKE),
            (None, _) => self.leave(allow, r, NO_SERVER),
            (Some((s, tools)), true) => {
                let rule = format!("{}/{tools}", s.server);
                self.put(allow, rule, only, Some(s));
            }
            _ => self.leave(allow, r, "several servers there may be meant by it"),
        }
    }

    // ------------------------------------------------------------ Copilot CLI

    /// What it was told to run without asking in one project, the `tool_approvals` of a location.
    pub fn copilot(&mut self, approvals: &[Value], servers: &[Named], at: &Path) {
        let allow = Verdict::Allow;
        for a in approvals {
            match a.text("kind") {
                "commands" => {
                    for c in a.texts("commandIdentifiers") {
                        match copilots(&c) {
                            Ok(rule) => self.take(allow, rule, Some(at)),
                            Err(why) => self.leave(allow, &c, why),
                        }
                    }
                }
                "mcp" => {
                    let server = a.text("serverName");
                    let tool = match a.at("toolName") {
                        Value::Null => "*",
                        t => t.as_str().unwrap_or_default(),
                    };
                    let rule = format!("{server}/{tool}");
                    if servers.iter().any(|s| s.is.server == server) && !tool.is_empty() {
                        self.put(allow, rule, Some(at), Some(any_of(server)));
                    } else {
                        self.leave(allow, &rule, NO_SERVER);
                    }
                }
                "read" => self.leave(allow, "read", NO_NEED),
                "write" => self.leave(allow, "write", NO_EDITS),
                other => self.leave(allow, other, "cheaphand has no such tool"),
            }
        }
    }

    // ------------------------------------------------------------ Antigravity

    /// `permissions` of its settings.
    pub fn agy(&mut self, v: &Value, servers: &[Named], only: Option<&Path>) {
        self.each(v, |out, verdict, r| {
            out.agys(verdict, r, servers, only);
        });
    }

    fn agys(&mut self, verdict: Verdict, r: &str, servers: &[Named], only: Option<&Path>) {
        let allows = verdict == Verdict::Allow;
        let Some((action, target)) = r
            .split_once('(')
            .and_then(|(a, t)| Some((a, t.strip_suffix(')')?.trim())))
            .filter(|(a, t)| !a.contains(' ') && !t.is_empty())
        else {
            return self.unclear(verdict, r);
        };
        let missing = |commands: bool, files: bool| {
            move |why: String| Missing {
                commands: commands.then(|| why.clone()),
                files: files.then_some(why),
                ..Missing::default()
            }
        };
        match action {
            "command" if target == "*" => self.take(verdict, "bash".to_owned(), only),
            "command" if target.starts_with("regex:") => {
                self.lack(verdict, r, NOT_ALIKE, missing(true, false));
            }
            "command" => match prefix(target, allows) {
                Ok(_) if allows && WRAPPERS.contains(&first(target)) => {
                    self.leave(verdict, r, RUNS_OTHERS);
                }
                Ok(c) => self.take(verdict, c, only),
                Err(why) => self.lack(verdict, r, why, missing(true, false)),
            },
            "mcp" if target == "*" && !allows => self.take(verdict, "*/*".to_owned(), only),
            "mcp" if target == "*" => {
                for s in servers {
                    let of = Some(s.is.clone());
                    self.put(verdict, format!("{}/*", s.is.server), only, of);
                }
            }
            "mcp" => {
                let (server, tool) = target.split_once('/').unwrap_or((target, "*"));
                let known = servers.iter().any(|s| s.is.server == server);
                if allows && !known {
                    return self.leave(verdict, r, NO_SERVER);
                }
                self.put(
                    verdict,
                    format!("{server}/{tool}"),
                    only,
                    Some(any_of(server)),
                );
            }
            "read_file" if allows => self.leave(verdict, r, NO_NEED),
            "write_file" if allows => self.leave(verdict, r, NO_EDITS),
            "read_file" | "write_file" => self.lack(verdict, r, NO_FILES, missing(false, true)),
            "read_url" | "execute_url" | "download_url" => {
                self.lack(verdict, r, NO_ADDRESS, |why| Missing {
                    web: Some(why),
                    ..Missing::default()
                });
            }
            "unsandboxed" => self.lack(verdict, r, NOT_ALIKE, missing(true, false)),
            _ if allows => self.leave(verdict, r, "cheaphand has no such tool"),
            _ => self.unclear(verdict, r),
        }
    }
}

/// A server as the rules of `tool` name it. `plugin` is the one that brings it.
pub(crate) fn named(tool: Tool, plugin: &str, server: &str) -> Named {
    if tool != Tool::Claude {
        return Named {
            told: server.to_owned(),
            is: any_of(server),
        };
    }
    let told = match plugin {
        "" => told(server),
        p => told(&format!("plugin_{p}_{server}")),
    };
    Named {
        told,
        is: Source {
            server: server.to_owned(),
            plugin: Some(plugin.to_owned()),
        },
    }
}

fn any_of(server: &str) -> Source {
    Source {
        server: server.to_owned(),
        plugin: None,
    }
}

/// The name of a server or of its tool as a model is told it, which has no other signs than these.
pub(crate) fn told(name: &str) -> String {
    let fine = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
    { name.chars() }
        .map(|c| if fine(c) { c } else { '_' })
        .collect()
}

/// Which tools of the server that is told as `server` the pattern `name` may be about, as patterns
/// for their names.
fn tools_of(name: &str, server: &str) -> Vec<String> {
    // `mcp__a` is about the server `a__b` as well.
    let above = server.match_indices("__").map(|(at, _)| &server[..at]);
    if { above }.any(|s| {
        name.strip_prefix("mcp__")
            .is_some_and(|n| n == s || n == format!("{s}__"))
    }) {
        return vec!["*".to_owned()];
    }
    let server = format!("mcp__{server}");
    let mut out = Vec::new();
    if fits(name, &server) {
        out.push("*".to_owned());
    }
    for (at, _) in name.match_indices("__") {
        if fits(&name[..at], &server) {
            let tool = &name[at + 2..];
            out.push(if tool.is_empty() { "*" } else { tool }.to_owned());
        }
    }
    // A star may stand for the end of the server's name and the beginning of the tool's.
    let begins = format!("{server}__");
    for (at, _) in name.match_indices('*') {
        if fits(&name[..=at], &begins) {
            out.push(name[at..].to_owned());
        }
    }
    out.sort();
    out.dedup();
    if out.iter().any(|t| t == "*") {
        out = vec!["*".to_owned()];
    }
    out
}

/// `Tool` or `Tool(what)`, if it is written so.
fn parts(r: &str) -> Option<(&str, &str)> {
    let (tool, inner) = match r.split_once('(') {
        Some((t, rest)) => (t.trim_end(), rest.strip_suffix(')')?.trim()),
        None => (r, ""),
    };
    let odd = |c: char| c.is_whitespace() || "(),".contains(c);
    (!tool.is_empty() && !tool.contains(odd)).then_some((tool, inner))
}

/// Tools of Claude Code that cheaphand has no other way for, so that nothing here is let run by what
/// is forbidden with them.
const CLAUDES_ALONE: [&str; 63] = [
    "Artifact",
    "AskUserQuestion",
    "BashOutput",
    "Brief",
    "Cd",
    "CodeHost",
    "Config",
    "CronCreate",
    "CronDelete",
    "CronList",
    "EndConversation",
    "EnterPlanMode",
    "EnterWorktree",
    "ExitPlanMode",
    "ExitWorktree",
    "KillBash",
    "KillShell",
    "LSP",
    "ListAgents",
    "ListConnectors",
    "ListMcpResourcesTool",
    "ListPlugins",
    "ListSkills",
    "McpEvents",
    "Monitor",
    "NotebookRead",
    "PowerShell",
    "PushNotification",
    "REPL",
    "ReadMcpResourceDirTool",
    "ReadMcpResourceTool",
    "ReadNotifications",
    "RemoteTrigger",
    "ReportFindings",
    "ScheduleWakeup",
    "SearchMcpRegistry",
    "SearchPlugins",
    "SearchSkills",
    "SendFeedback",
    "SendMessage",
    "SendUserFile",
    "ShareOnboardingGuide",
    "Skill",
    "SlashCommand",
    "Sleep",
    "StructuredOutput",
    "SubagentHandback",
    "SuggestConnectors",
    "SuggestPluginInstall",
    "SuggestSkills",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskOutput",
    "TaskStop",
    "TaskUpdate",
    "TeamCreate",
    "TeamDelete",
    "TodoRead",
    "TodoWrite",
    "ToolSearch",
    "WaitForMcpServers",
    "Workflow",
];

fn first(command: &str) -> &str {
    command.split([' ', ':', '*']).next().unwrap_or_default()
}

/// What runs its arguments and is no part of a command to Antigravity.
const WRAPPERS: [&str; 5] = ["env", "nice", "nohup", "timeout", "sudo"];

/// Claude Code asks about these, whatever a rule for all of their uses says.
fn runs_others(inner: &str) -> bool {
    let program = first(inner);
    let some = ["find", "flock", "ionice", "setsid", "watch"].contains(&program);
    // Before the star comes what limits the rule, and in `* --version` there is nothing.
    (some && inner.contains('*')) || program.is_empty()
}

/// `run_in_background:true` is about how a command is called, and not a command.
fn is_parameter(inner: &str) -> bool {
    const NAMES: [&str; 6] = [
        "command",
        "dangerouslyDisableSandbox",
        "description",
        "run_in_background",
        "timeout",
        "allowed_domains",
    ];
    let named = inner.split_once(':');
    named.is_some_and(|(n, v)| NAMES.contains(&n.trim()) && v != "*")
}

/// Whether the text of a rule means the same to cheaphand, letter by letter.
fn plain(text: &str, allows: bool) -> Result<(), &'static str> {
    // Quotes are taken out before a rule is looked at here, and not there.
    if text.contains(['"', '\'', '\\', '\n']) {
        return Err(NOT_ALIKE);
    }
    // There a line is taken apart first, so that a rule for several commands fits none.
    if allows && text.contains(['&', '|', ';', '<', '>', '$', '`']) {
        return Err(NOT_ALIKE);
    }
    Ok(())
}

/// What is between the parentheses of `Bash(…)`.
fn command(inner: &str, allows: bool) -> Result<String, &'static str> {
    plain(inner, allows)?;
    // `npm run *` is also `npm run`, but only where this is its only star.
    let stem = inner.strip_suffix(" *").filter(|s| !s.contains('*'));
    Ok(match stem {
        Some(s) => format!("bash({s}:*)"),
        None => format!("bash({inner})"),
    })
}

/// The words that a command begins with, in which a star is only a star.
fn prefix(target: &str, allows: bool) -> Result<String, &'static str> {
    plain(target, allows)?;
    if target.contains('*') {
        return Err(NOT_ALIKE);
    }
    let words: Vec<_> = target.split_whitespace().collect();
    Ok(format!("bash({}:*)", words.join(" ")))
}

/// Programs of which Copilot CLI takes the word after the name as a part of it, as its help has them.
const WITH_SUB: [&str; 11] = [
    "cargo", "dotnet", "gh", "git", "go", "gradle", "mvn", "npm", "pip", "pnpm", "yarn",
];

/// A command as Copilot CLI saves it. It knows one by its program, or by that and the next word, so
/// that `git push` is every push. Tried with 1.0.129.
fn copilots(id: &str) -> Result<String, &'static str> {
    plain(id, true)?;
    if let Some(stem) = id.strip_suffix(":*") {
        return if stem.contains('*') {
            Err(NOT_ALIKE)
        } else {
            Ok(format!("bash({stem}:*)"))
        };
    }
    if id.contains('*') {
        return Err(NOT_ALIKE);
    }
    let words: Vec<_> = id.split_whitespace().collect();
    let sub = words.first().is_some_and(|w| WITH_SUB.contains(w));
    Ok(match words.len() {
        0 => return Err(NOT_ALIKE),
        1 if !sub => format!("bash({id}:*)"),
        2 if sub => format!("bash({id}:*)"),
        _ => format!("bash({id})"),
    })
}
