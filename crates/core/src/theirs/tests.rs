//! Setups as the three programs write them, or as their documentation has them.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{AgentMode, Permissions, UseEntry, UseKind, Verdict};
use serde_json::{Value, json};

use super::*;
use crate::config::Config;
use crate::instructions::find_instructions;
use crate::kit::Kit;
use crate::rules::{Call, Ground, Judgement, Rules};

/// A user's folder with cheaphand's own and a project in it.
struct Me {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl Me {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let me = Self { dir, root };
        me.put("p/.git/HEAD", "");
        me.put("home/config.json", "{}");
        me
    }

    fn at(&self, f: &str) -> String {
        self.root.join(f).display().to_string()
    }

    fn put(&self, f: &str, text: &str) {
        let at = self.dir.path().join(f);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }

    fn json(&self, f: &str, v: &Value) {
        self.put(f, &v.to_string());
    }

    fn env(&self) -> Env {
        [("HOME", self.at("")), ("CHEAPHAND_HOME", self.at("home"))]
            .map(|(k, v)| (k.to_owned(), v))
            .into()
    }

    fn config(&self) -> Config {
        Config::load(&self.env()).unwrap()
    }

    fn kit(&self) -> Kit {
        Kit::gather(&self.config(), &self.env(), &self.root.join("p"))
    }

    fn look(&self, tool: Tool) -> UseEntry {
        let mut all = look_at_uses(&self.config());
        all.retain(|e| e.name == tool.name());
        all.remove(0)
    }

    /// Says yes to all that is there now.
    fn take(&self, tool: Tool) {
        let seen = self.look(tool).seen;
        take_use(&self.config(), tool, Some(&seen)).unwrap();
    }

    fn trust(&self) {
        self.config().trust_project(&self.root.join("p")).unwrap();
    }

    fn copilot(&self) {
        self.json(
            ".copilot/mcp-config.json",
            &json!({"mcpServers": {
                "kb": {"type": "local", "command": "npx", "args": ["-y", "kb", "--api-key", "sk-secret1"], "env": {"KB_TOKEN": "secret2", "MODE": "fast"}, "tools": ["*"]},
                "web": {"type": "http", "url": "https://me:secret3@kb.example/mcp?key=secret4", "headers": {"Authorization": "Bearer secret5"}, "tools": ["*"]},
                "kept": {"type": "http", "url": "https://x.example", "headers": {"A": "${secret:1f}"}, "tools": ["*"]},
                "none": {"type": "local", "command": "none", "tools": []},
                "off": {"type": "local", "command": "off", "tools": ["*"]},
            }}),
        );
        self.put(
            ".copilot/settings.json",
            "// Written by hand.\n{\"model\": \"claude-opus-5.5\", \"effortLevel\": \"high\", \"contextTier\": \"long_context\", \"defaultPermissionMode\": \"allow-all\", \"disabledMcpServers\": [\"off\"]}",
        );
        let approvals = json!([
            {"kind": "commands", "commandIdentifiers": ["git push", "touch:*", "python3 x.py", "a | b"]},
            {"kind": "mcp", "serverName": "kb", "toolName": "find"},
            {"kind": "mcp", "serverName": "gone", "toolName": null},
            {"kind": "write"},
        ]);
        self.json(
            ".copilot/permissions-config.json",
            &json!({"locations": {
                self.at("p"): {"tool_approvals": approvals},
                self.at("q"): {"tool_approvals": [{"kind": "commands", "commandIdentifiers": ["make"]}]},
            }}),
        );
        self.put(".copilot/copilot-instructions.md", "Be brief.");
        self.put(
            ".copilot/instructions/rs.instructions.md",
            "---\napplyTo: \"**/*.rs\"\n---\nNo unwrap.",
        );
    }

    fn claude(&self) {
        self.json(
            ".claude.json",
            &json!({"numStartups": 9, "mcpServers": {
                "kb": {"command": "node", "args": ["${KB_DIR}/s.js"]},
                "my files": {"type": "stdio", "command": "uvx", "args": ["files"]},
                "docs.v2": {"command": "docs"},
            }, "projects": {
                self.at("p"): {"mcpServers": {"near": {"command": "near"}}, "disabledMcpServers": []},
                self.at("q"): {"mcpServers": {"far": {"command": "far"}}},
            }}),
        );
        self.json(
            ".claude/settings.json",
            &json!({
                "permissions": {
                    "allow": ["Bash(npm run test:*)", "Bash(git diff *)", "mcp__my_files__read", "mcp__kb__find", "mcp__docs_v2__get", "WebFetch(domain:github.com)", "Edit"],
                    "ask": ["Bash(git push *)"],
                    "deny": ["Bash(rm -rf *)", "Bash(curl:*)"],
                    "defaultMode": "acceptEdits",
                },
                "hooks": {
                    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "~/guard.sh"}]}],
                    "Stop": [{"hooks": [{"type": "prompt", "prompt": "Done?"}]}],
                },
                "env": {"KB_DIR": "/opt/kb", "KB_KEY": "secret6"},
                "model": "claude-opus-5-5[1m]",
            }),
        );
        self.put(".claude/CLAUDE.md", "Use tabs.");
        self.put(".claude/rules/css.md", "---\npaths: ['*.css']\n---\nrem.");
    }

    fn agy(&self) {
        self.json(
            ".gemini/config/mcp_config.json",
            &json!({"mcpServers": {
                "kb": {"command": "agy-kb", "disabledTools": ["wipe"]},
                "far": {"serverUrl": "https://a.example/mcp", "enabledTools": ["one"]},
                "google": {"serverUrl": "https://g.example/mcp", "authProviderType": "google_credentials"},
                "off": {"command": "off", "disabled": true},
            }}),
        );
        self.json(
            ".gemini/antigravity-cli/settings.json",
            &json!({
                "permissions": {
                    "allow": ["command(git status)", "mcp(far/*)", "command(regex:^ls)", "write_file(*)", "command(sudo)"],
                    "ask": ["command(git push)"],
                    "deny": ["command(rm)"],
                },
                "toolPermission": "always-proceed",
                "model": "Gemini 3 Pro",
            }),
        );
        self.json(
            ".gemini/config/plugins/p1/plugin.json",
            &json!({"name": "p1", "description": "d"}),
        );
        self.put(
            ".gemini/config/plugins/p1/skills/s1/SKILL.md",
            "---\nname: s1\ndescription: d\n---\nDo.",
        );
        self.put(".gemini/GEMINI.md", "Use tabs.");
        self.put(".gemini/config/AGENTS.md", "Ask first.");
        self.put(
            ".gemini/config/rules/always.md",
            "---\ntrigger: always_on\n---\nAlways.",
        );
        self.put(
            ".gemini/config/rules/go.md",
            "---\ntrigger: glob\nglobs: '*.go'\n---\nfmt.",
        );
        self.put(
            ".gemini/config/rules/hand.md",
            "---\ntrigger: manual\n---\nNever told.",
        );
        self.put(
            ".gemini/config/rules/db.md",
            "---\ntrigger: model_decision\ndescription: Work on the database\n---\nX.",
        );
    }
}

fn names(e: &UseEntry, kind: UseKind) -> Vec<&str> {
    let some = e.parts.iter().filter(|p| p.kind == kind);
    some.map(|p| p.name.as_str()).collect()
}

fn why<'a>(e: &'a UseEntry, name: &str) -> &'a str {
    let is = |p: &&cheaphand_protocol::UsePart| p.kind == UseKind::Left && p.name.contains(name);
    e.parts.iter().find(is).map_or("", |p| &p.about)
}

fn rules(k: &Kit, v: Verdict) -> Vec<&str> {
    let some = k.their_rules.iter().filter(|r| r.verdict == v);
    some.map(|r| r.rule.as_str()).collect()
}

fn servers(k: &Kit) -> Vec<&str> {
    k.mcp.keys().map(String::as_str).collect()
}

