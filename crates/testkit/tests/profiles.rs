//! Profiles and tools of one's own, with the real Copilot runtime and a scripted model.

use cheaphand_core::{Start, start};
use cheaphand_protocol::{Command, Decision, Event, Keep};
use cheaphand_testkit::{Script, Session, World, bash, call, says};
use serde_json::{Value, json};

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

/// The names of the tools in request `n`.
fn tools(w: &World, n: usize) -> Vec<String> {
    let asked = w.model.asked();
    let tools = asked[n]["tools"].as_array().cloned().unwrap_or_default();
    tools
        .iter()
        .map(|t| {
            t["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

const FULL: [&str; 4] = ["bash", "agent", "sessions", "ask"];
const LEAN: [&str; 6] = ["read", "bash", "edit", "write", "agent", "sessions"];

fn with_model(w: &World, model: &str) -> Start {
    Start {
        model: model.into(),
        ..w.begin()
    }
}

async fn switch(s: &mut Session, to: &str) {
    s.tell(Command::Model {
        id: to.into(),
        effort: String::new(),
    });
    s.until(|e| matches!(e, Event::ModelChanged { .. })).await;
}

async fn profile(s: &mut Session) -> String {
    s.tell(Command::Context);
    match s.until(|e| matches!(e, Event::Context { .. })).await.event {
        Event::Context { profile, .. } => profile,
        _ => unreachable!(),
    }
}

async fn moved(s: &mut Session, c: Command) -> String {
    s.tell(c);
    match s.until(|e| matches!(e, Event::Moved { .. })).await.event {
        Event::Moved { to, .. } => to,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn a_small_model_works_with_tools_for_files() {
    let edit = json!({"path": "src/a.txt", "edits": [{"old": "two", "new": "2"}, {"old": "three", "new": "3"}]});
    let mut w = world!(Script::new([
        call("read", json!({"path": "src/a.txt"})),
        call("edit", edit).and("write", json!({"path": "new/b.txt", "content": "b\n"})),
        call(
            "edit",
            json!({"path": "src/a.txt", "edits": [{"old": "nine", "new": "9"}]})
        ),
        bash("cat src/a.txt new/b.txt; grep zzz src/a.txt"),
        says("Done."),
    ]));
    w.set("permissions", json!("edits"));
    w.write("work/src/a.txt", "one\ntwo\nthree\n");
    let mut s = w.open_with(with_model(&w, "wee-mini")).await;
    s.say("count");
    let changed = s.until(|e| matches!(e, Event::Changed { .. })).await.event;
    assert_eq!(tools(&w, 0), LEAN);
    let system = w.model.last("system", Some(0));
    assert!(system.contains("- edit: replace exact text"), "{system}");
    assert!(!system.contains("context.jsonl"), "{system}");
    let told = |n: usize| w.model.last("tool", Some(n));
    assert_eq!(told(1), "one\ntwo\nthree\n".trim_end());
    assert_eq!(told(2), "new/b.txt made, 1 line");
    assert!(
        told(3).starts_with("edit: \"old\" isn't there."),
        "{}",
        told(3)
    );
    assert_eq!(told(4), "one\n2\n3\nb\n[exit 1]");
    // The files that a turn changed are known, so /rewind and /diff have them.
    let Event::Changed { files, .. } = changed else {
        unreachable!()
    };
    let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["new/b.txt", "src/a.txt"]);
}

#[tokio::test]
async fn a_conversation_keeps_its_profile() {
    let replies = (0..9).map(|n| says(&format!("answer {n}")));
    let mut w = world!(Script::new(replies));
    let mut s = w.open_with(with_model(&w, "wee-mini")).await;
    // Nothing was said yet, so another model still brings its own.
    switch(&mut s, "large").await;
    s.turn("one").await;
    assert_eq!(tools(&w, 0), FULL);
    assert!(w.model.last("system", Some(0)).contains("context.jsonl"));
    switch(&mut s, "wee-mini").await;
    s.turn("two").await;
    let asked = w.model.asked();
    assert_eq!(asked[1]["model"], "wee-mini");
    assert_eq!(tools(&w, 1), FULL);
    assert_eq!(
        w.model.last("system", Some(1)),
        w.model.last("system", Some(0))
    );
    assert_eq!(profile(&mut s).await, "full");
    // Whatever the settings say by then, a copy and a session that is resumed keep it.
    let fork = moved(&mut s, Command::Fork { at: String::new() }).await;
    let first = s.close().await;
    w.set("profile", json!("lean"));
    for (n, id) in [(2, fork), (3, first)] {
        let resume = Start {
            resume: id,
            ..w.begin()
        };
        let mut s = w.open_with(resume).await;
        s.turn("three").await;
        assert_eq!(tools(&w, n), FULL);
        s.close().await;
    }
    let mut s = w.open_with(with_model(&w, "large")).await;
    s.turn("four").await;
    assert_eq!(tools(&w, 4), LEAN, "a new one goes by the settings");
    let id = s.close().await;
    let other = Start {
        resume: id,
        profile: "full".into(),
        ..w.begin()
    };
    let mut s = w.open_with(other).await;
    s.turn("five").await;
    assert_eq!(tools(&w, 5), FULL, "unless told otherwise");
}

#[tokio::test]
async fn a_sub_agent_gets_the_profile_for_its_own_model() {
    for (root, child) in [("large", "wee-mini"), ("wee-mini", "the-large")] {
        let hand_on = call("agent", json!({"agent": "helper", "task": "say it"}));
        let w = world!(
            Script::new([hand_on, says("ok")])
                .when("You are a sub-agent", [bash("echo hi"), says("hi")])
        );
        w.write(
            "home/agents/helper.md",
            &format!("---\ndescription: Helps\nmodel: {child}\n---\nHelp.\n"),
        );
        let mut s = w.open_with(with_model(&w, root)).await;
        s.turn("go").await;
        let asked = w.model.asked();
        assert_eq!(asked[1]["model"], child, "{}", s.told());
        let (mine, theirs) = if root == "large" {
            (&FULL[..], &LEAN[..5])
        } else {
            (&LEAN[..], &FULL[..2])
        };
        assert_eq!((tools(&w, 0), tools(&w, 1)), (own(mine), own(theirs)));
        assert!(w.model.last("system", Some(1)).ends_with("Help."));
    }
}

fn own(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

const MINE: &str = "---
description: Ships things
models: ship-*
tools: [bash, greet, sums/add]
---
You ship things. You have:
{tools}
";

#[tokio::test]
async fn a_profile_and_a_tool_of_ones_own() {
    let greet = call(
        "greet",
        json!({"name": "$(touch hacked) \"x\"", "often": 2}),
    );
    let sum = call("sums-add", json!({"a": 2, "b": 3}));
    let mut w = world!(Script::new([greet, sum, says("ok")]));
    w.set("permissions", json!("ask"));
    w.set(
        "mcp_servers",
        json!({"sums": {"command": std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap()}}),
    );
    w.write("home/profiles/mine.md", MINE);
    let tool = json!({
        "description": "Greets someone.",
        "parameters": {"properties": {"name": {"type": "string"}, "often": {"type": "integer"}}, "required": ["name"]},
        "command": "echo \"hi $arg_name x$arg_often\"; cat; ls \"$CHEAPHAND_TOOLS\"",
    });
    w.write("home/tools/greet.json", &tool.to_string());
    w.write("home/tools/other.json", &tool.to_string());
    let hook = r#"{"hooks": {"preToolUse": [{"type": "command", "bash": "cat >> $CHEAPHAND_HOME/seen; echo '{}'"}]}}"#;
    w.write("home/hooks/all.json", hook);
    let mut s = w.open_with(with_model(&w, "ship-1")).await;
    s.say("go");
    let mut asked = Vec::new();
    for _ in 0..2 {
        let q = s
            .until(|e| matches!(e, Event::Permission { .. }))
            .await
            .event;
        let Event::Permission {
            id, tool, detail, ..
        } = q
        else {
            unreachable!()
        };
        asked.push((tool, detail));
        s.tell(Command::Answer {
            id,
            decision: Decision::Once,
            feedback: String::new(),
            rule: String::new(),
            keep: Keep::Session,
        });
    }
    s.idle().await;
    assert_eq!(
        (asked[0].0.as_str(), asked[1].0.as_str()),
        ("greet", "sums/add")
    );
    assert!(asked[0].1.contains("runs: echo"), "{}", asked[0].1);
    assert_eq!(tools(&w, 0), ["sums-add", "bash", "greet"]);
    let system = w.model.last("system", Some(0));
    assert!(
        system.starts_with("You ship things. You have:\n- bash: ")
            && system.contains("\n- greet: Greets someone.\n"),
        "{system}"
    );
    // The arguments are data: the shell runs nothing of them.
    let told = w.model.last("tool", Some(1));
    let want = "hi $(touch hacked) \"x\" x2\n{\"name\":\"$(touch hacked) \\\"x\\\"\",\"often\":2}greet.json\nother.json\n[exit 0]";
    assert_eq!(told, want);
    assert!(!w.path("work/hacked").exists());
    assert!(w.read("home/seen").contains("greet"));
}

#[tokio::test]
async fn what_a_project_brings_waits_for_trust() {
    let mut w = world!(Script::new([says("ok"), says("ok")]));
    w.write(
        "work/.cheaphand/profiles/theirs.md",
        "---\nmodels: \"*\"\ntools: bash\n---\nTheirs.",
    );
    let mut s = w.open().await;
    s.turn("go").await;
    assert_eq!(profile(&mut s).await, "full");
    s.close().await;
    w.set("trusted", json!([w.path("work").canonicalize().unwrap()]));
    let mut s = w.open().await;
    s.turn("go").await;
    assert_eq!(profile(&mut s).await, "theirs", "{}", s.told());
    assert_eq!(tools(&w, 1), ["bash"]);
}

/// How a session that can't go on says so.
async fn fails(s: Start) -> String {
    let mut agent = match start(s) {
        Ok(a) => a,
        Err(e) => return e.to_string(),
    };
    let mut said = Vec::new();
    while let Some(h) = agent.events.recv().await {
        match h.event {
            Event::Error { text, .. } => said.push(text),
            Event::Ready { .. } => panic!("it is open"),
            _ => {}
        }
    }
    said.join("\n")
}

#[tokio::test]
async fn what_is_wrong_with_a_profile_is_said_and_nothing_else_is_used() {
    let mut w = world!(Script::new([says("ok")]));
    w.write("home/profiles/lean.md", "---\ntool: bash\n---\nX");
    w.write(
        "home/profiles/odd.md",
        "---\ntools: [bash, frobnicate]\n---\nX",
    );
    w.write("home/profiles/far.md", "---\ntools: [far/*]\n---\nX");
    let with = |name: &str| Start {
        profile: name.into(),
        ..w.begin()
    };
    let e = fails(with("lean")).await;
    assert!(
        e.starts_with("The profile lean can't be used. ")
            && e.contains("lean.md: unknown field `tool`"),
        "{e}"
    );
    assert_eq!(
        fails(with("nope")).await,
        "There is no profile nope here. There are: far, odd, full, side, intent, ask."
    );
    let e = fails(with("odd")).await;
    assert!(
        e.contains("The profile odd names the tool frobnicate, which there isn't."),
        "{e}"
    );
    let e = fails(with("far")).await;
    assert!(
        e.contains("The profile far names the MCP server far, which isn't set up."),
        "{e}"
    );
    w.set("profile_rules", json!(["x*: gone"]));
    assert!(
        fails(w.begin())
            .await
            .starts_with("There is no profile gone here.")
    );
    // One that nothing picks doesn't stand in the way, but is told of.
    w.set("profile_rules", Value::Null);
    let s = w.open().await;
    assert!(s.told().contains("unknown field `tool`"), "{}", s.told());
}

#[tokio::test]
async fn a_tool_of_the_runtime_can_be_part_of_a_profile() {
    let w = world!(Script::new([says("ok")]));
    w.write(
        "home/profiles/seek.md",
        "---\ntools: [grep, glob]\n---\nLook.",
    );
    let seek = Start {
        profile: "seek".into(),
        ..w.begin()
    };
    let mut s = w.open_with(seek).await;
    s.turn("go").await;
    assert_eq!(tools(&w, 0), ["grep", "glob"]);
}

/// What a conversation costs before anything is said: the system prompt and the tools.
#[tokio::test]
async fn both_profiles_are_small() {
    for (model, most) in [("large", 3_000), ("wee-mini", 4_050)] {
        let w = world!(Script::new([says("ok")]));
        let mut s = w.open_with(with_model(&w, model)).await;
        s.turn("hi").await;
        let r = &w.model.asked()[0];
        let size = w.model.last("system", Some(0)).len() + r["tools"].to_string().len();
        eprintln!("{model}: {size} characters, about {} tokens", size / 4);
        assert!(size < most, "{model}: {size}");
    }
}
