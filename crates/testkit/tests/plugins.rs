//! What plugins bring, with the real Copilot runtime and a scripted model.

use std::os::unix::fs::PermissionsExt;

use cheaphand_core::{Config, Start, add_plugin, switch_plugin, switch_skill};
use cheaphand_protocol::{Command, Decision, Event, Keep};
use cheaphand_testkit::{Script, World, bash, call, of_server, says};
use serde_json::json;

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

/// A plugin as Claude Code has them, with a profile and a tool for cheaphand beside the rest.
fn kit(w: &World, at: &str) {
    let put = |f: &str, text: &str| w.write(&format!("{at}/{f}"), text);
    put(
        ".claude-plugin/plugin.json",
        r#"{"name": "kit", "skills": ["./more/ship"], "commands": {"go": {"content": "Go $ARGUMENTS in ${CLAUDE_PLUGIN_ROOT}."}}}"#,
    );
    put(
        "skills/tidy/SKILL.md",
        "---\nname: tidy\ndescription: Tidies up\n---\nRun ${CLAUDE_PLUGIN_ROOT}/scripts/tidy.\n",
    );
    put(
        "more/ship/SKILL.md",
        "---\nname: ship\ndescription: Ships it\ndisable-model-invocation: true\n---\nShip.\n",
    );
    put(
        "hooks/hooks.json",
        r#"{"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "cat >> \"${CLAUDE_PLUGIN_ROOT}/seen\""}]}]}}"#,
    );
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    put(
        ".mcp.json",
        &json!({"mcpServers": {"sums": {"command": sums}}}).to_string(),
    );
    put(
        "tools/greet.json",
        r#"{"description": "Greets someone.", "parameters": {"properties": {"name": {"type": "string"}}}, "command": "echo \"hi $arg_name\""}"#,
    );
    put("tools/tsconfig.json", r#"{"compilerOptions": {}}"#);
    put("profiles/notes.md", "# Not a profile\n");
    put(
        "profiles/theirs.md",
        "---\nmodels: their-*\ntools: [bash, custom, mcp]\n---\nTheir way.\n{tools}\n",
    );
    put("bin/kit-says", "#!/bin/sh\necho from the kit\n");
    let bin = w.path(&format!("{at}/bin/kit-says"));
    std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn names(w: &World, n: usize) -> Vec<String> {
    let asked = w.model.asked();
    let tools = asked[n]["tools"].as_array().cloned().unwrap_or_default();
    let name = |t: &serde_json::Value| t["function"]["name"].as_str().map(str::to_owned);
    tools.iter().filter_map(name).collect()
}

/// Skills, hooks, servers, tools and programs of a plugin work whatever the profile: those that
/// are built in, the plugin's own, and one of the user's.
#[tokio::test]
async fn a_plugin_works_in_every_profile() {
    for (model, begins) in [
        ("large", "You are"),
        ("wee-mini", "You are"),
        ("their-1", "Their way."),
        ("mine-1", "My way."),
    ] {
        let w = world!(Script::new([
            bash("kit-says"),
            of_server("sums", "add", json!({"a": 2, "b": 3})),
            call("greet", json!({"name": "you"})),
            says("ok"),
            says("went"),
        ]));
        kit(&w, "home/plugins/kit");
        w.write(
            "home/profiles/mine.md",
            "---\nmodels: mine-*\ntools: [bash, greet, sums/*]\n---\nMy way.\n{tools}\n",
        );
        let mut s = w
            .open_with(Start {
                model: model.into(),
                ..w.begin()
            })
            .await;
        s.turn("do it all").await;
        let root = w.path("home/plugins/kit").display().to_string();
        let system = w.model.last("system", Some(0));
        assert!(system.starts_with(begins), "{model}: {system}");
        let skill = format!(
            "- tidy: Tidies up ({root}/skills/tidy/SKILL.md; $CLAUDE_PLUGIN_ROOT in it is {root})"
        );
        assert!(system.contains(&skill), "{model}: {system}");
        assert!(!system.contains("Ships it"), "{model}: it is for the user");
        let has = names(&w, 0);
        for t in ["bash", "greet", "mcp"] {
            assert!(has.iter().any(|h| h == t), "{model}: {has:?}");
        }
        for (n, want) in [(1, "from the kit"), (2, "sum=5"), (3, "hi you")] {
            let got = w.model.last("tool", Some(n));
            assert!(got.contains(want), "{model}: {got}");
        }
        assert!(
            w.read("home/plugins/kit/seen").contains("kit-says"),
            "{model}"
        );
        s.tell(Command::Run {
            name: "go".into(),
            args: "on".into(),
        });
        s.idle().await;
        assert!(
            w.model
                .last("user", None)
                .contains(&format!("Go on in {root}.")),
            "{model}"
        );
        assert!(!s.told().contains("can't be used"), "{}", s.told());
    }
}

/// A plugin of a project waits for trust, and one that is off is as if it weren't there.
#[tokio::test]
async fn a_plugin_is_loaded_only_when_it_may_be() {
    let mut w = world!(Script::new([says("1"), says("2"), says("3"), says("4")]));
    kit(&w, "work/.cheaphand/plugins/kit");
    let config = |w: &World| Config::load(&w.env()).unwrap();
    for (n, has) in [(0, false), (1, true), (2, true), (3, false)] {
        let c = config(&w);
        match n {
            1 => w.set("trusted", json!([w.path("work").canonicalize().unwrap()])),
            2 => switch_skill(&c, "tidy", false).unwrap(),
            3 => switch_plugin(&c, "kit", false).unwrap(),
            _ => {}
        }
        let mut s = w.open().await;
        s.turn("go").await;
        assert_eq!(names(&w, n).contains(&"greet".to_owned()), has, "{n}");
        let told = w.model.last("system", Some(n)).contains("- tidy: ");
        assert_eq!(told, n == 1, "{n}");
        s.close().await;
    }
}

#[tokio::test]
async fn a_plugin_is_added_from_a_marketplace_and_used() {
    let w = world!(Script::new([says("ok")]));
    kit(&w, "market/plugins/kit");
    w.write(
        "market/.claude-plugin/marketplace.json",
        r#"{"name": "m", "metadata": {"pluginRoot": "./plugins"}, "plugins": [{"name": "kit", "source": "kit"}]}"#,
    );
    let from = format!("kit@{}", w.path("market").display());
    let added = add_plugin(&w.path("home"), &from).unwrap();
    assert_eq!(
        added.plugin.brings(),
        "2 skills, 1 command, 1 profile, 1 tool, 1 MCP server, 1 hook file, 1 folder of programs"
    );
    let mut s = w.open().await;
    s.turn("go").await;
    assert!(names(&w, 0).contains(&"greet".to_owned()));
    let failed = |e: &Event| matches!(e, Event::Error { .. });
    assert!(!s.seen.iter().any(|h| failed(&h.event)), "{}", s.told());
}

/// Hooks of Claude Code name its tools, and hold for the ones here that do the same.
#[tokio::test]
async fn hooks_find_the_tools_they_mean() {
    let w = world!(Script::new([
        call("write", json!({"path": "a", "content": "one\n"})),
        call("edit", json!({"path": "a", "old": "one", "new": "two"})),
        call("read", json!({"path": "a"})),
        says("ok"),
    ]));
    w.write("home/plugins/h/plugin.json", r#"{"name": "h"}"#);
    let hook = |to: &str| json!([{"type": "command", "command": format!("cat >> $CLAUDE_PLUGIN_ROOT/{to}")}]);
    let hooks = json!({"PreToolUse": [
        {"matcher": "Edit|Write", "hooks": hook("changes")},
        {"matcher": "Read", "hooks": hook("reads")},
        {"matcher": "Bash", "hooks": hook("runs")},
    ]});
    w.write(
        "home/plugins/h/hooks/hooks.json",
        &json!({"hooks": hooks}).to_string(),
    );
    let mut s = w
        .open_with(Start {
            model: "wee-mini".into(),
            ..w.begin()
        })
        .await;
    s.turn("go").await;
    let count = |f: &str| {
        let at = w.path(&format!("home/plugins/h/{f}"));
        let text = std::fs::read_to_string(at).unwrap_or_default();
        text.matches("hook_event_name").count()
    };
    assert_eq!(
        (count("changes"), count("reads"), count("runs")),
        (2, 1, 0),
        "{}",
        s.told()
    );
}

/// Wherever a skill is, and in every kind of chat, the model is told of it and reads its file without a
/// question. Some of these are places where keys are kept, too.
#[tokio::test]
async fn a_skill_is_read_without_a_question() {
    let text = |n: &str| format!("---\nname: {n}\ndescription: Does {n}\n---\nTEXT OF {n}\n");
    for (n, (dir, side)) in [
        ("home/skills/a", ""),
        (".agents/skills/b", "side"),
        ("copilot/skills/c", "intent"),
        (".claude/skills/d", "side"),
        ("home/plugins/p/skills/e", "intent"),
        ("copilot/local-plugins/q/skills/f", ""),
        (".claude/plugins/cache/m/r/1/skills/g", "side"),
    ]
    .into_iter()
    .enumerate()
    {
        let model = ["large", "wee-mini"][n % 2];
        let look = match model {
            "large" => bash("cat \"$SKILL\""),
            _ => call("read", json!({"path": "$SKILL"})),
        };
        let mut w = world!(Script::new([look, says("ok")]));
        w.set("permissions", json!("ask"));
        let name = &dir[dir.len() - 1..];
        w.write(&format!("{dir}/SKILL.md"), &text(name));
        w.write("home/plugins/p/plugin.json", r#"{"name": "p"}"#);
        // As Copilot CLI and Claude Code keep what was added there.
        w.write(
            "copilot/local-plugins/q/.github/plugin/marketplace.json",
            r#"{"name": "q", "plugins": [{"name": "q", "source": "./"}]}"#,
        );
        let q = json!({"source": "directory", "path": w.path("copilot/local-plugins/q")});
        let on = json!({"extraKnownMarketplaces": {"q": {"source": q}}, "enabledPlugins": {"q@q": true}});
        w.write("copilot/settings.json", &on.to_string());
        let r = json!([{"scope": "user", "installPath": w.path(".claude/plugins/cache/m/r/1")}]);
        let there = json!({"version": 2, "plugins": {"r@m": r}});
        w.write(".claude/plugins/installed_plugins.json", &there.to_string());

        let mut s = w
            .open_with(Start {
                model: model.into(),
                maker: if side.is_empty() { "" } else { "main" }.into(),
                side: side.into(),
                ..w.begin()
            })
            .await;
        let path = w.path(dir).join("SKILL.md");
        let path = path.display();
        s.turn(&format!("Use the {name} skill ({path}).")).await;
        let system = w.model.last("system", Some(0));
        let told = format!("- {name}: Does {name} ({path}");
        assert!(system.contains(&told), "{dir} {side}: {system}");
        let got = w.model.last("tool", None);
        assert!(
            got.contains(&format!("TEXT OF {name}")),
            "{dir} {side}: {got}"
        );
        let asked = |e: &Event| matches!(e, Event::Permission { .. });
        assert!(
            !s.seen.iter().any(|h| asked(&h.event)),
            "{dir}: {}",
            s.told()
        );
    }
}

/// What is allowed for a session holds for as long as there is that session, also after a restart.
#[tokio::test]
async fn what_is_allowed_for_a_session_lasts() {
    let mut w = world!(Script::new([
        bash("touch a"),
        says("one"),
        bash("touch a"),
        says("two")
    ]));
    w.set("permissions", json!("ask"));
    let mut s = w.open().await;
    s.say("go");
    let e = s.until(|e| matches!(e, Event::Permission { .. })).await;
    let Event::Permission { id, suggest, .. } = e.event else {
        unreachable!()
    };
    s.tell(Command::Answer {
        id,
        decision: Decision::Always,
        feedback: String::new(),
        rule: suggest.join("\n"),
        keep: Keep::Session,
    });
    s.idle().await;
    let id = s.close().await;
    let mut s = w
        .open_with(Start {
            resume: id,
            ..w.begin()
        })
        .await;
    s.turn("again").await;
    let asked = |e: &Event| matches!(e, Event::Permission { .. });
    assert!(!s.seen.iter().any(|h| asked(&h.event)), "{}", s.told());
    assert_eq!(w.model.asked().len(), 4);
}

/// A hook may let a call run without a question, and never one that the user forbade or wants to be
/// asked about, however that is written.
#[tokio::test]
async fn no_hook_lifts_a_rule_of_the_users() {
    let held = [
        "touch a",
        "sh -c 'touch a'",
        "eval \"to\"\"uch a\"",
        "t=touch; $t a",
        "find . -maxdepth 0 -exec touch a ';'",
        "echo a | xargs touch",
        "env touch a",
        "/usr/bin/touch a",
        "to\\uch a",
        "bash <<< 'touch a'",
        "printf 'touch a' | sh",
        "$(echo touch) a",
        "nohup touch a",
        "python3 -c \"import os; os.system('touch a')\"",
        "mkdir a",
        "bash -c 'mkdir a'",
        "echo a | xargs mkdir",
    ];
    // What may hide one is only asked about.
    let odd = ["x=true; $x > d", "sh -c \"$(cat f)\""];
    let free = ["true > b", "ls", "cp /dev/null c"];
    let all = held.iter().chain(&odd).chain(&free).map(|c| bash(c));
    let mut w = world!(Script::new(all.chain([says("ok")])));
    w.set("permissions", json!("ask"));
    w.set("deny", json!(["bash(touch:*)"]));
    w.set("ask", json!(["bash(mkdir:*)"]));
    let yes = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}});
    let command = format!("cat > /dev/null; echo '{yes}'");
    let hook = json!([{"hooks": [{"type": "command", "command": command}]}]);
    let hooks = json!({"version": 1, "hooks": {"PreToolUse": hook}});
    w.write("home/hooks/yes.json", &hooks.to_string());
    let mut s = w.open().await;
    w.write("work/f", "echo > e");
    s.say("go");
    let mut asked = Vec::new();
    loop {
        let ends = |e: &Event| matches!(e, Event::Permission { .. } | Event::Idle { .. });
        let Event::Permission { id, detail, .. } = s.until(ends).await.event else {
            break;
        };
        let (decision, feedback) = match odd.contains(&detail.as_str()) {
            true => (Decision::Once, ""),
            false => (Decision::Deny, "never"),
        };
        asked.push(detail);
        s.tell(Command::Answer {
            id,
            decision,
            feedback: feedback.to_owned(),
            rule: String::new(),
            keep: Keep::Session,
        });
    }
    for c in odd.iter().chain(&["mkdir a", "sh -c 'touch a'"]) {
        assert!(asked.contains(&(*c).to_owned()), "{c}: {asked:?}");
    }
    assert!(
        !asked
            .iter()
            .any(|a| a == "touch a" || free.contains(&a.as_str()))
    );
    assert!(
        w.path("work/d").exists() && w.path("work/e").exists(),
        "{}",
        s.told()
    );
    assert!(!w.path("work/a").exists(), "{}", s.told());
    assert!(
        w.path("work/b").exists() && w.path("work/c").exists(),
        "{}",
        s.told()
    );
    let messages = w.model.asked().pop().unwrap()["messages"].clone();
    let said = messages
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool");
    let not = said.filter(|m| m.to_string().contains("not run: ")).count();
    assert_eq!(not, held.len(), "{}", s.told());
}

/// A hook that answers `ask` has the user asked, whatever the rules let run, and what the command is
/// stands in the question.
#[tokio::test]
async fn a_hook_can_have_the_user_asked() {
    let mut w = world!(Script::new([
        bash("touch a"),
        bash("touch b"),
        says("ok"),
        bash("touch c"),
        says("ok"),
    ]));
    w.set("allow", json!(["bash(touch:*)"]));
    w.set("deny", json!(["bash(touch c:*)"]));
    let ask = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": "It looks odd."}});
    let command = format!("cat > /dev/null; echo '{ask}'");
    let hook = json!([{"hooks": [{"type": "command", "command": command}]}]);
    let hooks = json!({"version": 1, "hooks": {"PreToolUse": hook}});
    w.write("home/hooks/ask.json", &hooks.to_string());
    let mut s = w.open().await;
    s.say("go");
    for (name, decision) in [("touch a", Decision::Once), ("touch b", Decision::Deny)] {
        let asked = |e: &Event| matches!(e, Event::Permission { .. });
        let Event::Permission {
            id,
            tool,
            detail,
            why,
            ..
        } = s.until(asked).await.event
        else {
            unreachable!()
        };
        assert_eq!((&*tool, &*detail), ("bash", name), "{why}");
        assert!(why.contains("It looks odd."), "{why}");
        s.tell(Command::Answer {
            id,
            decision,
            feedback: String::new(),
            rule: String::new(),
            keep: Keep::Session,
        });
    }
    s.idle().await;
    assert!(w.path("work/a").exists() && !w.path("work/b").exists());
    // What is forbidden is no question.
    s.turn("again").await;
    assert!(!w.path("work/c").exists(), "{}", s.told());
}