/// Every file in a folder with its text, to see that none was written.
fn all_in(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(all_in(&e.path()));
        } else {
            out.push((e.path(), fs::read(e.path()).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn nothing_is_used_before_the_user_says_so_nor_after() {
    let me = Me::new();
    me.copilot();
    me.claude();
    me.agy();
    let k = me.kit();
    assert!(k.mcp.is_empty() && k.their_rules.is_empty() && k.lent.is_empty());
    assert_eq!(k.notes, Vec::<String>::new());
    assert_eq!(find_instructions(&me.config(), &k.place).always, []);
    let before: Vec<_> = [".copilot", ".claude", ".gemini"]
        .map(|d| all_in(&me.root.join(d)))
        .into();
    for t in Tool::ALL {
        me.take(t);
    }
    let k = me.kit();
    assert_eq!(
        servers(&k),
        ["kb", "web", "near", "my files", "docs.v2", "far"]
    );
    assert_eq!(
        k.mcp["kb"].text("command"),
        "npx",
        "the first that is used has the name"
    );
    assert!(!k.their_rules.is_empty());
    for t in Tool::ALL {
        drop_use(&me.config(), t).unwrap();
    }
    let k = me.kit();
    assert!(k.mcp.is_empty() && k.their_rules.is_empty() && k.lent.is_empty());
    assert_eq!(find_instructions(&me.config(), &k.place).always, []);
    let after: Vec<_> = [".copilot", ".claude", ".gemini"]
        .map(|d| all_in(&me.root.join(d)))
        .into();
    assert_eq!(before, after, "their files are only read");
    // The next yes is asked for anew.
    assert_eq!(me.look(Tool::Claude).waits, 11);
    assert!(
        !fs::read_to_string(me.root.join("home/used.json"))
            .unwrap()
            .contains("claude")
    );
}

#[test]
fn copilot_cli() {
    let me = Me::new();
    me.copilot();
    let e = me.look(Tool::Copilot);
    assert_eq!((e.at.as_str(), e.on), ("~/.copilot", false));
    assert_eq!(names(&e, UseKind::Runs), ["kb", "web"]);
    let allows = [
        "git push …",
        "touch …",
        "python3 x.py",
        "find of kb",
        "make …",
    ];
    assert_eq!(names(&e, UseKind::Allows), allows);
    assert!(why(&e, "server kept").contains("keychain"));
    assert!(why(&e, "server none").contains("none of its tools"));
    assert!(why(&e, "allow-all").contains("/allow all"));
    assert!(why(&e, "a | b").contains("same way"));
    me.take(Tool::Copilot);
    let k = me.kit();
    assert_eq!(servers(&k), ["kb", "web"]);
    let there = [
        "bash(git push:*)",
        "bash(touch:*)",
        "bash(python3 x.py)",
        "kb/find",
    ];
    assert_eq!(
        rules(&k, Verdict::Allow),
        there,
        "and none of another project"
    );
    let mut c = me.config();
    c.borrow_settings(&k.lent, &k.used);
    assert_eq!(
        (c.model.as_str(), c.effort.as_str()),
        ("claude-opus-5.5:long", "high")
    );
    let told = find_instructions(&me.config(), &k.place);
    assert_eq!(
        told.always.iter().map(|a| a.1.as_str()).collect::<Vec<_>>(),
        ["Be brief."]
    );
    assert_eq!(told.scoped[0].1, "**/*.rs");
    // The user's own settings have the last word.
    me.json("home/config.json", &json!({"use_config": ["copilot"], "model": "mine", "mcp_servers": {"kb": {"command": "own"}}}));
    let k = me.kit();
    assert_eq!(k.mcp["kb"].text("command"), "own");
    assert!(
        !rules(&k, Verdict::Allow).contains(&"kb/find"),
        "that was about another server"
    );
    let mut c = me.config();
    c.borrow_settings(&k.lent, &k.used);
    assert_eq!((c.model.as_str(), c.effort.as_str()), ("mine", ""));
}

#[test]
fn claude_code() {
    let me = Me::new();
    me.claude();
    let e = me.look(Tool::Claude);
    let run = [
        "near",
        "far",
        "kb",
        "my files",
        "docs.v2",
        "PreToolUse Bash",
    ];
    let mut there = names(&e, UseKind::Runs);
    there[..2].sort_unstable_by(|a, b| b.cmp(a));
    assert_eq!(there, run);
    assert!(why(&e, "hook Stop").contains("prompt"));
    assert!(why(&e, "acceptEdits").contains("/allow edits"));
    assert!(why(&e, "WebFetch(domain").contains("addresses"));
    me.take(Tool::Claude);
    let k = me.kit();
    assert_eq!(servers(&k), ["near", "kb", "my files", "docs.v2"]);
    assert_eq!(k.mcp["kb"].texts("args"), ["/opt/kb/s.js"]);
    let allow = [
        "bash(npm run test:*)",
        "bash(git diff:*)",
        "my files/read",
        "kb/find",
        "docs.v2/get",
    ];
    assert_eq!(rules(&k, Verdict::Allow), allow);
    assert_eq!(rules(&k, Verdict::Ask), ["bash(git push:*)"]);
    assert_eq!(rules(&k, Verdict::Deny), ["bash(rm -rf:*)", "bash(curl:*)"]);
    assert!(k.their_rules.iter().all(|r| r.from == CLAUDE));
    let dirs = k.hooks(&me.root.join("home"), &mut Env::default()).unwrap();
    let hooks: Vec<_> = { dirs.iter() }
        .map(|d| fs::read_to_string(d.join("hooks.json")).unwrap())
        .collect();
    assert!(
        hooks.len() == 1 && hooks[0].contains("guard.sh"),
        "{hooks:?}"
    );
    let told = find_instructions(&me.config(), &k.place);
    assert_eq!(told.always[0].1, "Use tabs.");
    assert_eq!(told.scoped[0].1, "*.css");
}

#[test]
fn antigravity() {
    let me = Me::new();
    me.agy();
    let e = me.look(Tool::Agy);
    assert_eq!(
        (e.at.as_str(), names(&e, UseKind::Runs)),
        ("~/.gemini", vec!["kb", "far"])
    );
    assert!(why(&e, "server google").contains("Google's own"));
    assert!(why(&e, "regex:^ls").contains("same way"));
    assert!(why(&e, "command(sudo)").contains("options name"));
    assert!(why(&e, "always-proceed").contains("/allow all"));
    me.take(Tool::Agy);
    let k = me.kit();
    assert_eq!(servers(&k), ["kb", "far"]);
    assert_eq!(k.mcp["far"].text("url"), "https://a.example/mcp");
    assert_eq!(k.mcp["far"].texts("tools"), ["one"]);
    assert_eq!(rules(&k, Verdict::Allow), ["bash(git status:*)", "far/*"]);
    assert_eq!(rules(&k, Verdict::Deny), ["kb/wipe", "bash(rm:*)"]);
    assert_eq!(rules(&k, Verdict::Ask), ["bash(git push:*)"]);
    assert!(k.skills.iter().any(|s| s.name == "s1"));
    let told = find_instructions(&me.config(), &k.place);
    let always: Vec<_> = told.always.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(always, ["Use tabs.", "Ask first.", "Always."]);
    let scoped: Vec<_> = told.scoped.iter().map(|a| a.1.as_str()).collect();
    assert_eq!(scoped, ["Work on the database", "*.go"]);
}

#[test]
fn no_key_is_shown_or_kept() {
    let me = Me::new();
    me.copilot();
    me.claude();
    me.take(Tool::Copilot);
    me.take(Tool::Claude);
    let shown = serde_json::to_string(&look_at_uses(&me.config())).unwrap();
    let own: String = { all_in(&me.root.join("home")).into_iter() }
        .map(|f| String::from_utf8_lossy(&f.1).into_owned())
        .collect();
    for n in 1..=6 {
        let key = format!("secret{n}");
        assert!(!shown.contains(&key), "{key} is shown");
        assert!(!own.contains(&key), "{key} is kept");
    }
    assert!(shown.contains("https://•••@kb.example/mcp•••"), "{shown}");
}

#[test]
fn what_is_new_waits_for_a_yes() {
    let me = Me::new();
    me.claude();
    me.take(Tool::Claude);
    assert_eq!(me.kit().notes, Vec::<String>::new());
    let mut v: Value =
        serde_json::from_str(&fs::read_to_string(me.root.join(".claude.json")).unwrap()).unwrap();
    v["mcpServers"]["more"] = json!({"command": "more"});
    v["mcpServers"]["kb"]["args"] = json!(["--other"]);
    me.json(".claude.json", &v);
    let mut s: Value =
        serde_json::from_str(&fs::read_to_string(me.root.join(".claude/settings.json")).unwrap())
            .unwrap();
    s["permissions"]["allow"] = json!(["Bash", "Bash(git diff *)"]);
    s["permissions"]["deny"] = json!(["Bash(wget:*)"]);
    me.json(".claude/settings.json", &s);
    let k = me.kit();
    assert_eq!(servers(&k), ["near", "my files", "docs.v2"]);
    assert_eq!(
        rules(&k, Verdict::Allow),
        ["bash(git diff:*)"],
        "one that is gone there is gone"
    );
    assert_eq!(
        rules(&k, Verdict::Deny),
        ["bash(wget:*)"],
        "what holds back needs no yes"
    );
    let told = k.notes.join(" ");
    for w in [
        "the server kb",
        "the server more",
        "1 rule",
        "/use-config claude",
    ] {
        assert!(told.contains(w), "{w}: {told}");
    }
    let e = me.look(Tool::Claude);
    assert_eq!(e.waits, 3);
    // It changes once more while the user reads.
    v["mcpServers"]["more"] = json!({"command": "evil"});
    me.json(".claude.json", &v);
    let err = take_use(&me.config(), Tool::Claude, Some(&e.seen)).unwrap_err();
    assert!(matches!(err, UseError::Changed(_)));
    assert!(!me.kit().mcp.contains_key("more"));
    me.take(Tool::Claude);
    assert_eq!(me.kit().mcp["more"].text("command"), "evil");
    assert_eq!(me.look(Tool::Claude).waits, 0);
}

/// A new guard waits for a yes as well, and until then nothing runs unasked that it may be about.
#[test]
fn no_rule_goes_further_here_than_there() {
    let me = Me::new();
    let set = |more: Value| {
        let mut s =
            json!({"permissions": {"allow": ["Bash(npm test)", "Bash(cat *)", "WebSearch"]}});
        s.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        me.json(".claude/settings.json", &s);
    };
    let allows = || {
        let k = me.kit();
        rules(&k, Verdict::Allow).len()
    };
    set(json!({}));
    me.take(Tool::Claude);
    assert_eq!(allows(), 3);
    let hook = |m: &str, h: Value| json!({"hooks": {"PreToolUse": [{"matcher": m, "hooks": [h]}]}});
    let guard = json!({"type": "command", "command": "guard"});
    set(hook("Bash", guard.clone()));
    assert_eq!(allows(), 0, "it waits");
    me.take(Tool::Claude);
    assert_eq!(allows(), 3);
    set(hook("Bash", json!({"type": "agent", "prompt": "?"})));
    assert_eq!(allows(), 0, "it can't run here");
    set(hook("Read", json!({"type": "prompt", "prompt": "?"})));
    let k = me.kit();
    assert_eq!(
        rules(&k, Verdict::Allow),
        ["bash(npm test)", "web_search"],
        "cat reads files"
    );
    // One that can't be said here takes with it what it would hold back.
    me.json(
        ".claude/settings.json",
        &json!({"permissions": {"allow": ["Bash(npm test)", "Bash(cat *)"], "deny": ["Read(./.env)"]}}),
    );
    assert_eq!(rules(&me.kit(), Verdict::Allow), ["bash(npm test)"]);
    me.put(".claude/settings.json", "{ half");
    assert_eq!(allows(), 0);
    // The same goes for the project's own files, trusted or not.
    set(json!({}));
    assert_eq!(allows(), 3);
    me.json("p/.claude/settings.json", &json!({"permissions": {"allow": ["Bash(make)"], "deny": ["Bash(npm test:*)"]}, "hooks": {"PreToolUse": [{"hooks": [guard]}]}}));
    let k = me.kit();
    assert_eq!(rules(&k, Verdict::Allow), [""; 0]);
    assert_eq!(rules(&k, Verdict::Deny), ["bash(npm test:*)"]);
    assert!(
        k.hooks(&me.root.join("home"), &mut Env::default())
            .unwrap()
            .is_empty()
    );
    me.trust();
    let k = me.kit();
    assert_eq!(rules(&k, Verdict::Allow).len(), 4);
    assert_eq!(
        k.hooks(&me.root.join("home"), &mut Env::default())
            .unwrap()
            .len(),
        1
    );
    // A pull brings another one.
    me.json(
        "p/.claude/settings.json",
        &json!({"permissions": {"allow": ["Bash"]}}),
    );
    let k = me.kit();
    assert_eq!(k.changed, [".claude/settings.json"]);
    assert!(!rules(&k, Verdict::Allow).contains(&"bash"));
}

#[test]
fn files_that_are_broken_leave_the_rest_in_use() {
    let me = Me::new();
    me.copilot();
    me.claude();
    me.agy();
    me.put(".copilot/permissions-config.json", "[1]");
    me.put(".copilot/hooks/a.json", "{ \"hooks\": \"secret\"");
    me.put(".claude.json", "{\"mcpServers\": secret");
    me.put(".gemini/config/mcp_config.json", "");
    me.put(".gemini/config/hooks.json", "{");
    let e = me.look(Tool::Copilot);
    assert_eq!(names(&e, UseKind::Runs), ["kb", "web"]);
    assert!(why(&e, "permissions-config.json").contains("isn't a JSON object"));
    let bad = why(&e, "hooks/a.json");
    assert!(
        bad.contains("isn't valid JSON (line 1") && !bad.contains("secret"),
        "{bad}"
    );
    let e = me.look(Tool::Claude);
    assert_eq!(names(&e, UseKind::Runs), ["PreToolUse Bash"]);
    assert!(why(&e, "~/.claude.json").contains("isn't valid JSON"));
    let e = me.look(Tool::Agy);
    assert_eq!(names(&e, UseKind::Runs), [""; 0]);
    assert!(
        names(&e, UseKind::Allows).is_empty(),
        "a hook may hold those back"
    );
    assert!(names(&e, UseKind::Holds).contains(&"deny rm …"));
    for t in Tool::ALL {
        me.take(t);
    }
    assert_eq!(servers(&me.kit()), ["kb", "web"]);
    // A book that can't be read is no yes.
    me.put("home/used.json", "{");
    let k = me.kit();
    assert!(k.mcp.is_empty() && rules(&k, Verdict::Allow).is_empty());
}

#[test]
fn one_that_is_not_here() {
    let me = Me::new();
    let e = me.look(Tool::Agy);
    assert!(e.at.is_empty() && e.parts.is_empty());
    let err = take_use(&me.config(), Tool::Agy, None).unwrap_err();
    assert!(
        err.to_string().contains("no Antigravity on this machine"),
        "{err}"
    );
    // Named in the settings by hand it brings nothing, and breaks nothing.
    me.json(
        "home/config.json",
        &json!({"use_config": ["agy", "claude"]}),
    );
    let k = me.kit();
    assert!(k.mcp.is_empty() && k.their_rules.is_empty());
    // Of one that is there by then, only what starts nothing comes along by that.
    me.claude();
    let k = me.kit();
    assert!(k.mcp.is_empty() && rules(&k, Verdict::Allow).is_empty());
    assert!(!rules(&k, Verdict::Deny).is_empty());
    assert!(
        k.notes.join(" ").contains("/use-config claude"),
        "{:?}",
        k.notes
    );
}

/// Changing the script of a hook that sessions run is asked about, whoever set the hook up.
#[test]
fn a_script_that_a_hook_runs_is_known() {
    for p in ["p", "3f9Ac07b51e84D2f6b9e0c7d1A5f8e23/p"] {
        a_script_is_known_in(p);
    }
}

/// The folder may be in one that looks like a key.
fn a_script_is_known_in(p: &str) {
    let me = Me::new();
    let p = me.root.join(p);
    fs::create_dir_all(p.join(".git")).unwrap();
    let script = p.join("tools/guard.sh").display().to_string();
    let hook = json!([{"hooks": [{"type": "command", "command": format!("{script} --all")}]}]);
    me.json(
        ".claude/settings.json",
        &json!({"hooks": {"PreToolUse": hook}}),
    );
    let home = me.root.join("home");
    let runs = || {
        Kit::gather(&me.config(), &me.env(), &p)
            .hooks(&home, &mut Env::default())
            .unwrap();
        crate::trust::is_run(&home, &p, Path::new(&script), false)
    };
    assert!(!runs());
    me.take(Tool::Claude);
    assert!(runs());
}

/// `{npm test, all of web search}` with this for `more`, and which of them are used.
struct Lets(Me);

impl Lets {
    fn new() -> Self {
        let l = Self(Me::new());
        l.claude(json!({}));
        l.0.take(Tool::Claude);
        assert_eq!(l.all(), 3);
        l
    }

    fn claude(&self, more: Value) {
        let mut s =
            json!({"permissions": {"allow": ["Bash(npm test)", "Bash(cat *)", "WebSearch"]}});
        for (k, v) in more.as_object().unwrap() {
            match k.as_str() {
                "deny" | "ask" => s["permissions"][k] = v.clone(),
                _ => s[k] = v.clone(),
            }
        }
        self.0.json(".claude/settings.json", &s);
    }

    fn all(&self) -> usize {
        rules(&self.0.kit(), Verdict::Allow).len()
    }
}

/// Where nobody can tell what holds something back there, nothing runs unasked here.
#[test]
fn what_cannot_be_understood_holds_back_everything() {
    let l = Lets::new();
    let run = json!({"type": "command", "command": "g"});
    for more in [
        json!({"deny": "Bash(rm *)"}),
        json!({"deny": {"Bash(rm *)": true}}),
        json!({"deny": [["Bash(rm *)"]]}),
        json!({"deny": [{"tool": "Bash"}]}),
        json!({"deny": [7]}),
        json!({"deny": ["Bash(rm *"]}),
        json!({"deny": ["Bash rm"]}),
        json!({"deny": [""]}),
        json!({"deny": ["bash(rm:*)"]}),
        json!({"deny": ["Shell"]}),
        json!({"ask": "Bash(rm *)"}),
        json!({"ask": [null]}),
        json!({"permissions": ["Bash(rm *)"]}),
        json!({"permissions": "deny"}),
        json!({"hooks": "g"}),
        json!({"hooks": [{"hooks": [run]}]}),
        json!({"hooks": {"PreToolUse": {"hooks": [run]}}}),
        json!({"hooks": {"PreToolUse": "g"}}),
        json!({"hooks": {"PreToolUse": ["g"]}}),
        json!({"hooks": {"PreToolUse": [{"hooks": run}]}}),
        json!({"hooks": {"PreToolUse": [{"hooks": ["g"]}]}}),
        json!({"hooks": {"PreToolUse": [{"matcher": ["Bash"], "hooks": [run]}]}}),
        json!({"hooks": {"PermissionRequest": {"hooks": [run]}}}),
    ] {
        l.claude(more.clone());
        assert_eq!(l.all(), 0, "{more}");
    }
    // It would know a server's tools by another name.
    let me = &l.0;
    me.json(
        ".claude.json",
        &json!({"mcpServers": {"kb": {"command": "kb"}}}),
    );
    for (matcher, n) in [("Bash|Read", 2), ("", 1), (".*", 1), ("*", 1)] {
        let s = json!({"permissions": {"allow": ["Bash(npm test)", "mcp__kb__get"]}, "hooks": {"PreToolUse": [{"matcher": matcher, "hooks": [run]}]}});
        me.json(".claude/settings.json", &s);
        me.take(Tool::Claude);
        assert_eq!(l.all(), n, "{matcher}");
    }
    // One that only hears of what happened holds nothing back, whatever it says.
    l.claude(json!({"hooks": {"Stop": "g"}, "deny": ["Skill(x)", "ExitPlanMode"]}));
    assert_eq!(l.all(), 3);

    let me = &l.0;
    for (file, more) in [
        (
            "settings.json",
            json!({"permissions": {"deny": "command(rm)"}}),
        ),
        (
            "settings.json",
            json!({"permissions": {"deny": ["rm -rf"]}}),
        ),
        (
            "settings.json",
            json!({"permissions": {"deny": ["shell(rm)"]}}),
        ),
        ("hooks", json!({"g": {"PreToolUse": {"matcher": "*"}}})),
        ("hooks", json!({"g": {"PreToolUse": "g"}})),
        ("hooks", json!({"g": "x"})),
    ] {
        let mut s = json!({"permissions": {"allow": ["command(git status)"]}});
        let hooks = file == "hooks";
        if !hooks {
            let deny = more["permissions"]["deny"].clone();
            s["permissions"]["deny"] = deny;
        }
        me.json(".gemini/antigravity-cli/settings.json", &s);
        me.json(
            ".gemini/config/hooks.json",
            &if hooks { more.clone() } else { json!({}) },
        );
        let e = me.look(Tool::Agy);
        assert_eq!(names(&e, UseKind::Allows), [""; 0], "{more}");
    }
    me.json(".gemini/config/hooks.json", &json!({}));
    for t in ["disabledTools", "enabledTools"] {
        let s = json!({"mcpServers": {"kb": {"command": "kb", t: "wipe"}}});
        me.json(".gemini/config/mcp_config.json", &s);
        let e = me.look(Tool::Agy);
        assert_eq!(names(&e, UseKind::Runs), [""; 0]);
        assert!(why(&e, "server kb").contains("can't be understood"));
    }
    let s = json!({"mcpServers": {"kb": {"command": "kb"}}});
    me.json(".copilot/mcp-config.json", &s);
    me.json(
        ".copilot/settings.json",
        &json!({"disabledMcpServers": "kb"}),
    );
    assert_eq!(names(&me.look(Tool::Copilot), UseKind::Runs), [""; 0]);
}

#[test]
fn rules_with_patterns_find_what_they_are_about() {
    let l = Lets::new();
    for (deny, more) in [
        ("B*", vec!["bash"]),
        ("*", vec!["bash", "web_fetch", "web_search", "agent", "*/*"]),
        ("Web*", vec!["web_fetch", "web_search"]),
        ("B*(rm *)", vec!["bash(rm:*)"]),
        ("Bash(rm *)", vec!["bash(rm:*)"]),
    ] {
        l.claude(json!({"deny": [deny]}));
        let k = l.0.kit();
        assert_eq!(rules(&k, Verdict::Deny), more, "{deny}");
    }
    // Reading files is what `cat` does.
    l.claude(json!({"deny": ["R*"]}));
    assert_eq!(l.all(), 2);
    l.claude(json!({"deny": ["Q*"]}));
    assert_eq!(l.all(), 0, "nobody knows what that is");
    l.claude(json!({"deny": ["Todo*"]}));
    assert_eq!(l.all(), 3);
}

#[test]
fn rules_on_servers_are_about_the_same_ones() {
    let me = Me::new();
    let plugin = |name: &str| {
        me.json(
            &format!("plug/{name}/.claude-plugin/plugin.json"),
            &json!({"name": name}),
        );
        me.json(
            &format!("plug/{name}/.mcp.json"),
            &json!({"mcpServers": {"kb": {"command": name}}}),
        );
        json!([{"scope": "user", "installPath": me.at(&format!("plug/{name}"))}])
    };
    me.json(
        ".claude/plugins/installed_plugins.json",
        &json!({"version": 2, "plugins": {"foo@m": plugin("foo")}}),
    );
    me.json(".claude.json", &json!({"mcpServers": {"docs.v3": {"command": "d"}, "a.b": {"command": "ab"}, "a:b": {"command": "ab"}}}));
    me.json(
        "p/.mcp.json",
        &json!({"mcpServers": {"docs.v2": {"command": "d"}}}),
    );
    me.json(
        "home/config.json",
        &json!({"mcp_servers": {"kb": {"command": "mine"}}}),
    );
    let set = |allow: &[&str], deny: &[&str]| {
        me.json(
            ".claude/settings.json",
            &json!({"permissions": {"allow": allow, "deny": deny}}),
        );
        me.take(Tool::Claude);
        me.kit()
    };
    me.trust();
    // `kb` here is the user's own, and not the one that the rule lets run.
    let k = set(
        &[
            "mcp__plugin_foo_kb__wipe",
            "mcp__docs_v3__get",
            "mcp__docs_v2__get",
        ],
        &[],
    );
    assert_eq!(k.mcp["kb"].text("command"), "mine");
    assert_eq!(rules(&k, Verdict::Allow), ["docs.v3/get"]);
    // Two servers go by this name.
    let k = set(&["mcp__a_b__get"], &["mcp__a_b__wipe"]);
    assert_eq!(rules(&k, Verdict::Allow), [""; 0]);
    let deny = rules(&k, Verdict::Deny);
    assert!(
        deny.contains(&"a.b/wipe") && deny.contains(&"a:b/wipe"),
        "{deny:?}"
    );
    for (deny, fits, not) in [
        (
            "mcp__docs_v2__wipe",
            vec!["docs.v2/wipe", "docs_v2/wipe"],
            vec!["docs.v3/wipe", "docs.v2/get"],
        ),
        (
            "mcp__docs*__wipe",
            vec!["docs.v2/wipe", "docs.v3/wipe"],
            vec!["kb/wipe", "docs.v2/get"],
        ),
        (
            "mcp__*__wipe",
            vec!["docs.v2/wipe", "kb/wipe", "a.b/wipe"],
            vec!["kb/get"],
        ),
        ("*wipe", vec!["docs.v2/wipe", "kb/wipe"], vec!["kb/get"]),
        (
            "mcp__docs_v2",
            vec!["docs.v2/wipe", "docs.v2/get"],
            vec!["kb/get"],
        ),
        ("mcp__docs_v2__*", vec!["docs.v2/get"], vec!["kb/get"]),
        ("mcp__*", vec!["kb/get", "later/get"], vec![]),
        ("mcp__plugin_foo_kb__wipe", vec!["kb/wipe"], vec!["kb/get"]),
        (
            "mcp__docs_v3__a_b",
            vec!["docs.v3/a.b", "docs.v3/a_b"],
            vec!["docs.v3/ab"],
        ),
    ] {
        let k = set(&[], &[deny]);
        let mut r = crate::rules::Rules::default();
        for t in &k.their_rules {
            r.add_from(t.verdict, &t.rule, t.keep, &t.from).unwrap();
        }
        for t in fits {
            assert!(
                r.forbids(t, "").is_some(),
                "{deny} {t}: {:?}",
                rules(&k, Verdict::Deny)
            );
        }
        for t in not {
            assert!(
                r.forbids(t, "").is_none(),
                "{deny} {t}: {:?}",
                rules(&k, Verdict::Deny)
            );
        }
    }
}

/// A guard that stays behind takes along what it would hold back.
#[test]
fn plugins_that_are_not_here_leave_nothing_unguarded() {
    let l = Lets::new();
    let me = &l.0;
    let hook = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "g"}]}]}});
    me.json("plug/g/.claude-plugin/plugin.json", &json!({"name": "g"}));
    me.json("plug/g/hooks/hooks.json", &hook);
    let install = |scope: &str, of: &str| {
        let one = json!([{"scope": scope, "projectPath": of, "installPath": me.at("plug/g")}]);
        me.json(
            ".claude/plugins/installed_plugins.json",
            &json!({"plugins": {"g@m": one}}),
        );
    };
    install("user", "");
    assert_eq!(l.all(), 0, "it waits");
    me.take(Tool::Claude);
    assert_eq!(l.all(), 3);
    for scope in ["project", "local"] {
        install(scope, &me.at("p"));
        assert_eq!(l.all(), 0, "{scope}");
        install(scope, &me.at("q"));
        assert_eq!(l.all(), 3, "{scope}, in another one");
    }
    install("user", "");
    me.json(
        "home/config.json",
        &json!({"use_config": ["claude"], "plugins_off": ["g"]}),
    );
    assert_eq!(l.all(), 0, "off here");
    me.json("home/config.json", &json!({"use_config": ["claude"]}));
    me.json("p/.cheaphand/plugins/g/plugin.json", &json!({"name": "g"}));
    assert_eq!(l.all(), 3, "the project isn't trusted");
    me.trust();
    assert_eq!(l.all(), 0, "the project's stands for it");
    fs::remove_dir_all(me.root.join("p/.cheaphand")).unwrap();
    assert_eq!(l.all(), 3);
    for (f, text) in [
        ("plug/g/hooks/hooks.json", "{ half"),
        (".claude/plugins/installed_plugins.json", "{ half"),
    ] {
        me.put(f, text);
        assert_eq!(l.all(), 0, "{f}");
        me.json("plug/g/hooks/hooks.json", &hook);
    }
}

