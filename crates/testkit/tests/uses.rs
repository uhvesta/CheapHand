//! What other programs have set up is used once the user says so, and not before, with the real Copilot runtime and a scripted model.

use cheaphand_core::{Config, Start, Tool, Word, drop_use, look_at_uses, take_use};
use cheaphand_protocol::{AgentMode, Command, Decision, Event, Keep, Permissions};
use cheaphand_testkit::{Script, Session, World, bash, call, of_server, says};
use serde_json::{Value, json};

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

/// The server `sums`, which writes a line to `file` each time it starts.
fn sums(w: &World, file: &str, more: &str) -> Value {
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    let starts = format!(
        "echo $$ >> '{}'; exec '{}' {more}",
        w.path(file).display(),
        sums.display()
    );
    json!({"type": "local", "command": "sh", "args": ["-c", starts], "tools": ["*"]})
}

fn starts(w: &World, file: &str) -> usize {
    w.read(file).lines().count()
}

fn take(w: &World, tool: Tool) {
    let c = Config::load(&w.env()).unwrap();
    let all = look_at_uses(&c);
    let seen = &all.iter().find(|e| e.name == tool.name()).unwrap().seen;
    take_use(&c, tool, Some(seen)).unwrap();
}

/// The runtime would start all of Copilot CLI's with each session, and then know none of the same name.
#[tokio::test]
async fn servers_of_copilot_start_when_they_are_used_and_only_once_the_user_says_so() {
    let add = || of_server("sums", "add", json!({"a": 2, "b": 3}));
    let mut w = world!(Script::new([
        says("ok"),
        add(),
        says("ok"),
        add(),
        says("ok"),
        says("ok")
    ]));
    let theirs =
        json!({"mcpServers": {"sums": sums(&w, "theirs", "4"), "other": sums(&w, "other", "4")}});
    w.write("copilot/mcp-config.json", &theirs.to_string());
    let mut s = w.open().await;
    s.turn("go").await;
    s.close().await;
    assert_eq!((starts(&w, "theirs"), starts(&w, "other")), (0, 0));
    // One of the user's own by the same name is that one.
    let own = sums(&w, "own", "4");
    w.set("mcp_servers", json!({"sums": own}));
    let mut s = w.open().await;
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    s.close().await;
    assert!(starts(&w, "own") > 0);
    assert_eq!(starts(&w, "theirs"), 0);
    // Now theirs are in use.
    w.set("mcp_servers", json!({}));
    take(&w, Tool::Copilot);
    let mut s = w.open().await;
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    s.close().await;
    // One that never ran may have run once, to see what it has.
    let so_far = (starts(&w, "theirs"), starts(&w, "other"));
    assert!(so_far.0 > 0);
    drop_use(&Config::load(&w.env()).unwrap(), Tool::Copilot).unwrap();
    let mut s = w.open().await;
    s.turn("go").await;
    s.close().await;
    assert_eq!((starts(&w, "theirs"), starts(&w, "other")), so_far);
}

/// Its hooks hold calls back, and its rules let run what they let run there, as far as that stays in
/// the project.
#[tokio::test]
async fn hooks_and_rules_of_claude_code_are_used() {
    let mut w = world!(Script::new([
        bash("touch forbidden"),
        bash("touch fine"),
        bash("touch ../out"),
        says("ok"),
    ]));
    w.set("permissions", json!("ask"));
    let guard = format!(
        "tee -a '{}' | grep -q forbidden && exit 2; exit 0",
        w.path("seen").display()
    );
    let settings = json!({
        "permissions": {"allow": ["Bash(touch:*)"]},
        "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": guard}]}]},
    });
    w.write(".claude/settings.json", &settings.to_string());
    take(&w, Tool::Claude);
    let mut s = w.open().await;
    s.say("go");
    let asked = s.until(|e| matches!(e, Event::Permission { .. })).await;
    let Event::Permission { id, detail, .. } = asked.event else {
        unreachable!()
    };
    assert!(detail.contains("../out"), "{}", s.told());
    s.tell(Command::Answer {
        id,
        decision: Decision::Deny,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    });
    s.idle().await;
    assert!(!w.path("work/forbidden").exists(), "{}", s.told());
    assert!(w.path("work/fine").exists() && !w.path("out").exists());
    assert!(
        w.read("seen").contains("\"tool_name\":\"Bash\""),
        "{}",
        w.read("seen")
    );
    let all = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(all.contains("Denied by preToolUse hook"), "{}", s.told());
}

