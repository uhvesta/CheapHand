//! What keeps the conversation in the provider's cache while tools work, with the real Copilot
//! runtime and a scripted model.

use std::time::Duration;

use cheaphand_core::{Runtimes, delete_copies};
use cheaphand_protocol::{Command, Event, Spending};
use cheaphand_testkit::{Say, Script, Session, World, bash, call, says};
use serde_json::{Value, json};
use tokio::time::sleep;

const ASKS: &str = "Reply with OK and nothing else.";
/// It lasts for two seconds here, and a request goes out after one.
const TIMES: &str = "[models.\"script*\"]\nlasts = \"2s\"\nbefore = \"1s\"\n";

/// What a model says that has read most of the conversation in its cache.
fn known(s: Say) -> Say {
    s.tokens(9_000).cached(8_900).costs(20)
}

async fn world(times: &str, asked: Say, says: impl IntoIterator<Item = Say>) -> Option<World> {
    let script = Script::new(says.into_iter().map(known)).when(ASKS, [asked]);
    let w = World::new(script).await?;
    w.write("home/cache.toml", times);
    Some(w)
}

macro_rules! world {
    ($($a:expr),*) => {
        match world($($a),*).await {
            Some(w) => w,
            None => return,
        }
    };
}

fn messages(r: &Value) -> &[Value] {
    r["messages"].as_array().unwrap()
}

fn is_ping(r: &Value) -> bool {
    let last = messages(r).last().unwrap();
    last["role"] == "user" && last["content"].to_string().contains(ASKS)
}

/// The requests of the conversation, and those that only read the cache.
fn asked(w: &World) -> (Vec<Value>, Vec<Value>) {
    w.model.asked().into_iter().partition(|r| !is_ping(r))
}

async fn used(s: &mut Session) -> Spending {
    s.tell(Command::Usage);
    match s.until(|e| matches!(e, Event::Spending { .. })).await.event {
        Event::Spending { spending } => *spending,
        _ => unreachable!(),
    }
}

/// How many went out by the end of a turn with this command.
async fn pings(times: String, asked_: Say, command: &str) -> Option<(usize, Spending)> {
    let w = world(&times, asked_, [bash(command), says("Done.")]).await?;
    let mut s = w.open().await;
    s.turn("go").await;
    let (talk, pings) = asked(&w);
    assert_eq!(talk.len(), 2);
    Some((pings.len(), used(&mut s).await))
}

#[tokio::test]
async fn a_long_command_keeps_the_cache_and_changes_nothing() {
    let w = world!(
        TIMES,
        known(says("OK")),
        [
            bash("echo one"),
            bash("sleep 3.5; echo two"),
            says("Done."),
            says("Again.")
        ]
    );
    let mut s = w.open().await;
    s.turn("go").await;
    let (talk, pings) = asked(&w);
    assert_eq!(talk.len(), 3);
    assert!((2..=3).contains(&pings.len()), "{}", pings.len());
    // It is the last request to the letter, and one short message.
    for p in &pings {
        let (before, now) = (messages(&talk[1]), messages(p));
        assert_eq!(now[..before.len()], *before);
        assert_eq!(now.len(), before.len() + 1);
        for key in ["model", "tools", "tool_choice", "reasoning_effort"] {
            assert_eq!(p[key], talk[1][key], "{key}");
        }
    }
    let u = used(&mut s).await;
    assert_eq!(u.session.warming.requests, pings.len() as u64);
    assert_eq!(
        u.session.warming.credits(),
        Some(pings.len() as u64 * 20_000_000)
    );
    assert_eq!(u.session.talk.requests, 3);
    // Nobody saw it, and the model never hears of it.
    assert!(!s.told().contains("OK"), "{}", s.told());
    s.turn("and now?").await;
    let (talk, _) = asked(&w);
    assert!(!talk[3].to_string().contains(ASKS));
    assert_eq!(messages(&talk[3])[..5], messages(&talk[2])[..5]);
    // The copies are gone.
    assert_eq!(kept(&w), [&*s.agent.id]);
}

/// The sessions that the runtime has files of.
fn kept(w: &World) -> Vec<String> {
    let all = std::fs::read_dir(w.path("copilot/session-state")).unwrap();
    let all = all.map(|e| e.unwrap().file_name().into_string().unwrap());
    all.filter(|n| !n.starts_with('.')).collect()
}

