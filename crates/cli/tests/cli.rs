//! The program itself, with the real Copilot runtime where there is one and a scripted model.

use std::process::Output;

use cheaphand_testkit::{Script, World, bash, says};
use serde_json::{Value, json};
use tokio::process::Command;

async fn cheaphand(w: &World, args: &[&str]) -> Output {
    let mut c = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap());
    c.args(args)
        .env_clear()
        .envs(w.env())
        .current_dir(w.path("work"));
    c.stdin(std::process::Stdio::null()).output().await.unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[tokio::test]
async fn one_task_prints_its_answer() {
    let Some(mut w) = World::new(Script::new([
        bash("touch made"),
        says("Done."),
        says("Again."),
    ]))
    .await
    else {
        return;
    };
    w.set("permissions", json!("ask"));
    let o = cheaphand(&w, &["-p", "make it", "--allow", "bash(touch:*)"]).await;
    assert_eq!(
        (text(&o.stdout).as_str(), o.status.code()),
        ("Done.\n", Some(0)),
        "{}",
        text(&o.stderr)
    );
    assert!(text(&o.stderr).contains("> $ touch made") && w.path("work/made").exists());
    let o = cheaphand(&w, &["-c", "-p", "more", "--output", "json"]).await;
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((&v["ok"], &v["result"]), (&json!(true), &json!("Again.")));
    assert!(
        w.model
            .asked()
            .last()
            .unwrap()
            .to_string()
            .contains("make it")
    );
    let o = cheaphand(&w, &["sessions"]).await;
    let line = text(&o.stdout);
    assert!(
        line.contains(v["session"].as_str().unwrap().get(..8).unwrap()) && line.contains("make it")
    );
}

#[tokio::test]
async fn nobody_is_there_to_approve() {
    let Some(mut w) = World::new(Script::new([bash("touch made"), says("I can't.")])).await else {
        return;
    };
    w.set("permissions", json!("ask"));
    let o = cheaphand(&w, &["-p", "make it", "--output", "stream"]).await;
    let lines: Vec<Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let events: Vec<_> = lines.iter().filter_map(|v| v["event"].as_str()).collect();
    assert!(
        events.contains(&"permission") && events.last() == Some(&"idle"),
        "{events:?}"
    );
    assert!(!w.path("work/made").exists());
    assert!(w.model.last("tool", None).contains("Nobody is here"));
}

#[tokio::test]
async fn a_goal_that_isnt_met_fails() {
    let script = Script::new([says("Did half.")]).when("NOT MET", [says("NOT MET: half")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let o = cheaphand(&w, &["-p", "/goal all of it", "--max-turns", "1"]).await;
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("goal paused: half"),
        "{}",
        text(&o.stderr)
    );
}

#[tokio::test]
async fn what_is_wrong_is_said() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    for (args, code, part) in [
        (&["-p", " "][..], 2, "The message is empty"),
        (&["-c", "-p", "x"], 2, "no session to continue"),
        (
            &["-r", "zz", "-p", "x"],
            2,
            "No session here starts with zz",
        ),
        (&["-C", "/nowhere", "sessions"], 2, "no folder /nowhere"),
        (&["config", "colour"], 2, "no setting \"colour\""),
        (&["config", "effort", "a", "b"], 0, ""),
        (&["config", "bash_timeout", "soon"], 2, "bash_timeout"),
        (&["mcp", "remove", "x"], 2, "no server x"),
        (&["plugin", "remove", "x"], 1, "no plugin x"),
        (&["-p", "x", "--allow", "bash("], 1, "can't be read"),
        (&["--frobnicate"], 2, "--frobnicate"),
        (&["stop"], 0, "no server running"),
    ] {
        let o = cheaphand(&w, args).await;
        let said = text(&o.stderr);
        assert!(
            o.status.code() == Some(code) && said.contains(part),
            "{args:?}: {:?} {said}",
            o.status
        );
    }
}

#[tokio::test]
async fn settings_and_servers_are_changed() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    for args in [
        &["config", "compact_rules", ">800k: 500k, small*: 60%"][..],
        &["mcp", "add", "files", "-e", "A=b", "npx", "-y", "server"],
        &[
            "mcp",
            "add",
            "web",
            "-H",
            "Authorization: Bearer $TOKEN",
            "https://example.com/mcp",
        ],
    ] {
        let o = cheaphand(&w, args).await;
        assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
    }
    let v: Value = serde_json::from_str(&w.read("home/config.json")).unwrap();
    assert_eq!(v["compact_rules"], json!([">800k: 500k", "small*: 60%"]));
    assert_eq!(
        v["mcp_servers"]["files"],
        json!({"command": "npx", "args": ["-y", "server"], "env": {"A": "b"}})
    );
    assert_eq!(
        v["mcp_servers"]["web"]["headers"]["Authorization"],
        "Bearer $TOKEN"
    );
    let o = cheaphand(&w, &["mcp", "remove", "files"]).await;
    assert!(o.status.success() && !w.read("home/config.json").contains("npx"));
}

#[tokio::test]
async fn doctor_finds_everything() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let o = cheaphand(&w, &["doctor"]).await;
    let said = text(&o.stdout);
    assert!(
        o.status.success() && said.contains("Everything a session needs is here"),
        "{said}"
    );
    assert!(
        said.contains("server: not running") && !said.contains(&w.path("").display().to_string())
    );
    w.write("home/config.json", "{");
    let o = cheaphand(&w, &["doctor"]).await;
    assert!(o.status.code() == Some(1) && text(&o.stdout).contains("FIX"));
}