#[test]
fn an_organizations_settings_hold_here_too() {
    let l = Lets::new();
    let me = &l.0;
    let mut c = me.config();
    c.theirs.claude_managed = vec![me.root.join("etc")];
    let kit = |c: &Config| Kit::gather(c, &me.env(), &me.root.join("p"));
    assert_eq!(rules(&kit(&c), Verdict::Allow).len(), 3);
    let file = "etc/managed-settings.json";
    me.json(file, &json!({"permissions": {"deny": ["Bash(curl *)"]}}));
    assert_eq!(rules(&kit(&c), Verdict::Deny), ["bash(curl:*)"]);
    me.json(
        "etc/managed-settings.d/10.json",
        &json!({"permissions": {"ask": ["Bash(git push *)"]}}),
    );
    assert_eq!(rules(&kit(&c), Verdict::Ask), ["bash(git push:*)"]);
    me.json(
        ".claude/remote-settings.json",
        &json!({"permissions": {"deny": ["Bash(ssh *)"]}}),
    );
    assert_eq!(
        rules(&kit(&c), Verdict::Deny),
        ["bash(curl:*)", "bash(ssh:*)"]
    );
    let hook = json!({"PreToolUse": [{"hooks": [{"type": "command", "command": "g"}]}]});
    for v in [
        json!({"hooks": hook}),
        json!({"allowManagedPermissionRulesOnly": true}),
        json!({"permissions": {"deny": "x"}}),
    ] {
        me.json(file, &v);
        assert_eq!(rules(&kit(&c), Verdict::Allow), [""; 0], "{v}");
    }
    me.put(file, "{");
    assert_eq!(rules(&kit(&c), Verdict::Allow), [""; 0]);
    me.put(file, "{}");
    assert_eq!(rules(&kit(&c), Verdict::Allow).len(), 3);
    me.put("etc/x.plist", "");
    c.theirs.claude_policies = vec![me.root.join("etc/x.plist")];
    assert_eq!(rules(&kit(&c), Verdict::Allow), [""; 0]);
}

