//! The intents of sessions over the socket: agents take what is next, and what they need comes to the
//! inbox.

use std::path::Path;
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{
    Command, Decision, Event, Intent, IntentChange, Intents, NewIntent, OpenSession, SessionList,
    Stage, StepState, WhyKind,
};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Say, Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::time::timeout;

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

struct Front {
    client: Client,
    events: Events,
}

async fn front(home: &Path) -> Front {
    for _ in 0..500 {
        if let Ok((client, events)) = connect(home).await {
            return Front { client, events };
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the server doesn't answer");
}

const READY: IntentChange = IntentChange::Ready { under: false };

impl Front {
    async fn intents(&self) -> Intents {
        let t = self.client.call("intents.get", json!({})).await.unwrap();
        serde_json::from_value(t).unwrap()
    }

    async fn add(&self, title: &str, text: &str, parent: &str) -> String {
        let n = NewIntent {
            title: title.into(),
            text: text.into(),
            parent: parent.into(),
            ..NewIntent::default()
        };
        let n = serde_json::to_value(n).unwrap();
        let new = self.client.call("intents.add", n).await.unwrap();
        new["session"].as_str().unwrap().to_owned()
    }

    async fn change(&self, id: &str, c: IntentChange) {
        let c = json!({"session": id, "change": c});
        self.client.call("intents.change", c).await.unwrap();
    }

    /// One that an agent may take.
    async fn ready(&self, title: &str, parent: &str) -> String {
        let id = self.add(title, &format!("{title} works"), parent).await;
        self.change(&id, READY).await;
        id
    }

    async fn call(&self, method: &str, p: Value) -> Result<Value, String> {
        let r = self.client.call(method, p).await;
        r.map_err(|e| e.to_string())
    }

    async fn run(&self, on: bool, at_once: u64) {
        let p = json!({"on": on, "at_once": at_once});
        self.client.call("intents.run", p).await.unwrap();
    }

    async fn list(&self) -> SessionList {
        let all = self.call("session.list", json!({})).await.unwrap();
        serde_json::from_value(all).unwrap()
    }

    async fn open(&self, id: &str) {
        let o = OpenSession {
            resume: id.into(),
            ..OpenSession::default()
        };
        self.client.open(&o).await.unwrap();
    }

    /// Asks again whenever something is said to be different, until it fits.
    async fn until(&mut self, fits: impl Fn(&Intents) -> bool) -> Intents {
        loop {
            let t = self.intents().await;
            if fits(&t) {
                return t;
            }
            loop {
                let got = timeout(Duration::from_secs(30), self.events.recv()).await;
                let Ok(Some((_, h))) = got else {
                    panic!("it never came to that: {t:#?}")
                };
                if h.event == Event::Intents {
                    break;
                }
            }
        }
    }

    async fn event(&mut self, fits: impl Fn(&Event) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((_, h))) = got else {
                panic!("it never came")
            };
            if fits(&h.event) {
                return h.event;
            }
        }
    }

    /// Until the turn of this session is over.
    async fn over(&mut self, session: &str) {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((of, h))) = got else {
                panic!("it never came")
            };
            if of == session && h.agent.is_none() && matches!(h.event, Event::Idle { .. }) {
                return;
            }
        }
    }

    async fn turn(&mut self, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
        self.over(session).await;
    }

    /// Has what was found out in a session made into its intent.
    async fn fill_in(&mut self, session: &str) {
        let c = Command::Run {
            name: "intent".into(),
            args: String::new(),
        };
        self.client.command(session, &c).await.unwrap();
        self.over(session).await;
    }
}

fn done(what: &str) -> Say {
    call("progress", json!({"done": what}))
}

fn is(t: &Intents, id: &str, stage: Stage) -> bool {
    t.get(id).is_some_and(|i| i.stage == stage)
}

fn why(i: &Intent) -> (WhyKind, &str) {
    let w = i.why.as_ref().expect("a reason");
    (w.kind, w.text.as_str())
}

