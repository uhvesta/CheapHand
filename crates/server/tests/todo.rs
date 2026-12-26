//! The todo tree with agents that work on it: the runner, what they may do to the list, and what
//! becomes of it when something goes wrong.

use std::path::{Path, PathBuf};
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{
    AskKind, Command, Decision, Event, Happened, Keep, Mark, OpenSession, Progress, SessionList,
    TodoItem, TodoTree,
};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Say, Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

struct Front {
    client: Client,
    events: Events,
    seen: Vec<(String, Happened)>,
}

fn serve(w: &World) -> JoinHandle<()> {
    let s = Serving {
        home: w.path("home"),
        leave: false,
        port: None,
        build: "test".into(),
    };
    let env = w.env();
    tokio::spawn(async move { serve_in(s, env).await.expect("a server") })
}

async fn front(home: &Path) -> Front {
    for _ in 0..500 {
        if let Ok((client, events)) = connect(home).await {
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
    async fn call(&self, method: &str, p: Value) -> Result<TodoTree, String> {
        let r = self.client.call(method, p).await;
        r.map(|v| serde_json::from_value(v).expect("a tree"))
            .map_err(|e| e.to_string())
    }

    async fn change(&self, c: Value) -> TodoTree {
        self.call("todo.change", json!({"change": c}))
            .await
            .unwrap()
    }

    async fn run(&self, p: Value) -> TodoTree {
        self.call("todo.run", p).await.unwrap()
    }

    /// Waits until the tree is so, going by the events that say when to look.
    async fn until(&mut self, what: &str, fits: impl Fn(&TodoTree) -> bool) -> TodoTree {
        let mut t = self.call("todo.read", json!({})).await.unwrap();
        while !fits(&t) {
            loop {
                let got = timeout(Duration::from_secs(30), self.events.recv()).await;
                let Ok(Some((s, h))) = got else {
                    panic!("never {what}: {}", drawn(&t));
                };
                let news = matches!(h.event, Event::Todo);
                self.seen.push((s, h));
                if news {
                    break;
                }
            }
            t = self.call("todo.read", json!({})).await.unwrap();
        }
        t
    }

    async fn event(&mut self, fits: impl Fn(&Event) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((s, h))) = got else {
                panic!("it never came: {:#?}", self.seen);
            };
            self.seen.push((s, h.clone()));
            if fits(&h.event) {
                return h.event;
            }
        }
    }
}

fn drawn(t: &TodoTree) -> String {
    let one = |i: &TodoItem| {
        let ask = i.ask.as_ref().map(|a| format!(": {}", a.text));
        format!(
            "{}{} {:?} {:?}{}",
            "  ".repeat(t.depth(i.id)),
            i.title,
            i.mark,
            i.progress,
            ask.unwrap_or_default()
        )
    };
    let all: Vec<_> = t.items.iter().map(one).collect();
    format!("running {} {:?}\n{}", t.running, t.why, all.join("\n"))
}

fn item<'a>(t: &'a TodoTree, title: &str) -> &'a TodoItem {
    let i = t.items.iter().find(|i| i.title == title);
    i.unwrap_or_else(|| panic!("no {title} in\n{}", drawn(t)))
}

fn stands(t: &TodoTree, title: &str, p: Progress) -> bool {
    item(t, title).progress == p
}

fn ask(t: &TodoTree, title: &str) -> (AskKind, String) {
    let a = item(t, title).ask.clone().unwrap_or_default();
    (a.kind, a.text)
}

/// An item whose agent is known by the word in its notes, which no other agent hears.
fn new(title: &str) -> Value {
    json!({"title": title, "done_when": "it works", "notes": format!("word-{title}")})
}

fn done(text: &str) -> Say {
    call("todo", json!({"done": text}))
}

/// Everything that an agent was told, with the word of its item in it.
fn asked(w: &World, word: &str) -> Vec<String> {
    let all = w.model.asked();
    let text = all.iter().map(Value::to_string);
    text.filter(|t| t.contains(word)).collect()
}