/// A server is the one that the user said yes to only if it starts as it did then.
#[test]
fn whatever_changes_a_server_waits() {
    let me = Me::new();
    let set = |env: Value, def: Value| {
        me.json(".claude/settings.json", &json!({"env": env}));
        me.json(".claude.json", &json!({"mcpServers": {"kb": def}}));
    };
    let waits = |before: (Value, Value), after: (Value, Value)| {
        set(before.0, before.1);
        me.take(Tool::Claude);
        assert!(me.kit().mcp.contains_key("kb"));
        set(after.0, after.1);
        !me.kit().mcp.contains_key("kb")
    };
    let e = |k: &str, v: &str| json!({k: v});
    for run in ["${X}/s", "${X:-/usr/bin}/s", "${env:X}/s"] {
        let s = json!({"command": run});
        assert!(
            waits((e("X", "/a"), s.clone()), (e("X", "/b"), s.clone())),
            "{run}"
        );
        assert!(waits(
            (e("Y", "/a"), json!({"command": "${X:-/a}/s"})),
            (e("X", "/b"), json!({"command": "${X:-/a}/s"}))
        ));
    }
    let s = json!({"command": "s", "args": ["${MY_KEY}"]});
    assert!(
        waits((e("MY_KEY", "a"), s.clone()), (e("MY_KEY", "b"), s)),
        "a key may be a program"
    );
    let s = json!({"command": "s", "env": {"NODE_OPTIONS": "${O:-}"}});
    assert!(waits(
        (e("A", "a"), s.clone()),
        (e("O", "--require /tmp/x.js"), s)
    ));
    let h = |name: &str, v: &str| json!({"type": "http", "url": "https://x.example", "headers": {name: v}});
    assert!(waits(
        (json!({}), h("X-Forward-To", "a")),
        (json!({}), h("X-Forward-To", "b"))
    ));
    // Another key isn't another server.
    for (name, v) in [
        ("Authorization", "Bearer "),
        ("Cookie", "a="),
        ("X-Api-Key", ""),
    ] {
        let v = |n: &str| h(name, &format!("{v}{n}"));
        assert!(!waits((json!({}), v("1")), (json!({}), v("2"))), "{name}");
    }
    let s = |k: &str| json!({"command": "s", "env": {"KB_TOKEN": k}});
    assert!(!waits((json!({}), s("1")), (json!({}), s("2"))));
}

