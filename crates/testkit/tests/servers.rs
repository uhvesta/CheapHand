//! MCP servers that the user turned off stay off, with the real Copilot runtime and a scripted model.

use std::time::Duration;

use cheaphand_core::{Config, Start, add_plugin, switch_server};
use cheaphand_protocol::{AgentMode, Command, Event, Filled, Happened, McpServer, Reaction};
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

/// Whether the model was told of `word` in its last request.
fn told_of(w: &World, word: &str) -> bool {
    w.model.asked().last().unwrap().to_string().contains(word)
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

#[tokio::test]
async fn one_that_is_turned_off_is_off_in_every_session() {
    let mut w = world!(Script::new(ok(20)));
    let def = sums(&w, "ran", "");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    let mut other = w.open().await;
    s.turn("go").await;
    assert!(told_of(&w, "sums-add"));
    other.turn("go").await;
    assert!(told_of(&w, "sums-add"));
    assert_eq!(starts(&w, "ran"), 2);

    s.tell(switch("sums", false));
    until_it_is(&mut s, "sums", "disabled").await;
    s.turn("go").await;
    assert!(!told_of(&w, "sums"), "this one drops it");
    // Nobody told this one: it looks by itself.
    other.turn("go").await;
    assert!(!told_of(&w, "sums"), "{}", other.told());
    // Neither has it running any more.
    for pid in w.read("ran").lines() {
        let gone = || !std::path::Path::new(&format!("/proc/{pid}/exe")).exists();
        for _ in 0..50 {
            if gone() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(cfg!(not(target_os = "linux")) || gone(), "{pid} runs");
    }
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
    assert_eq!(starts(&w, "ran"), 2, "and it never started");

    // Only the user's word brings it back, at once in a session that began without it.
    let mut s = w
        .open_with(Start {
            resume: id,
            ..w.begin()
        })
        .await;
    s.tell(switch("sums", true));
    until_it_is(&mut s, "sums", "connected").await;
    s.turn("go").await;
    assert!(told_of(&w, "sums-add"), "{}", s.told());
    other.turn("go").await;
    until_it_is(&mut other, "sums", "connected").await;
    other.turn("go").await;
    assert!(told_of(&w, "sums-add"), "{}", other.told());
    assert!(!w.read("home/config.json").contains("mcp_off"));
    // One that was open when it went off, and closed when it came back, has it again as well.
    other.tell(switch("sums", false));
    until_it_is(&mut other, "sums", "disabled").await;
    let id = other.close().await;
    s.tell(switch("sums", true));
    until_it_is(&mut s, "sums", "connected").await;
    let mut other = w.open_with(resumes(&id)).await;
    until_it_is(&mut other, "sums", "connected").await;
    other.turn("go").await;
    assert!(told_of(&w, "sums-add"), "{}", other.told());
}

/// Where the settings can't be written it holds at least here.
#[tokio::test]
async fn one_is_off_here_though_that_cant_be_kept() {
    let mut w = world!(Script::new(ok(3)));
    let def = sums(&w, "ran", "");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    s.turn("go").await;
    let whole = w.read("home/config.json");
    w.write("home/config.json", "{ half written");
    s.tell(switch("sums", false));
    s.until(|e| matches!(e, Event::Error { text, .. } if text.contains("this session only")))
        .await;
    until_it_is(&mut s, "sums", "disabled").await;
    s.turn("go").await;
    assert!(!told_of(&w, "sums"));
    // The file counts again once it is changed.
    w.write("home/config.json", &whole);
    s.turn("go").await;
    until_it_is(&mut s, "sums", "connected").await;
}

/// A project, a plugin, a profile and the settings of a project all want it.
#[tokio::test]
async fn nothing_that_is_loaded_turns_one_on() {
    let mut w = world!(Script::new(ok(9)));
    w.set("mcp_off", json!(["sums"]));
    let def = sums(&w, "ran", "");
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
    until_it_is(&mut s, "sums", "connected").await;
    s.turn("go").await;
    assert!(told_of(&w, "sums-add"), "{}", s.told());
}

#[tokio::test]
async fn all_are_off_with_one_switch() {
    let mut w = world!(Script::new(ok(9)));
    let (a, b) = (sums(&w, "ran-a", ""), sums(&w, "ran-b", ""));
    w.set("mcp_servers", json!({"suma": a, "sumb": b}));
    let mut s = w.open().await;
    s.tell(switch("sumb", false));
    s.tell(switch("", false));
    until_it_is(&mut s, "suma", "disabled").await;
    s.turn("go").await;
    assert!(!told_of(&w, "suma") && !told_of(&w, "sumb"));
    let (list, off) = servers(&mut s).await;
    let of = |n: &str| list.iter().find(|m| m.name == n).unwrap().off;
    assert!(off && !of("suma") && of("sumb"));
    s.close().await;

    // One that is found later is off too.
    let c = sums(&w, "ran-c", "");
    let mut all = serde_json::from_str::<Value>(&w.read("home/config.json")).unwrap();
    assert_eq!(all["mcp"], false);
    let mut all = all["mcp_servers"].take();
    all["sumc"] = c;
    w.set("mcp_servers", all);
    let mut s = w.open().await;
    s.turn("go").await;
    assert!(!told_of(&w, "sum"), "{}", w.model.asked().last().unwrap());
    let ran = |w: &World| ["ran-a", "ran-b", "ran-c"].map(|f| starts(w, f));
    assert_eq!(ran(&w), [1, 1, 0]);

    s.tell(switch("", true));
    until_it_is(&mut s, "suma", "connected").await;
    until_it_is(&mut s, "sumc", "connected").await;
    s.turn("go").await;
    assert!(told_of(&w, "suma-add") && told_of(&w, "sumc-add") && !told_of(&w, "sumb"));
    assert_eq!(ran(&w), [2, 1, 1]);
}

/// The model takes no notice of one that is off, however many tools it has.
#[tokio::test]
async fn one_that_is_off_costs_nothing() {
    let mut w = world!(Script::new(ok(3)));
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
    // And they are looked up as ever once it is on.
    s.tell(switch("sums", true));
    until_it_is(&mut s, "sums", "connected").await;
    s.turn("go").await;
    assert!(told_of(&w, "more_60") && !told_of(&w, "in the way number 60"));
}

/// Nobody so much as knocks at a server elsewhere, so none can ask for a sign-in.
#[tokio::test]
async fn one_that_wants_a_sign_in_is_left_alone() {
    let mut w = world!(Script::new(ok(2)));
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
    assert!(
        tokio::time::timeout(Duration::from_secs(20), door.accept())
            .await
            .is_ok()
    );
    assert!(!w.read("home/config.json").contains("disabled"));
}

/// The model is in the middle of its work with it.
#[tokio::test]
async fn a_call_to_one_that_was_turned_off_does_nothing() {
    let sum = call("sums-add", json!({"a": 2, "b": 3}));
    let mut w = world!(Script::new([bash("sleep 2"), sum, says("ok")]));
    let def = sums(&w, "ran", "");
    w.set("mcp_servers", json!({"sums": def}));
    let mut s = w.open().await;
    s.say("go");
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
    // As `cheaphand mcp off sums` does it, in another program.
    switch_server(&Config::load(&w.env()).unwrap(), "sums", false).unwrap();
    s.idle().await;
    assert!(!w.model.last("tool", None).contains("sum="), "{}", s.told());
    assert_eq!(starts(&w, "ran"), 1);
}

/// A server may ask the user for a few things while its tool runs.
#[tokio::test]
async fn what_a_server_asks_for_is_filled_in() {
    let ask = || call("sums-add", json!({"a": 15, "b": 1}));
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
    let def = sums(&w, "ran", "");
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