/// The names of the tools in a request.
fn tools(r: &Value) -> Vec<String> {
    let all = r["tools"].as_array().cloned().unwrap_or_default();
    let name = |t: &Value| {
        t["function"]["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    all.iter().map(name).collect()
}

/// The first request of the session that `text` was said in.
fn asked_of(w: &World, text: &str) -> Value {
    let mut all = w.model.asked().into_iter();
    all.find(|r| r["messages"].to_string().contains(text))
        .expect("a request")
}

fn in_work(w: &World) -> OpenSession {
    OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env().into(),
        ..OpenSession::default()
    }
}

#[tokio::test]
async fn an_intent_is_found_out_and_worked_through_in_one_chat() {
    let spec = "Fine.\n\n```intent\nWhat: Customers pay by card\nDone when: The bank is asked\n```";
    let w = world!(
        Script::new([])
            .when("Title: Pay", [
                says("By card or by invoice?"),
                says(spec),
                call("progress", json!({"steps": [{"text": "Look", "state": "done"}, {"text": "Write", "state": "doing"}], "link": "https://github.com/o/r/pull/7"})),
                // As some models write it.
                call("progress", json!({"steps": "[\"Look\", {\"text\": \"Write\", \"state\": \"in_progress\"}]"})),
                call("progress", json!({"steps": [{"text": "Look", "state": "done"}, {"text": "Write", "state": "nearly"}]})),
                call("progress", json!({"later": {"title": "Tidy up", "open": "Which warnings?"}})),
                done("The bank is asked."),
                says("Bye."),
            ])
            .when("Title: Charge", [done("It charges."), says("Bye.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let shop = f.add("Shop", "Money comes in", "").await;
    let pay = f.add("Pay", "", &shop).await;
    let t = f.intents().await;
    assert!(t.intents.iter().all(|i| i.draft));
    assert_eq!((t.run, t.at_once, t.inbox.len()), (false, 1, 0));
    // Each is a session, and none of them runs or has a folder.
    let all = f.list().await.sessions;
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|s| !s.open && s.cwd.is_empty()), "{all:?}");

    f.open(&pay).await;
    f.turn(&pay, "Let's see").await;
    assert!(
        f.intents().await.get(&pay).unwrap().needs_intent(),
        "it finds out first"
    );
    let r = asked_of(&w, "Let's see");
    assert_eq!(tools(&r).last().map(String::as_str), Some("progress"));
    let told = r["messages"].to_string();
    for part in ["it is a draft", "State: draft", "- Shop: Money comes in"] {
        assert!(told.contains(part), "{part}: {told}");
    }
    f.fill_in(&pay).await;
    let t = f.until(|t| !t.get(&pay).unwrap().text.is_empty()).await;
    let i = t.get(&pay).unwrap();
    assert_eq!(
        i.text,
        "What: Customers pay by card\nDone when: The bank is asked"
    );
    assert!(i.draft && i.title == "Pay");

    // Shop is a draft, so nothing under it starts.
    f.run(true, 1).await;
    f.change(&pay, READY).await;
    assert_eq!(f.intents().await.working(), 0);
    let no = f.call("intents.start", json!({"session": pay})).await;
    let no = no.unwrap_err();
    assert!(no.contains("\"Shop\" above it isn't ready"), "{no}");
    let charge = f.ready("Charge", &shop).await;
    f.change(&shop, READY).await;

    let both = |t: &Intents| is(t, &pay, Stage::NeedsYou) && is(t, &charge, Stage::NeedsYou);
    let t = f.until(both).await;
    let i = t.get(&pay).unwrap();
    assert_eq!(why(i), (WhyKind::SaysDone, "The bank is asked."));
    assert_eq!((i.steps.len(), i.steps[1].state), (2, StepState::Doing));
    let later = t.intents.iter().find(|i| i.title == "Tidy up").unwrap();
    assert!(later.needs_intent() && later.from == pay && later.parent == shop);
    let inbox: Vec<_> = t.inbox.iter().map(|w| w.session.as_str()).collect();
    assert_eq!(inbox, [charge.as_str(), &pay]);

    // The agent that found it out went on in the same chat, and heard that it is ready.
    let all = w.model.asked();
    let told = all
        .iter()
        .rfind(|r| r["messages"].to_string().contains("Let's see"));
    let told = told.unwrap()["messages"].to_string();
    assert!(
        told.contains("The intent of this session is ready") && told.contains("State: ready"),
        "{told}"
    );
    let all = f.list().await.sessions;
    let s = all.iter().find(|s| s.id == pay).unwrap();
    assert!(s.cwd.ends_with("spaces/pay"), "{}", s.cwd);
    assert_eq!(
        s.about.attachments[0].target,
        "https://github.com/o/r/pull/7"
    );
    assert_eq!((s.about.parent.as_str(), all.len()), (shop.as_str(), 4));

    f.change(&pay, IntentChange::Agree).await;
    f.change(&charge, IntentChange::Agree).await;
    f.call("session.archive", json!({"session": later.id}))
        .await
        .unwrap();
    let t = f.until(|t| is(t, &shop, Stage::NeedsYou)).await;
    assert_eq!((t.inbox.len(), t.inbox[0].why.kind), (1, WhyKind::AllDone));
    f.client.stop(true).await.unwrap();
}

/// What `cheaphand intents lay` leaves for the server, which isn't there to run in these tests.
fn lay(what: &Value) -> Say {
    let what = what.to_string().replace('\'', "'\\''");
    bash(&format!(
        "mkdir -p $CHEAPHAND_SENDS && echo '{what}' > $CHEAPHAND_SENDS/1.tree"
    ))
}

#[tokio::test]
async fn a_session_lays_out_a_goal_under_itself_and_takes_it_back() {
    let goal = json!([
        {"title": "Pay", "by_yourself": true, "open": "Which bank?", "under": [{"title": "Look at two", "intent": "A table of both"}]},
        {"title": "Imprint", "by_yourself": true, "intent": "There is a page"},
    ]);
    let w = world!(
        Script::new([
            says("We need cards."),
            lay(&goal),
            says("It is there."),
            // One more where it only hears afterwards what came of it.
            says("I see."),
            says("Good."),
        ])
        .when("Title: Pay", [says("Which one?")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let s = f.client.open(&in_work(&w)).await.unwrap().session;
    f.turn(&s, "What do we need?").await;
    f.turn(&s, "Make a tree of it").await;
    let t = f.until(|t| t.intents.len() == 4).await;
    let of = |title: &str| t.intents.iter().find(|i| i.title == title).unwrap().clone();
    let (pay, look, page) = (of("Pay"), of("Look at two"), of("Imprint"));
    assert!(t.get(&s).unwrap().plain);
    assert_eq!((&pay.parent, &look.parent, &page.parent), (&s, &pay.id, &s));
    assert!(pay.needs_intent() && !look.needs_intent() && page.draft);
    assert_eq!(f.list().await.sessions.iter().filter(|s| s.open).count(), 1);

    // A chat below reads what was said above, and works where nobody else does.
    f.open(&pay.id).await;
    f.turn(&pay.id, "Which banks are there?").await;
    let told = asked_of(&w, "Which banks are there?")["messages"].to_string();
    let above = w.path(&format!("home/sessions/{}/above.md", pay.id));
    assert!(told.contains(&above.display().to_string()), "{told}");
    assert!(
        std::fs::read_to_string(above)
            .unwrap()
            .contains("We need cards.")
    );
    let work = w.path("work").display().to_string();
    assert!(told.contains(&format!("works in {work}.")), "{told}");

    // The one above hears once of what was agreed below.
    let text = IntentChange::Text {
        text: "Both pages are there".into(),
    };
    f.change(&page.id, text).await;
    f.turn(&s, "Anything new?").await;
    let told = w.model.asked().last().unwrap()["messages"].to_string();
    assert_eq!(told.matches("Both pages are there").count(), 1, "{told}");
    assert!(
        told.contains("What stands under this session is different"),
        "{told}"
    );
    // It also heard what came of its own, with their ids.
    assert!(
        told.contains("What stands under this session now") && told.contains(&pay.id[..8]),
        "{told}"
    );

    let said = f.call("intents.undo", json!({"session": s})).await.unwrap();
    assert_eq!(
        said["said"],
        "Took back 1 draft. 2 stay, since you had to do with them."
    );
    assert!(f.intents().await.get(&look.id).is_none());
    assert_eq!(f.list().await.sessions.len(), 3);
    let no = f.call("intents.undo", json!({"session": s})).await;
    assert!(no.unwrap_err().contains("Nothing was laid out"));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_tree_is_made_with_the_user_one_step_after_the_other() {
    let level = json!([{"title": "Pay", "open": "Which bank?"}, {"title": "Imprint", "open": "Whose name?"}]);
    let goal = json!({"id": "this", "intent": "What: A shop\nDone when: It sells"});
    let w = world!(
        // The last that was said decides, however often it hears something between.
        Script::new([])
            .when("Work on the intent", [says("I built it.")])
            .when("Those two", [lay(&level), says("Pay comes next.")])
            .when("that is the goal", [lay(&goal), says("The goal is there.")])
            .when("Lay out the shop", [lay(&level), says("First the goal.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let s = f.client.open(&in_work(&w)).await.unwrap().session;
    let heard = || w.model.asked().last().unwrap()["messages"].to_string();
    f.turn(&s, "Lay out the shop").await;
    f.turn(&s, "Anything else?").await;
    let told = heard();
    assert!(
        told.contains("The goal of this session isn't written down yet"),
        "{told}"
    );
    assert_eq!(f.intents().await.intents.len(), 1);

    // The goal is the intent of the session, and what its agent hears of it.
    f.turn(&s, "Yes, that is the goal").await;
    let t = f.until(|t| t.of(&s).is_some()).await;
    let i = t.of(&s).unwrap();
    assert!(i.draft && i.text.contains("It sells") && !i.laid);
    let file = w.path(&format!("home/sessions/{s}/intent.md"));
    f.turn(&s, "Those two").await;
    // On a slow machine it hears only with the next message what came of what it did.
    f.turn(&s, "And now?").await;
    let told = heard();
    assert!(
        told.contains("The goal of this session is written down."),
        "{told}"
    );
    assert_eq!(
        told.matches("It is still a draft").count(),
        1,
        "{}",
        told.replace("\\n", "\n")
    );
    let t = f.until(|t| t.intents.len() == 3).await;
    let next = t.get(t.to_settle()[0]).unwrap();
    assert_eq!(next.title, "Pay");
    assert!(told.contains("Pay (draft, next to settle)"), "{told}");

    // Without anything under it, it is done here, where the agent has no way to say that it is.
    f.call("intents.undo", json!({"session": s})).await.unwrap();
    f.change(&s, READY).await;
    f.call("intents.start", json!({"session": s}))
        .await
        .unwrap();
    let t = f.until(|t| is(t, &s, Stage::NeedsYou)).await;
    let why = t.of(&s).unwrap().why.clone().unwrap();
    assert_eq!(
        (why.kind, why.text.as_str()),
        (WhyKind::SaysDone, "I built it.")
    );
    assert!(file.exists());
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn one_that_is_laid_out_may_have_instructions_of_its_own() {
    let all = json!([
        {"title": "Pay", "by_yourself": true, "open": "Which bank?", "prompt": "Ask the bank first.",
         "under": [{"title": "Look at two", "open": "Which?"}]},
        {"title": "Judge", "by_yourself": true, "open": "Is it any good?", "prompt": "You are a judge.", "prompt_alone": true},
    ]);
    let other = json!({"id": "Pay", "prompt": "Never ask.", "agreed": true});
    let w = world!(
        Script::new([lay(&all), says("There."), says("I see."),])
            .when(
                "Tell it otherwise",
                [lay(&other), says("Oh."), says("Oh."), says("Oh.")]
            )
            .when(
                "Title: Pay",
                [says("Which one?"), says("Fine."), says("Good.")]
            )
            .when("Title: Look at two", [says("Hm.")])
            .when("Title: Judge", [says("No.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let s = f.client.open(&in_work(&w)).await.unwrap().session;
    f.turn(&s, "Lay it out by yourself").await;
    let t = f.until(|t| t.intents.len() == 4).await;
    let of = |title: &str| {
        let i = t.intents.iter().find(|i| i.title == title);
        i.unwrap().id.clone()
    };
    let (pay, look, judge) = (of("Pay"), of("Look at two"), of("Judge"));
    let system = |said: &str| {
        let r = asked_of(&w, said);
        r["messages"][0]["content"].to_string()
    };
    f.open(&pay).await;
    f.turn(&pay, "Go to the bank").await;
    let told = system("Go to the bank");
    assert!(
        told.contains("Ask the bank first.") && told.contains("not the user's"),
        "{told}"
    );
    let whole = told.len();
    // Nothing of it goes on to those under it.
    f.open(&look).await;
    f.turn(&look, "Look at both").await;
    assert!(
        !asked_of(&w, "Look at both")
            .to_string()
            .contains("Ask the bank first.")
    );
    f.open(&judge).await;
    f.turn(&judge, "Is it good?").await;
    let told = system("Is it good?");
    assert!(
        told.starts_with("\"Instructions for this session") && told.contains("You are a judge."),
        "{told}"
    );
    assert!(told.len() < whole, "{told}");

    // The user's own hand counts, from the next message on, and no agent writes over it.
    let mine = json!({"do": "prompt", "text": "Ask me first."});
    f.call("about.change", json!({"session": pay, "change": mine}))
        .await
        .unwrap();
    f.turn(&pay, "And now?").await;
    let r = asked_of(&w, "And now?")["messages"].to_string();
    assert_eq!(r.matches("Ask me first.").count(), 1, "{r}");
    assert!(
        r.contains("The user's instructions for this session alone"),
        "{r}"
    );
    f.turn(&s, "Tell it otherwise").await;
    f.turn(&s, "What came of it?").await;
    let told = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(
        told.contains("The user has changed the instructions of"),
        "{told}"
    );
    let none = json!({"do": "prompt", "text": ""});
    f.call("about.change", json!({"session": pay, "change": none}))
        .await
        .unwrap();
    f.turn(&pay, "At last").await;
    let r = asked_of(&w, "At last")["messages"].to_string();
    assert!(r.contains("don't hold any more"), "{r}");
    let list = f.list().await;
    let about = &list.sessions.iter().find(|x| x.id == pay).unwrap().about;
    assert!(about.prompt.theirs && about.prompt.text.is_empty());

    // What stays when the rest is taken back keeps what it was given.
    f.call("intents.undo", json!({"session": s})).await.ok();
    let list = f.list().await;
    let of = |id: &str| {
        list.sessions
            .iter()
            .find(|x| x.id == id)
            .unwrap()
            .about
            .prompt
            .text
            .clone()
    };
    assert_eq!(
        (of(&judge).as_str(), of(&pay).as_str()),
        ("You are a judge.", "")
    );

    // Its command has it done itself, by the name that it left it by, and hears of its own.
    let sends = w.path(&format!("home/sessions/{s}/sends"));
    std::fs::create_dir_all(&sends).unwrap();
    std::fs::write(sends.join("1.tree"), r#"{"title": "No", "open": "x"}"#).unwrap();
    std::fs::write(
        sends.join("2.tree"),
        r#"{"title": "Ship", "open": "x", "by_yourself": true}"#,
    )
    .unwrap();
    let laid = |name: &str| json!({"session": s, "name": name});
    let no = f.call("intents.laid", laid("1.tree")).await.unwrap_err();
    assert!(no.contains("isn't written down yet"), "{no}");
    let yes = f.call("intents.laid", laid("2.tree")).await.unwrap();
    assert!(
        yes["told"].as_str().unwrap().contains(" Ship (draft"),
        "{yes}"
    );
    let none = f.call("intents.laid", laid("2.tree")).await.unwrap();
    assert_eq!(none["told"], "");
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn what_the_user_had_to_do_with_stays_when_the_rest_is_taken_back() {
    let goal = json!([
        {"title": "A", "by_yourself": true, "intent": "a"},
        {"title": "B", "by_yourself": true, "intent": "b"},
        {"title": "C", "by_yourself": true, "intent": "c"},
        {"title": "D", "by_yourself": true, "intent": "d"}
    ]);
    let again = |id: &str| json!({"id": id, "intent": "else"});
    let w = world!(
        Script::new([lay(&goal), says("There."), lay(&again("zz")), says("Oh.")])
            .when("Title: B", [says("Hm.")])
            .when("Something else", [says("Yes?")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let s = f.client.open(&in_work(&w)).await.unwrap().session;
    f.turn(&s, "Make a tree").await;
    let t = f.until(|t| t.intents.len() == 5).await;
    let of = |title: &str| {
        let i = t.intents.iter().find(|i| i.title == title);
        i.unwrap().id.clone()
    };
    let (b, c, d) = (of("B"), of("C"), of("D"));
    // A tag, and a session of its own under one, are something too.
    let tag = json!({"do": "tag", "tag": "soon", "on": true});
    f.call("about.change", json!({"session": c, "change": tag}))
        .await
        .unwrap();
    let other = f.client.open(&in_work(&w)).await.unwrap().session;
    f.turn(&other, "Something else").await;
    let under = json!({"do": "move", "parent": d});
    f.call("about.change", json!({"session": other, "change": under}))
        .await
        .unwrap();
    f.open(&b).await;
    f.turn(&b, "Is that all?").await;
    // What can't be done is told to the agent, and nothing of it is.
    f.turn(&s, "Change it").await;
    let told = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(
        told.contains("Nothing was laid out.") && told.contains("zz isn't one of those"),
        "{told}"
    );
    let said = f.call("intents.undo", json!({"session": s})).await.unwrap();
    assert_eq!(
        said["said"],
        "Took back 1 draft. 3 stay, since you had to do with them."
    );
    assert!(f.intents().await.get(&b).is_some());
    f.client.stop(true).await.unwrap();
}

fn needing(t: &Intents) -> usize {
    t.intents
        .iter()
        .filter(|i| i.stage == Stage::NeedsYou)
        .count()
}

#[tokio::test]
async fn two_are_at_work_at_once_and_a_question_is_answered_from_the_inbox() {
    let q = json!({"question": "Which bank?", "choices": [{"label": "A"}, {"label": "B"}]});
    let mut w = world!(
        Script::new([])
            .when(
                "Title: One",
                [call("ask", q), done("With bank B."), says("Bye.")]
            )
            .when(
                "Title: Two",
                [
                    bash("curl -s http://127.0.0.1:1; true"),
                    done("Two."),
                    says("Bye.")
                ]
            )
    );
    w.set("permissions", json!("ask"));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let (one, two) = (f.ready("One", "").await, f.ready("Two", "").await);
    f.run(true, 2).await;
    let t = f.until(|t| needing(t) == 2 && t.inbox.len() == 2).await;
    let asks = |id: &str| t.inbox.iter().find(|w| w.session == id).unwrap().clone();
    let (q, p) = (asks(&one), asks(&two));
    assert_eq!(
        (q.why.kind, q.title.as_str(), q.why.choices.len()),
        (WhyKind::Question, "Which bank?", 2)
    );
    assert_eq!((p.why.kind, p.chat.as_str()), (WhyKind::Permission, "Two"));
    // One who looks at the session sees the question there.
    f.call("session.look", json!({"session": q.session, "on": true}))
        .await
        .unwrap();
    assert_eq!(f.intents().await.inbox.len(), 1);
    f.call("session.look", json!({"session": q.session, "on": false}))
        .await
        .unwrap();
    assert_eq!(f.intents().await.inbox.len(), 2);
    // Nobody sees it any more who left without a word on that.
    f.call("session.look", json!({"session": q.session, "on": true}))
        .await
        .unwrap();
    f.call("session.leave", json!({"session": q.session}))
        .await
        .unwrap();
    assert_eq!(f.intents().await.inbox.len(), 2);

    let c = Command::reply(q.why.id, "B");
    f.client.command(&q.session, &c).await.unwrap();
    let c = Command::Answer {
        id: p.why.id,
        decision: Decision::Once,
        feedback: String::new(),
        rule: String::new(),
        keep: Default::default(),
    };
    f.client.command(&p.session, &c).await.unwrap();
    let says_done = |t: &Intents| t.inbox.iter().all(|w| w.why.kind == WhyKind::SaysDone);
    let t = f.until(|t| needing(t) == 2 && says_done(t)).await;
    assert_eq!(
        why(t.get(&one).unwrap()),
        (WhyKind::SaysDone, "With bank B.")
    );
    f.client.stop(true).await.unwrap();
}

/// Those that Run has begun share what may be used, and what isn't begun by then waits.
#[tokio::test]
async fn the_agents_stop_once_the_credits_are_used_up() {
    let step = || bash("echo hi").costs(1000);
    let mut w = world!(
        Script::new([])
            .when(
                "Title: First",
                [step(), done("It works.").costs(1000), says("Bye.")]
            )
            .when(
                "Title: Second",
                [
                    step(),
                    says("That is half of it."),
                    done("Now it works."),
                    says("Bye.")
                ]
            )
            .when("Title: Third", [step(), done("This too."), says("Bye.")])
    );
    w.set("most_credits", json!(3));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let first = f.ready("First", "").await;
    let second = f.ready("Second", "").await;
    let third = f.ready("Third", "").await;
    f.run(true, 1).await;
    let t = f.until(|t| !t.run && is(t, &second, Stage::NeedsYou)).await;
    assert!(t.paused.contains("credits"), "{}", t.paused);
    assert_eq!(
        why(t.get(&first).unwrap()),
        (WhyKind::SaysDone, "It works.")
    );
    let (kind, text) = why(t.get(&second).unwrap());
    assert!(
        kind == WhyKind::Stopped && text.contains("credits"),
        "{text}"
    );
    assert!(is(&t, &third, Stage::Open));
    let last = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(last.contains("Title: Second") && last.contains("credits for this are used up"));

    // Run gives them as many again.
    f.run(true, 1).await;
    let t = f.until(|t| is(t, &third, Stage::NeedsYou)).await;
    assert_eq!(
        why(t.get(&second).unwrap()),
        (WhyKind::SaysDone, "Now it works.")
    );
    assert_eq!(
        why(t.get(&third).unwrap()),
        (WhyKind::SaysDone, "This too.")
    );
    assert!(t.run && t.paused.is_empty());
}

#[tokio::test]
async fn one_that_isnt_done_goes_on_and_is_there_after_a_restart() {
    let w = world!(Script::new([]).when(
        "Title: Job",
        [
            done("First."),
            says("Bye."),
            done("Second."),
            says("Bye."),
            says("Hm."),
            says("I can't."),
            bash("sleep 60"),
            // The server that ends may still hear it.
            done("Third."),
            done("Third."),
            says("Bye."),
        ]
    ));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let job = f.ready("Job", "").await;
    f.call("intents.start", json!({"session": job}))
        .await
        .unwrap();
    f.until(|t| is(t, &job, Stage::NeedsYou)).await;
    f.change(
        &job,
        IntentChange::NotYet {
            text: "The end is missing".into(),
        },
    )
    .await;
    let second = |t: &Intents| {
        t.get(&job)
            .unwrap()
            .why
            .as_ref()
            .is_some_and(|w| w.text == "Second.")
    };
    f.until(second).await;
    assert!(
        w.model.asked()[2]["messages"]
            .to_string()
            .contains("The end is missing")
    );

    // It hears of what changed, is asked once why it stopped, and then its user is.
    f.change(
        &job,
        IntentChange::Text {
            text: "Nobody waits".into(),
        },
    )
    .await;
    f.change(
        &job,
        IntentChange::NotYet {
            text: String::new(),
        },
    )
    .await;
    let t = f
        .until(|t| {
            t.get(&job)
                .unwrap()
                .why
                .as_ref()
                .is_some_and(|w| w.kind == WhyKind::Stopped)
        })
        .await;
    assert_eq!(why(t.get(&job).unwrap()).1, "I can't.");
    let said = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(
        said.contains("Nobody waits") && said.contains("didn't say that it is done"),
        "{said}"
    );
    assert_eq!(t.inbox.len(), 1);

    // A server that ends takes nothing along.
    f.call("intents.start", json!({"session": job}))
        .await
        .unwrap();
    f.run(true, 1).await;
    f.until(|t| is(t, &job, Stage::Working)).await;
    while w.model.asked().len() < 7 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.client.stop(true).await.unwrap();
    while f.events.recv().await.is_some() {}
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let t = f.until(|t| is(t, &job, Stage::NeedsYou)).await;
    let i = t.get(&job).unwrap();
    assert_eq!(why(i), (WhyKind::SaysDone, "Third."));
    assert!(tools(w.model.asked().last().unwrap()).contains(&"progress".to_owned()));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn stopping_and_failing_leave_it_to_the_user() {
    let w = world!(
        Script::new([])
            .when(
                "Title: Slow",
                [bash("sleep 60"), done("Slow."), says("Bye.")]
            )
            .when(
                "Title: Dear",
                [Say::fails(402, "Nothing left"), done("Dear."), says("Bye.")]
            )
            .when("Title: Next", [done("Next."), says("Bye.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let slow = f.ready("Slow", "").await;
    f.run(true, 1).await;
    f.until(|t| is(t, &slow, Stage::Working)).await;
    while w.model.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.call("intents.stop", json!({"session": slow}))
        .await
        .unwrap();
    let t = f.intents().await;
    assert_eq!(
        (why(t.get(&slow).unwrap()).0, t.inbox.len()),
        (WhyKind::Stopped, 0)
    );
    f.call("session.archive", json!({"session": slow, "force": true}))
        .await
        .unwrap();

    // What all would meet with pauses them all.
    let (dear, next) = (f.ready("Dear", "").await, f.ready("Next", "").await);
    let t = f.until(|t| is(t, &dear, Stage::NeedsYou)).await;
    assert_eq!(why(t.get(&dear).unwrap()).0, WhyKind::Failed);
    assert!(!t.run && !t.paused.is_empty(), "{t:#?}");
    assert!(is(&t, &next, Stage::Open));
    f.run(true, 1).await;
    let t = f
        .until(|t| is(t, &dear, Stage::NeedsYou) && is(t, &next, Stage::NeedsYou))
        .await;
    assert_eq!(
        (why(t.get(&dear).unwrap()).1, t.paused.as_str()),
        ("Dear.", "")
    );

    // It goes with its session.
    f.call("session.delete", json!({"sessions": [dear], "force": true}))
        .await
        .unwrap();
    f.until(|t| t.get(&dear).is_none() && t.get(&slow).is_some_and(|i| i.archived))
        .await;
    f.client.stop(true).await.unwrap();
}

/// Has a command go on in the background until the file `end` is there, and then says something.
fn left_running() -> Say {
    let wait = "while ! test -e end; do sleep 0.05; done; echo > ended";
    call("bash", json!({"command": wait, "background": true}))
}

#[tokio::test]
async fn what_runs_in_the_background_has_no_stopped_agent_go_on() {
    let w = world!(
        Script::new([])
            .when(
                "Title: Watched",
                [left_running(), bash("sleep 60"), says("I went on.")]
            )
            .when("Title: Alone", [left_running(), bash("sleep 60")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let watched = f.ready("Watched", "").await;
    f.run(true, 2).await;
    f.until(|t| is(t, &watched, Stage::Working)).await;
    f.open(&watched).await;
    let sleeps = |e: &Event| matches!(e, Event::ToolStart { args, .. } if args == "sleep 60");
    f.event(sleeps).await;
    f.call("intents.stop", json!({"session": watched}))
        .await
        .unwrap();
    f.over(&watched).await;
    let home = w.path("home");
    let cwd = |id: &str| cheaphand_core::load_session(&home, id).unwrap().cwd;
    let asked = w.model.asked().len();
    std::fs::write(cwd(&watched).join("end"), "").unwrap();
    f.event(|e| matches!(e, Event::Tasks { list } if list.is_empty()))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(w.model.asked().len(), asked, "nobody asked for more");
    let t = f.intents().await;
    let stopped = (WhyKind::Stopped, "You stopped it.");
    assert_eq!(why(t.get(&watched).unwrap()), stopped);

    // Where nobody looks on, the command ends with it.
    let alone = f.ready("Alone", "").await;
    f.until(|t| is(t, &alone, Stage::Working)).await;
    while !w.model.asked().iter().any(|r| {
        let said = r["messages"].to_string();
        said.contains("Title: Alone") && said.contains("in the background")
    }) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.call("intents.stop", json!({"session": alone}))
        .await
        .unwrap();
    let open = |l: &SessionList| l.sessions.iter().any(|s| s.id == alone && s.open);
    for _ in 0..500 {
        if !open(&f.list().await) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!open(&f.list().await), "it stays open for the command");
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn what_is_put_away_at_work_is_stopped() {
    let w = world!(
        Script::new([bash("sleep 60"), says("I went on.")])
            .when("Title: Job", [bash("sleep 60"), says("I went on.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let job = f.ready("Job", "").await;
    f.run(true, 1).await;
    f.until(|t| is(t, &job, Stage::Working)).await;
    f.open(&job).await;
    let sleeps = |e: &Event| matches!(e, Event::ToolStart { args, .. } if args == "sleep 60");
    f.event(sleeps).await;
    let chat = f.client.open(&in_work(&w)).await.unwrap().session;
    let go = Command::Prompt {
        text: "go".into(),
        queue: false,
    };
    f.client.command(&chat, &go).await.unwrap();
    f.event(sleeps).await;
    for id in [&job, &chat] {
        let away = |force: bool| json!({"session": id, "force": force});
        let a = f.call("session.archive", away(false)).await.unwrap();
        assert_eq!(a["busy"].as_array().unwrap().len(), 1);
        f.call("session.archive", away(true)).await.unwrap();
        f.over(id).await;
    }
    let t = f.intents().await;
    assert_eq!((t.working(), w.model.asked().len()), (0, 2));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_damaged_file_is_said_and_kept() {
    let w = world!(Script::new([]));
    w.write("home/todo.json", "{\"todo\": {\"items\": [");
    serve(&w);
    let f = front(&w.path("home")).await;
    let why = f.call("intents.get", json!({})).await.unwrap_err();
    assert!(why.contains("todo.json.damaged"), "{why}");
    assert!(f.call("intents.run", json!({"on": true})).await.is_err());
    assert_eq!(w.read("home/todo.json.damaged"), "{\"todo\": {\"items\": [");
    f.add("New", "", "").await;
    assert_eq!(f.intents().await.intents.len(), 1);
    assert!(w.read("home/todo.json.damaged").ends_with('['));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn one_that_cant_be_taken_leaves_no_session() {
    let w = world!(Script::new([]));
    serve(&w);
    let f = front(&w.path("home")).await;
    let long = "x".repeat(1 << 20);
    let why = f.call("intents.add", json!({"title": "a", "text": long}));
    assert!(why.await.unwrap_err().contains("too long"));
    assert!(f.list().await.sessions.is_empty());
    let id = f.add(&format!("two\nlines {long}"), "It works", "").await;
    let of = |t: &Intents| t.intents.iter().find(|i| i.id == id).unwrap().title.clone();
    let title = of(&f.intents().await);
    assert!(title.starts_with("two lines x") && title.len() == 200);
    assert_eq!(f.list().await.sessions[0].title, title);
    let text = format!("other\n{long}");
    f.change(&id, IntentChange::Title { text }).await;
    assert_eq!(f.list().await.sessions[0].title, of(&f.intents().await));
}

/// Its user made it with nothing in it, and wrote it by hand.
#[tokio::test]
async fn one_that_is_written_by_hand_is_called_by_what_it_says() {
    let w = world!(Script::new([]));
    serve(&w);
    let f = front(&w.path("home")).await;
    let write = |text: &str| IntentChange::Text { text: text.into() };
    let one = f.add("", "", "").await;
    let text = "Why: it is slow\nWhat: Make the parser faster.\nDone when: it is";
    f.change(&one, write(text)).await;
    let two = f.add("", "", "").await;
    f.change(&two, write("the docs say how")).await;
    // It has a name from then on.
    f.change(&two, write("the docs say why")).await;
    let list = f.list().await.sessions;
    let title = |id: &str| list.iter().find(|s| s.id == id).unwrap().title.clone();
    assert_eq!(title(&one), "Make the parser faster");
    assert_eq!(title(&two), "the docs say how");
    let all = f.intents().await;
    assert_eq!(all.get(&one).unwrap().title, title(&one));
}

#[tokio::test]
async fn one_that_cant_be_kept_leaves_no_session() {
    let w = world!(Script::new([]));
    // It can be begun again there once the folder is back.
    let at = w.path("home/intents.json");
    std::os::unix::fs::symlink(w.path("home/disk/i.json"), at).unwrap();
    serve(&w);
    let f = front(&w.path("home")).await;
    let why = f.call("intents.add", json!({"title": "a", "text": "b"}));
    assert!(why.await.unwrap_err().contains("can't be saved"));
    assert!(f.list().await.sessions.is_empty() && f.intents().await.intents.is_empty());
    std::fs::create_dir(w.path("home/disk")).unwrap();
    let id = f.add("a", "b", "").await;
    assert_eq!(f.intents().await.intents[0].id, id);
}

#[tokio::test]
async fn other_sessions_are_told_nothing_of_it() {
    let w = world!(Script::new([says("a"), says("b"), says("c")]));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let o = || OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env().into(),
        ..OpenSession::default()
    };
    let s = f.client.open(&o()).await.unwrap().session;
    f.turn(&s, "hello").await;
    f.client
        .call("session.close", json!({"session": s}))
        .await
        .unwrap();
    f.add("Shop", "It sells", "").await;
    let s = f.client.open(&o()).await.unwrap().session;
    f.turn(&s, "hello").await;
    let all = w.model.asked();
    // Each has a file named for it and the time in its message, and is the same otherwise.
    let of = |r: &Value| {
        let text = json!([r["tools"], r["messages"]]).to_string();
        let (head, rest) = text.split_once("/sessions/").unwrap();
        let (told, time) = rest[36..].split_once("<current_datetime>").unwrap();
        let (_, said) = time.split_once('<').unwrap();
        [head, told, said].map(str::to_owned)
    };
    assert_eq!(of(&all[0]), of(&all[all.len() - 1]));
    assert!(!all[0].to_string().contains("propose"));
    f.client.stop(true).await.unwrap();
}

/// What `cheaphand review` leaves for the server, which isn't there to run in these tests.
fn send(title: &str) -> Say {
    bash(&format!(
        "mkdir -p $CHEAPHAND_SENDS && echo '{{\"root\": \"'$PWD'\", \"branch\": \"b\", \"base\": \"main\", \"title\": \"{title}\", \"files\": 1, \"add\": 1, \"del\": 0}}' > $CHEAPHAND_SENDS/1.json"
    ))
}

#[tokio::test]
async fn reviews_and_what_agents_came_to_are_in_the_inbox() {
    let w = world!(
        Script::new([says("Whole.")])
            .when("NOT MET", [says("MET: all there")])
            .when(
                "Title: Part",
                [
                    send("The part"),
                    done("Look at it."),
                    says("Bye."),
                    says("Because.")
                ]
            )
            .when("send it", [send("The rest"), says("Sent.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let part = f.ready("Part", "").await;
    f.run(true, 1).await;
    let t = f
        .until(|t| is(t, &part, Stage::NeedsYou) && t.inbox.iter().any(|w| w.review.is_some()))
        .await;
    // One entry for both.
    let [one] = t.inbox.as_slice() else {
        panic!("{:#?}", t.inbox)
    };
    assert_eq!(
        (one.session.as_str(), one.why.kind, one.title.as_str()),
        (part.as_str(), WhyKind::Review, "The part")
    );

    // Its user asks something by hand, and it is still done as the agent said.
    f.open(&part).await;
    f.turn(&part, "Why so?").await;
    let t = f.until(|t| is(t, &part, Stage::NeedsYou)).await;
    assert_eq!(
        why(t.get(&part).unwrap()),
        (WhyKind::SaysDone, "Look at it.")
    );
    f.change(&part, IntentChange::Agree).await;
    assert!(f.intents().await.inbox.is_empty());

    // Sessions outside the tree have theirs there as well.
    let o = in_work(&w);
    let s = f.client.open(&o).await.unwrap().session;
    f.turn(&s, "send it").await;
    let t = f.until(|t| t.inbox.len() == 1).await;
    let id = t.inbox[0].review.as_ref().unwrap().id;
    let c = json!({"session": s, "change": {"do": "dealt", "id": id}});
    f.call("about.change", c).await.unwrap();
    f.until(|t| t.inbox.is_empty()).await;

    let s = f.client.open(&o).await.unwrap().session;
    let c = Command::Goal {
        text: "make it whole".into(),
    };
    f.client.command(&s, &c).await.unwrap();
    let t = f.until(|t| t.inbox.len() == 1).await;
    assert_eq!(
        (t.inbox[0].session.as_str(), t.inbox[0].why.kind),
        (s.as_str(), WhyKind::SaysDone)
    );
    f.call("session.look", json!({"session": s, "on": true}))
        .await
        .unwrap();
    f.until(|t| t.inbox.is_empty()).await;
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_sub_agent_has_nothing_to_say_of_the_intent() {
    let w = world!(Script::new([]).when("Paint it", [says("Painted.")]).when(
        "Title: Fence",
        [
            call("agent", json!({"task": "Paint it"})),
            done("Done."),
            says("Bye.")
        ]
    ));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let fence = f.ready("Fence", "").await;
    f.run(true, 1).await;
    f.until(|t| is(t, &fence, Stage::NeedsYou)).await;
    let sub = asked_of(&w, "You are a sub-agent");
    assert!(!tools(&sub).contains(&"progress".to_owned()));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn one_is_begun_by_hand_changed_taken_back_and_rewound() {
    let w = world!(Script::new([]).when(
        "Title: Roof",
        [
            says("Slate or tiles?"),
            bash("sleep 60"),
            done("It is on."),
            says("Bye."),
            says("Back."),
        ]
    ));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let roof = f.ready("Roof", "").await;
    f.open(&roof).await;
    let s = roof.clone();
    // What its user writes themselves is no reason to ask why the agent stopped.
    f.turn(&s, "What do you need?").await;
    // It is still ready, for when its turn comes.
    f.until(|t| is(t, &roof, Stage::Open)).await;
    assert_eq!(w.model.asked().len(), 1);

    let go = Command::Prompt {
        text: "Slate".into(),
        queue: false,
    };
    f.client.command(&s, &go).await.unwrap();
    f.event(|e| matches!(e, Event::ToolStart { .. })).await;
    assert!(is(&f.intents().await, &roof, Stage::Working));
    f.change(&roof, IntentChange::Draft).await;
    f.event(|e| matches!(e, Event::Idle { aborted: true }))
        .await;
    let t = f.intents().await;
    let i = t.get(&roof).unwrap();
    assert!(i.draft && i.stage == Stage::Open && t.inbox.is_empty());

    f.change(&roof, IntentChange::Ready { under: false }).await;
    f.call("intents.start", json!({"session": roof}))
        .await
        .unwrap();
    f.until(|t| is(t, &roof, Stage::NeedsYou)).await;

    // After a rewind another session goes on with it.
    f.client.command(&s, &Command::Points).await.unwrap();
    let points = f.event(|e| matches!(e, Event::Points { .. })).await;
    let Event::Points { list, .. } = points else {
        unreachable!()
    };
    let c = Command::Rewind {
        at: list[0].id.clone(),
        talk: true,
        files: false,
        mine: false,
    };
    f.client.command(&s, &c).await.unwrap();
    let Event::Moved { to, .. } = f.event(|e| matches!(e, Event::Moved { .. })).await else {
        unreachable!()
    };
    let o = OpenSession {
        resume: to.clone(),
        ..OpenSession::default()
    };
    f.client.open(&o).await.unwrap();
    let t = f.intents().await;
    assert!(t.of(&to).is_some_and(|i| i.title == "Roof") && t.get(&roof).is_none());
    f.turn(&to, "Again").await;
    let last = w.model.asked().pop().unwrap();
    assert!(tools(&last).contains(&"progress".to_owned()));
    assert!(last["messages"].to_string().contains("Title: Roof"));
    f.client.stop(true).await.unwrap();
}
