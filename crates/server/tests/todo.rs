//! The todo tree over the socket: agents take what is next, and what they need comes to the inbox.

use std::path::Path;
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{
    Command, Decision, Event, Item, ItemChange, NewItem, OpenSession, Proposal, Proposed,
    SessionList, Stage, StepState, Todo, WhyKind,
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

impl Front {
    async fn todo(&self) -> Todo {
        let t = self.client.call("todo.get", json!({})).await.unwrap();
        serde_json::from_value(t).unwrap()
    }

    async fn add(&self, title: &str, outcome: &str, parent: u64) -> u64 {
        let n = NewItem {
            title: title.into(),
            outcome: outcome.into(),
            parent,
            ..NewItem::default()
        };
        let n = serde_json::to_value(n).unwrap();
        let new = self.client.call("todo.add", n).await.unwrap();
        new["id"].as_u64().unwrap()
    }

    async fn change(&self, id: u64, c: ItemChange) {
        let c = json!({"id": id, "change": c});
        self.client.call("todo.change", c).await.unwrap();
    }

    /// An item that an agent may take.
    async fn ready(&self, title: &str, parent: u64) -> u64 {
        let id = self.add(title, &format!("{title} works"), parent).await;
        self.change(id, ItemChange::Ready { under: false }).await;
        id
    }

    async fn call(&self, method: &str, p: Value) -> Result<Value, String> {
        let r = self.client.call(method, p).await;
        r.map_err(|e| e.to_string())
    }

    async fn run(&self, on: bool, at_once: u64) {
        let p = json!({"on": on, "at_once": at_once});
        self.client.call("todo.run", p).await.unwrap();
    }

    /// Asks again whenever the tree is said to be different, until it fits.
    async fn until(&mut self, fits: impl Fn(&Todo) -> bool) -> Todo {
        loop {
            let t = self.todo().await;
            if fits(&t) {
                return t;
            }
            loop {
                let got = timeout(Duration::from_secs(30), self.events.recv()).await;
                let Ok(Some((_, h))) = got else {
                    panic!("it never came to that: {t:#?}")
                };
                if h.event == Event::Todo {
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

    async fn turn(&mut self, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
        self.event(|e| matches!(e, Event::Idle { .. })).await;
    }

    /// Has what was said in a planning chat made into what its item says.
    async fn fill_in(&mut self, session: &str) {
        let c = Command::Run {
            name: "intent".into(),
            args: String::new(),
        };
        self.client.command(session, &c).await.unwrap();
        self.event(|e| matches!(e, Event::Idle { .. })).await;
    }

    async fn plan(&mut self, id: u64) -> String {
        let o = OpenSession {
            beside: format!("item-{id}"),
            side: "intent".into(),
            ..OpenSession::default()
        };
        self.client.open(&o).await.unwrap().session
    }
}

fn done(what: &str) -> Say {
    call("todo", json!({"done": what}))
}

fn is(t: &Todo, id: u64, stage: Stage) -> bool {
    t.item(id).is_some_and(|i| i.stage == stage)
}

fn why(i: &Item) -> (WhyKind, &str) {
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

#[tokio::test]
async fn an_item_is_planned_and_worked_through_in_its_order() {
    let proposal = json!({"outcome": "Customers pay by card", "items": [
        {"title": "Form", "outcome": "The form takes a card"},
        {"title": "Fields", "outcome": "All fields are checked", "under": "Form"},
        {"title": "Charge", "outcome": "The bank is asked"},
    ]});
    let w = world!(
        Script::new([])
            .when("which agents work through later", [
                says("By card or by invoice?"),
                call("propose", json!({"items": [{"title": "a", "outcome": "b", "under": "nowhere"}]})),
                call("propose", proposal),
                says("There it is."),
            ])
            .when("# Fields", [
                call("todo", json!({"steps": [{"text": "Look", "state": "done"}, {"text": "Write", "state": "doing"}], "link": "https://github.com/o/r/pull/7"})),
                call("todo", json!({"later": {"title": "Tidy up", "outcome": "No warnings"}})),
                done("All are checked."),
                says("Bye."),
            ])
            .when("# Charge", [done("It charges."), says("Bye.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let shop = f.add("Shop", "", 0).await;
    let pay = f.add("Pay", "", shop).await;
    let t = f.todo().await;
    assert!(t.items.iter().all(|i| i.draft));
    assert_eq!((t.run, t.at_once, t.inbox.len()), (false, 1, 0));

    let chat = f.plan(pay).await;
    f.turn(&chat, "Let's plan it").await;
    let t = f.todo().await;
    assert!(
        t.item(pay).unwrap().proposal.is_none(),
        "it finds out first"
    );
    f.fill_in(&chat).await;
    let r = asked_of(&w, "Let's plan it");
    assert_eq!(tools(&r).last().map(String::as_str), Some("propose"));
    let told = r["messages"].to_string();
    assert!(told.contains("# Pay") && told.contains("- Shop"), "{told}");
    assert!(
        w.model.asked()[2]["messages"]
            .to_string()
            .contains("isn't among those before it")
    );
    let p = f.todo().await.item(pay).unwrap().proposal.clone().unwrap();
    assert_eq!((p.items.len(), p.items[1].under), (3, Some(0)));
    // The same chat is there again.
    assert_eq!(f.plan(pay).await, chat);

    f.change(
        pay,
        ItemChange::Accept {
            proposal: p,
            ready: true,
        },
    )
    .await;
    f.run(true, 1).await;
    // Pay and Shop are drafts, so nothing in them starts.
    let t = f.todo().await;
    let of = |title: &str| t.items.iter().find(|i| i.title == title).unwrap().id;
    let (fields, charge) = (of("Fields"), of("Charge"));
    assert_eq!(
        (t.working(), t.item(pay).unwrap().outcome.as_str()),
        (0, "Customers pay by card")
    );
    let no = f
        .call("todo.start", json!({"id": fields}))
        .await
        .unwrap_err();
    assert!(no.contains("\"Shop\" above it isn't ready"), "{no}");
    f.change(pay, ItemChange::Ready { under: false }).await;
    f.change(
        shop,
        ItemChange::Outcome {
            text: "Money comes in".into(),
        },
    )
    .await;
    f.change(shop, ItemChange::Ready { under: false }).await;

    let t = f
        .until(|t| is(t, fields, Stage::NeedsYou) && is(t, charge, Stage::NeedsYou))
        .await;
    let i = t.item(fields).unwrap();
    assert_eq!(why(i), (WhyKind::SaysDone, "All are checked."));
    assert_eq!((i.steps.len(), i.steps[1].state), (2, StepState::Doing));
    assert_eq!(i.links[0].target, "https://github.com/o/r/pull/7");
    let later = t.items.iter().find(|i| i.title == "Tidy up").unwrap();
    assert!(later.draft && later.from == fields && later.parent == i.parent);
    let inbox: Vec<_> = t.inbox.iter().map(|w| (w.item, w.why.kind)).collect();
    assert_eq!(
        inbox,
        [(charge, WhyKind::SaysDone), (fields, WhyKind::SaysDone)]
    );

    // What the agent was told, and where it works.
    let r = asked_of(&w, "# Fields");
    assert_eq!(tools(&r).last().map(String::as_str), Some("todo"));
    let told = r["messages"].to_string();
    for part in [
        "The form takes a card",
        "Money comes in",
        "All fields are checked",
    ] {
        assert!(told.contains(part), "{part}: {told}");
    }
    let all: SessionList =
        serde_json::from_value(f.call("session.list", json!({})).await.unwrap()).unwrap();
    let s = all.sessions.iter().find(|s| s.item == fields).unwrap();
    assert!(s.cwd.ends_with("spaces/shop/pay/form/fields"), "{}", s.cwd);
    assert_eq!((s.title.as_str(), all.sessions.len()), ("Fields", 2));

    f.change(fields, ItemChange::Agree).await;
    f.change(later.id, ItemChange::Drop).await;
    let t = f.todo().await;
    assert_eq!(
        (t.inbox.len(), t.item(fields).unwrap().stage),
        (2, Stage::Done)
    );
    assert!(t.inbox.iter().any(|w| w.why.kind == WhyKind::AllDone));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn two_are_at_work_at_once_and_a_question_is_answered_from_the_inbox() {
    let q = json!({"question": "Which bank?", "choices": [{"label": "A"}, {"label": "B"}]});
    let mut w = world!(
        Script::new([])
            .when(
                "# One",
                [call("ask", q), done("With bank B."), says("Bye.")]
            )
            .when(
                "# Two",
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
    let (one, two) = (f.ready("One", 0).await, f.ready("Two", 0).await);
    f.run(true, 2).await;
    let t = f
        .until(|t| t.needing_you() == 2 && t.inbox.len() == 2)
        .await;
    let asks = |id: u64| t.inbox.iter().find(|w| w.item == id).unwrap().clone();
    let (q, p) = (asks(one), asks(two));
    assert_eq!(
        (q.why.kind, q.title.as_str(), q.why.choices.len()),
        (WhyKind::Question, "Which bank?", 2)
    );
    assert_eq!((p.why.kind, p.chat.as_str()), (WhyKind::Permission, "Two"));
    // One who looks at the session sees the question there.
    f.call("session.look", json!({"session": q.session, "on": true}))
        .await
        .unwrap();
    assert_eq!(f.todo().await.inbox.len(), 1);
    f.call("session.look", json!({"session": q.session, "on": false}))
        .await
        .unwrap();

    let c = Command::Reply {
        id: q.why.id,
        text: "B".into(),
    };
    f.client.command(&q.session, &c).await.unwrap();
    let c = Command::Answer {
        id: p.why.id,
        decision: Decision::Once,
        feedback: String::new(),
        rule: String::new(),
        keep: Default::default(),
    };
    f.client.command(&p.session, &c).await.unwrap();
    let says_done = |t: &Todo| t.inbox.iter().all(|w| w.why.kind == WhyKind::SaysDone);
    let t = f.until(|t| t.needing_you() == 2 && says_done(t)).await;
    assert_eq!(
        why(t.item(one).unwrap()),
        (WhyKind::SaysDone, "With bank B.")
    );
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn one_that_isnt_done_goes_on_and_is_there_after_a_restart() {
    let w = world!(Script::new([]).when(
        "# Job",
        [
            done("First."),
            says("Bye."),
            done("Second."),
            says("Bye."),
            says("Hm."),
            says("I can't."),
            bash("sleep 60"),
            done("Third."),
            says("Bye."),
        ]
    ));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let job = f.ready("Job", 0).await;
    f.call("todo.start", json!({"id": job})).await.unwrap();
    let t = f.until(|t| is(t, job, Stage::NeedsYou)).await;
    let session = t.item(job).unwrap().session.clone();
    f.change(
        job,
        ItemChange::NotYet {
            text: "The end is missing".into(),
        },
    )
    .await;
    let second = |t: &Todo| {
        t.item(job)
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
        job,
        ItemChange::Outcome {
            text: "Nobody waits".into(),
        },
    )
    .await;
    f.change(
        job,
        ItemChange::NotYet {
            text: String::new(),
        },
    )
    .await;
    let t = f
        .until(|t| {
            t.item(job)
                .unwrap()
                .why
                .as_ref()
                .is_some_and(|w| w.kind == WhyKind::Stopped)
        })
        .await;
    assert_eq!(why(t.item(job).unwrap()).1, "I can't.");
    let said = w.model.asked().last().unwrap()["messages"].to_string();
    assert!(
        said.contains("Nobody waits") && said.contains("didn't say that the item is done"),
        "{said}"
    );
    assert_eq!(t.inbox.len(), 1);

    // A server that ends takes nothing along.
    f.call("todo.start", json!({"id": job})).await.unwrap();
    f.run(true, 1).await;
    f.until(|t| is(t, job, Stage::Working)).await;
    while w.model.asked().len() < 7 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.client.stop(true).await.unwrap();
    while f.events.recv().await.is_some() {}
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let t = f.until(|t| is(t, job, Stage::NeedsYou)).await;
    let i = t.item(job).unwrap();
    assert_eq!(
        (why(i), i.session.as_str()),
        ((WhyKind::SaysDone, "Third."), session.as_str())
    );
    assert!(tools(w.model.asked().last().unwrap()).contains(&"todo".to_owned()));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn stopping_and_failing_leave_it_to_the_user() {
    let w = world!(
        Script::new([])
            .when("# Slow", [bash("sleep 60"), done("Slow."), says("Bye.")])
            .when(
                "# Dear",
                [Say::fails(402, "Nothing left"), done("Dear."), says("Bye.")]
            )
            .when("# Next", [done("Next."), says("Bye.")])
    );
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let slow = f.ready("Slow", 0).await;
    f.run(true, 1).await;
    f.until(|t| is(t, slow, Stage::Working)).await;
    while w.model.asked().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    f.call("todo.stop", json!({"id": slow})).await.unwrap();
    let t = f.todo().await;
    assert_eq!(
        (why(t.item(slow).unwrap()).0, t.inbox.len()),
        (WhyKind::Stopped, 0)
    );
    f.change(slow, ItemChange::Drop).await;

    // What all would meet with pauses them all.
    let (dear, next) = (f.ready("Dear", 0).await, f.ready("Next", 0).await);
    let t = f.until(|t| is(t, dear, Stage::NeedsYou)).await;
    assert_eq!(why(t.item(dear).unwrap()).0, WhyKind::Failed);
    assert!(!t.run && !t.paused.is_empty(), "{t:#?}");
    assert!(is(&t, next, Stage::Open));
    f.run(true, 1).await;
    let t = f
        .until(|t| is(t, dear, Stage::NeedsYou) && is(t, next, Stage::NeedsYou))
        .await;
    assert_eq!(
        (why(t.item(dear).unwrap()).1, t.paused.as_str()),
        ("Dear.", "")
    );

    // It goes with its item, and its session is put away.
    f.change(dear, ItemChange::Delete).await;
    let all = f.call("session.list", json!({})).await.unwrap();
    let all: SessionList = serde_json::from_value(all).unwrap();
    let s = all.sessions.iter().find(|s| s.title == "Dear").unwrap();
    assert_eq!(
        (s.item, s.about.standing),
        (0, cheaphand_protocol::Standing::Archived)
    );
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_damaged_tree_is_said_and_kept() {
    let w = world!(Script::new([]));
    w.write("home/todo.json", "{\"todo\": {\"items\": [");
    serve(&w);
    let f = front(&w.path("home")).await;
    let why = f.call("todo.get", json!({})).await.unwrap_err();
    assert!(why.contains("todo.json.damaged"), "{why}");
    assert!(f.call("todo.run", json!({"on": true})).await.is_err());
    assert_eq!(w.read("home/todo.json.damaged"), "{\"todo\": {\"items\": [");
    f.add("New", "", 0).await;
    assert_eq!(f.todo().await.items.len(), 1);
    assert!(w.read("home/todo.json.damaged").ends_with('['));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn other_sessions_are_told_nothing_of_it() {
    let w = world!(Script::new([says("a"), says("b"), says("c")]));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let o = || OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env(),
        ..OpenSession::default()
    };
    let s = f.client.open(&o()).await.unwrap().session;
    f.turn(&s, "hello").await;
    f.client
        .call("session.close", json!({"session": s}))
        .await
        .unwrap();
    f.add("Shop", "It sells", 0).await;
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

#[tokio::test]
async fn a_chat_that_an_item_comes_from_can_be_read_where_it_is_planned() {
    let w = world!(Script::new([
        says("We need cards."),
        says("Hi."),
        says("Hi again.")
    ]));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let o = OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env(),
        ..OpenSession::default()
    };
    let from = f.client.open(&o).await.unwrap().session;
    f.turn(&from, "What do we need?").await;
    let n = json!({"title": "Cards", "chat": from});
    let id = f.call("todo.add", n).await.unwrap()["id"].as_u64().unwrap();
    let chat = f.plan(id).await;
    f.turn(&chat, "Plan").await;
    let told = w.model.asked().last().unwrap()["messages"].to_string();
    let said = w.path(&format!("home/sessions/{chat}/said.md"));
    assert!(told.contains(&said.display().to_string()), "{told}");
    assert!(
        std::fs::read_to_string(said)
            .unwrap()
            .contains("We need cards.")
    );
    // The agent hears of the item again only when it is different.
    f.turn(&chat, "And").await;
    let count = |t: &str| {
        let r = w.model.asked().last().unwrap()["messages"].to_string();
        r.matches(t).count()
    };
    assert_eq!(count("# Cards"), 1);
    let p = Proposal {
        items: vec![Proposed {
            title: "x".into(),
            outcome: "y".into(),
            under: None,
        }],
        ..Proposal::default()
    };
    f.change(
        id,
        ItemChange::Accept {
            proposal: p,
            ready: false,
        },
    )
    .await;
    f.turn(&chat, "So").await;
    assert_eq!((count("# Cards"), count("- x (draft): y")), (2, 1));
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
                "# Part",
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
    let part = f.ready("Part", 0).await;
    f.run(true, 1).await;
    let t = f
        .until(|t| is(t, part, Stage::NeedsYou) && t.inbox.iter().any(|w| w.review.is_some()))
        .await;
    // One entry for both.
    let [one] = t.inbox.as_slice() else {
        panic!("{:#?}", t.inbox)
    };
    assert_eq!(
        (one.item, one.why.kind, one.title.as_str()),
        (part, WhyKind::Review, "The part")
    );
    let i = t.item(part).unwrap();
    assert_eq!(i.links[0].name, "The part");

    // Its user asks something by hand, and it is still done as the agent said.
    let o = OpenSession {
        item: part,
        ..OpenSession::default()
    };
    let o = f.client.open(&o).await.unwrap();
    assert_eq!(o.session, i.session);
    f.turn(&o.session, "Why so?").await;
    let t = f.until(|t| is(t, part, Stage::NeedsYou)).await;
    assert_eq!(
        why(t.item(part).unwrap()),
        (WhyKind::SaysDone, "Look at it.")
    );
    f.change(part, ItemChange::Agree).await;
    assert!(f.todo().await.inbox.is_empty());

    // Sessions outside the tree have theirs there as well.
    let o = OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env(),
        ..OpenSession::default()
    };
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
async fn a_sub_agent_has_nothing_to_say_of_the_item() {
    let w = world!(Script::new([]).when("Paint it", [says("Painted.")]).when(
        "# Fence",
        [
            call("agent", json!({"task": "Paint it"})),
            done("Done."),
            says("Bye.")
        ]
    ));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let fence = f.ready("Fence", 0).await;
    f.run(true, 1).await;
    f.until(|t| is(t, fence, Stage::NeedsYou)).await;
    let sub = asked_of(&w, "You are a sub-agent");
    assert!(!tools(&sub).contains(&"todo".to_owned()));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn an_item_is_begun_by_hand_changed_taken_back_and_rewound() {
    let w = world!(Script::new([]).when(
        "# Roof",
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
    let roof = f.ready("Roof", 0).await;
    let o = OpenSession {
        item: roof,
        ..OpenSession::default()
    };
    let s = f.client.open(&o).await.unwrap().session;
    // What its user writes themselves is no reason to ask why the agent stopped.
    f.turn(&s, "What do you need?").await;
    let t = f.until(|t| is(t, roof, Stage::NeedsYou)).await;
    let slate = (WhyKind::Stopped, "Slate or tiles?");
    assert_eq!(why(t.item(roof).unwrap()), slate);
    assert_eq!(w.model.asked().len(), 1);

    let go = Command::Prompt {
        text: "Slate".into(),
        queue: false,
    };
    f.client.command(&s, &go).await.unwrap();
    f.event(|e| matches!(e, Event::ToolStart { .. })).await;
    assert!(is(&f.todo().await, roof, Stage::Working));
    f.change(roof, ItemChange::Draft).await;
    f.event(|e| matches!(e, Event::Idle { aborted: true }))
        .await;
    let t = f.todo().await;
    let i = t.item(roof).unwrap();
    assert!(i.draft && i.stage == Stage::Open && t.inbox.is_empty());

    f.change(roof, ItemChange::Ready { under: false }).await;
    f.call("todo.start", json!({"id": roof})).await.unwrap();
    f.until(|t| is(t, roof, Stage::NeedsYou)).await;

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
    assert_eq!(f.todo().await.item(roof).unwrap().session, to);
    f.turn(&to, "Again").await;
    let last = w.model.asked().pop().unwrap();
    assert!(tools(&last).contains(&"todo".to_owned()));
    assert!(last["messages"].to_string().contains("# Roof"));
    f.client.stop(true).await.unwrap();
}