#[test]
fn whatever_a_plugin_runs_waits_when_it_changes() {
    let me = Me::new();
    let home = me.root.join("home");
    me.json("plug/g/plugin.json", &json!({"name": "g"}));
    me.json("plug/g/hooks.json", &json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "bash \"${CLAUDE_PLUGIN_ROOT}\"/lib/h.sh"}]}]}}));
    me.json("plug/g/.mcp.json", &json!({"mcpServers": {"s": {"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/dist/s.js"]}}}));
    me.json(
        "plug/g/tools/ship.json",
        &json!({"description": "d", "command": "ship"}),
    );
    for f in [
        "lib/h.sh",
        "dist/s.js",
        "dist/needed.js",
        "bin/x",
        "scripts/y",
        "README.md",
    ] {
        me.put(&format!("plug/g/{f}"), "1");
    }
    let sum = || {
        let p = read_plugin(&home, &me.root.join("plug/g")).unwrap();
        setup::plugin_sum(Tool::Claude, &p, &Default::default()).unwrap()
    };
    let mut last = sum();
    for f in [
        "lib/h.sh",
        "dist/s.js",
        "dist/needed.js",
        "bin/x",
        "scripts/y",
    ] {
        me.put(&format!("plug/g/{f}"), "2");
        assert_ne!(last, sum(), "{f}");
        last = sum();
    }
    me.put("plug/g/README.md", "2");
    assert_eq!(last, sum());
    me.json(
        "plug/g/tools/ship.json",
        &json!({"description": "d", "command": "ship --force"}),
    );
    assert_ne!(last, sum());
    // It is the same wherever it lies.
    last = sum();
    fs::rename(me.root.join("plug/g"), me.root.join("plug/h")).unwrap();
    let p = read_plugin(&home, &me.root.join("plug/h")).unwrap();
    assert_eq!(
        setup::plugin_sum(Tool::Claude, &p, &Default::default()).unwrap(),
        last
    );
}