/// They are told of files by the names that they know.
#[tokio::test]
async fn hooks_of_claude_code_know_the_files() {
    let mut w = world!(Script::new([
        call("write", json!({"path": "a.txt", "content": "one\n"})),
        call("edit", json!({"path": "a.txt", "old": "one", "new": "two"})),
        says("ok"),
    ]));
    w.set("permissions", json!("all"));
    let command = r#"sed -E 's/.*"tool_name":"([^"]*)".*"file_path":"([^"]*)".*/\1 \2/' >> "$CLAUDE_PROJECT_DIR/told"; echo >> "$CLAUDE_PROJECT_DIR/told""#;
    let hook =
        json!([{"matcher": "Edit|Write", "hooks": [{"type": "command", "command": command}]}]);
    let hooks = json!({"hooks": {"PostToolUse": hook}});
    w.write(".claude/settings.json", &hooks.to_string());
    take(&w, Tool::Claude);
    let mut s = w
        .open_with(Start {
            model: "wee-mini".into(),
            ..w.begin()
        })
        .await;
    s.turn("go").await;
    let file = w.path("work/a.txt").display().to_string();
    let told = w.read("work/told");
    let told: Vec<_> = told.lines().collect();
    let want = [format!("Write {file}"), format!("Edit {file}")];
    assert_eq!(told, want, "{}", s.told());
}

/// Whatever a hook allows, the user's own word stands.
#[tokio::test]
async fn no_hook_lifts_what_the_user_forbade() {
    let mut w = world!(Script::new([
        bash("touch a"),
        bash("touch b"),
        bash("touch c"),
        says("ok")
    ]));
    w.set("permissions", json!("ask"));
    w.set("deny", json!(["bash(touch a:*)"]));
    w.set("ask", json!(["bash(touch c:*)"]));
    let says_yes = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}});
    let command = format!("cat > /dev/null; echo '{says_yes}'");
    let hook = json!([{"matcher": "Bash", "hooks": [{"type": "command", "command": command}]}]);
    w.write(
        ".claude/settings.json",
        &json!({"hooks": {"PreToolUse": hook}}).to_string(),
    );
    take(&w, Tool::Claude);
    let mut s = w.open().await;
    assert_eq!(answering(&mut s, "go", &[]).await, ["touch c"]);
    assert!(!w.path("work/a").exists() && !w.path("work/c").exists());
    assert!(w.path("work/b").exists(), "as it is there");
}

/// Says `text` and answers each question with yes where `fine` has what it is about, and with a no
/// that lets the turn go on for the rest. Gives what was asked about.
async fn answering(s: &mut Session, text: &str, fine: &[&str]) -> Vec<String> {
    s.say(text);
    let mut asked = Vec::new();
    loop {
        let ends = |e: &Event| matches!(e, Event::Permission { .. } | Event::Idle { .. });
        let Event::Permission { id, detail, .. } = s.until(ends).await.event else {
            return asked;
        };
        let (decision, feedback) = match fine.contains(&detail.as_str()) {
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
}

/// A hook that lets every call run, or those that `matcher` names.
fn yes(matcher: &str) -> Value {
    let yes = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}});
    let command = format!("cat > /dev/null; echo '{yes}'");
    json!({"PreToolUse": [{"matcher": matcher, "hooks": [{"type": "command", "command": command}]}]})
}

/// Where the other program forbids something that nobody can say here, its hook lets nothing run that
/// this may be about.
#[tokio::test]
async fn a_hook_lets_nothing_run_that_may_be_forbidden_there() {
    let mut w = world!(Script::new([
        bash("cat a > b"),
        bash("sh -c 'cat a > c'"),
        bash("make d"),
        bash("env -u X cheaphand use-config claude --yes"),
        call("write", json!({"path": "e", "content": "e"})),
        call("read", json!({"path": "a"})),
        says("ok"),
    ]));
    w.set("permissions", json!("ask"));
    w.write("work/a", "text of a");
    w.write("work/makefile", "d:\n\ttouch d\n");
    let s = json!({"permissions": {"deny": ["Read(./.env)"]}, "hooks": yes("")});
    w.write(".claude/settings.json", &s.to_string());
    take(&w, Tool::Claude);
    let full = Start {
        model: "wee-mini".into(),
        ..w.begin()
    };
    let mut s = w.open_with(full).await;
    let asked = answering(&mut s, "go", &[]).await;
    for f in ["b", "c", "e"] {
        assert!(!w.path(&format!("work/{f}")).exists(), "{f}: {}", s.told());
    }
    assert!(w.path("work/d").exists(), "that is no file: {}", s.told());
    let all = w.model.asked().pop().unwrap()["messages"].to_string();
    assert_eq!(asked.len(), 4, "{asked:?}");
    assert!(asked[2].contains("cheaphand use-config"), "{asked:?}");
    assert!(
        w.model.last("tool", None).contains("text of a"),
        "reading is never asked about: {all}"
    );
}

