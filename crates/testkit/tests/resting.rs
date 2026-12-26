//! Sessions that share a runtime, leave it while they have nothing to do, and are back on one when
//! they need it, with the real Copilot runtime and a scripted model.

use std::os::unix::fs::PermissionsExt;
use std::process::Command as Program;
use std::time::Duration;

use cheaphand_core::{Runtimes, Start, Word};
use cheaphand_protocol::{Command, Event, Permissions};
use cheaphand_testkit::{Script, Session, World, bash, call, of_server, says};
use serde_json::{Value, json};

/// How long a session here does nothing before it leaves its runtime.
const SOON: Duration = Duration::from_millis(300);

/// A world whose runtimes write down their processes.
async fn world(script: Script) -> Option<World> {
    let mut w = World::new(script).await?;
    let real = cheaphand_testkit::runtime()?;
    let text = format!(
        "#!/bin/sh\necho $$ >> '{}'\nexec '{}' \"$@\"\n",
        w.path("started").display(),
        real.display()
    );
    w.write("runtime.sh", &text);
    let at = w.path("runtime.sh");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o700)).unwrap();
    w.set("runtime", json!(at));
    Some(w)
}

macro_rules! world {
    ($script:expr) => {
        match world($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

fn started(w: &World) -> Vec<String> {
    w.read("started").lines().map(str::to_owned).collect()
}

fn signal(pid: &str, what: &str) -> bool {
    let mut kill = Program::new("kill");
    kill.args([what, pid]).stderr(std::process::Stdio::null());
    kill.status().unwrap().success()
}

/// The runtimes that are at work.
fn at_work(w: &World) -> Vec<String> {
    let all = started(w).into_iter();
    all.filter(|pid| signal(pid, "-0")).collect()
}

async fn until(what: &str, is: impl Fn() -> bool) {
    for _ in 0..200 {
        if is() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} never was");
}

/// Waits until no runtime is left.
async fn rested(w: &World) {
    until("a rest", || at_work(w).is_empty()).await;
}

fn resting(w: &World) -> Start {
    Start {
        rests: Some(SOON),
        ..w.begin()
    }
}

/// What the model was sent last, without the time before each message.
fn asked(w: &World) -> Value {
    let mut r = w.model.asked().pop().unwrap();
    for m in r["messages"].as_array_mut().unwrap() {
        if let Some(t) = m["content"].as_str().filter(|_| m["role"] == "user") {
            let said = t.split("</current_datetime>").last().unwrap().trim();
            m["content"] = json!(said);
        }
    }
    r
}

fn wrong(s: &Session) -> Vec<&Event> {
    let is = |e: &&Event| matches!(e, Event::Error { .. } | Event::Stopped);
    s.seen.iter().map(|h| &h.event).filter(is).collect()
}

/// The model gets the same, word for word, whether or not the session rested in between, and
/// nobody who looks on is told of it.
#[tokio::test]
async fn a_rest_changes_nothing() {
    let script = || {
        Script::new([
            says("Noted."),
            bash("echo out; echo 2 > b"),
            says("It ran."),
            says("Plum."),
        ])
    };
    let mut sent = Vec::new();
    for rests in [false, true] {
        let w = world!(script());
        let start = if rests { resting(&w) } else { w.begin() };
        let mut s = w.open_with(start).await;
        for (i, text) in ["the word is plum", "run it", "which word?"]
            .iter()
            .enumerate()
        {
            if rests {
                rested(&w).await;
                assert_eq!(started(&w).len(), i + 1);
            }
            let from = s.seen.len();
            s.turn(text).await;
            let users = { s.seen[from..].iter() }.filter(|h| matches!(h.event, Event::User { .. }));
            assert_eq!(users.count(), 1, "{}", s.told());
        }
        let own = [w.path(""), s.agent.id.clone().into()].map(|p| p.display().to_string());
        let all = asked(&w).to_string();
        let all = own.iter().fold(all, |t, o| t.replace(o.as_str(), "OWN"));
        // Times differ, and the size is a guess of the runtime's, which is a little off after either.
        let (from, on) = all.split_once("[exit 0, ").unwrap();
        let on = on.split_once(']').unwrap().1;
        let all: Value = serde_json::from_str(&format!("{from}{on}")).unwrap();
        assert!(wrong(&s).is_empty(), "{}", s.told());
        s.close().await;
        assert!(at_work(&w).is_empty());
        sent.push(all);
    }
    assert_eq!(sent[0], sent[1]);
}

/// All that a session can do by itself, right after a rest.
#[tokio::test]
async fn whatever_comes_first_after_a_rest_works() {
    let w = world!(Script::new([
        bash("echo new > made"),
        says("Made."),
        says("Beside."),
        says("Here again."),
    ]));
    let mut s = w.open_with(resting(&w)).await;
    // Nothing was said, so the runtime has nothing of it.
    rested(&w).await;
    s.tell(Command::Rename {
        title: "Plums".into(),
    });
    s.until(|e| matches!(e, Event::Title { .. })).await;
    rested(&w).await;
    s.turn("make it").await;
    rested(&w).await;
    s.tell(Command::Btw {
        text: "aside?".into(),
    });
    s.until(|e| matches!(e, Event::Aside { answer, .. } if answer == "Beside."))
        .await;
    rested(&w).await;
    s.tell(Command::Context);
    let told = s.until(|e| matches!(e, Event::Context { .. })).await;
    assert!(matches!(told.event, Event::Context { limit, .. } if limit > 0));
    rested(&w).await;
    s.tell(Command::Model {
        id: "other".into(),
        effort: String::new(),
    });
    s.until(|e| matches!(e, Event::ModelChanged { id, .. } if id == "other"))
        .await;
    rested(&w).await;
    s.turn("and now?").await;
    assert_eq!(asked(&w)["model"], "other");
    rested(&w).await;
    let before = started(&w).len();
    s.tell(Command::Stir);
    until("ready", || started(&w).len() > before).await;
    s.tell(Command::Points);
    let points = s.until(|e| matches!(e, Event::Points { .. })).await;
    let Event::Points { list, .. } = points.event else {
        unreachable!()
    };
    let said: Vec<_> = list.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(said, ["make it", "and now?"]);
    assert!(wrong(&s).is_empty(), "{}", s.told());
    // It is on the disk as it would be without all that.
    let id = s.close().await;
    let s = w
        .open_with(Start {
            resume: id,
            ..w.begin()
        })
        .await;
    let title = |e: &Event| matches!(e, Event::Title { text } if text == "Plums");
    assert!(s.seen.iter().any(|h| title(&h.event)), "{}", s.told());
}

/// An MCP server may have something in its memory once it was used. It runs on while the session that
/// used it rests, and isn't started again when that goes on.
#[tokio::test]
async fn a_server_that_was_used_stays_while_its_session_rests() {
    let sum = || of_server("sums", "add", json!({"a": 2, "b": 3}));
    let mut w = world!(Script::new([sum(), says("Five."), sum(), says("Five.")]));
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    let starts = format!(
        "echo $$ >> '{}'; exec '{}'",
        w.path("ran").display(),
        sums.display()
    );
    let def = json!({"command": "sh", "args": ["-c", starts]});
    w.set("mcp_servers", json!({"sums": def}));
    let start = Start {
        rests: Some(SOON / 5),
        ..w.begin()
    };
    let mut s = w.open_with(start).await;
    s.turn("add them").await;
    let runs = || w.read("ran").lines().last().unwrap().to_owned();
    let used = runs();
    tokio::time::sleep(SOON * 5).await;
    assert_eq!(at_work(&w).len(), 1, "that is the server's");
    s.turn("add them again").await;
    assert!(w.model.last("tool", None).contains("sum=5"), "{}", s.told());
    assert_eq!(runs(), used, "it is the same one");
    assert!(wrong(&s).is_empty(), "{}", s.told());
    s.close().await;
    tokio::time::sleep(SOON).await;
    assert!(at_work(&w).is_empty());
}

/// What the user does with the servers in one session wakes no other.
#[tokio::test]
async fn servers_that_are_turned_off_elsewhere_wake_nobody() {
    let mut w = world!(Script::new([says("Noted."), says("Still here.")]));
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    w.set("mcp_servers", json!({"sums": {"command": sums}}));
    let start = Start {
        rests: Some(SOON / 5),
        ..w.begin()
    };
    let mut s = w.open_with(start).await;
    s.turn("note it").await;
    rested(&w).await;
    w.set("mcp_off", json!(["sums"]));
    s.agent.words.send(Word::Servers).unwrap();
    tokio::time::sleep(SOON).await;
    assert_eq!(started(&w).len(), 1);
    let before = asked(&w)["tools"].clone();
    s.turn("are you there?").await;
    assert_eq!(asked(&w)["tools"], before, "what was said is not read anew");
    s.close().await;
}

/// Sessions from two terminals share a runtime, and one whose account or path is another doesn't.
#[tokio::test]
async fn one_runtime_does_for_many() {
    let w = world!(Script::default().when("", [says("Hello.")]));
    let runtimes = Runtimes::staying(SOON);
    let start = |vars: &[(&str, &str)]| {
        let mut s = Start {
            runtimes: runtimes.clone(),
            ..resting(&w)
        };
        let vars = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned()));
        s.env.extend(vars);
        s
    };
    let mut all = Vec::new();
    for vars in [
        [("TMUX_PANE", "%1")],
        [("TMUX_PANE", "%2")],
        // The history of a shell can have a name for each.
        [("ATUIN_SESSION", "3")],
        [("PATH", "/usr/bin:/bin")],
    ] {
        all.push(w.open_with(start(&vars)).await);
    }
    assert_eq!(at_work(&w).len(), 2);
    for s in &mut all {
        s.turn("hello").await;
    }
    let id = all.remove(0).close().await;
    // The others go on.
    all[0].turn("hello again").await;
    let mut again = w
        .open_with(Start {
            resume: id,
            ..start(&[])
        })
        .await;
    again.turn("hello once more").await;
    rested(&w).await;
    runtimes.end().await;
}

/// A runtime that is killed takes no session with it, nor what others do on it.
#[tokio::test]
async fn a_runtime_that_is_killed_hurts_nobody() {
    let slow = "touch at-work; sleep 1; echo it ran";
    let w = world!(
        Script::default()
            .when(
                "stuck one",
                [bash("sleep 20"), bash("sleep 20"), says("Unstuck.")]
            )
            .when("cut off by an error", [says("All done.")])
            .when("long one", [bash(slow), says("Too late.")])
            .when("quick one", [says("Quick.")])
    );
    let runtimes = Runtimes::staying(Duration::from_secs(60));
    let start = || Start {
        runtimes: runtimes.clone(),
        ..w.begin()
    };
    let (mut busy, mut idle) = (w.open_with(start()).await, w.open_with(start()).await);
    idle.turn("quick one").await;
    busy.say("long one");
    until("at work", || w.path("work/at-work").exists()).await;
    let first = started(&w);
    assert_eq!(first.len(), 1);
    signal(&first[0], "-9");
    busy.idle().await;
    let of = |s: &Session| {
        let short = |e: &Event| match e {
            Event::Busy => Some("busy".to_owned()),
            Event::Idle { aborted } => Some(format!("idle {aborted}")),
            Event::Answer { text } => Some(text.clone()),
            Event::Note { text } => Some(text.clone()),
            _ => None,
        };
        s.seen
            .iter()
            .filter_map(|h| short(&h.event))
            .collect::<Vec<_>>()
    };
    let note = "The Copilot runtime stopped by itself and is started again. The turn goes on.";
    let cut = "The last turn was cut off while a tool ran, so files may be changed only in part.";
    let all = ["busy", note, cut, "All done.", "idle false"];
    assert_eq!(of(&busy), all, "{}", busy.told());
    let ends = { busy.seen.iter() }.filter(|h| matches!(h.event, Event::ToolEnd { .. }));
    assert_eq!(ends.count(), 1, "{}", busy.told());
    idle.turn("another quick one").await;
    for s in [&busy, &idle] {
        assert!(wrong(s).is_empty(), "{}", s.told());
    }
    // It may have ended because of that one, which so is on another now, and then on its own.
    assert_eq!(at_work(&w).len(), 2);
    busy.say("the stuck one");
    for own in [1, 3] {
        busy.until(|e| matches!(e, Event::ToolStart { .. })).await;
        // Often it isn't written down by then, and is sent again.
        signal(&started(&w)[own], "-9");
    }
    busy.until(|e| matches!(e, Event::Stopped)).await;
    idle.turn("the last quick one").await;
    assert!(wrong(&idle).is_empty(), "{}", idle.told());
    // What it has of the conversation is whole.
    let id = busy.agent.id.clone();
    let mut again = w
        .open_with(Start {
            resume: id,
            ..start()
        })
        .await;
    again.tell(Command::Retry);
    again
        .until(|e| matches!(e, Event::Answer { text } if text == "Unstuck."))
        .await;
    let said = asked(&w)["messages"].to_string();
    assert_eq!(said.matches("\"long one\"").count(), 1, "{said}");
    runtimes.end().await;
}

/// What it asked for is asked for again if the model still wants it, so nobody is to answer the old
/// question, and the session rests as any other.
#[tokio::test]
async fn a_question_goes_with_the_runtime_that_asked() {
    let ask = call("ask", json!({"question": "Which one?"}));
    let w = world!(
        Script::default()
            .when("cut off by an error", [says("Never mind.")])
            .when("ask me", [ask, says("Never mind.")])
            .when("run it", [bash("touch ran"), says("Never mind.")])
    );
    for text in ["ask me", "run it"] {
        let mut s = w
            .open_with(Start {
                permissions: Some(Permissions::Ask),
                ..resting(&w)
            })
            .await;
        s.say(text);
        let asked = s
            .until(|e| matches!(e, Event::Question { .. } | Event::Permission { .. }))
            .await;
        signal(started(&w).last().unwrap(), "-9");
        s.until(|e| match (&asked.event, e) {
            (Event::Question { id, .. }, Event::Answered { id: over, .. })
            | (Event::Permission { id, .. }, Event::Settled { id: over, .. }) => id == over,
            _ => false,
        })
        .await;
        s.until(|e| matches!(e, Event::Answer { text } if text == "Never mind."))
            .await;
        rested(&w).await;
        s.close().await;
    }
    assert!(!w.path("work/ran").exists());
}

/// The runtime tells of a message a moment before it writes it down.
#[tokio::test]
async fn a_message_that_the_runtime_had_no_time_to_write_down_is_sent_again() {
    let slow = |text| says(text).after(Duration::from_secs(20));
    let w = world!(
        Script::default()
            .when("plum", [slow("Late."), says("Plum.")])
            .when("first word", [says("Noted.")])
            .when("pear", [slow("Late."), says("Pear.")])
    );
    for (early, late) in [("first word", "plum"), ("", "pear")] {
        let mut s = w.open().await;
        if !early.is_empty() {
            s.turn(early).await;
        }
        let before = w.model.asked().len();
        s.say(late);
        until("the model was asked", || w.model.asked().len() > before).await;
        signal(started(&w).last().unwrap(), "-9");
        let kept = w.path("copilot/session-state").join(&s.agent.id);
        let kept = std::fs::read_to_string(kept.join("events.jsonl")).unwrap_or_default();
        s.idle().await;
        let said = asked(&w)["messages"].to_string();
        assert_eq!(said.matches(late).count(), 1, "{said}");
        // On a slow machine it had the time, and then it is told to go on.
        let nudged = said.contains("cut off by an error");
        assert!(!nudged || kept.contains(late), "{said}");
        let users = { s.seen.iter() }.filter(|h| matches!(h.event, Event::User { .. }));
        assert_eq!(users.count(), 1 + usize::from(!early.is_empty()));
        assert!(wrong(&s).is_empty(), "{}", s.told());
        s.close().await;
    }
}

/// The same where the session ends with the last of its runtimes.
#[tokio::test]
async fn a_message_that_no_runtime_had_time_to_write_down_is_kept_for_the_next_time() {
    let slow = || says("Late.").after(Duration::from_secs(20));
    let w = world!(
        Script::default()
            .when("plum", [slow(), slow(), slow(), says("Plum.")])
            .when("first word", [says("Noted.")])
    );
    let mut s = w.open().await;
    s.turn("first word").await;
    let before = w.model.asked().len();
    s.say("plum");
    for n in 1..=3 {
        until("the model was asked", || {
            w.model.asked().len() == before + n
        })
        .await;
        signal(started(&w).last().unwrap(), "-9");
    }
    s.until(|e| matches!(e, Event::Stopped)).await;
    let mut again = w
        .open_with(Start {
            resume: s.agent.id.clone(),
            ..w.begin()
        })
        .await;
    again.tell(Command::Retry);
    again
        .until(|e| matches!(e, Event::Answer { text } if text == "Plum."))
        .await;
    let said = asked(&w)["messages"].to_string();
    assert_eq!(said.matches("plum").count(), 1, "{said}");
}

/// What it says of a conversation that is gone is no word of a new one.
#[tokio::test]
async fn a_session_whose_conversation_is_gone_says_so_after_a_rest() {
    let w = world!(Script::new([says("Noted."), says("Which word?")]));
    let mut s = w.open_with(resting(&w)).await;
    s.turn("the word is plum").await;
    rested(&w).await;
    let kept = w.path("copilot/session-state").join(&s.agent.id);
    std::fs::remove_file(kept.join("events.jsonl")).unwrap();
    s.say("which word?");
    s.until(|e| matches!(e, Event::Stopped)).await;
    let gone =
        |e: &&Event| matches!(e, Event::Error { text, .. } if text.contains("can't be resumed"));
    assert_eq!(
        wrong(&s).into_iter().filter(gone).count(),
        1,
        "{}",
        s.told()
    );
    assert_eq!(w.model.asked().len(), 1);
}

/// The runtime takes the first message after a rest where it can't write it down, and never answers.
#[tokio::test]
async fn a_message_that_cannot_be_written_down_after_a_rest_waits() {
    let w = world!(Script::new([says("Noted."), says("Plum.")]));
    let mut s = w.open_with(resting(&w)).await;
    s.turn("the word is plum").await;
    rested(&w).await;
    let kept = w.path("copilot/session-state").join(&s.agent.id);
    let mode = |m| std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    if std::fs::create_dir(kept.join("root-may")).is_ok() {
        return;
    }
    s.turn("which word?").await;
    let told = s.told();
    assert!(told.contains("The conversation can't be kept"), "{told}");
    assert_eq!(w.model.asked().len(), 1);
    mode(0o700);
    s.tell(Command::Retry);
    s.idle().await;
    let said = asked(&w)["messages"].to_string();
    assert_eq!(said.matches("which word?").count(), 1, "{said}");
}

/// One that was at work on a runtime that ended has the next for itself, but not for good, and that
/// stays for nobody.
#[tokio::test]
async fn a_runtime_for_one_session_ends_with_its_rest() {
    let slow = "touch at-work; sleep 5";
    let w = world!(
        Script::default()
            .when("cut off by an error", [says("Here.")])
            .when("long one", [bash(slow)])
            .when("", [says("Hello.")])
    );
    let runtimes = Runtimes::staying(Duration::from_secs(60));
    let start = || Start {
        runtimes: runtimes.clone(),
        ..resting(&w)
    };
    let mut s = w.open_with(start()).await;
    s.say("long one");
    until("at work", || w.path("work/at-work").exists()).await;
    signal(&started(&w)[0], "-9");
    s.idle().await;
    rested(&w).await;
    // With the next one it is as it was.
    let mut other = w.open_with(start()).await;
    s.turn("again").await;
    other.turn("hello").await;
    assert_eq!(at_work(&w).len(), 1);
    runtimes.end().await;
}