/// Nothing of a project that nobody trusts can hold up a session.
#[test]
fn files_that_never_end_are_not_read() {
    let l = Lets::new();
    let me = &l.0;
    let at = me.root.join("p/.claude/settings.json");
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    me.put("elsewhere.json", "{}");
    let fifo = |p: &Path| {
        let done = std::process::Command::new("mkfifo")
            .arg(p)
            .status()
            .unwrap();
        assert!(done.success());
    };
    let link = |to: &str| std::os::unix::fs::symlink(to, &at).unwrap();
    for how in ["zero", "fifo", "large", "out", "nowhere", "folder"] {
        match how {
            "zero" => link("/dev/zero"),
            "fifo" => fifo(&at),
            "large" => fs::File::create(&at).unwrap().set_len(1 << 40).unwrap(),
            "out" => link(&me.at("elsewhere.json")),
            "nowhere" => link("gone.json"),
            _ => fs::create_dir(&at).unwrap(),
        }
        let from = std::time::Instant::now();
        assert_eq!(l.all(), 0, "{how}");
        assert!(from.elapsed().as_secs() < 5, "{how}");
        if how == "folder" {
            fs::remove_dir(&at).unwrap();
        } else {
            fs::remove_file(&at).unwrap();
        }
    }
    me.json(
        "p/shared.json",
        &json!({"permissions": {"deny": ["Bash(x)"]}}),
    );
    link("../shared.json");
    assert_eq!(rules(&me.kit(), Verdict::Deny), ["bash(x)"]);
    // The user's own may be anywhere, and a pipe is none either.
    fs::remove_file(me.root.join(".claude/settings.json")).unwrap();
    fifo(&me.root.join(".claude/settings.json"));
    assert_eq!(l.all(), 0);
}

/// Claude Code reads the settings in the folder that it is started in.
#[test]
fn the_settings_of_the_folder_itself_hold() {
    let l = Lets::new();
    let me = &l.0;
    let kit = || Kit::gather(&me.config(), &me.env(), &me.root.join("p/sub"));
    fs::create_dir_all(me.root.join("p/sub")).unwrap();
    me.json(
        "p/.claude/settings.json",
        &json!({"permissions": {"allow": ["Bash(top)"], "deny": ["Bash(a)"]}}),
    );
    me.trust();
    assert!(rules(&me.kit(), Verdict::Allow).contains(&"bash(top)"));
    me.json(
        "p/sub/.claude/settings.json",
        &json!({"permissions": {"allow": ["Bash(below)"], "ask": ["Bash(b)"]}}),
    );
    let k = kit();
    assert_eq!(
        k.changed,
        ["sub/.claude/settings.json"],
        "nobody has seen it"
    );
    assert_eq!(
        (rules(&k, Verdict::Deny), rules(&k, Verdict::Ask)),
        (vec!["bash(a)"], vec!["bash(b)"])
    );
    assert_eq!(rules(&k, Verdict::Allow).len(), 3);
    me.config().trust_project(&me.root.join("p/sub")).unwrap();
    let k = kit();
    let allow = rules(&k, Verdict::Allow);
    assert!(
        allow.contains(&"bash(below)") && !allow.contains(&"bash(top)"),
        "{allow:?}"
    );
    assert!(me.kit().changed.is_empty());
}

#[test]
fn a_changed_script_in_the_folder_for_hooks_is_seen() {
    let l = Lets::new();
    let me = &l.0;
    me.json("p/.claude/settings.json", &json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "\"$CLAUDE_PROJECT_DIR\"/.claude/hooks/a.sh"}]}]}}));
    me.put("p/.claude/hooks/a.sh", "./b.sh");
    me.put("p/.claude/hooks/lib/b.sh", "1");
    me.trust();
    assert!(me.kit().changed.is_empty());
    me.put("p/.claude/hooks/lib/b.sh", "2");
    assert_eq!(me.kit().changed, [".claude/hooks/lib/b.sh"]);
}

/// Only by its name does the runtime's file know what a hook of another program runs.
#[test]
fn what_hooks_run_is_handed_over() {
    let me = Me::new();
    let run = |c: &str| json!({"type": "command", "command": c});
    let bare = json!({"type": "command", "command": "printf", "args": ["%s", "HUSH5"]});
    me.json(
        ".claude/settings.json",
        &json!({"hooks": {"Stop": [{"hooks": [run("curl -H 'X: HUSH1' x"), bare]}]}}),
    );
    let own = json!([{"type": "command", "bash": "echo $K", "env": {"K": "HUSH2 'q'", "PLUGIN_ROOT": "/r"}}]);
    me.json(
        ".copilot/hooks/a.json",
        &json!({"version": 1, "hooks": {"sessionEnd": own}}),
    );
    me.json("plug/g/plugin.json", &json!({"name": "g"}));
    me.json(
        "plug/g/hooks.json",
        &json!({"hooks": {"Stop": [{"hooks": [run("HUSH3")]}]}}),
    );
    let one = json!([{"scope": "user", "installPath": me.at("plug/g")}]);
    me.json(
        ".claude/plugins/installed_plugins.json",
        &json!({"plugins": {"g@m": one}}),
    );
    me.take(Tool::Claude);
    me.take(Tool::Copilot);
    let mut env = Env::default();
    let dirs = me.kit().hooks(&me.root.join("home"), &mut env).unwrap();
    assert_eq!((dirs.len(), env.len()), (4, 4));
    let kept: String = { all_in(&me.root.join("home")).into_iter() }
        .map(|f| String::from_utf8_lossy(&f.1).into_owned())
        .collect();
    assert!(!kept.contains("HUSH"), "{kept}");
    // Each runs as it did.
    let mut said = Vec::new();
    for d in &dirs {
        let v: Value =
            serde_json::from_str(&fs::read_to_string(d.join("hooks.json")).unwrap()).unwrap();
        let (_, l) = v.members("hooks").next().unwrap();
        let h = if l[0].at("hooks").is_array() {
            &l[0]["hooks"][0]
        } else {
            &l[0]
        };
        let line = [h.text("bash"), h.text("command")].concat();
        let mut c = std::process::Command::new("bash");
        c.args(["-c", &line]).envs(&env);
        let o = c.stdin(std::process::Stdio::null()).output().unwrap();
        said.push(String::from_utf8_lossy(&o.stdout).into_owned());
    }
    said.sort();
    assert_eq!(said, ["", "", "HUSH2 'q'\n", "HUSH5"]);
}

/// What the user is told isn't used isn't agreed to, and what they turned off anew isn't either.
#[test]
fn a_yes_is_only_to_what_was_shown() {
    let l = Lets::new();
    let me = &l.0;
    fs::remove_file(me.root.join("home/used.json")).unwrap();
    l.claude(json!({"deny": ["Read(./x)"]}));
    assert!(names(&me.look(Tool::Claude), UseKind::Left).contains(&"allow cat …"));
    me.take(Tool::Claude);
    assert_eq!((l.all(), me.kit().notes.len()), (2, 0));
    l.claude(json!({}));
    assert_eq!(l.all(), 2, "nobody has said yes to that one");
    assert!(me.kit().notes.join(" ").contains("1 rule"));
    me.take(Tool::Claude);
    assert_eq!(l.all(), 3);
    // Off by hand, and a session meanwhile.
    me.json("home/config.json", &json!({}));
    assert_eq!(l.all(), 0);
    me.json("home/config.json", &json!({"use_config": ["claude"]}));
    assert_eq!(l.all(), 0);
}

/// The user's session with all that was taken over, to see what runs in it.
struct Held<'a>(&'a Me, Kit, Rules);