#[tokio::test]
async fn no_copy_is_left_when_the_session_closes_meanwhile() {
    let slow = known(says("OK")).after(Duration::from_secs(20));
    let w = world!(TIMES, slow, [bash("sleep 1.5"), says("Done.")]);
    let env = [("COPILOT_HOME", "copilot"), ("HOME", "")];
    let env = env.map(|(k, at)| (k.to_owned(), w.path(at).display().to_string()));
    let mut s = w.open().await;
    s.turn("go").await;
    // One that is in use stays, whoever starts meanwhile.
    delete_copies(&env.into(), &w.path("home"));
    assert_eq!(kept(&w).len(), 2);
    let id = s.agent.id.clone();
    s.close().await;
    for _ in 0..100 {
        if kept(&w).len() == 1 {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(kept(&w), [id]);
}

#[tokio::test]
async fn a_server_in_the_background_keeps_nothing_warm_for_long() {
    let server = json!({"command": "sleep 60", "background": true});
    let w = world!(
        &format!("background = \"3s\"\n{TIMES}"),
        known(says("OK")),
        [
            call("bash", server),
            says("It runs."),
            says("Yes."),
            bash("sleep 1.6"),
            says("Done.")
        ]
    );
    let mut s = w.open().await;
    s.turn("start it").await;
    sleep(Duration::from_millis(5500)).await;
    let n = asked(&w).1.len();
    assert!((1..=3).contains(&n), "{n}");
    // It costs nothing after a later turn either.
    s.turn("does it run?").await;
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(asked(&w).1.len(), n);
    // What the turn waits for counts as before.
    s.turn("and now?").await;
    assert_eq!(asked(&w).1.len(), n + 1);
}

#[tokio::test]
async fn none_goes_out_where_it_would_save_nothing() {
    let ok = || known(says("OK"));
    let long = "sleep 2.6";
    let (off, few, dear, unknown, quick) = tokio::join!(
        pings(format!("{TIMES}on = false\n"), ok(), long),
        pings(format!("{TIMES}min_tokens = 10000\n"), ok(), long),
        pings(format!("{TIMES}most = 1\n"), ok(), long),
        pings(String::new(), ok(), long),
        pings(TIMES.to_owned(), ok(), "sleep 0.2"),
    );
    for (what, got, want) in [
        ("off", off, 0),
        ("few", few, 0),
        ("most", dear, 1),
        ("unknown", unknown, 0),
        ("quick", quick, 0),
    ] {
        let Some((n, u)) = got else { return };
        assert_eq!(n, want, "{what}");
        assert_eq!(u.session.warming.requests, want as u64, "{what}");
    }
}

#[tokio::test]
async fn one_that_finds_no_cache_is_the_last() {
    let missed = says("OK").tokens(9_000).costs(500);
    let failed = Say::fails(400, "no");
    let long = "sleep 3.4";
    let (missed, failed) = tokio::join!(
        pings(TIMES.to_owned(), missed, long),
        pings(TIMES.to_owned(), failed, long)
    );
    for got in [missed, failed] {
        let Some((n, _)) = got else { return };
        assert_eq!(n, 1);
    }
}

#[tokio::test]
async fn the_switch_holds_at_once() {
    let mut w = world!(
        TIMES,
        known(says("OK")),
        [bash("sleep 3.4"), says("Done."), says("Again.")]
    );
    w.set("keep_warm", json!(false));
    let mut s = w.open().await;
    s.say("go");
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
    sleep(Duration::from_millis(500)).await;
    assert_eq!(asked(&w).1.len(), 0);
    w.set("keep_warm", json!(true));
    // As the server does once the settings changed.
    s.tell(Command::Mcp);
    sleep(Duration::from_millis(1200)).await;
    assert_eq!(asked(&w).1.len(), 1);
    w.set("keep_warm", json!(false));
    s.idle().await;
    assert_eq!(asked(&w).1.len(), 1);
}

#[tokio::test]
async fn a_question_keeps_nothing_warm() {
    let ask = call(
        "ask",
        json!({"questions": [{"question": "Red or blue?", "choices": ["Red", "Blue"]}]}),
    );
    let w = world!(TIMES, known(says("OK")), [ask, says("Red it is.")]);
    let mut s = w.open().await;
    s.say("go");
    let asked_ = s.until(|e| matches!(e, Event::Question { .. })).await;
    sleep(Duration::from_millis(2500)).await;
    let Event::Question { id, .. } = asked_.event else {
        unreachable!()
    };
    s.tell(Command::reply(id, "Red"));
    s.idle().await;
    // The cache was gone by the time of the answer, so nothing was sent then either.
    assert_eq!(asked(&w).1.len(), 0);
}

#[tokio::test]
async fn sub_agents_and_background_commands_count_as_work() {
    let script = Script::new([
        known(call("agent", json!({"task": "look around"}))),
        known(bash("sleep 0.1")),
        known(says("Done.")),
        known(call(
            "bash",
            json!({"command": "sleep 2.8", "background": true}),
        )),
        known(says("It runs.")),
        known(says("It ended.")),
    ])
    .when(ASKS, [known(says("OK"))])
    .when(
        "You are a sub-agent",
        [known(bash("sleep 1.6")), known(says("a report"))],
    );
    let Some(w) = World::new(script).await else {
        return;
    };
    w.write("home/cache.toml", TIMES);
    let mut start = w.begin();
    // It leaves its runtime while the command goes on.
    start.runtimes = Runtimes::staying(Duration::from_millis(100));
    start.rests = Some(Duration::from_millis(300));
    let mut s = w.open_with(start).await;
    s.turn("first").await;
    // On a slow machine there is time for one more.
    let first = asked(&w).1.len();
    assert!((1..=2).contains(&first), "{first}");
    s.turn("second").await;
    s.idle().await;
    let n = asked(&w).1.len();
    assert!((1..=3).contains(&(n - first)), "{first}, {n}");
    // Nothing works any more.
    sleep(Duration::from_millis(1500)).await;
    assert_eq!(asked(&w).1.len(), n);
}

#[tokio::test]
async fn the_tools_of_servers_are_named_and_not_started_again() {
    let mut w = world!(TIMES, known(says("OK")), [bash("sleep 1.6"), says("Done.")]);
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    let starts = format!(
        "echo $$ >> '{}'; exec '{}'",
        w.path("starts").display(),
        sums.display()
    );
    w.set(
        "mcp_servers",
        json!({"sums": {"command": "sh", "args": ["-c", starts]}}),
    );
    let mut s = w.open().await;
    s.turn("go").await;
    let (talk, pings) = asked(&w);
    assert_eq!(pings.len(), 1);
    assert!(talk[0]["tools"].to_string().contains("sums"));
    assert_eq!(pings[0]["tools"].to_string(), talk[0]["tools"].to_string());
    assert_eq!(w.read("starts").lines().count(), 1);
}