fn space(w: &World, name: &str) -> PathBuf {
    w.path("home/spaces").join(name)
}

#[tokio::test]
async fn three_items_with_a_question_and_a_follow_up() {
    let script = Script::new([])
        .when(
            "word-First",
            [
                call(
                    "todo",
                    json!({"steps": [{"text": "look", "done": true}, "write"], "link": "https://jira.example/T-1"}),
                ),
                bash("echo one > one.txt"),
                call(
                    "todo",
                    json!({"follow_up": {"title": "Later", "done_when": "x"}}),
                ),
                done("one.txt is there").and("bash", json!({"command": "true"})),
                says("That is it."),
            ],
        )
        .when(
            "word-Second",
            [
                call("ask", json!({"question": "Red or blue?", "choices": ["Red", "Blue"]})),
                done("It is blue"),
                says("Blue it is."),
            ],
        )
        .when("word-Third", [done("three"), says("Done.")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let mut other = front(&w.path("home")).await;
    other.call("todo.read", json!({})).await.unwrap();
    let shop = json!({"title": "Shop", "notes": "All of it is for the shop", "items": [new("First"), new("Second"), new("Third")]});
    let t = f.change(json!({"do": "add", "items": [shop]})).await;
    assert_eq!((t.items.len(), t.running, t.next), (4, false, 2));
    f.run(json!({"on": true})).await;

    // The question of the second one holds up nobody.
    let t = f
        .until("all three need the person", |t| t.need_you().count() == 3)
        .await;
    assert_eq!(ask(&t, "First"), (AskKind::Done, "one.txt is there".into()));
    assert_eq!(
        ask(&t, "Second"),
        (AskKind::Question, "Red or blue?".into())
    );
    assert_eq!(item(&t, "Second").ask.as_ref().unwrap().choices.len(), 2);
    assert_eq!(ask(&t, "Third").0, AskKind::Done);
    assert!(t.running, "it goes on until it is paused");
    let first = item(&t, "First");
    assert_eq!((first.steps.len(), first.steps[0].done), (2, true));
    assert_eq!(first.links[0].name, "jira.example/T-1");
    assert!(space(&w, "1-shop/2-first/one.txt").is_file());
    assert_eq!(
        first.folder,
        space(&w, "1-shop/2-first").display().to_string()
    );

    // What came up stands beside its source, and nobody begins it.
    let later = item(&t, "Later");
    assert_eq!((later.mark, later.from), (Mark::Draft, first.id));
    let at = |n: &str| t.items.iter().position(|i| i.title == n);
    assert_eq!(at("Later"), at("First").map(|n| n + 1));
    assert!(later.session.is_empty());

    // The agent knew what its item is for, and had the tool.
    let heard = &asked(&w, "word-Third")[0];
    assert!(heard.contains("All of it is for the shop"), "{heard}");
    assert!(!heard.contains("word-First") && heard.contains("\"name\":\"todo\""));

    let second = item(&t, "Second").id;
    f.call("todo.say", json!({"id": second, "text": "Blue"}))
        .await
        .unwrap();
    let t = f
        .until("the second is done", |t| {
            ask(t, "Second") == (AskKind::Done, "It is blue".into())
        })
        .await;
    assert!(asked(&w, "word-Second").last().unwrap().contains("Blue"));
    for n in ["First", "Second", "Third"] {
        f.change(json!({"do": "agree", "id": item(&t, n).id})).await;
    }
    let t = f
        .change(json!({"do": "drop", "id": item(&t, "Later").id}))
        .await;
    assert_eq!(
        ask(&t, "Shop"),
        (AskKind::Done, "All 4 in it are done.".into())
    );
    assert_eq!(t.count(1), (3, 3));
    // The other window saw all of it.
    let theirs = other.until("it is the same", |o| *o == t).await;
    assert_eq!(theirs, t);

    // Their chats are only listed where somebody asks for them.
    let list = async |p: Value| -> Vec<u64> {
        let l: SessionList =
            serde_json::from_value(f.client.call("session.list", p).await.unwrap()).unwrap();
        l.sessions.iter().map(|s| s.todo).collect()
    };
    assert!(list(json!({})).await.is_empty());
    let mut all = list(json!({"todo": true})).await;
    all.sort_unstable();
    assert_eq!(all, [2, 3, 4]);
    f.change(json!({"do": "show", "id": 2, "on": true})).await;
    assert_eq!(list(json!({})).await, [2]);
    f.change(json!({"do": "remove", "id": 1})).await;
    assert_eq!(list(json!({})).await, [0, 0, 0], "they stay as sessions");
}

#[tokio::test]
async fn it_is_paused_stopped_and_goes_on() {
    let slow = "sleep 1; echo step";
    let script = Script::new([])
        .when(
            "word-First",
            [
                bash(slow),
                bash(slow),
                bash(slow),
                done("in the end"),
                says("Done."),
            ],
        )
        .when(
            "word-Second",
            [bash("sleep 60"), done("two"), says("Done.")],
        );
    let Some(w) = World::new(script).await else {
        return;
    };
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let t = f
        .change(json!({"do": "add", "items": [new("First"), new("Second")]}))
        .await;
    let (one, two) = (item(&t, "First").id, item(&t, "Second").id);
    f.run(json!({"on": true})).await;
    f.until("it works", |t| stands(t, "First", Progress::Working))
        .await;
    let t = f.run(json!({"on": false})).await;
    assert_eq!((t.running, t.pausing), (false, true));
    let t = f.until("it is paused", |t| !t.pausing).await;
    assert!(stands(&t, "First", Progress::Open), "{}", drawn(&t));
    assert!(t.items[0].told && !t.items[0].session.is_empty());

    // Only this one, though it is paused.
    f.run(json!({"on": true, "item": two})).await;
    let t = f
        .until("the second works", |t| {
            stands(t, "Second", Progress::Working)
        })
        .await;
    assert!(!t.running && stands(&t, "First", Progress::Open));
    let e = f
        .call(
            "todo.change",
            json!({"change": {"do": "mark", "id": two, "mark": "draft"}}),
        )
        .await;
    assert!(e.unwrap_err().contains("Stop it first"));
    while asked(&w, "word-Second").is_empty() {
        sleep(Duration::from_millis(20)).await;
    }
    f.run(json!({"on": false, "item": two})).await;
    let t = f
        .until("it stopped", |t| stands(t, "Second", Progress::NeedsYou))
        .await;
    assert_eq!(
        ask(&t, "Second"),
        (AskKind::Stopped, "You stopped it.".into())
    );

    // Both go on in the chats that they had.
    let was = t.items[0].session.clone();
    f.run(json!({"on": true})).await;
    let t = f
        .until("the first is done", |t| {
            ask(t, "First").0 == AskKind::Done && stands(t, "First", Progress::NeedsYou)
        })
        .await;
    assert_eq!(t.items[0].session, was);
    let heard = asked(&w, "word-First");
    assert!(heard.last().unwrap().contains("Go on with your item."));
    f.call("todo.say", json!({"id": two, "text": "Without the wait"}))
        .await
        .unwrap();
    f.until("the second is done", |t| {
        ask(t, "Second") == (AskKind::Done, "two".into())
    })
    .await;
    assert!(
        asked(&w, "word-Second")
            .last()
            .unwrap()
            .contains("Without the wait")
    );
    // One that is stopped before it has begun stops as well.
    f.run(json!({"on": true, "item": two})).await;
    f.run(json!({"on": false, "item": two})).await;
    f.until("it stopped again", |t| {
        ask(t, "Second") == (AskKind::Stopped, "You stopped it.".into())
            || ask(t, "Second") == (AskKind::Stopped, "Done.".into())
    })
    .await;
    // Not good enough.
    f.call("todo.say", json!({"id": one, "text": "Look again"}))
        .await
        .unwrap();
    f.until("it is looked at again", |t| {
        ask(t, "First") == (AskKind::Stopped, "Done.".into())
    })
    .await;
}

#[tokio::test]
async fn what_fails_waits_for_the_person_and_a_limit_pauses_all() {
    let script = Script::new([])
        .when("word-Quiet", [says("I looked, and I'm not sure.")])
        .when("word-Broke", [Say::fails(402, "no credits left")])
        .when("word-Next", [done("next"), says("Done.")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let t = f
        .change(json!({"do": "add", "items": [new("Quiet"), new("Broke"), new("Next"), {"title": "Unsaid"}]}))
        .await;
    f.run(json!({"on": true})).await;
    let t2 = f.until("it is paused", |t| !t.running).await;
    assert_eq!(
        ask(&t2, "Quiet"),
        (AskKind::Stopped, "I looked, and I'm not sure.".into())
    );
    assert!(t2.why.contains("no credits left"), "{}", drawn(&t2));
    assert!(stands(&t2, "Broke", Progress::Open), "{}", drawn(&t2));
    assert!(stands(&t2, "Next", Progress::Open));
    // A folder that can't be is told of, and the next one goes on.
    f.change(json!({"do": "remove", "id": item(&t, "Broke").id}))
        .await;
    w.write("home/spaces/3-next", "in the way");
    let t = f.change(json!({"do": "add", "items": [new("Fine")]})).await;
    assert_eq!(t.items.len(), 4);
    f.run(json!({"on": true})).await;
    let t = f
        .until("both are told of", |t| t.need_you().count() == 3)
        .await;
    assert!(
        ask(&t, "Next").1.contains("There can't be a folder"),
        "{}",
        drawn(&t)
    );
    assert!(t.running);
    // One that doesn't say when it is done is nobody's to begin.
    assert!(stands(&t, "Unsaid", Progress::Open));
}

#[tokio::test]
async fn it_goes_on_after_the_server_was_away() {
    let script = Script::new([])
        .when(
            "word-First",
            [bash("sleep 30"), done("after all"), says("Done.")],
        )
        .when(
            "word-Second",
            [
                call("ask", json!({"question": "Which one?"})),
                done("that one"),
                says("Done."),
            ],
        );
    let Some(w) = World::new(script).await else {
        return;
    };
    let server = serve(&w);
    let mut f = front(&w.path("home")).await;
    f.change(json!({"do": "add", "items": [new("Second"), new("First")]}))
        .await;
    f.run(json!({"on": true})).await;
    let was = f
        .until("one asks and one works", |t| {
            stands(t, "First", Progress::Working) && stands(t, "Second", Progress::NeedsYou)
        })
        .await;
    while asked(&w, "word-First").is_empty() {
        sleep(Duration::from_millis(20)).await;
    }
    f.client
        .call("server.stop", json!({"force": true}))
        .await
        .unwrap();
    timeout(Duration::from_secs(20), server)
        .await
        .expect("it ends")
        .unwrap();
    let text = w.read("home/todo/tree.json");
    assert!(text.contains("\"progress\": \"working\""), "{text}");

    serve(&w);
    let mut f = front(&w.path("home")).await;
    let t = f
        .until("it is done", |t| {
            ask(t, "First") == (AskKind::Done, "after all".into())
        })
        .await;
    assert_eq!(item(&t, "First").session, item(&was, "First").session);
    // The question is still there, and its answer finds its way.
    assert_eq!(ask(&t, "Second"), (AskKind::Question, "Which one?".into()));
    let id = item(&t, "Second").id;
    f.call("todo.say", json!({"id": id, "text": "The other"}))
        .await
        .unwrap();
    f.until("it is answered", |t| ask(t, "Second").0 == AskKind::Done)
        .await;
    let heard = asked(&w, "word-Second");
    assert!(
        heard.iter().any(|h| h.contains("My answer: The other")),
        "{heard:#?}"
    );
}

#[tokio::test]
async fn nothing_is_run_that_has_to_be_asked_about() {
    let script = Script::new([])
        .when(
            "word-First",
            [bash("echo x > x.txt"), done("x"), says("Done.")],
        )
        .when("word-Second", [done("y"), says("Done.")]);
    let Some(mut w) = World::new(script).await else {
        return;
    };
    w.set("permissions", json!("ask"));
    serve(&w);
    let mut f = front(&w.path("home")).await;
    f.change(json!({"do": "add", "items": [new("First"), new("Second")]}))
        .await;
    f.run(json!({"on": true})).await;
    let t = f
        .until("the next one went on", |t| t.need_you().count() == 2)
        .await;
    let i = item(&t, "First");
    let a = i.ask.clone().unwrap();
    assert_eq!(a.kind, AskKind::Permission);
    assert!(a.text.contains("echo x > x.txt"), "{}", a.text);
    let c = Command::Answer {
        id: a.id,
        decision: Decision::Once,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    };
    f.client.command(&i.session, &c).await.unwrap();
    f.until("it is done", |t| {
        ask(t, "First") == (AskKind::Done, "x".into())
    })
    .await;
}

#[tokio::test]
async fn a_chat_proposes_and_the_person_adds() {
    let block = "Here:\n\n```todo\n- Sort by price\n  Done when: cheap ones are first\n- Filter (draft)\n```";
    let script = Script::new([
        says("What is it about?"),
        says(block),
        call("todo", json!({"follow_up": {"title": "Sneaky"}})),
        says("I can't."),
        says(block),
        says("(nothing)"),
    ]);
    let Some(w) = World::new(script).await else {
        return;
    };
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let rough = json!({"title": "Search", "mark": "incomplete", "notes": "Somehow better"});
    let t = f.change(json!({"do": "add", "items": [rough]})).await;
    let id = t.items[0].id;
    let o = OpenSession {
        todo: id,
        env: w.env(),
        ..OpenSession::default()
    };
    let s = f.client.open(&o).await.unwrap().session;
    let say = |text: &str| Command::Prompt {
        text: text.into(),
        queue: false,
    };
    f.client.command(&s, &say("hello")).await.unwrap();
    f.event(|e| matches!(e, Event::Idle { .. })).await;
    assert!(w.model.asked()[0].to_string().contains("Somehow better"));
    f.client.command(&s, &say("break it up")).await.unwrap();
    let e = f.event(|e| matches!(e, Event::Proposed { .. })).await;
    let Event::Proposed { parent, items } = e else {
        unreachable!()
    };
    assert_eq!((parent, items.len()), (id, 2));
    assert_eq!(items[1].mark, Mark::Draft);
    // Until the person adds them there is nothing, and the agent can't.
    f.event(|e| matches!(e, Event::Idle { .. })).await;
    f.client
        .command(&s, &say("add one yourself"))
        .await
        .unwrap();
    f.event(|e| matches!(e, Event::ToolEnd { ok: false, .. }))
        .await;
    f.event(|e| matches!(e, Event::Idle { .. })).await;
    let t = f.call("todo.read", json!({})).await.unwrap();
    assert_eq!(
        (t.items.len(), t.items[0].session.as_str()),
        (1, s.as_str())
    );
    // Who opens it now sees what was proposed.
    let mut other = front(&w.path("home")).await;
    assert_eq!(other.client.open(&o).await.unwrap().session, s);
    other
        .event(|e| matches!(e, Event::Proposed { items, .. } if items.len() == 2))
        .await;
    let t = f
        .change(json!({"do": "add", "parent": id, "items": items, "session": s}))
        .await;
    assert_eq!((t.items.len(), t.next), (3, t.items[1].id));
    let gone = |e: &Event| matches!(e, Event::Proposed { items, .. } if items.is_empty());
    other.event(gone).await;

    // An ordinary session becomes an item, and hears of none of this before.
    let o = OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env(),
        ..OpenSession::default()
    };
    let s = f.client.open(&o).await.unwrap().session;
    f.client.command(&s, &say("plain work")).await.unwrap();
    f.event(|e| matches!(e, Event::Idle { .. })).await;
    let heard = asked(&w, "plain work");
    assert!(!heard[0].contains("\"name\":\"todo\"") && !heard[0].contains("todo list"));
    let proposed = |f: &Front| {
        f.seen
            .iter()
            .any(|(of, h)| *of == s && matches!(h.event, Event::Proposed { .. }))
    };
    assert!(!proposed(&f), "nobody asked it for items");
    let t = f.change(json!({"do": "adopt", "session": s})).await;
    let i = t.items.last().unwrap();
    assert_eq!((i.session.as_str(), i.mark), (s.as_str(), Mark::Draft));
    assert_eq!(i.folder, w.path("work").display().to_string());
    let e = f
        .call(
            "todo.change",
            json!({"change": {"do": "adopt", "session": s}}),
        )
        .await;
    assert!(e.unwrap_err().contains("belongs to"));
}

/// The process of a session's runtime, by what it was started with.
fn runtimes(w: &World) -> Vec<i32> {
    let of = format!("COPILOT_HOME={}", w.path("copilot").display());
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = all.filter_map(|d| d.file_name().to_str()?.parse::<i32>().ok());
    let ours = |p: &i32| {
        let env = std::fs::read(format!("/proc/{p}/environ")).unwrap_or_default();
        *p != std::process::id() as i32 && String::from_utf8_lossy(&env).contains(&of)
    };
    pids.filter(ours).collect()
}

#[tokio::test]
async fn a_chat_that_was_put_on_the_list_is_worked_on_and_survives_a_crash() {
    let script = Script::new([says("Hello.")]).when(
        "word-Chat",
        [bash("sleep 60"), done("all of it"), says("Done.")],
    );
    let Some(w) = World::new(script).await else {
        return;
    };
    serve(&w);
    let mut f = front(&w.path("home")).await;
    let o = OpenSession {
        cwd: w.path("work").display().to_string(),
        env: w.env(),
        ..OpenSession::default()
    };
    let s = f.client.open(&o).await.unwrap().session;
    let c = Command::Prompt {
        text: "hello".into(),
        queue: false,
    };
    f.client.command(&s, &c).await.unwrap();
    f.event(|e| matches!(e, Event::Idle { .. })).await;
    f.change(json!({"do": "adopt", "session": s})).await;
    f.change(
        json!({"do": "edit", "id": 1, "title": "Chat", "done_when": "x", "notes": "word-Chat"}),
    )
    .await;
    f.change(json!({"do": "mark", "id": 1, "mark": "ready"}))
        .await;
    // It is still open, without the tool, and is opened again for that.
    f.run(json!({"on": true, "item": 1})).await;
    while asked(&w, "word-Chat").is_empty() {
        sleep(Duration::from_millis(20)).await;
    }
    let heard = asked(&w, "word-Chat").remove(0);
    assert!(heard.contains("\"name\":\"todo\"") && heard.contains("Hello."));
    if !cfg!(target_os = "linux") {
        return;
    }
    // Its runtime goes away in the middle of it.
    for p in runtimes(&w) {
        let _ = std::process::Command::new("kill")
            .args(["-9", &p.to_string()])
            .status();
    }
    let t = f
        .until("it is done all the same", |t| {
            ask(t, "Chat") == (AskKind::Done, "all of it".into())
        })
        .await;
    assert_eq!(t.items[0].session, s);
}