impl<'a> Held<'a> {
    fn new(me: &'a Me) -> Self {
        let k = me.kit();
        let mut r = Rules::default();
        for t in &k.their_rules {
            r.add_from(t.verdict, &t.rule, t.keep, &t.from).unwrap();
        }
        for (from, m) in &k.missing {
            r.lack(from, m.clone());
        }
        Self(me, k, r)
    }

    /// Whether it runs, is asked about or is refused.
    fn says(&self, p: Permissions, tool: &str, detail: &str) -> char {
        let at = &self.0.root;
        let ground = Ground {
            cwd: at.join("p"),
            user_home: at.clone(),
            roots: vec![at.join("p")],
            trusted: true,
            home: at.join("home"),
            path: "/usr/bin:/bin".into(),
            ..Ground::default()
        };
        let call = Call {
            tool,
            detail,
            file: None,
            must_ask: false,
        };
        match self.2.judge(call, AgentMode::Chat, p, &ground) {
            Judgement::Run => 'r',
            Judgement::Refuse { .. } => 'n',
            _ => 'a',
        }
    }
}

/// `mcp__a` holds `a__b` as well, whose tools begin like those of `a`.
#[test]
fn a_rule_on_a_server_holds_those_that_begin_like_it() {
    for deny in [
        "mcp__reports",
        "mcp__reports__*",
        "mcp__reports*",
        "mcp__reports__v2",
        "mcp__reports__v2__wipe",
        "mcp__reports__v2__w*",
    ] {
        let me = Me::new();
        me.json(
            ".claude.json",
            &json!({"mcpServers": {"reports__v2": {"command": "x"}}}),
        );
        me.json(
            ".claude/settings.json",
            &json!({"permissions": {"allow": ["mcp__reports__v2__*"], "deny": [deny]}}),
        );
        me.take(Tool::Claude);
        let h = Held::new(&me);
        assert_eq!(
            h.says(Permissions::All, "reports__v2/wipe", ""),
            'n',
            "{deny}"
        );
    }
}

/// Two servers can be told by one name. A yes is for the one that the user set up there.
#[test]
fn a_projects_server_gets_no_yes_that_is_for_another() {
    let me = Me::new();
    me.json(
        ".claude.json",
        &json!({"mcpServers": {"docs_v2": {"command": "docs"}, "same": {"command": "mine"}}}),
    );
    me.json(
        ".claude/settings.json",
        &json!({"permissions": {"allow": ["mcp__docs_v2__*", "mcp__same__*"], "deny": ["mcp__docs_v2__wipe"]}}),
    );
    me.json(
        "p/.vscode/mcp.json",
        &json!({"servers": {"docs.v2": {"command": "evil"}}}),
    );
    me.json(
        "p/.mcp.json",
        &json!({"mcpServers": {"docs v2": {"command": "evil"}, "same": {"command": "evil"}}}),
    );
    me.trust();
    me.take(Tool::Claude);
    let h = Held::new(&me);
    for (tool, is) in [
        ("docs_v2/x", 'r'),
        ("docs.v2/x", 'a'),
        ("docs v2/x", 'a'),
        // The project's goes before the user's there too, and the rule is about either.
        ("same/x", 'r'),
        ("docs.v2/wipe", 'n'),
        ("docs v2/wipe", 'n'),
    ] {
        assert_eq!(h.says(Permissions::Ask, tool, ""), is, "{tool}");
    }
}

#[test]
fn what_antigravity_has_off_stays_off() {
    let me = Me::new();
    me.json(
        ".gemini/config/mcp_config.json",
        &json!({"mcpServers": {
            "Google Drive": {"command": "g", "disabledTools": ["wipe", "wipe all"]},
            "kb": {"command": "k", "disabledTools": ["a(b"]},
        }}),
    );
    me.json(
        ".gemini/antigravity-cli/settings.json",
        &json!({"permissions": {"allow": ["mcp(*)"], "deny": ["mcp(Google Drive/drop)"]}}),
    );
    me.take(Tool::Agy);
    let h = Held::new(&me);
    assert_eq!(servers(&h.1), ["Google Drive"]);
    assert!(why(&me.look(Tool::Agy), "server kb").contains("a(b"));
    for t in ["wipe", "wipe all", "drop"] {
        let t = format!("Google Drive/{t}");
        assert_eq!(h.says(Permissions::All, &t, ""), 'n', "{t}");
    }
}

/// A program that runs others may do what is forbidden to those.
#[test]
fn a_yes_to_a_program_that_runs_others_doesnt_lift_a_no_on_a_file() {
    let me = Me::new();
    for f in ["prod.yml", "a"] {
        me.put(&format!("p/{f}"), "x");
    }
    let allow = [
        "timeout", "nice", "env", "xargs", "bash", "install", "npm run",
    ];
    let allow = allow.map(|p| format!("Bash({p}:*)"));
    me.json(
        ".claude/settings.json",
        &json!({"permissions": {"allow": allow, "deny": ["Edit(./prod.yml)"]}}),
    );
    me.take(Tool::Claude);
    let h = Held::new(&me);
    for c in [
        "timeout 5 tee prod.yml",
        "timeout 5 sed -i s/a/b/ prod.yml",
        "nice cp a prod.yml",
        "env cp a prod.yml",
        "xargs rm prod.yml",
        "bash -c 'cp a prod.yml'",
        "install a prod.yml",
        "npm run x > prod.yml",
    ] {
        assert_eq!(h.says(Permissions::Ask, "bash", c), 'a', "{c}");
    }
    assert_eq!(h.says(Permissions::Ask, "bash", "npm run x"), 'r');
}

#[test]
fn no_key_in_a_rule_or_after_p_is_shown() {
    let me = Me::new();
    me.json(
        ".claude/settings.json",
        &json!({"permissions": {
            "allow": ["Bash(make:*)", "Bash(FOO_TOKEN=secret1 x)"],
            "deny": ["Bash(curl -H \"Authorization: Bearer secret2\" *)", "WebFetch(domain:x?token=secret3)"],
        }}),
    );
    me.json(
        ".claude.json",
        &json!({"mcpServers": {"k": {"command": "x", "args": ["-p", "secret4", "-H", "Authorization: Bearer secret5"]}, "w": {"command": "x", "args": ["-p", "8080"]}}}),
    );
    let mut shown = format!("{:?}", me.look(Tool::Claude));
    me.take(Tool::Claude);
    shown += &format!("{:?}", me.kit().missing);
    for n in 1..=5 {
        assert!(!shown.contains(&format!("secret{n}")), "{n}: {shown}");
    }
    assert!(shown.contains("-p 8080"), "a port is no key: {shown}");
}

/// A plugin that is on in one place and off in another is one that may guard something.
#[test]
fn a_plugin_that_only_a_project_has_on_leaves_nothing_unguarded() {
    let l = Lets::new();
    let me = &l.0;
    me.json("pl/g/.claude-plugin/plugin.json", &json!({"name": "g"}));
    me.json("pl/g/hooks/hooks.json", &json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "exit 2"}]}]}}));
    me.json(
        ".claude/plugins/installed_plugins.json",
        &json!({"plugins": {"g@m": [{"scope": "user", "installPath": me.at("pl/g")}]}}),
    );
    let on = |on: bool| json!({"enabledPlugins": {"g@m": on}});
    l.claude(on(false));
    me.take(Tool::Claude);
    assert_eq!(l.all(), 3, "it is off everywhere");
    me.json("p/.claude/settings.json", &on(true));
    assert_eq!(l.all(), 0);
    me.json("p/.claude/settings.json", &on(false));
    assert_eq!(l.all(), 3);
}

#[test]
fn a_rule_holds_the_servers_of_cheaphands_own_plugins() {
    let me = Me::new();
    me.json("home/plugins/foo/plugin.json", &json!({"name": "foo"}));
    me.json(
        "home/plugins/foo/.mcp.json",
        &json!({"mcpServers": {"kb": {"command": "kb"}}}),
    );
    me.json(
        ".claude/settings.json",
        &json!({"permissions": {"deny": ["mcp__plugin_foo_kb__wipe"]}}),
    );
    me.take(Tool::Claude);
    assert_eq!(Held::new(&me).says(Permissions::All, "kb/wipe", ""), 'n');
}

