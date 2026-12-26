//! What goes wrong between the model, the runtime and a session, caused on purpose. Each time the
//! user reads in plain words what happened and what helps, and the session goes on from there.

use std::time::{Duration, Instant};

use cheaphand_core::Start;
use cheaphand_protocol::{Command, Event, Way};
use cheaphand_testkit::{Say, Script, Session, World, bash, call, says};
use serde_json::json;
use tokio::time::timeout;

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

fn long() -> Say {
    says(&"half ".repeat(60))
}

/// The errors so far: what they say, and what helps.
fn errors(s: &Session) -> Vec<(String, Way)> {
    let mut all = Vec::new();
    for h in &s.seen {
        if let Event::Error { text, way } = &h.event {
            all.push((text.clone(), *way));
        }
    }
    all
}

fn answers(s: &Session) -> Vec<&str> {
    let of = |h: &'_ cheaphand_protocol::Happened| matches!(h.event, Event::Answer { .. });
    let all = s.seen.iter().filter(|h| of(h));
    all.map(|h| match &h.event {
        Event::Answer { text } => text.as_str(),
        _ => "",
    })
    .collect()
}

/// Has the model fail like this, then goes on from there and gets an answer.
async fn fails(say: Say, words: &str, way: Way) {
    let w = world!(
        Script::new([])
            .when("cut off by an error", [says("fine now")])
            .when("Paint the fence", [say])
    );
    let mut s = w.open().await;
    s.turn("Paint the fence").await;
    let told = errors(&s);
    let [(text, helps)] = told.as_slice() else {
        panic!("{}", s.told())
    };
    assert!(text.starts_with(words), "{text}");
    assert!(text.contains("/retry"), "{text}");
    assert_eq!(*helps, way, "{text}");
    for odd in ["ECONN", "retried 5 times", "HTTP request", "os error"] {
        assert!(!text.contains(odd), "{text}");
    }
    s.tell(Command::Retry);
    s.idle().await;
    assert_eq!(answers(&s), ["fine now"], "{}", s.told());
    let last = w.model.asked().pop().unwrap()["messages"].to_string();
    assert_eq!(last.matches("Paint the fence").count(), 1, "{last}");
    assert_eq!(errors(&s).len(), 1);
}

#[tokio::test]
async fn going_on_before_the_failed_turn_is_over() {
    let w = world!(
        Script::new([])
            .when("cut off by an error", [says("fine now")])
            .when("Paint the fence", [Say::fails(402, "Nothing left")])
    );
    let mut s = w.open().await;
    s.say("Paint the fence");
    s.until(|e| matches!(e, Event::Error { .. })).await;
    s.tell(Command::Retry);
    s.until(|e| matches!(e, Event::Answer { text } if text == "fine now"))
        .await;
    assert_eq!(errors(&s).len(), 1);
}

#[tokio::test]
async fn an_answer_that_is_always_cut_off() {
    let cut = long().cut_after(20);
    fails(cut, "The connection to the model broke off.", Way::Retry).await;
}

#[tokio::test]
async fn a_provider_in_trouble() {
    let say = Say::fails(500, "Overloaded");
    fails(
        say,
        "The model's provider has trouble: Overloaded",
        Way::Retry,
    )
    .await;
}

#[tokio::test]
async fn no_credits() {
    let say = Say::fails(402, "You have no credits left");
    let words = "The model's provider wants more credits: You have no credits left";
    fails(say, words, Way::Model).await;
}

#[tokio::test]
async fn a_key_that_is_no_good() {
    let say = Say::fails(401, "Bad key");
    let words = "Authentication failed with provider";
    fails(say, words, Way::Retry).await;
}

#[tokio::test]
async fn a_model_that_is_gone() {
    let say = Say::fails(404, "The model scripted does not exist");
    fails(say, "Model 'scripted' not found", Way::Model).await;
}

#[tokio::test]
async fn an_answer_with_nothing_in_it() {
    fails(says(""), "No response was returned", Way::Retry).await;
}