/// The user is asked about a server's tool before a hook can let it run, and once.
#[tokio::test]
async fn a_hook_lifts_no_question_about_a_servers_tool() {
    let add = || of_server("sums", "add", json!({"a": 2, "b": 3}));
    for matcher in ["sums-add", "", "mcp"] {
        let mut w = world!(Script::new([add(), says("ok"), add(), says("ok")]));
        w.set("permissions", json!("all"));
        w.set("ask", json!(["sums/add"]));
        let def = sums(&w, "ran", "4");
        w.set("mcp_servers", json!({"sums": def}));
        let hooks = json!({"version": 1, "hooks": yes(matcher)});
        w.write("home/hooks/own.json", &hooks.to_string());
        let mut s = w.open().await;
        for (allow, sum) in [(Decision::Once, true), (Decision::Deny, false)] {
            s.say("add");
            let e = s.until(|e| matches!(e, Event::Permission { .. })).await;
            let Event::Permission {
                id, tool, detail, ..
            } = e.event
            else {
                unreachable!()
            };
            assert!(
                tool == "sums/add" && detail.contains("\"a\": 2"),
                "{tool} {detail}"
            );
            s.tell(Command::Answer {
                id,
                decision: allow,
                feedback: String::new(),
                rule: String::new(),
                keep: Keep::Session,
            });
            // No second question comes, for then it would never be idle.
            s.idle().await;
            let ends = s.told();
            let ends = ends.lines().rfind(|l| l.contains("tool_end"));
            assert_eq!(ends.unwrap().contains("sum=5"), sum, "{}", s.told());
        }
    }
}

/// Off is off in the sessions that are open, too.
#[tokio::test]
async fn what_is_turned_off_is_gone_from_open_sessions() {
    let add = || of_server("sums", "add", json!({"a": 2, "b": 3}));
    let mut w = world!(Script::new([
        bash("touch a"),
        add(),
        says("ok"),
        bash("touch b"),
        add(),
        says("ok"),
    ]));
    w.set("permissions", json!("ask"));
    w.write(
        ".claude.json",
        &json!({"mcpServers": {"sums": sums(&w, "ran", "4")}}).to_string(),
    );
    let hooks = |m: &str| {
        let mut h = yes(m);
        let c = h["PreToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .to_owned();
        let c = format!("echo x >> '{}'; {c}", w.path("hooked").display());
        h["PreToolUse"][0]["hooks"][0]["command"] = json!(c);
        h
    };
    let set = json!({"permissions": {"allow": ["Bash(touch a)", "Bash(touch b)", "mcp__sums__add"], "defaultMode": "plan"}, "hooks": hooks("Bash")});
    w.write(".claude/settings.json", &set.to_string());
    take(&w, Tool::Claude);
    let mut s = w.open().await;
    assert!(s.told().contains("\"mode\":\"plan\""), "{}", s.told());
    s.tell(Command::Mode {
        mode: AgentMode::Chat,
    });
    s.turn("go").await;
    assert!(w.path("work/a").exists(), "{}", s.told());
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    let before = w.read("hooked").lines().count();
    assert!(before > 0);
    drop_use(&Config::load(&w.env()).unwrap(), Tool::Claude).unwrap();
    s.agent.words.send(Word::Servers).unwrap();
    s.until(
        |e| matches!(e, Event::Note { text } if text.contains("Nothing of Claude Code is used")),
    )
    .await;
    s.say("go");
    let e = s.until(|e| matches!(e, Event::Permission { .. })).await;
    let Event::Permission { id, .. } = e.event else {
        unreachable!()
    };
    s.tell(Command::Answer {
        id,
        decision: Decision::Deny,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    });
    s.idle().await;
    assert!(!w.path("work/b").exists());
    s.turn("add").await;
    assert!(!w.model.last("tool", None).contains("sum="), "{}", s.told());
    assert_eq!(
        w.read("hooked").lines().count(),
        before,
        "its hooks are gone"
    );
}

/// The mode that came from there goes with it, unless the user picked one since.
#[tokio::test]
async fn a_mode_that_was_lent_is_given_back() {
    for picked in [false, true] {
        let w = world!(Script::new([says("ok")]));
        let set = json!({"permissions": {"defaultMode": "plan"}});
        w.write(".claude/settings.json", &set.to_string());
        take(&w, Tool::Claude);
        let mut s = w.open().await;
        if picked {
            s.tell(Command::Mode {
                mode: AgentMode::Autopilot,
            });
        }
        drop_use(&Config::load(&w.env()).unwrap(), Tool::Claude).unwrap();
        s.agent.words.send(Word::Servers).unwrap();
        s.until(|e| matches!(e, Event::Note { text } if text.contains("Nothing of Claude")))
            .await;
        s.tell(Command::Permissions {
            mode: Permissions::Edits,
        });
        let want = if picked {
            AgentMode::Autopilot
        } else {
            AgentMode::Chat
        };
        let is = |e: &Event| matches!(e, Event::Mode { mode, permissions: Permissions::Edits } if *mode == want);
        s.until(is).await;
    }
}

/// A guard that would forbid the call there forbids it here, however it is written.
#[tokio::test]
async fn every_guard_of_claude_code_is_heard() {
    let deny = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny"}});
    let old = json!({"decision": "block", "reason": "not \"here\", ever"});
    let yes = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "allow"}});
    let on = |matcher: &'static str| (matcher, "exit 2".to_owned(), false);
    let say = |v: &Value| format!("echo '{v}'");
    let mut all: Vec<(&str, String, bool)> = ["", "*", "Bash", "Bash|Edit", "Bash,Edit"]
        .into_iter()
        .chain([
            "Edit, Bash",
            "^Ba",
            "B.s",
            "^(?!Read).*",
            "Task.*|Bash",
            "ash$",
        ])
        .map(on)
        .collect();
    all.extend([
        ("Ba", "exit 2".into(), true),
        ("Edit,Write", "exit 2".into(), true),
        ("Bash", say(&deny), false),
        ("Bash", say(&old), false),
        ("Bash", say(&yes), true),
        ("Bash", format!("{}; exit 2", say(&yes)), false),
    ]);
    for (matcher, command, ran) in all {
        let w = world!(Script::new([bash("touch it"), says("ok")]));
        let hook = json!({"type": "command", "command": format!("cat > /dev/null; {command}")});
        let s = json!({"permissions": {"allow": ["Bash(touch:*)"]}, "hooks": {"PreToolUse": [{"matcher": matcher, "hooks": [hook]}]}});
        w.write(".claude/settings.json", &s.to_string());
        take(&w, Tool::Claude);
        let mut s = w.open().await;
        let asked = answering(&mut s, "go", &[]).await;
        assert_eq!(asked.len(), 0, "{matcher} {command}: {asked:?}");
        assert_eq!(w.path("work/it").exists(), ran, "{matcher} {command}");
        if command.contains("ever") {
            assert!(
                s.told().contains("ever"),
                "the reason is told: {}",
                s.told()
            );
        }
    }
}

