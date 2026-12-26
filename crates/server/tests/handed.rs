//! What agents hand off: sessions in the tree that work on the engine of another, and go on by
//! themselves after that.

use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_core::{SessionInfo, list_sessions, sends_of};
use cheaphand_protocol::{
    Command, Decision, Event, Happened, Keep, OpenSession, Opened, Permissions, SessionEntry,
    Standing, Verdict,
};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Say, Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

const CHILD: &str = "You are a sub-agent";

struct Front {
    client: Client,
    events: Events,
    seen: Vec<(String, Happened)>,
}

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

fn serve(w: &World) {
    let s = Serving {
        home: w.path("home"),
        leave: false,
        port: None,
        build: "test".into(),
    };
    let env = w.env();
    tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
}

async fn front(w: &World) -> Front {
    for _ in 0..500 {
        if let Ok((client, events)) = connect(&w.path("home")).await {
            return Front {
                client,
                events,
                seen: Vec::new(),
            };
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("the server doesn't answer");
}

impl Front {
    async fn until(&mut self, session: &str, fits: impl Fn(&Happened) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((s, h))) = got else {
                panic!("it never came. What did: {:#?}", self.seen)
            };
            self.seen.push((s.clone(), h.clone()));
            if s == session && fits(&h) {
                return h.event;
            }
        }
    }

    /// Waits for something that the session itself did.
    async fn own(&mut self, session: &str, fits: fn(&Event) -> bool) -> Event {
        let own = |h: &Happened| h.agent.is_none() && fits(&h.event);
        self.until(session, own).await
    }

    async fn new_session(&mut self, w: &World) -> String {
        let o = OpenSession {
            cwd: w.path("work").display().to_string(),
            env: w.env().into(),
            ..OpenSession::default()
        };
        let id = self.client.open(&o).await.unwrap().session;
        self.own(&id, |e| matches!(e, Event::Ready { .. })).await;
        id
    }

    async fn open(&self, w: &World, id: &str) -> Opened {
        let o = OpenSession {
            resume: id.into(),
            env: w.env().into(),
            ..OpenSession::default()
        };
        self.client.open(&o).await.unwrap()
    }

    async fn say(&self, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
    }

    async fn turn(&mut self, session: &str, text: &str) {
        self.say(session, text).await;
        self.own(session, is_idle).await;
    }

    async fn call(&self, method: &str, p: Value) -> Result<Value, String> {
        self.client.call(method, p).await.map_err(|e| e.message)
    }

    async fn entry(&self, id: &str) -> SessionEntry {
        let all = self.client.sessions("").await.unwrap().sessions;
        let of = all.into_iter().find(|s| s.id == id);
        of.expect("it is in the list")
    }

    /// The list once it says this of a session.
    async fn entry_when(&self, id: &str, fits: fn(&SessionEntry) -> bool) -> SessionEntry {
        for _ in 0..300 {
            let e = self.entry(id).await;
            if fits(&e) {
                return e;
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("{:#?}", self.entry(id).await);
    }

    fn saw(&self, session: &str, fits: impl Fn(&Happened) -> bool) -> bool {
        self.seen.iter().any(|(s, h)| s == session && fits(h))
    }
}

fn is_idle(e: &Event) -> bool {
    matches!(e, Event::Idle { .. })
}

fn asks(e: &Event) -> bool {
    matches!(e, Event::Permission { .. })
}

fn hand_on(task: &str) -> Say {
    call("agent", json!({"task": task}))
}

fn once(id: String) -> Command {
    Command::Answer {
        id,
        decision: Decision::Once,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    }
}

/// The session that was handed off with this task.
fn of_task(w: &World, task: &str) -> SessionInfo {
    let mut all = list_sessions(&w.path("home")).into_iter();
    let of = all.find(|s| s.title == task && s.origin.how == "handed");
    of.expect("it was handed off")
}

#[tokio::test]
async fn one_at_work_is_opened_like_any_other() {
    let mut w = world!(Script::new([hand_on("Count."), says("Counted.")]).when(
        CHILD,
        [bash("make count"), says("seven"), says("and again seven")]
    ));
    w.set("permissions", json!("ask"));
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.until(&main, |h| asks(&h.event)).await;
    let child = of_task(&w, "Count.").id;

    // It asks, and so does the one that waits for it.
    let e = f.entry(&child).await;
    assert_eq!((e.from.as_str(), e.how.as_str()), (&*main, "handed"));
    assert!(e.open && e.working && e.asks, "{e:#?}");
    assert!(f.entry(&main).await.asks);
    let all = f.call("intents.get", json!({})).await.unwrap();
    let inbox = all["inbox"].as_array().unwrap();
    assert_eq!(inbox.len(), 1, "{all:#}");
    assert_eq!(inbox[0]["session"], *child);

    // Whoever opens it gets all of it, as its own.
    let mut g = front(&w).await;
    assert!(g.open(&w, &child).await.joined);
    let Event::Permission { id, .. } = g.own(&child, asks).await else {
        unreachable!()
    };
    assert!(g.saw(&child, |h| h.agent.is_none()
        && matches!(&h.event, Event::User { text } if text == "Count.")));
    assert!(g.saw(&child, |h| matches!(h.event, Event::Ready { .. })));
    let other = Command::Model {
        id: "other".into(),
        effort: String::new(),
    };
    let why = g.client.command(&child, &other).await.unwrap_err().message;
    let says = "It works for \"split it\". Stop it there or wait until it is done.";
    assert_eq!(why, says);

    // What is written there reaches it at its next step, and the answer goes to the one above.
    g.say(&child, "count again after that").await;
    g.client.command(&child, &once(id)).await.unwrap();
    g.own(&child, is_idle).await;
    f.own(&main, is_idle).await;
    assert!(f.saw(&main, |h| h.agent.is_some()
        && matches!(&h.event, Event::User { text } if text == "count again after that")));
    assert!(!f.saw(&main, |h| h.agent.is_some()
        && matches!(h.event, Event::Ready { .. } | Event::Usage { .. })));
    let e = f
        .entry_when(&child, |e| !e.working && e.about.unread > 0)
        .await;
    assert!(!e.asks && e.about.wrote, "{e:#?}");
}

/// While one works for another, what is said to it waits, joins, comes back and is sent now as in any
/// session, and the one above gets what it says last.
#[tokio::test]
async fn what_waits_for_one_at_work_is_taken_back_or_sent_now() {
    let script = Script::new([hand_on("Count."), says("Counted.")]);
    let w = world!(script.when(CHILD, [bash("sleep 60"), says("nine, by twos")]));
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    let begins =
        |h: &Happened| matches!(&h.event, Event::ToolStart { args, .. } if args.contains("sleep"));
    f.until(&main, begins).await;
    let child = of_task(&w, "Count.").id;
    let mut g = front(&w).await;
    g.open(&w, &child).await;
    let waits = |what: &'static str| {
        move |h: &Happened| {
            matches!(&h.event, Event::Queue { list, .. }
                if list.iter().map(|q| &*q.text).collect::<String>() == what)
        }
    };
    g.say(&child, "by threes").await;
    g.say(&child, "please").await;
    g.until(&child, waits("by threes\nplease")).await;
    let back = Command::TakeBack { id: 0, to: 0 };
    g.client.command(&child, &back).await.unwrap();
    let e = g
        .own(&child, |e| matches!(e, Event::TakenBack { .. }))
        .await;
    assert!(matches!(e, Event::TakenBack { text, .. } if text == "by threes\nplease"));
    g.until(&child, waits("")).await;

    // The same goes where the one above shows it.
    let agent = f.seen.iter().find_map(|(_, h)| h.agent.clone()).unwrap();
    let within = |command| Command::Within {
        agent: agent.clone(),
        command: Box::new(command),
    };
    f.until(&main, waits("by threes\nplease")).await;
    f.until(&main, waits("")).await;
    let text = "by fours".to_owned();
    let say = Command::Say {
        agent: agent.clone(),
        text,
    };
    f.client.command(&main, &say).await.unwrap();
    f.until(&main, waits("by fours")).await;
    let back = within(Command::TakeBack { id: 0, to: 0 });
    f.client.command(&main, &back).await.unwrap();
    let theirs =
        |h: &Happened| matches!(&h.event, Event::TakenBack { text, .. } if text == "by fours");
    f.until(&main, theirs).await;
    g.until(&child, waits("by fours")).await;
    g.until(&child, waits("")).await;
    assert!(!g.saw(&child, theirs));
    g.say(&child, "by twos").await;
    f.until(&main, waits("by twos")).await;
    let now = within(Command::Force);
    f.client.command(&main, &now).await.unwrap();
    g.own(
        &child,
        |e| matches!(e, Event::Answer { text } if text == "nine, by twos"),
    )
    .await;
    f.own(&main, is_idle).await;
    let told = w.model.last("tool", None);
    assert!(told.contains("nine, by twos"), "{told}");
}

#[tokio::test]
async fn one_that_is_done_goes_on_by_itself() {
    let w = world!(
        Script::new([
            hand_on("Count."),
            says("Counted."),
            says("eight, sorry"),
            says("Noted.")
        ])
        .when(CHILD, [bash("echo 7"), says("seven")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.turn(&main, "split it").await;
    let child = of_task(&w, "Count.").id;
    let e = f.entry(&child).await;
    assert!(e.open && !e.working && e.about.is_empty(), "{e:#?}");

    let o = f.open(&w, &child).await;
    assert!(!o.joined, "it has an engine of its own now");
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.turn(&child, "really?").await;
    assert!(!f.saw(
        &main,
        |h| matches!(&h.event, Event::User { text } if text == "really?")
    ));
    assert!(f.entry(&child).await.about.wrote);

    // The one that handed it off only hears of that when its user says so.
    f.call("session.report", json!({"session": child}))
        .await
        .unwrap();
    f.own(
        &main,
        |e| matches!(e, Event::Answer { text } if text == "Noted."),
    )
    .await;
    let heard = w.model.last("user", None);
    assert!(heard.contains("handed off as `Count.`") && heard.contains("eight, sorry"));
    let why = f.call("session.report", json!({"session": main})).await;
    assert!(why.unwrap_err().contains("No agent handed"));
}

/// Who watched it to the end writes in it: the message goes to its own engine.
#[tokio::test]
async fn a_message_to_one_that_is_done_is_not_lost() {
    let w = world!(
        Script::new([hand_on("Count."), says("Counted."), says("eight, sorry")])
            .when(CHILD, [bash("sleep 0.5"), says("seven")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.until(&main, |h| matches!(h.event, Event::Child { .. }))
        .await;
    let child = of_task(&w, "Count.").id;
    assert!(f.open(&w, &child).await.joined);
    f.own(&main, is_idle).await;
    assert!(f.saw(&child, |h| is_idle(&h.event)));

    f.say(&child, "really?").await;
    f.own(&child, |e| matches!(e, Event::Stopped)).await;
    let late = f.own(&child, |e| matches!(e, Event::Unheard { .. })).await;
    let Event::Unheard { commands } = late else {
        unreachable!()
    };
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.client.command(&child, &commands[0]).await.unwrap();
    f.own(
        &child,
        |e| matches!(e, Event::Answer { text } if text == "eight, sorry"),
    )
    .await;
}

#[tokio::test]
async fn what_nobody_touched_goes_to_the_archive() {
    let w = world!(
        Script::new([
            hand_on("Count one.").and("agent", json!({"task": "Count two."})),
            says("Counted."),
            says("Fine."),
            says("Fine."),
        ])
        .when(
            CHILD,
            [
                bash("sleep 0.5"),
                bash("sleep 0.5"),
                says("seven"),
                says("seven"),
                says("seven")
            ]
        )
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.until(
        &main,
        |h| matches!(&h.event, Event::ToolStart { args, .. } if args == "sleep 0.5"),
    )
    .await;
    let (one, two) = (of_task(&w, "Count one."), of_task(&w, "Count two."));
    let two_call = json!({"session": main, "agent": two.origin.call, "text": "and then?"});
    f.call("session.say", two_call).await.unwrap();
    f.own(&main, is_idle).await;
    let archived = |e: &SessionEntry| e.about.standing == Standing::Archived;
    sleep(Duration::from_millis(200)).await;
    assert!(!archived(&f.entry(&one.id).await), "its result is new");

    f.turn(&main, "good").await;
    f.entry_when(&one.id, |e| e.about.standing == Standing::Archived)
        .await;
    assert!(!archived(&f.entry(&two.id).await), "the user wrote in it");

    // One that is brought back stays, and one that nobody touched goes with its parent.
    f.call("session.archive", json!({"session": one.id, "on": false}))
        .await
        .unwrap();
    f.turn(&main, "good").await;
    sleep(Duration::from_millis(200)).await;
    assert!(!archived(&f.entry(&one.id).await));
    f.client.close(&main).await.unwrap();
    f.call("session.delete", json!({"sessions": [main]}))
        .await
        .unwrap();
    let left = list_sessions(&w.path("home"));
    let left: Vec<_> = left.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(left, ["Count two."]);
}

/// What the command `cheaphand sessions archive` leaves is looked at once the command is done.
#[tokio::test]
async fn an_agent_puts_away_what_it_no_longer_needs() {
    let w = world!(
        Script::new([
            hand_on("Count."),
            bash("echo done"),
            says("Put away."),
            bash("echo done"),
            says("It stays."),
            says("I see.")
        ])
        .when(CHILD, [bash("echo 7"), says("seven")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    let sends = sends_of(&w.path("home"), &main);
    f.say(&main, "split it").await;
    f.until(
        &main,
        |h| matches!(&h.event, Event::ToolEnd { output, .. } if output.starts_with("seven")),
    )
    .await;
    let child = of_task(&w, "Count.").id;
    std::fs::create_dir_all(&sends).unwrap();
    std::fs::write(sends.join("1.away"), &child).unwrap();
    f.own(&main, is_idle).await;
    f.entry_when(&child, |e| e.about.standing == Standing::Archived)
        .await;

    std::fs::write(sends.join("2.away"), &main).unwrap();
    f.turn(&main, "and this one").await;
    assert_eq!(f.entry(&main).await.about.standing, Standing::Open);
    f.turn(&main, "so?").await;
    let heard = w.model.last("user", None);
    assert!(
        heard.contains("wasn't put away: no agent of yours made it"),
        "{heard}"
    );
}

#[tokio::test]
async fn what_is_handed_on_further_down_shows_on_every_level() {
    let mut w = world!(
        Script::new([hand_on("upper"), says("Done.")])
            .when("upper", [hand_on("lower"), says("from above")])
            .when("lower", [bash("make lower"), says("from below")])
    );
    w.set("agent_depth", json!(2));
    w.set("permissions", json!("ask"));
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    let Event::Permission { id, .. } = f.until(&main, |h| asks(&h.event)).await else {
        unreachable!()
    };
    let (upper, lower) = (of_task(&w, "upper"), of_task(&w, "lower"));
    assert_eq!((&upper.origin.from, &lower.origin.from), (&main, &upper.id));
    for s in [&main, &upper.id, &lower.id] {
        assert!(f.entry(s).await.asks, "{s}");
    }
    let mut g = front(&w).await;
    g.open(&w, &upper.id).await;
    let call = lower.origin.call.clone();
    g.until(&upper.id, |h| {
        h.agent.as_ref() == Some(&call) && asks(&h.event)
    })
    .await;
    assert!(g.saw(&upper.id, |h| h.agent.is_none()
        && matches!(&h.event, Event::Child { child, .. } if *child == lower.id)));
    g.client.command(&upper.id, &once(id)).await.unwrap();
    g.own(&upper.id, is_idle).await;
    f.own(&main, is_idle).await;
    assert!(g.saw(&upper.id, |h| matches!(
        &h.event,
        Event::Answer { text } if text == "from above"
    ) && h.agent.is_none()));
}

#[tokio::test]
async fn the_end_of_the_one_above_stops_it_and_it_can_go_on() {
    let w = world!(
        Script::new([hand_on("Count."), says("I was stopped.")])
            .when(CHILD, [bash("echo 7; sleep 20")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.until(&main, |h| matches!(h.event, Event::ToolOutput { .. }))
        .await;
    let child = of_task(&w, "Count.").id;
    f.open(&w, &child).await;
    f.client.close(&main).await.unwrap();
    f.own(&child, is_idle).await;
    f.own(&child, |e| matches!(e, Event::Stopped)).await;
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.turn(&child, "go on").await;
    let last = w.model.asked().last().unwrap().to_string();
    assert!(
        last.contains("sleep 20") && last.contains("go on"),
        "{last}"
    );
    assert_eq!(of_task(&w, "Count.").permissions, Some(Permissions::All));
}

#[tokio::test]
async fn what_the_user_said_to_it_waits_there_when_the_one_above_ends() {
    let w = world!(
        Script::new([hand_on("Count."), says("I was stopped.")])
            .when(CHILD, [bash("echo 7; sleep 20"), says("In blue it is.")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.until(&main, |h| matches!(h.event, Event::ToolOutput { .. }))
        .await;
    let child = of_task(&w, "Count.").id;
    f.open(&w, &child).await;
    f.say(&child, "count in blue").await;
    f.own(
        &child,
        |e| matches!(e, Event::Queue { list, .. } if list.iter().any(|q| q.text == "count in blue")),
    )
    .await;
    // The record says so already, should the server be killed.
    let waits = || of_task(&w, "Count.").owed.waits;
    for _ in 0..300 {
        if !waits().is_empty() {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(waits(), ["count in blue"]);
    f.client.close(&main).await.unwrap();
    f.own(&child, |e| matches!(e, Event::Stopped)).await;
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.turn(&child, "go on").await;
    // The runtime may have come to it while the session closed, and then it isn't said again.
    let heard = w.model.asked().pop().unwrap()["messages"].to_string();
    assert_eq!(heard.matches("count in blue").count(), 1, "{heard}");
    assert!(heard.contains("go on"), "{heard}");
    assert!(waits().is_empty());
}

#[tokio::test]
async fn one_that_never_began_can_be_opened() {
    let w = world!(Script::new([hand_on("Count."), says("Seven.")]));
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.say(&main, "split it").await;
    f.own(&main, |e| matches!(e, Event::Child { .. })).await;
    // It is still being opened.
    let child = of_task(&w, "Count.").id;
    f.open(&w, &child).await;
    f.client.close(&main).await.unwrap();
    f.own(&child, |e| matches!(e, Event::Stopped)).await;
    assert!(!of_task(&w, "Count.").hears.is_empty());
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.turn(&child, "go on").await;
    let heard = w.model.last("user", None);
    assert!(
        heard.contains("Count.\ngo on") && heard.contains("handed off by another session"),
        "{heard}"
    );
}

#[tokio::test]
async fn what_is_forbidden_later_is_so_in_what_was_handed_off() {
    let w = world!(
        Script::new([hand_on("Count."), says("Done.")])
            .when("count again", [bash("touch counted"), says("I tried.")])
            .when(CHILD, [says("Counted.")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.turn(&main, "split it").await;
    let child = of_task(&w, "Count.").id;
    // It goes its own way from here on.
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    f.client.close(&child).await.unwrap();
    f.own(&child, |e| matches!(e, Event::Stopped)).await;
    let forbid = Command::Rule {
        verdict: Verdict::Deny,
        rule: "bash(touch:*)".into(),
        keep: Keep::Session,
        remove: false,
    };
    f.client.command(&main, &forbid).await.unwrap();
    f.own(&main, |e| matches!(e, Event::Rules { .. })).await;
    f.client.close(&main).await.unwrap();
    f.own(&main, |e| matches!(e, Event::Stopped)).await;
    f.open(&w, &child).await;
    f.turn(&child, "count again").await;
    assert!(w.model.last("tool", None).contains("touch"));
    assert!(!w.path("work/counted").exists());
}

/// The same at once in one that is open, until it is lifted there.
#[tokio::test]
async fn what_is_forbidden_now_is_so_in_open_ones_that_were_handed_off() {
    let w = world!(
        Script::new([hand_on("Count."), says("Done."), says("Well.")])
            .when(
                "count again",
                [
                    bash("touch counted"),
                    says("I tried."),
                    bash("touch counted"),
                    says("I did."),
                ]
            )
            .when(CHILD, [says("Counted.")])
    );
    serve(&w);
    let mut f = front(&w).await;
    let main = f.new_session(&w).await;
    f.turn(&main, "split it").await;
    let child = of_task(&w, "Count.").id;
    f.open(&w, &child).await;
    f.own(&child, |e| matches!(e, Event::Ready { .. })).await;
    let rule = |remove| Command::Rule {
        verdict: Verdict::Deny,
        rule: "bash(touch:*)".into(),
        keep: Keep::Session,
        remove,
    };
    let holds = |e: &Event| matches!(e, Event::Rules { list } if !list.is_empty());
    let none = |e: &Event| matches!(e, Event::Rules { list } if list.is_empty());

    f.client.command(&main, &rule(false)).await.unwrap();
    f.own(&child, holds).await;
    f.turn(&child, "count again").await;
    assert!(w.model.last("tool", None).contains("touch"));
    assert!(!w.path("work/counted").exists());

    // It isn't this one's own rule.
    f.client.command(&child, &rule(true)).await.unwrap();
    f.own(
        &child,
        |e| matches!(e, Event::Note { text } if text.contains("handed this one off")),
    )
    .await;
    f.client.command(&main, &rule(true)).await.unwrap();
    f.own(&child, none).await;
    f.turn(&child, "now count").await;
    assert!(w.path("work/counted").exists());

    // After a rewind another session goes on with what the first one handed off.
    f.turn(&main, "well?").await;
    f.client.command(&main, &Command::Points).await.unwrap();
    let e = f.own(&main, |e| matches!(e, Event::Points { .. })).await;
    let Event::Points { list, .. } = e else {
        unreachable!()
    };
    let back = Command::Rewind {
        at: list[1].id.clone(),
        talk: true,
        files: false,
        mine: false,
    };
    f.client.command(&main, &back).await.unwrap();
    let e = f.own(&main, |e| matches!(e, Event::Moved { .. })).await;
    let Event::Moved { to, .. } = e else {
        unreachable!()
    };
    f.open(&w, &to).await;
    f.own(&to, |e| matches!(e, Event::Ready { .. })).await;
    f.client.command(&to, &rule(false)).await.unwrap();
    f.own(&child, holds).await;
}