#[tokio::test]
async fn a_message_that_is_too_long() {
    let w = world!(Script::new([Say::fails(413, "Request too large")]));
    let mut s = w.open().await;
    s.turn("Paint the fence").await;
    let (text, way) = errors(&s).pop().unwrap();
    assert!(
        text.contains("too long") && text.contains("/compact"),
        "{text}"
    );
    assert_eq!(way, Way::Compact);
}

/// The runtime gives up on this one after a minute.
#[tokio::test]
async fn a_rate_limit_that_lasts() {
    let w = world!(
        Script::new(vec![Say::fails(429, "Slow down"); 9]).when("Never mind", [says("fine")])
    );
    let mut s = w.open().await;
    s.say("Paint the fence");
    s.until(|e| matches!(e, Event::Note { text } if text.contains("rate limit")))
        .await;
    // Nobody has to wait for the end of it.
    s.tell(Command::Abort);
    let stops = timeout(Duration::from_secs(3), s.idle()).await;
    assert!(stops.is_ok(), "it went on");
    assert!(errors(&s).is_empty(), "{}", s.told());
    s.turn("Never mind").await;
}

#[tokio::test]
async fn a_second_try_says_what_was_wrong_with_the_first() {
    let w = world!(Script::new([
        Say::fails(529, "Overloaded"),
        says("The fence is green")
    ]));
    let mut s = w.open().await;
    s.turn("Paint the fence").await;
    assert_eq!(answers(&s), ["The fence is green"]);
    assert!(
        s.told()
            .contains("The model is overloaded (529). Trying again…"),
        "{}",
        s.told()
    );
}

#[tokio::test]
async fn a_message_to_the_turn_at_work_is_heard_at_its_next_step() {
    let w = world!(Script::new([bash("sleep 1"), says("Quickly then")]));
    let mut s = w.open().await;
    s.say("Paint the fence");
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
    s.say("be quick");
    let waits = |e: &Event| matches!(e, Event::Queue { list, .. } if list.len() == 1);
    s.until(waits).await;
    // It shows as said once the model has it.
    let is = |e: &Event| matches!(e, Event::User { text } if text == "be quick");
    s.until(is).await;
    s.idle().await;
    assert_eq!(s.seen.iter().filter(|h| is(&h.event)).count(), 1);
}