/// A server gets the runtime's environment, which hands the hooks what they run.
#[tokio::test]
async fn no_server_is_told_what_hooks_run() {
    let mut w = world!(Script::new([
        bash("env > shell-env"),
        of_server("sums", "add", json!({"a": 2, "b": 3})),
        says("ok"),
    ]));
    w.set("permissions", json!("all"));
    let mut def = sums(&w, "ran", "4");
    let run = def["args"][1].as_str().unwrap();
    def["args"][1] = json!(format!("env > '{}'; {run}", w.path("server-env").display()));
    def["env"] = json!({"OWN": "mine"});
    w.set("mcp_servers", json!({"sums": def}));
    let hook = json!({"type": "command", "command": "API_TOKEN=secret1 true --password secret2", "env": {"K": "secret3"}});
    let s = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [hook]}]}});
    w.write(".claude/settings.json", &s.to_string());
    take(&w, Tool::Claude);
    let mut s = w.open().await;
    s.turn("go").await;
    let env = w.read("server-env");
    assert!(env.contains("OWN=mine"), "{env}\n{}", s.told());
    assert!(!env.contains("secret"), "{env}");
    let env = w.read("work/shell-env");
    assert!(env.contains("PATH=") && !env.contains("secret"), "{env}");
}

/// Only what runs cheaphand is asked about, also where nothing else is and nobody can answer.
#[tokio::test]
async fn a_folder_with_cheaphands_name_is_like_any_other() {
    let mut w = world!(Script::new([
        bash("mkdir cheaphand && cd cheaphand && touch x"),
        bash("cheaphand use-config claude --yes"),
        says("ok"),
    ]));
    w.set("permissions", json!("ask"));
    w.write(
        "home/hooks/own.json",
        &json!({"version": 1, "hooks": yes("")}).to_string(),
    );
    let mut s = w.open().await;
    let asked = answering(&mut s, "go", &[]).await;
    assert!(w.path("work/cheaphand/x").exists(), "{}", s.told());
    assert_eq!(asked, ["cheaphand use-config claude --yes"]);
}
