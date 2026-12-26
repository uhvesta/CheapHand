//! What requests cost, as the real Copilot runtime passes it on from a scripted model.

use cheaphand_core::Start;
use cheaphand_protocol::{AgentMode, Command, Event, Permissions, Spending};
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

async fn used(s: &mut Session) -> Spending {
    s.tell(Command::Usage);
    match s.until(|e| matches!(e, Event::Spending { .. })).await.event {
        Event::Spending { spending } => *spending,
        _ => unreachable!(),
    }
}

/// Thousandths of a credit.
fn milli(t: cheaphand_protocol::Tally) -> Option<u64> {
    t.credits().map(|n| n / 1_000_000)
}

fn resumed(w: &World, id: &str) -> Start {
    Start {
        resume: id.to_owned(),
        ..w.begin()
    }
}

/// What each turn was told to have taken, the last word on it.
fn turns(s: &Session) -> Vec<Option<u64>> {
    let mut all: Vec<(String, Option<u64>)> = Vec::new();
    for h in &s.seen {
        if let Event::Spent { turn, used } = &h.event {
            all.retain(|t| t.0 != *turn);
            all.push((turn.clone(), milli(*used)));
        }
    }
    all.into_iter().map(|t| t.1).collect()
}

async fn moved(s: &mut Session) -> String {
    match s.until(|e| matches!(e, Event::Moved { .. })).await.event {
        Event::Moved { to, .. } => to,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn credits_are_counted_once_wherever_the_session_goes() {
    let w = world!(
        Script::new([
            call("agent", json!({"task": "look around"})).costs(1000),
            says("Done.").costs(200),
            says("Second.").costs(30),
            says("Third.").costs(4),
            says("Forked.").costs(7),
        ])
        .when(
            "You are a sub-agent",
            [bash("echo hi").costs(100), says("a report").costs(50)]
        )
        .when("KEEP-THIS", [says("<summary>KEPT</summary>").costs(5000)])
    );
    let mut s = w.open().await;
    s.turn("first").await;
    let u = used(&mut s).await;
    assert_eq!(milli(u.session.talk), Some(1200));
    assert_eq!(milli(u.session.agents), Some(150));
    assert_eq!((u.agents.len(), &*u.agents[0].task), (1, "look around"));
    assert_eq!(u.turn, u.session);
    assert_eq!(u.total().untold, 0);
    assert_eq!((u.models.len(), &*u.models[0].model), (1, "scripted"));
    s.turn("second").await;
    assert_eq!(turns(&s), [Some(1350), Some(30)]);
    // A summary costs as well.
    s.tell(Command::Compact {
        focus: "KEEP-THIS".into(),
        with: String::new(),
        label: String::new(),
        from: String::new(),
        to: String::new(),
        show: false,
    });
    s.until(|e| matches!(e, Event::Pill { place: Some(_), .. }))
        .await;
    let u = used(&mut s).await;
    assert_eq!(milli(u.session.compacting), Some(5000));
    assert_eq!(milli(u.total()), Some(6380));
    // It is all there after a restart, and nothing is counted again.
    let id = s.close().await;
    let mut s = w.open_with(resumed(&w, &id)).await;
    let again = used(&mut s).await;
    assert_eq!(again.session, u.session);
    s.turn("third").await;
    s.tell(Command::Points);
    let list = match s.until(|e| matches!(e, Event::Points { .. })).await.event {
        Event::Points { list, .. } => list,
        _ => unreachable!(),
    };
    // What a turn took that is taken back was used all the same.
    s.tell(Command::Rewind {
        at: list.last().unwrap().id.clone(),
        talk: true,
        files: false,
        mine: false,
    });
    let to = moved(&mut s).await;
    s.close().await;
    let mut s = w.open_with(resumed(&w, &to)).await;
    assert_eq!(milli(used(&mut s).await.total()), Some(6384));
    // A copy begins at nothing.
    s.tell(Command::Fork { at: String::new() });
    let to = moved(&mut s).await;
    s.close().await;
    let mut s = w.open_with(resumed(&w, &to)).await;
    let u = used(&mut s).await;
    assert_eq!((u.total().requests, u.partly), (0, false));
    s.turn("fourth").await;
    assert_eq!(milli(used(&mut s).await.total()), Some(7));
}

#[tokio::test]
async fn what_copilot_is_silent_on_is_untold() {
    let w = world!(
        Script::new([bash("make deploy"), says("ok").costs(10)])
            .when(
                "You decide whether a coding agent may run",
                [says("ALLOW").costs(3)]
            )
            .when("Is it met now?", [says("MET: it is")])
    );
    w.write("work/Makefile", "deploy:\n\t@echo deployed\n");
    let mut s = w.open().await;
    s.tell(Command::Permissions {
        mode: Permissions::Auto,
    });
    s.tell(Command::Goal {
        text: "deploy it".into(),
    });
    s.idle().await;
    let u = used(&mut s).await;
    // The first had no cost told, and of the check whether the goal is met nothing is told.
    let talk = u.session.talk;
    assert_eq!((talk.requests, talk.untold, milli(talk)), (2, 1, Some(10)));
    let checks = u.session.checks;
    assert_eq!(
        (checks.requests, checks.untold, milli(checks)),
        (2, 1, Some(3))
    );
    assert!(u.own_provider);
}

#[tokio::test]
async fn the_runtime_leaves_nothing_in_the_temporary_folder() {
    let mut w = world!(Script::new([
        bash("echo \"for a command: $TMPDIR\""),
        says("ok")
    ]));
    w.write("tmp/mine", "");
    let tmp = w.path("tmp");
    // An MCP server gets the folder that it would get without cheaphand.
    let command = format!("echo \"$TMPDIR\" > '{}'; exit 1", w.path("seen").display());
    w.set(
        "mcp_servers",
        json!({"tells": {"command": "sh", "args": ["-c", command]}}),
    );
    let mut start = w.begin();
    let at = tmp.display().to_string();
    start.env.insert("TMPDIR".into(), at.clone());
    let mut s = w.open_with(start).await;
    s.turn("where?").await;
    assert!(s.told().contains(&format!("for a command: {at}")));
    let ended = |e: &Event| matches!(e, Event::Note { text } if text.contains("MCP server tells"));
    if !s.seen.iter().any(|h| ended(&h.event)) {
        s.until(ended).await;
    }
    s.close().await;
    assert_eq!(w.read("seen").trim(), at);
    let left: Vec<_> = std::fs::read_dir(&tmp)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["mine"]);
}

#[tokio::test]
async fn sub_agents_wrap_up_too_once_the_credits_are_used() {
    let steps = (0..4).map(|_| bash("echo hi").costs(1000));
    let mut w = world!(
        Script::new([
            call("agent", json!({"task": "look around"})).costs(1000),
            says("That is where it stands."),
        ])
        .when("You are a sub-agent", steps.chain([says("a report")]))
    );
    w.set("most_credits", json!(2));
    let mut s = w
        .open_with(Start {
            mode: Some(AgentMode::Autopilot),
            ..w.begin()
        })
        .await;
    s.turn("go").await;
    let told = |r: &&Value| {
        let all = r["messages"].to_string();
        all.contains("You are a sub-agent") && all.contains("credits for this are used up")
    };
    let asked = w.model.asked();
    let told: Vec<_> = asked.iter().filter(told).collect();
    assert_eq!(
        told.len(),
        4,
        "from the step after the one that used the last"
    );
    let last = told[3]["messages"].to_string();
    assert_eq!(last.matches("credits for this are used up").count(), 1);
}
