//! Comments on the changes of a session: they go to its agent, which answers each in its thread.

use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{Command, Event, OpenSession, Permissions, Spot, Stands, Thread};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Say, Script, World, bash, says};
use serde_json::{Value, json};
use tokio::time::timeout;

struct Rig {
    w: World,
    client: Client,
    events: Events,
    session: String,
}

fn at(line: u32) -> Value {
    json!({"file": "a.txt", "side": "new", "line": line})
}

impl Rig {
    /// A session that has said something, in a folder with a file of six lines.
    async fn new(script: Script) -> Option<Self> {
        let w = World::new(script).await?;
        w.write("work/a.txt", "one\ntwo\nthree\nfour\nfive\nsix\n");
        Self::serve(&w);
        let (client, events) = Self::front(&w).await;
        let open = OpenSession {
            cwd: w.path("work").display().to_string(),
            env: w.env(),
            permissions: Some(Permissions::All),
            ..OpenSession::default()
        };
        let session = client.open(&open).await.unwrap().session;
        let mut r = Self {
            w,
            client,
            events,
            session,
        };
        r.until(|e| matches!(e, Event::Ready { .. })).await;
        Some(r)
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

    async fn front(w: &World) -> (Client, Events) {
        for _ in 0..500 {
            if let Ok(f) = connect(&w.path("home")).await {
                return f;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the server doesn't answer");
    }

    async fn until(&mut self, fits: impl Fn(&Event) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let (_, h) = got.expect("it never came").expect("a server");
            if fits(&h.event) {
                return h.event;
            }
        }
    }

    async fn say(&mut self, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(&self.session, &c).await.unwrap();
    }

    async fn idle(&mut self) {
        self.until(|e| matches!(e, Event::Idle { .. })).await;
    }

    async fn ask(&self, what: &str, mut p: Value) -> Result<Vec<Thread>, String> {
        p["session"] = self.session.clone().into();
        let v: Value = self.client.call(what, p).await.map_err(|e| e.to_string())?;
        Ok(serde_json::from_value(v["threads"].clone()).unwrap())
    }

    async fn note(&self, line: u32, code: &str, text: &str) {
        let c = json!({"do": "add", "at": at(line), "code": code, "text": text});
        self.ask("notes.change", json!({"change": c}))
            .await
            .unwrap();
    }

    async fn all(&self) -> Vec<Thread> {
        self.ask("notes.list", json!({})).await.unwrap()
    }
}

#[tokio::test]
async fn each_comment_is_answered_in_its_thread() {
    let script = Script::new([
        says("Hello."),
        // Lines move, and one that was spoken about is changed.
        bash("{ printf 'zero\\nhalf\\n'; cat a.txt; } > b && mv b a.txt"),
        bash("sed s/five/FIVE/ a.txt > b && mv b a.txt"),
        says("**#1:** It says two because it follows one.\n\n[#2] Done.\n\nIt shouts now."),
        says("It was so before."),
        says("I looked at other things."),
    ]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("hi").await;
    r.idle().await;
    r.note(2, "two", "why?").await;
    r.note(5, "five", "make it loud").await;
    assert!(r.all().await.iter().all(|t| t.stands == Stands::Unsent));
    let sent = r.ask("notes.send", json!({})).await.unwrap();
    assert!(sent.iter().all(|t| t.stands == Stands::Sent));
    r.idle().await;
    let asked = r.w.model.last("user", Some(1));
    assert!(asked.contains("#1 a.txt:2\n> two\nwhy?"), "{asked}");
    assert!(
        asked.contains("#2 a.txt:5\n> five\nmake it loud"),
        "{asked}"
    );

    let all = r.all().await;
    let says = |t: &Thread| t.said.last().unwrap().text.clone();
    assert!(all.iter().all(|t| t.stands == Stands::Answered), "{all:#?}");
    assert_eq!(says(&all[0]), "It says two because it follows one.");
    assert_eq!(says(&all[1]), "Done.\n\nIt shouts now.");
    // The first stays on its line, and the second on what became of it.
    let file = r.w.read("work/a.txt");
    assert_eq!((all[0].at.line, all[1].at.line), (4, 7), "{file}");
    let new = Spot {
        file: "a.txt".into(),
        line: 7,
        ..Spot::default()
    };
    assert_eq!(all[1].said[1].changed, Some(new));

    // One reply goes alone, and is answered though the agent forgets its number.
    let reply = json!({"do": "reply", "id": 1, "text": "since when?"});
    r.ask("notes.change", json!({"change": reply}))
        .await
        .unwrap();
    r.ask("notes.send", json!({"only": 1})).await.unwrap();
    r.idle().await;
    let all = r.all().await;
    assert_eq!(says(&all[0]), "It was so before.");
    let asked = r.w.model.last("user", None);
    assert!(
        asked.contains("since when?") && !asked.contains("why?"),
        "{asked}"
    );

    // Two that nothing is said to are still open.
    r.note(1, "zero", "a").await;
    r.note(3, "one", "b").await;
    r.ask("notes.send", json!({})).await.unwrap();
    r.idle().await;
    let stands: Vec<_> = r.all().await.iter().map(|t| t.stands).collect();
    use Stands::{Answered, Open};
    assert_eq!(stands, [Answered, Answered, Open, Open]);
    // The user changes the file by hand, and looks at all changes again.
    let file = format!("begin\n{}", r.w.read("work/a.txt"));
    r.w.write("work/a.txt", &file);
    let root = json!({"root": r.w.path("work")});
    let _ = r.client.call("review.diff", root).await;
    let moved = |e: &Event| matches!(e, Event::Notes { threads } if threads[0].at.line == 5);
    r.until(moved).await;
    // Its line goes away with the file.
    std::fs::remove_file(r.w.path("work/a.txt")).unwrap();
    assert!(r.all().await.iter().all(|t| t.gone));

    // They are there after the server was.
    r.client.stop(true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    Rig::serve(&r.w);
    (r.client, r.events) = Rig::front(&r.w).await;
    let why = r.ask("notes.send", json!({"only": 3})).await;
    assert!(why.unwrap_err().contains("isn't open"));
    let open = OpenSession {
        resume: r.session.clone(),
        env: r.w.env(),
        ..OpenSession::default()
    };
    r.client.open(&open).await.unwrap();
    let e = r.until(|e| matches!(e, Event::Notes { .. })).await;
    let Event::Notes { threads } = e else { return };
    assert_eq!(threads.len(), 4);
    // One on a line that is gone can be sent, and says that.
    r.ask("notes.send", json!({"only": 3})).await.unwrap();
    r.idle().await;
    let asked = r.w.model.last("user", None);
    assert!(asked.contains("(no longer there)\n> zero\na"), "{asked}");
}

#[tokio::test]
async fn a_busy_agent_takes_comments_too() {
    let script = Script::new([
        bash("sleep 1"),
        says("[#1] Two is two.\n\nAll else is done as well."),
        Say::fails(400, "no more"),
    ]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("work").await;
    r.until(|e| matches!(e, Event::ToolStart { .. })).await;
    r.note(2, "two", "why?").await;
    r.ask("notes.send", json!({})).await.unwrap();
    // Its writer says more while the agent is at it.
    let reply = json!({"do": "reply", "id": 1, "text": "or not"});
    r.ask("notes.change", json!({"change": reply}))
        .await
        .unwrap();
    r.idle().await;
    let t = &r.all().await[0];
    let said: Vec<_> = t.said.iter().map(|s| s.agent).collect();
    assert_eq!((said, t.stands), (vec![false, true, false], Stands::Unsent));

    // A turn that goes wrong leaves it where it was.
    r.ask("notes.send", json!({})).await.unwrap();
    r.idle().await;
    assert_eq!(r.all().await[0].stands, Stands::Unsent);
    let gone = json!({"change": {"do": "remove", "id": 1}});
    r.ask("notes.change", gone).await.unwrap();
    assert_eq!(r.all().await[0].stands, Stands::Answered);
}
