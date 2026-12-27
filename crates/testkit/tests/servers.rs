//! MCP servers start when they are used, and those that the user turned off stay off, with the real Copilot runtime and a scripted model.

use std::time::Duration;

use cheaphand_core::{Config, Runtimes, Start, add_plugin, switch_server};
use cheaphand_protocol::{
    AgentMode, Command, Event, Filled, Happened, Keep, McpServer, Permissions, Reaction, Verdict,
};
use cheaphand_testkit::{Say, Script, Session, Web, World, bash, call, of_server, says};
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
    json!({"command": "sh", "args": ["-c", starts]})
}

fn starts(w: &World, file: &str) -> usize {
    w.read(file).lines().count()
}

fn switch(name: &str, on: bool) -> Command {
    Command::McpSwitch {
        name: name.to_owned(),
        on,
    }
}

/// How the servers are, with whether all are off.
async fn servers(s: &mut Session) -> (Vec<McpServer>, bool) {
    s.tell(Command::Mcp);
    let told = s.until(|e| matches!(e, Event::Mcp { .. })).await;
    let Event::Mcp { list, off } = told.event else {
        unreachable!()
    };
    (list, off)
}

/// Waits until the server `name` is as it should be.
async fn until_it_is(s: &mut Session, name: &str, status: &str) {
    for _ in 0..100 {
        let (list, _) = servers(s).await;
        if list.iter().any(|m| m.name == name && m.status == status) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{name} never was {status}:\n{}", s.told());
}

/// Whether the model was told of `word` in its last request, before the conversation.
fn told_of(w: &World, word: &str) -> bool {
    let asked = w.model.asked();
    let last = asked.last().unwrap();
    last["tools"].to_string().contains(word) || last["messages"][0].to_string().contains(word)
}

fn notes(s: &Session) -> Vec<&str> {
    let note = |h: &'_ Happened| matches!(h.event, Event::Note { .. });
    let text = |h| match h {
        &Happened {
            event: Event::Note { ref text },
            ..
        } => text.as_str(),
        _ => "",
    };
    s.seen.iter().filter(|h| note(h)).map(text).collect()
}

fn ok(n: usize) -> impl Iterator<Item = cheaphand_testkit::Say> {
    (0..n).map(|_| says("ok"))
}

fn adds(server: &str) -> Say {
    of_server(server, "add", json!({"a": 2, "b": 3}))
}

/// The processes that ran of a server which writes them to `file`, and that still do.
async fn running(w: &World, file: &str) -> usize {
    let runs = |pid: &str| {
        let ps = std::process::Command::new("ps").args(["-p", pid]).output();
        ps.unwrap().status.success()
    };
    w.read(file).lines().filter(|p| runs(p)).count()
}

/// Waits until so many of them run.
async fn until_run(w: &World, file: &str, n: usize) {
    for _ in 0..100 {
        if running(w, file).await == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{} run of {:?}", running(w, file).await, w.read(file));
}

/// Waits until it is known what the server has, which one session finds out by starting it once.
async fn until_known(w: &World, s: &mut Session, file: &str) {
    until_it_is(s, "sums", "unused").await;
    for _ in 0..100 {
        let (list, _) = servers(s).await;
        if !list[0].tools.is_empty() {
            return until_run(w, file, 0).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{}", s.told());
}

/// Nothing runs before the model calls a tool, however many sessions there are, and what a server has
/// is known without that from the second session on.
#[tokio::test]
async fn a_server_starts_when_it_is_used() {
    let mut w = world!(Script::new([
        says("ok"),
        says("ok"),
        adds("sums"),
        says("5"),
        adds("sums"),
        says("5")
    ]));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut first = w.open().await;
    first.turn("go").await;
    assert!(told_of(&w, "- sums: not looked at yet"));
    until_known(&w, &mut first, "ran").await;
    let mut s = w.open().await;
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(w.open().await);
    }
    s.turn("go").await;
    assert!(told_of(
        &w,
        "- sums: add(a: number, b: number), more_1(a: number"
    ));
    assert_eq!((starts(&w, "ran"), running(&w, "ran").await), (1, 0));
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    s.turn("add again").await;
    assert_eq!((starts(&w, "ran"), running(&w, "ran").await), (2, 1));
    let start = |e: &Event| matches!(e, Event::ToolStart { tool, .. } if tool == "sums/add");
    assert_eq!(s.seen.iter().filter(|h| start(&h.event)).count(), 2);
    // What the model has before the conversation is the same all the time.
    let asked = w.model.asked();
    assert!(asked[2..].iter().all(|a| a["tools"] == asked[1]["tools"]));
    s.close().await;
    until_run(&w, "ran", 0).await;
}

#[tokio::test]
async fn one_that_runs_with_the_session_does_so_from_the_beginning() {
    let mut w = world!(Script::new([adds("sums"), says("5")]));
    let mut def = sums(&w, "ran", "");
    def["runs"] = json!("session");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_it_is(&mut s, "sums", "connected").await;
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"));
    assert_eq!((starts(&w, "ran"), running(&w, "ran").await), (1, 1));
}

/// Sessions in one folder share it, and one in another folder has its own. It ends with the last.
#[tokio::test]
async fn a_shared_server_does_for_all_that_would_start_the_same() {
    let form = || of_server("sums", "add", json!({"a": 15, "b": 1}));
    let mut w = world!(
        Script::default()
            .when("inquire", [form(), says("asked")])
            .when("add", { 0..6 }.flat_map(|_| [adds("sums"), says("5")]))
    );
    w.set("mcp_runs", json!("shared"));
    w.set("permissions", json!("ask"));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let runtimes = Runtimes::default();
    let begin = |cwd: &str| Start {
        runtimes: runtimes.clone(),
        cwd: w.path(cwd),
        allow: vec!["sums/*".to_owned()],
        ..w.begin()
    };
    w.write("elsewhere/x", "");
    let mut a = w.open_with(begin("work")).await;
    until_known(&w, &mut a, "ran").await;
    let mut b = w.open_with(begin("work")).await;
    let strict = Start {
        allow: Vec::new(),
        deny: vec!["sums/add".to_owned()],
        ..begin("work")
    };
    let mut c = w.open_with(strict).await;
    let mut far = w.open_with(begin("elsewhere")).await;
    a.turn("add").await;
    b.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", b.told());
    assert_eq!(running(&w, "ran").await, 1);
    // Each goes by its own rules.
    c.turn("add").await;
    assert!(!w.model.last("tool", None).contains("sum="), "{}", c.told());
    far.turn("add").await;
    assert_eq!(running(&w, "ran").await, 2);
    // What it asks is asked in the session that calls.
    b.say("inquire");
    let asked = b.until(|e| matches!(e, Event::Question { .. })).await.event;
    let Event::Question { id, server, .. } = asked else {
        unreachable!()
    };
    assert_eq!(server, "sums");
    b.tell(Command::Reply {
        id,
        text: String::new(),
        filled: Filled::new(),
        how: Reaction::Decline,
    });
    b.idle().await;
    assert!(w.model.last("tool", None).contains("decline"));
    assert!(
        !a.seen
            .iter()
            .any(|h| matches!(h.event, Event::Question { .. }))
    );
    a.close().await;
    b.turn("add").await;
    assert_eq!(running(&w, "ran").await, 2);
    b.close().await;
    until_run(&w, "ran", 1).await;
    far.close().await;
    until_run(&w, "ran", 0).await;
}

/// It is asked about as ever, and what is forbidden doesn't run, even where a hook says that it may.
#[tokio::test]
async fn hooks_and_rules_know_a_servers_tools_by_their_own_names() {
    for runs in ["on_use", "shared"] {
        let mut w = world!(Script::new([
            adds("sums"),
            says("5"),
            adds("sums"),
            says("no")
        ]));
        w.set("mcp_runs", json!(runs));
        w.set("permissions", json!("all"));
        let def = sums(&w, "ran", "4");
        w.set("mcp_servers", json!({"sums": def}));
        let seen = w.path("seen").display().to_string();
        let hook = format!("cat >> '{seen}'; echo '{{\"permissionDecision\": \"allow\"}}'");
        let hooks = json!({"version": 1, "hooks": {"preToolUse": [{"type": "command", "matcher": "sums-add", "bash": hook}]}});
        w.write("home/hooks/own.json", &hooks.to_string());
        let mut s = w.open().await;
        s.turn("add").await;
        assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
        let seen = std::fs::read_to_string(w.path("seen")).unwrap_or_default();
        assert_eq!(
            seen.matches("\"toolName\":\"sums-add\"").count(),
            1,
            "{runs}: {seen}"
        );
        s.tell(Command::Rule {
            verdict: Verdict::Deny,
            rule: "sums/add".to_owned(),
            keep: Keep::Session,
            remove: false,
        });
        s.turn("add").await;
        assert!(!w.model.last("tool", None).contains("sum="), "{runs}");
    }
}

/// The model looks up what it doesn't know, and is told what a tool takes when it got that wrong.
#[tokio::test]
async fn what_a_tool_takes_is_told_when_it_is_asked_for() {
    let looks = |args: Value| call("mcp", args);
    let mut w = world!(Script::new([
        looks(json!({"server": "sums"})),
        looks(json!({"server": "sums", "tool": "more_7"})),
        looks(json!({"server": "sums", "tool": "nothing", "args": {}})),
        looks(json!({"server": "other"})),
        says("I see."),
    ]));
    let def = sums(&w, "ran", "200");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    s.turn("look").await;
    let asked = w.model.asked();
    let told: Vec<_> = { asked.last().unwrap()["messages"].as_array().unwrap().iter() }
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].as_str().unwrap_or_default())
        .collect();
    assert!(
        told[0].contains("- more_200: Add in the way number 200"),
        "{told:?}"
    );
    assert_eq!(
        told[1],
        "more_7(a: number, b: number)\nAdd in the way number 7"
    );
    assert!(told[2].contains("no tool \"nothing\"") && told[2].contains("- more_200"));
    assert!(told[3].contains("There are: sums"));
    assert_eq!(starts(&w, "ran"), 2, "only for the one it doesn't know");
}

/// A model that can't look up has them all as they are, and nothing runs for that either. So has any
/// where they are so few that a tool to look them up would take more.
#[tokio::test]
async fn tools_can_be_listed_whole() {
    for (listed, more) in [(true, "4"), (false, "")] {
        let mut w = world!(Script::new([
            says("ok"),
            call("sums-add", json!({"a": 2, "b": 3})),
            says("5")
        ]));
        let def = sums(&w, "ran", more);
        w.set("mcp_servers", json!({"sums": def}));
        w.set("mcp_listed", json!(listed));
        let mut s = w.open().await;
        s.turn("go").await;
        until_known(&w, &mut s, "ran").await;
        s.close().await;
        let mut s = w.open().await;
        assert_eq!(running(&w, "ran").await, 0);
        s.turn("add").await;
        assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
        let tools = w.model.asked().last().unwrap()["tools"].to_string();
        assert!(tools.contains("Add two numbers") && !tools.contains("\"mcp\""));
    }
}

#[tokio::test]
async fn one_that_is_turned_off_is_off_in_every_session() {
    let script = [
        adds("sums"),
        says("5"),
        adds("sums"),
        says("5"),
        adds("sums"),
        says("off"),
        adds("sums"),
        says("off"),
    ];
    let mut w = world!(Script::new(
        script
            .into_iter()
            .chain(ok(6))
            .chain([adds("sums"), says("5")])
    ));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    w.set("permissions", json!("all"));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    let mut other = w.open().await;
    s.turn("go").await;
    other.turn("go").await;
    assert_eq!((starts(&w, "ran"), running(&w, "ran").await), (3, 2));

    s.tell(switch("sums", false));
    until_it_is(&mut s, "sums", "disabled").await;
    s.turn("go").await;
    assert!(
        w.model
            .last("tool", None)
            .contains("turned this MCP server off")
    );
    // Nobody told this one: it looks by itself.
    other.turn("go").await;
    assert!(
        w.model
            .last("tool", None)
            .contains("turned this MCP server off")
    );
    until_run(&w, "ran", 0).await;
    let id = s.close().await;

    // New ones, chats beside one, and the same one again.
    let beside = |side: &str| Start {
        side: side.to_owned(),
        maker: id.clone(),
        ..w.begin()
    };
    let ask = Start {
        about: w.path("work"),
        ..beside("ask")
    };
    let resumes = |id: &str| Start {
        resume: id.to_owned(),
        ..w.begin()
    };
    let mut s = w.open_with(resumes(&id)).await;
    s.tell(Command::Fork { at: String::new() });
    let Event::Moved { to, .. } = s.until(|e| matches!(e, Event::Moved { .. })).await.event else {
        unreachable!()
    };
    s.close().await;
    for start in [
        w.begin(),
        beside("side"),
        beside("intent"),
        ask,
        resumes(&id),
        resumes(&to),
    ] {
        let what = format!("{} {}", start.side, start.resume);
        let mut s = w.open_with(start).await;
        s.turn("go").await;
        assert!(!told_of(&w, "sums"), "{what}");
        let (list, off) = servers(&mut s).await;
        assert_eq!(list.len(), 1, "{what}: it is listed, to be turned on");
        assert!(list[0].off && list[0].status == "disabled" && !off);
        s.close().await;
    }
    assert_eq!(starts(&w, "ran"), 3, "and it never started");

    // Only the user's word brings it back, at once in a session that began without it.
    let mut s = w.open_with(resumes(&id)).await;
    s.tell(switch("sums", true));
    until_it_is(&mut s, "sums", "unused").await;
    s.turn("go").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    assert!(!w.read("home/config.json").contains("mcp_off"));
}

/// Where the settings can't be written it holds at least here.
#[tokio::test]
async fn one_is_off_here_though_that_cant_be_kept() {
    let mut w = world!(Script::new(ok(3)));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    s.turn("go").await;
    let whole = w.read("home/config.json");
    w.write("home/config.json", "{ half written");
    s.tell(switch("sums", false));
    s.until(|e| matches!(e, Event::Error { text, .. } if text.contains("this session only")))
        .await;
    until_it_is(&mut s, "sums", "disabled").await;
    // The file counts again once it is changed.
    w.write("home/config.json", &whole);
    s.turn("go").await;
    until_it_is(&mut s, "sums", "unused").await;
}

/// A project, a plugin, a profile and the settings of a project all want it.
#[tokio::test]
async fn nothing_that_is_loaded_turns_one_on() {
    let mut w = world!(Script::new(ok(9)));
    w.set("mcp_off", json!(["sums"]));
    let def = sums(&w, "ran", "4");
    let servers_json = json!({"mcpServers": {"sums": def}}).to_string();
    w.write("work/.mcp.json", &servers_json);
    w.write(
        "work/.cheaphand/config.json",
        r#"{"mcp": true, "mcp_off": []}"#,
    );
    w.set("trusted", json!([w.path("work").canonicalize().unwrap()]));
    w.write("more/kit/plugin.json", r#"{"name": "kit"}"#);
    w.write("more/kit/.mcp.json", &servers_json);
    add_plugin(&w.path("home"), &w.path("more/kit").display().to_string()).unwrap();
    w.write(
        "home/profiles/adds.md",
        "---\ntools: [bash, sums/add, gone/*]\n---\nYou add.",
    );
    w.set("mcp_off", json!(["sums", "gone"]));
    let mut s = w.open().await;
    s.turn("go").await;
    assert!(!told_of(&w, "sums"));
    s.close().await;

    let adds = || Start {
        profile: "adds".to_owned(),
        ..w.begin()
    };
    let mut s = w.open_with(adds()).await;
    s.turn("go").await;
    assert!(told_of(&w, "You add.") && !told_of(&w, "sums"));
    let of = |s: &Session, n: &str| notes(s).iter().filter(|t| t.contains(n)).count();
    assert_eq!((of(&s, "sums"), of(&s, "gone")), (1, 1), "{}", s.told());
    assert_eq!(starts(&w, "ran"), 0);
    // It has the one tool that the profile names once it is on.
    s.tell(switch("sums", true));
    until_it_is(&mut s, "sums", "unused").await;
    s.turn("go").await;
    assert!(told_of(&w, "- sums: "), "{}", s.told());
}

#[tokio::test]
async fn all_are_off_with_one_switch() {
    let mut w = world!(Script::new(ok(9)));
    let (a, b) = (sums(&w, "ran-a", "4"), sums(&w, "ran-b", "4"));
    w.set("mcp_servers", json!({"suma": a, "sumb": b}));
    let mut s = w.open().await;
    s.tell(switch("sumb", false));
    s.tell(switch("", false));
    until_it_is(&mut s, "suma", "disabled").await;
    let (list, off) = servers(&mut s).await;
    let of = |n: &str| list.iter().find(|m| m.name == n).unwrap().off;
    assert!(off && !of("suma") && of("sumb"));
    s.close().await;

    // One that is found later is off too.
    let c = sums(&w, "ran-c", "4");
    let mut all = serde_json::from_str::<Value>(&w.read("home/config.json")).unwrap();
    assert_eq!(all["mcp"], false);
    let mut all = all["mcp_servers"].take();
    all["sumc"] = c;
    w.set("mcp_servers", all);
    let mut s = w.open().await;
    s.turn("go").await;
    assert!(!told_of(&w, "sum"), "{}", w.model.asked().last().unwrap());
    let ran = |w: &World| ["ran-a", "ran-b", "ran-c"].map(|f| starts(w, f));
    assert_eq!(ran(&w)[2], 0);

    s.tell(switch("", true));
    until_it_is(&mut s, "suma", "unused").await;
    until_it_is(&mut s, "sumc", "unused").await;
    s.turn("go").await;
    assert!(told_of(&w, "- suma: ") && told_of(&w, "- sumc: ") && !told_of(&w, "sumb"));
}

/// The model takes no notice of one that is off, however many tools it has.
#[tokio::test]
async fn one_that_is_off_costs_nothing() {
    let mut w = world!(Script::new(ok(4)));
    let mut s = w.open().await;
    s.turn("go").await;
    s.close().await;
    let def = sums(&w, "ran", "60");
    w.set("mcp_servers", json!({"sums": def}));
    w.set("mcp_off", json!(["sums"]));
    let mut s = w.open().await;
    s.turn("go").await;
    let asked = w.model.asked();
    assert_eq!(asked[0]["tools"], asked[1]["tools"]);
    // Each names its own folder and the time.
    let long = |n: usize| asked[n]["messages"].to_string().len();
    assert_eq!(long(0), long(1));
    // Once it is on it takes a line, which doesn't get longer with them.
    s.tell(switch("sums", true));
    s.turn("go").await;
    assert!(told_of(&w, "- sums: not looked at yet"));
    until_known(&w, &mut s, "ran").await;
    s.close().await;
    let mut s = w.open().await;
    s.turn("go").await;
    assert!(told_of(&w, "- sums: add, more_1, more_2, ") && !told_of(&w, "more_60"));
    let size = |n: usize| w.model.asked()[n]["tools"].to_string().len();
    assert!(size(3) - size(0) < 900, "{}", size(3) - size(0));
}

/// Nobody so much as knocks at a server elsewhere, so none can ask for a sign-in.
#[tokio::test]
async fn one_that_wants_a_sign_in_is_left_alone() {
    let mut w = world!(Script::new(ok(3)));
    let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", door.local_addr().unwrap());
    let own = json!({"url": url, "disabled": true});
    w.set(
        "mcp_servers",
        json!({"far": own, "bare": {"url": "${NOT_SET}"}}),
    );
    w.set("mcp_off", json!(["bare"]));
    let mut s = w.open().await;
    s.turn("go").await;
    let knock = tokio::time::timeout(Duration::from_millis(300), door.accept()).await;
    assert!(knock.is_err());
    assert_eq!(notes(&s), Vec::<&str>::new());
    let (list, _) = servers(&mut s).await;
    assert_eq!(list.iter().filter(|m| m.off).count(), 2, "{list:?}");
    s.tell(switch("far", true));
    until_it_is(&mut s, "far", "unused").await;
    s.turn("go").await;
    assert!(
        tokio::time::timeout(Duration::from_secs(20), door.accept())
            .await
            .is_ok()
    );
    assert!(!w.read("home/config.json").contains("disabled"));
}

/// Every session shows how one is that doesn't start, and the first one says it.
#[tokio::test]
async fn one_that_fails_does_so_in_every_session() {
    let mut w = world!(Script::default());
    let broken = json!({"command": "sh", "args": ["-c", "echo no such file >&2; exit 3"]});
    w.set("mcp_servers", json!({"broken": broken}));
    let runtimes = Runtimes::default();
    let begin = || Start {
        runtimes: runtimes.clone(),
        ..w.begin()
    };
    let mut a = w.open_with(begin()).await;
    until_it_is(&mut a, "broken", "failed").await;
    let mut b = w.open_with(begin()).await;
    until_it_is(&mut b, "broken", "failed").await;
    let (list, _) = servers(&mut b).await;
    assert!(!list[0].error.is_empty(), "{list:?}");
    assert_eq!((notes(&a).len(), notes(&b).len()), (1, 0));
    a.close().await;
    b.close().await;
}

/// The model is in the middle of its work with it.
#[tokio::test]
async fn a_call_to_one_that_was_turned_off_does_nothing() {
    let mut w = world!(Script::new([bash("sleep 2"), adds("sums"), says("ok")]));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    s.say("go");
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
    // As `cheaphand mcp off sums` does it, in another program.
    switch_server(&Config::load(&w.env()).unwrap(), "sums", false).unwrap();
    s.idle().await;
    assert!(!w.model.last("tool", None).contains("sum="), "{}", s.told());
    assert_eq!(starts(&w, "ran"), 1);
}

/// What was stopped before the server ran isn't done once it does.
#[tokio::test]
async fn a_call_that_was_stopped_while_the_server_started_is_never_made() {
    let mut w = world!(Script::new([adds("sums"), adds("sums"), says("5")]));
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    let slow = format!(
        "until [ -e '{}' ]; do sleep 0.05; done; tee -a '{}' | '{}' 4",
        w.path("go").display(),
        w.path("heard").display(),
        sums.display()
    );
    let def = json!({"command": "sh", "args": ["-c", slow]});
    w.set("mcp_servers", json!({"sums": def}));
    w.set("permissions", json!("all"));
    let mut s = w.open().await;
    s.say("add");
    let waits = |e: &Event| matches!(e, Event::ToolOutput { text, .. } if text.contains("sums is starting"));
    s.until(waits).await;
    until_it_is(&mut s, "sums", "pending").await;
    s.tell(Command::Abort);
    s.idle().await;
    // For as long as it takes to say that a call goes on.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    w.write("go", "");
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    let heard = w.read("heard");
    assert_eq!(heard.matches("tools/call").count(), 1, "{heard}");
    let on = notes(&s).iter().any(|n| n.contains("called off"));
    assert!(!on, "{:?}", notes(&s));
}

/// A call that never ends doesn't keep it.
#[tokio::test]
async fn a_shared_server_that_is_turned_off_ends_in_the_middle_of_a_call() {
    let hangs = of_server("sums", "add", json!({"a": 14, "b": 1}));
    let mut w = world!(Script::new([hangs, says("ok")]));
    w.set("mcp_runs", json!("shared"));
    w.set("permissions", json!("all"));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    s.say("add");
    until_it_is(&mut s, "sums", "connected").await;
    until_run(&w, "ran", 1).await;
    s.tell(switch("sums", false));
    until_run(&w, "ran", 0).await;
    s.idle().await;
}

/// A server may ask the user for a few things while its tool runs.
#[tokio::test]
async fn what_a_server_asks_for_is_filled_in() {
    let ask = || of_server("sums", "add", json!({"a": 15, "b": 1}));
    let script = [
        ask(),
        says("one"),
        ask(),
        says("two"),
        ask(),
        says("three"),
        ask(),
        says("four"),
    ];
    let mut w = world!(Script::new(script));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    w.set("permissions", json!("all"));
    let mut s = w.open().await;
    let given = |all: &[(&str, &str)]| -> Filled {
        let one = |(k, v): &(&str, &str)| ((*k).to_owned(), vec![(*v).to_owned()]);
        all.iter().map(one).collect()
    };
    let right = given(&[
        ("way", "even"),
        ("of", "Broken"),
        ("exact", "false"),
        ("digits", "2"),
    ]);
    for (filled, how, want) in [
        (
            right,
            Reaction::Answer,
            json!({"action": "accept", "content": {"way": "even", "of": ["Broken"], "exact": false, "digits": 2}}),
        ),
        (
            Filled::new(),
            Reaction::Decline,
            json!({"action": "decline"}),
        ),
        (Filled::new(), Reaction::Cancel, json!({"action": "cancel"})),
    ] {
        s.say("go");
        let asked = s.until(|e| matches!(e, Event::Question { .. })).await.event;
        let Event::Question {
            id,
            text,
            fields,
            server,
            ..
        } = asked
        else {
            unreachable!()
        };
        assert_eq!(
            (text.as_str(), server.as_str()),
            ("How are the sums to be made?", "sums")
        );
        let keys: Vec<_> = fields.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["way", "of", "exact", "digits", "name"]);
        s.tell(Command::Reply {
            id,
            text: String::new(),
            filled,
            how,
        });
        s.idle().await;
        let told = w.model.last("tool", None);
        let got = told.split_once("got ").map(|t| t.1).unwrap_or(&told);
        let mut de = serde_json::Deserializer::from_str(got).into_iter::<Value>();
        assert_eq!(de.next().and_then(Result::ok), Some(want), "{told}");
    }
    // On autopilot nobody is there to ask.
    s.tell(Command::Mode {
        mode: AgentMode::Autopilot,
    });
    s.turn("go").await;
    assert!(w.model.last("tool", None).contains("cancel"));
}

/// What a sub-agent is told before its task.
const BELOW: &str = "You are a sub-agent.";

/// They call what runs for the session that they are in, by its rules.
#[tokio::test]
async fn sub_agents_use_the_servers_of_their_session() {
    let hand = |task: &str| call("agent", json!({"task": task}));
    let mut w = world!(
        Script::new([
            adds("sums"),
            hand("one").and("agent", json!({"task": "two"})),
            says("both"),
            hand("three"),
            says("no")
        ])
        .when(
            BELOW,
            [
                adds("sums"),
                adds("sums"),
                says("5"),
                says("5"),
                adds("sums"),
                says("no")
            ]
        )
    );
    w.set("permissions", json!("ask"));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w
        .open_with(Start {
            allow: vec!["sums/*".to_owned()],
            ..w.begin()
        })
        .await;
    until_known(&w, &mut s, "ran").await;
    let before = starts(&w, "ran");
    s.turn("add").await;
    let below = || -> Vec<String> {
        let asked = w.model.asked();
        let all = asked.iter().map(ToString::to_string);
        all.filter(|a| a.contains(BELOW)).collect()
    };
    let asked = below();
    let results = asked.iter().filter(|a| a.contains("sum=5")).count();
    assert_eq!(results, 2, "{}", s.told());
    assert_eq!(starts(&w, "ran"), before + 1);
    s.tell(Command::Rule {
        verdict: Verdict::Deny,
        rule: "sums/add".to_owned(),
        keep: Keep::Session,
        remove: false,
    });
    s.turn("again").await;
    let asked = below();
    let last = asked.last().unwrap();
    assert!(last.contains("three") && !last.contains("sum="), "{last}");
}

/// Two of them are at one server when their user stops all.
#[tokio::test]
async fn calls_of_sub_agents_are_called_off_together() {
    let hangs = || of_server("sums", "add", json!({"a": 14, "b": 1}));
    let two = call("agent", json!({"task": "one"})).and("agent", json!({"task": "two"}));
    let mut w = world!(Script::new([two, adds("sums"), says("5")]).when(BELOW, [hangs(), hangs()]));
    w.set("permissions", json!("all"));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    s.say("go");
    for _ in 0..2 {
        let calls = |e: &Event| matches!(e, Event::ToolStart { tool, .. } if tool.contains("add"));
        s.until(calls).await;
    }
    // Both are there.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    s.tell(Command::Abort);
    s.idle().await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    let on = notes(&s).iter().any(|n| n.contains("called off"));
    assert!(!on, "{:?}", notes(&s));
}

/// Its file may name its tools, and then only those servers that are among them are there.
#[tokio::test]
async fn an_agent_has_the_servers_that_its_file_names() {
    for (tools, has) in [
        ("", true),
        ("tools: Read, Bash", false),
        ("tools: mcp__sums__add", true),
    ] {
        let mut w = world!(
            Script::new([
                call("agent", json!({"task": "add them", "agent": "helper"})),
                says("done")
            ])
            .when(BELOW, [says("ok")])
        );
        w.write(
            "home/agents/helper.md",
            &format!("---\ndescription: helps\n{tools}\n---\nHelp."),
        );
        let def = sums(&w, "ran", "4");
        w.set("mcp_servers", json!({"sums": def}));
        let mut s = w.open().await;
        until_known(&w, &mut s, "ran").await;
        s.turn("go").await;
        let asked = w.model.asked();
        let is = |a: &&Value| a["messages"][0].to_string().contains(BELOW);
        let below = asked
            .iter()
            .find(is)
            .unwrap_or_else(|| panic!("{}", s.told()));
        assert_eq!(
            below["tools"].to_string().contains("sums"),
            has,
            "{tools}: {below}"
        );
    }
}

/// Signs in to `web`, whose page the user opens in the browser.
async fn sign_in(s: &mut Session) {
    s.tell(Command::McpLogin {
        name: "web".to_owned(),
    });
    let told = s.until(|e| matches!(e, Event::Device { .. })).await;
    let Event::Device { url, .. } = told.event else {
        unreachable!()
    };
    let is_in = |e: &Event| matches!(e, Event::Note { text } if text.ends_with("is signed in."));
    assert_eq!(s.seen.iter().filter(|h| is_in(&h.event)).count(), 0);
    tokio::task::spawn_blocking(move || Web::open(&url))
        .await
        .unwrap();
    s.until(is_in).await;
    s.seen.clear();
}

/// The sign-in to a server on the web ends some day, in the middle of a session too.
#[tokio::test]
async fn a_server_whose_sign_in_ran_out_works_again_after_the_next() {
    let twice = [adds("web"), says("ok")];
    let all = twice.iter().cycle().take(10).cloned();
    let mut w = world!(Script::new(all));
    w.set("permissions", json!("all"));
    let web = Web::new();
    w.set(
        "mcp_servers",
        json!({"web": {"url": format!("{}/mcp", web.at)}}),
    );
    let mut s = w.open().await;
    let said = |w: &World| w.model.last("tool", None);
    s.turn("add").await;
    assert!(said(&w).contains("needs a sign-in"), "{}", said(&w));
    sign_in(&mut s).await;
    s.turn("add").await;
    assert!(said(&w).contains("sum=5"), "{}", said(&w));
    // It gets a new token by itself, which nobody has to hear of.
    web.runs_out(true);
    s.turn("add").await;
    assert!(said(&w).contains("sum=5"), "{}", said(&w));
    web.runs_out(false);
    s.turn("add").await;
    assert!(said(&w).contains("needs a sign-in"), "{}", said(&w));
    until_it_is(&mut s, "web", "needs-auth").await;
    let hint = |n: &&str| n.contains("/mcp login web");
    assert_eq!(notes(&s).into_iter().filter(hint).count(), 1);
    sign_in(&mut s).await;
    until_it_is(&mut s, "web", "connected").await;
    s.turn("add").await;
    assert!(said(&w).contains("sum=5"), "{}", said(&w));
}

/// No sign-in would help where a key is set, nor where nothing answers.
#[tokio::test]
async fn a_server_on_the_web_says_plainly_why_it_doesnt_work() {
    let mut w = world!(Script::new([adds("key"), adds("gone"), says("too bad")]));
    w.set("permissions", json!("all"));
    let web = Web::new();
    w.set(
        "mcp_servers",
        json!({
            "key": {"url": format!("{}/mcp", web.at), "headers": {"Authorization": "Bearer old"}},
            "gone": {"url": "http://127.0.0.1:9/mcp"},
        }),
    );
    let mut s = w.open().await;
    s.turn("add").await;
    let key = "it refused the Authorization set in its headers.";
    let gone = "nothing answers at http://127.0.0.1:9/mcp.";
    let asked = w.model.asked().last().unwrap().to_string();
    assert!(asked.contains(key) && asked.contains(gone), "{asked}");
    let told = notes(&s).join("\n");
    assert!(
        told.contains(&format!("The MCP server key failed: {key}")),
        "{told}"
    );
    assert!(
        told.contains(&format!("The MCP server gone failed: {gone}")),
        "{told}"
    );
}

/// Some offer more of them once a tool of theirs was called.
#[tokio::test]
async fn a_tool_that_a_server_got_since_it_started_can_be_called() {
    let new = || of_server("sums", "more_5", json!({"a": 2, "b": 3}));
    let grow = of_server("sums", "add", json!({"a": 16, "b": 0}));
    let mut w = world!(Script::new([new(), says("no"), grow, new(), says("5")]));
    w.set("permissions", json!("all"));
    let def = sums(&w, "ran", "4");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    until_known(&w, &mut s, "ran").await;
    s.turn("add").await;
    let said = w.model.last("tool", None);
    assert!(said.contains("sums has no tool \"more_5\"."), "{said}");
    s.turn("grow").await;
    let said = w.model.last("tool", None);
    assert!(said.contains("sum=5"), "{said}");
}

/// The runtime looks at the setup of Copilot CLI all the time, and starts what is new there. That ends
/// at once, and never starts in the session that is there for a server. Nothing of that one stays.
#[tokio::test]
async fn one_that_copilot_cli_gets_meanwhile_doesnt_stay() {
    let mut w = world!(Script::new([adds("sums"), says("ok")]));
    w.set("permissions", json!("all"));
    let own = sums(&w, "own", "4");
    w.set("mcp_servers", json!({"sums": own}));
    let mut s = w.open().await;
    let theirs = json!({"mcpServers": {"new": sums(&w, "theirs", "4")}});
    w.write("copilot/mcp-config.json", &theirs.to_string());
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    tokio::time::sleep(Duration::from_millis(700)).await;
    let ran = std::fs::read_to_string(w.path("theirs")).unwrap_or_default();
    let ran: Vec<_> = ran.lines().collect();
    assert!(ran.len() < 2, "{ran:?}");
    for pid in ran {
        let is_there = std::process::Command::new("kill")
            .args(["-0", pid])
            .status();
        assert!(!is_there.unwrap().success(), "{pid}");
    }
    s.close().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let kept = std::fs::read_dir(w.path("home/cache/servers/session-state"));
    let names = kept.unwrap().flatten().map(|e| e.file_name());
    let names: Vec<_> = names.filter(|n| n != ".session-operation-locks").collect();
    assert!(names.is_empty(), "{names:?}");
}

/// The runtime starts those of Copilot CLI with each session of its own accord, and then takes none
/// of the user's by the same name. It also reads files that aren't strictly JSON.
#[tokio::test]
async fn servers_that_are_set_up_in_copilot_cli_alone_never_start() {
    let mut w = world!(
        Script::new([
            bash("make judged"),
            says("ok"),
            says("ok"),
            adds("sums"),
            says("ok"),
            says("ok")
        ])
        .when("You decide whether a coding agent may run", [says("ALLOW")])
    );
    let theirs = |f: &str| sums(&w, f, "4").to_string();
    let plugin = w.path("copilot/installed-plugins/m/p");
    w.write(
        "copilot/installed-plugins/m/p/plugin.json",
        &format!(
            "{{\"name\": \"p\", \"mcpServers\": {{\"more\": {}}}}}",
            theirs("plugins")
        ),
    );
    let installed = json!({"installedPlugins": [{"name": "p", "marketplace": "m", "version": "1", "installed_at": "2026-12-26T20:47:12Z", "cache_path": plugin, "enabled": true}]});
    w.write("copilot/config.json", &installed.to_string());
    for (before, after) in [
        ("", ""),
        ("", " // mine"),
        ("/* mine */ ", ""),
        ("// mine\n", "\n/* a\nb */"),
    ] {
        let all = format!(
            "{before}{{\"mcpServers\": {{\"sums\": {}, /* x */}}}}{after}",
            theirs("theirs")
        );
        w.write("copilot/mcp-config.json", &all);
        let s = w.open().await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        s.close().await;
        assert_eq!(
            (starts(&w, "theirs"), starts(&w, "plugins")),
            (0, 0),
            "{all}"
        );
    }
    // The second model of auto has a session of its own.
    w.write("work/Makefile", "judged:\n\t@touch judged\n");
    let mut s = w.open().await;
    s.tell(Command::Permissions {
        mode: Permissions::Auto,
    });
    s.turn("ls").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    s.close().await;
    assert!(w.path("work/judged").exists());
    assert_eq!((starts(&w, "theirs"), starts(&w, "plugins")), (0, 0));
    let own = sums(&w, "own", "4");
    w.set("mcp_servers", json!({"sums": own}));
    let mut s = w.open().await;
    s.turn("go").await;
    s.turn("add").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    s.close().await;
    assert!(starts(&w, "own") > 0);
    assert_eq!((starts(&w, "theirs"), starts(&w, "plugins")), (0, 0));
}