#[tokio::test]
async fn what_was_cut_off_is_not_said_twice() {
    let w = world!(Script::new([long().cut_after(20), says("The whole of it")]));
    let mut s = w.open().await;
    s.turn("Go").await;
    let again = s.seen.iter().position(|h| h.event == Event::Again);
    let after = &s.seen[again.unwrap()..];
    let pieces: String = after
        .iter()
        .map(|h| match &h.event {
            Event::Delta { text } => text.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(pieces, "The whole of it");
    assert_eq!(answers(&s), ["The whole of it"]);
}

#[tokio::test]
async fn nobody_at_the_address() {
    let w = world!(Script::new([says("hello")]));
    let mut s = w.open().await;
    s.turn("Hi").await;
    w.model.leave();
    s.say("Paint the fence");
    s.tell(Command::Prompt {
        text: "Then the door".into(),
        queue: true,
    });
    s.idle().await;
    let (text, way) = errors(&s).pop().unwrap();
    assert!(
        text.contains("Check the network") && way == Way::Retry,
        "{text}"
    );
    // What waits doesn't go the same way.
    let left = |h: &&cheaphand_protocol::Happened| matches!(h.event, Event::Queue { .. });
    let Some(Event::Queue { list, .. }) = s.seen.iter().rfind(left).map(|h| &h.event) else {
        panic!("{}", s.told())
    };
    assert_eq!(list.len(), 1, "{}", s.told());
}

#[tokio::test]
async fn nothing_that_was_done_is_done_again() {
    let w = world!(Script::new(
        [bash("echo x >> log")]
            .into_iter()
            .chain(vec![Say::fails(500, "Overloaded"); 6])
            .chain([says("done")])
    ));
    let mut s = w.open().await;
    s.turn("Write a line").await;
    s.tell(Command::Retry);
    s.idle().await;
    assert_eq!(w.read("work/log"), "x\n");
    let last = w.model.last("user", None);
    assert!(last.contains("look before you do anything again"), "{last}");
    let shown = |e: &Event| matches!(e, Event::User { text } if text.contains("harness"));
    assert!(!s.seen.iter().any(|h| shown(&h.event)), "{}", s.told());
}

#[tokio::test]
async fn calls_that_make_no_sense() {
    let w = world!(Script::new([
        says("I look").garbled("bash"),
        call("nothing", json!({"a": 1})),
        call("bash", json!({"cmd": "ls"})),
        says("fine"),
    ]));
    let mut s = w.open().await;
    s.turn("Go").await;
    assert_eq!(answers(&s).last(), Some(&"fine"), "{}", s.told());
    let failed =
        |e: &Event| matches!(e, Event::ToolEnd { ok: false, output, .. } if !output.is_empty());
    assert_eq!(s.seen.iter().filter(|h| failed(&h.event)).count(), 3);
}

#[tokio::test]
async fn output_without_end_and_output_that_is_no_text() {
    let w = world!(Script::new([
        bash("head -c 30000000 /dev/zero | tr '\\0' 'a'; echo; echo the end"),
        bash("head -c 300000 /dev/urandom; printf '\\033[31mred\\007\\0'"),
        says("fine"),
    ]));
    let mut s = w.open().await;
    s.turn("Go").await;
    assert_eq!(answers(&s), ["fine"]);
    let sent = w.model.asked().pop().unwrap().to_string();
    assert!(
        sent.len() < 200_000,
        "{} bytes went to the model",
        sent.len()
    );
    assert!(sent.contains("the end"));
    let told: usize = s
        .seen
        .iter()
        .map(|h| {
            h.to_params()
                .values()
                .map(|v| v.to_string().len())
                .sum::<usize>()
        })
        .sum();
    // Of 30 million, and the slower the machine is, the more looks at it there are.
    assert!(told < 5_000_000, "{told} bytes went to the window");
}

/// Kills the runtime of this session, and not those of the tests beside it.
const KILL: &str = r#"for p in $(pgrep -P $PPID copilot); do ps eww $p | grep -q "CHEAPHAND_HOME=$CHEAPHAND_HOME " && kill -9 $p; done; sleep 20"#;

#[tokio::test]
async fn a_runtime_that_dies_in_a_turn() {
    // The turn goes on, in the end in a runtime of its own. If that dies too, the turn may be why.
    let w = world!(Script::new([
        bash(KILL),
        bash(KILL),
        bash(KILL),
        says("back")
    ]));
    let mut s = w.open().await;
    s.say("Break it");
    s.until(|e| matches!(e, Event::Stopped)).await;
    let (text, way) = errors(&s).pop().unwrap();
    assert!(
        text.contains("What was said is kept") && way == Way::Retry,
        "{text}"
    );
    let resume = s.agent.id.clone();
    let mut s = w
        .open_with(Start {
            resume,
            ..w.begin()
        })
        .await;
    s.tell(Command::Retry);
    s.idle().await;
    assert_eq!(answers(&s), ["back"]);
}

/// The runtime is started through `sh`, which does this around it.
fn through(w: &mut World, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let real = cheaphand_testkit::runtime().unwrap();
    let script = script.replace("RUNTIME", &format!("'{}' \"$@\"", real.display()));
    w.write("through", &format!("#!/bin/sh\n{script}\n"));
    let at = w.path("through");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    w.set("runtime", json!(at));
}

#[tokio::test]
async fn a_runtime_that_dies_is_noticed_whoever_holds_its_pipe() {
    // What it left behind holds the pipe, or what started it is still there.
    for script in [
        "sleep 40 & exec RUNTIME",
        "exec 3<&0; RUNTIME <&3 & echo $! >\"$CHEAPHAND_HOME/../pid\"; exec >&-; wait; sleep 40",
    ] {
        let mut w = world!(Script::new([
            bash("sleep 1; kill -9 $(cat $CHEAPHAND_HOME/../pid)"),
            says("back")
        ]));
        let script = script.replace(
            "exec RUNTIME",
            "echo $$ >\"$CHEAPHAND_HOME/../pid\"; exec RUNTIME",
        );
        through(&mut w, &script);
        let mut s = w.open().await;
        let since = Instant::now();
        s.turn("Break it").await;
        assert!(since.elapsed().as_secs() < 15, "{script}");
        assert_eq!(answers(&s), ["back"]);
        assert!(errors(&s).is_empty());
    }
}

#[tokio::test]
async fn a_runtime_that_ends_before_it_says_hello() {
    for script in ["sleep 40 & exit 3", "exec >&-; sleep 40"] {
        let mut w = world!(Script::new([]));
        through(&mut w, script);
        let since = Instant::now();
        let mut agent = cheaphand_core::start(w.begin()).unwrap();
        let first = agent.events.recv().await.unwrap();
        assert!(since.elapsed().as_secs() < 15, "{script}");
        let Event::Error { text, .. } = first.event else {
            panic!("{:?}", first.event)
        };
        assert!(text.contains("at once"), "{text}");
    }
}

#[tokio::test]
async fn a_sub_agent_whose_model_fails() {
    let w = world!(
        Script::new([
            call("agent", json!({"task": "Count the doors"})),
            says("It didn't work out."),
        ])
        .when("Count the doors\"}]", [Say::fails(402, "No credits")])
    );
    let mut s = w.open().await;
    s.say("Go");
    timeout(Duration::from_secs(25), s.idle()).await.unwrap();
    assert_eq!(
        answers(&s).last(),
        Some(&"It didn't work out."),
        "{}",
        s.told()
    );
    let end = |e: &Event| matches!(e, Event::ToolEnd { ok: false, output, .. } if output.contains("No credits"));
    assert!(s.seen.iter().any(|h| end(&h.event)), "{}", s.told());
}

/// The runtime waits a minute for one that never answers, and the session with it.
#[tokio::test]
async fn servers_that_dont_start_are_named() {
    let mut w = world!(Script::new([says("fine")]));
    w.set(
        "mcp_servers",
        json!({"quits": {"command": "false"}, "silent": {"command": "sleep", "args": ["600"]}}),
    );
    let mut agent = cheaphand_core::start(w.begin()).unwrap();
    let told = async {
        while let Some(h) = agent.events.recv().await {
            if let Event::Note { text } = h.event {
                return text;
            }
        }
        String::new()
    };
    let text = timeout(Duration::from_secs(10), told).await.unwrap();
    assert!(
        text.contains("quits, silent") && text.contains("/mcp turns one off"),
        "{text}"
    );
    w.set(
        "mcp_servers",
        json!({"quits": {"command": "false"}, "missing": {"command": "/no/such"}}),
    );
    let mut s = w.open().await;
    s.turn("Go").await;
    assert_eq!(answers(&s), ["fine"]);
    for name in ["quits", "missing"] {
        let note = |e: &Event| matches!(e, Event::Note { text } if text.contains(&format!("MCP server {name} failed")));
        assert!(s.seen.iter().any(|h| note(&h.event)), "{}", s.told());
    }
}

#[tokio::test]
async fn a_server_that_ends_in_a_call_starts_again() {
    let sum = |a: u32| call("sums-add", json!({"a": a, "b": 3}));
    // It comes back in its own time, and until then the model finds no such tool.
    let tries = (0..20).flat_map(|_| [sum(2).after(Duration::from_millis(300)), says("5")]);
    let mut w = world!(
        Script::new([sum(13), says("It broke off.")].into_iter().chain(tries))
            .when("Now the slow one", [sum(14), says("fine")])
    );
    let sums = std::path::absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
    w.set("mcp_servers", json!({"sums": {"command": sums}}));
    let mut s = w.open().await;
    s.turn("Go").await;
    let again = |e: &Event| matches!(e, Event::Note { text } if text.contains("It starts again"));
    assert_eq!(s.seen.iter().filter(|h| again(&h.event)).count(), 1);
    let mut tries = 0;
    while !w.model.last("tool", None).contains("sum=5") {
        tries += 1;
        assert!(tries < 20, "{}", s.told());
        s.turn("Try again").await;
    }
    // One that never answers holds nothing up that the user can't stop.
    s.say("Now the slow one");
    s.until(|e| matches!(e, Event::ToolStart { args, .. } if args.contains("14")))
        .await;
    s.tell(Command::Abort);
    timeout(Duration::from_secs(5), s.idle()).await.unwrap();
    s.turn("Go on").await;
}