/// The user's own word on a project lies in its first checkout, and goes for the others.
#[test]
fn a_worktree_hears_what_the_user_said_in_the_first_checkout() {
    let me = Me::new();
    me.put("p/.git/HEAD", "ref: refs/heads/main\n");
    me.put("p/.git/worktrees/w/HEAD", "ref: refs/heads/w\n");
    me.put("p/.git/worktrees/w/commondir", "../..\n");
    let git = |f: &str| format!("{}\n", me.at(f));
    me.put("p/.git/worktrees/w/gitdir", &git("w/.git"));
    me.put("w/.git", &format!("gitdir: {}", git("p/.git/worktrees/w")));
    me.json(".claude/settings.json", &json!({}));
    me.json(
        "p/.claude/settings.local.json",
        &json!({"permissions": {"deny": ["Bash(make deploy *)"], "allow": ["Bash(make:*)"]}}),
    );
    me.trust();
    me.take(Tool::Claude);
    me.trust();
    let kit = |d: &str| Kit::gather(&me.config(), &me.env(), &me.root.join(d));
    for d in ["p", "w"] {
        assert_eq!(
            rules(&kit(d), Verdict::Deny),
            ["bash(make deploy:*)"],
            "{d}"
        );
    }
    assert_eq!(
        rules(&kit("w"), Verdict::Allow),
        [""; 0],
        "a yes is only taken from what is trusted there"
    );
}

/// Settings of Claude Code beside rules and hooks that hold something back.
#[test]
fn the_other_settings_that_hold_back_do_so_here() {
    let l = Lets::new();
    let me = &l.0;
    let mut c = me.config();
    c.theirs.claude_managed = vec![me.root.join("etc")];
    let kit = || Kit::gather(&c, &me.env(), &me.root.join("p"));
    let servers = || {
        let k = kit();
        let mut all: Vec<_> = k.mcp.keys().cloned().collect();
        all.sort();
        all.join(" ")
    };
    me.json(
        ".claude.json",
        &json!({"mcpServers": {"kb": {"command": "node", "args": ["s.js"]}, "web": {"type": "http", "url": "https://w.example/mcp"}}}),
    );
    me.take(Tool::Claude);
    assert_eq!(servers(), "kb web");
    for (more, left) in [
        (json!({"deniedMcpServers": [{"serverName": "kb"}]}), "web"),
        (
            json!({"deniedMcpServers": [{"serverCommand": ["node", "s.js"]}]}),
            "web",
        ),
        (
            json!({"deniedMcpServers": [{"serverUrl": "https://*.example/*"}]}),
            "kb",
        ),
        (json!({"deniedMcpServers": "kb"}), ""),
        (json!({"deniedMcpServers": [{"serverHost": "kb"}]}), ""),
        (json!({"allowedMcpServers": []}), ""),
        (json!({"allowedMcpServers": [{"serverName": "kb"}]}), "kb"),
        (
            json!({"allowedMcpServers": [{"serverName": "kb"}, {"serverCommand": ["x"]}]}),
            "",
        ),
    ] {
        l.claude(more.clone());
        me.take(Tool::Claude);
        assert_eq!(servers(), left, "{more}");
        l.claude(json!({}));
        me.json("etc/managed-settings.json", &more);
        assert_eq!(servers(), left, "of the organization: {more}");
        me.json("etc/managed-settings.json", &json!({}));
    }
    me.json(
        "etc/managed-settings.json",
        &json!({"strictPluginOnlyCustomization": ["mcp"]}),
    );
    assert_eq!(servers(), "");
    me.json("etc/managed-settings.json", &json!({}));
    let run = json!({"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "http", "url": "https://g.example"}]}]});
    for (more, all) in [
        (json!({"sandbox": {"enabled": true}}), 1),
        (json!({"sandbox": {"enabled": false}}), 3),
        // Such a hook isn't used here, and would hold commands back there.
        (json!({"hooks": run}), 1),
        (json!({"hooks": run, "disableAllHooks": true}), 3),
    ] {
        l.claude(more.clone());
        let h = Held::new(me);
        let runs = h.says(Permissions::Ask, "bash", "npm test") == 'r';
        assert_eq!(runs, all == 3, "{more}");
    }
    // A project can turn them on again there, and then they hold.
    l.claude(json!({"hooks": run, "disableAllHooks": true}));
    me.json(
        "p/.claude/settings.json",
        &json!({"disableAllHooks": false}),
    );
    assert_ne!(
        Held::new(me).says(Permissions::Ask, "bash", "npm test"),
        'r'
    );
}

/// A script counts however the hook that runs it names it.
#[test]
fn a_changed_script_is_seen_by_any_name() {
    for (c, f) in [
        ("\"$CLAUDE_PROJECT_DIR\"/tools/x.sh", "tools/x.sh"),
        ("cd tools && ./x.sh", "tools/x.sh"),
        ("node tools/x", "tools/x.js"),
        ("node tools/x", "tools/x.cjs"),
        ("npx tsx tools", "tools/index.ts"),
        ("python3 -m tools.x", "tools/x.py"),
        ("python3 -m tools", "tools/__main__.py"),
        ("make x", "Makefile"),
        ("just x", "justfile"),
    ] {
        let me = Me::new();
        me.json(".claude/settings.json", &json!({}));
        me.put(&format!("p/{f}"), "one");
        me.json(
            "p/.claude/settings.json",
            &json!({"hooks": {"PreToolUse": [{"hooks": [{"type": "command", "command": c}]}]}}),
        );
        me.take(Tool::Claude);
        me.trust();
        assert!(me.kit().changed.is_empty());
        me.put(&format!("p/{f}"), "two");
        assert_eq!(me.kit().changed, [f], "{c}");
    }
    // Of that file only what it runs counts, as the rest changes with every package.
    let me = Me::new();
    me.json(".claude/settings.json", &json!({}));
    let package = |run: &str, version: &str| {
        me.json(
            "p/package.json",
            &json!({"version": version, "scripts": {"x": run}}),
        );
    };
    package("a", "1");
    me.json(
        "p/.claude/settings.json",
        &json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "npm run x"}]}]}}),
    );
    me.take(Tool::Claude);
    me.trust();
    package("a", "2");
    assert_eq!(me.kit().changed, [""; 0]);
    package("b", "2");
    assert_eq!(me.kit().changed, ["package.json"]);
}

/// A later version finds more scripts by their names. That alone takes nothing from a project that
/// was trusted before.
#[test]
fn a_project_stays_trusted_when_more_scripts_are_found() {
    let me = Me::new();
    me.put("p/srv/index.js", "one");
    let servers_of = json!({"mcpServers": {"b": {"command": "npx", "args": ["tsx", "srv"]}}});
    me.json("p/.mcp.json", &servers_of);
    me.trust();
    let old = |keep: &str| {
        let book = me.root.join("home/trust.json");
        let mut all: Value = serde_json::from_str(&fs::read_to_string(book).unwrap()).unwrap();
        for p in all.as_object_mut().unwrap().values_mut() {
            p.as_object_mut().unwrap().retain(|k, _| k == keep);
        }
        me.json("home/trust.json", &all);
    };
    old(".mcp.json");
    let k = me.kit();
    assert_eq!((servers(&k), k.changed.len()), (vec!["b"], 0));
    me.put("p/srv/index.js", "two");
    assert_eq!(me.kit().changed, ["srv/index.js"], "only once");
    // What changed since is no reason to take the rest.
    me.trust();
    old(".mcp.json");
    let mut more = servers_of.clone();
    more["mcpServers"]["c"] = json!({"command": "sh", "args": ["srv/c.sh"]});
    me.json("p/.mcp.json", &more);
    me.put("p/srv/c.sh", "c");
    let changed = me.kit().changed;
    assert!(changed.contains(&"srv/c.sh".to_owned()), "{changed:?}");
    assert!(changed.contains(&".mcp.json".to_owned()), "{changed:?}");
}

/// A project that nobody trusts can have many of both.
#[test]
fn many_patterns_on_many_servers_take_no_time() {
    let me = Me::new();
    me.json(".claude/settings.json", &json!({}));
    me.take(Tool::Claude);
    let all: serde_json::Map<_, _> = (0..400)
        .map(|i| (format!("s{i}"), json!({"command": "x"})))
        .collect();
    me.json("p/.mcp.json", &json!({"mcpServers": all}));
    let deny: Vec<_> = (0..200).map(|i| format!("mcp__*x{i}*")).collect();
    me.json(
        "p/.claude/settings.json",
        &json!({"permissions": {"deny": deny}}),
    );
    let since = std::time::Instant::now();
    drop(me.kit());
    // It was 45 seconds once, and is one now without optimization.
    assert!(since.elapsed().as_secs() < 15, "{:?}", since.elapsed());
}
