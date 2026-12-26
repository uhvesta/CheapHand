//! Comments on the changes of a session: they go to its agent, which answers each in its thread.

use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{Command, Event, OpenSession, Permissions, Spot, Stands, Thread};
use cheaphand_server::{ServeError, Serving, serve_in};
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
        Self::with(script, |_| ()).await
    }

    async fn with(script: Script, first: impl Fn(&World)) -> Option<Self> {
        let w = World::new(script).await?;
        w.write("work/a.txt", "one\ntwo\nthree\nfour\nfive\nsix\n");
        first(&w);
        Self::serve(&w);
        let (client, events) = Self::front(&w).await;
        let open = OpenSession {
            cwd: w.path("work").display().to_string(),
            env: w.env().into(),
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
        tokio::spawn(async move {
            // On a slow machine the one before may take a while to go.
            while let Err(e) = serve_in(s.clone(), env.clone()).await {
                assert!(matches!(e, ServeError::Running), "{e}");
            }
        });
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
        env: r.w.env().into(),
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

/// What was said in a thread, each with who it was.
fn told(t: &Thread) -> Vec<(bool, &str, &str)> {
    t.said
        .iter()
        .map(|s| (s.agent, s.by.as_str(), s.text.as_str()))
        .collect()
}

/// What works in a chat works in a comment too, where it makes sense, and the thread says what came
/// of it.
#[tokio::test]
async fn commands_work_in_a_question() {
    let answers = [
        "One.",
        "Two.",
        "Two again.",
        "Anew.",
        "Tidy.",
        "Short.",
        "Quick.",
        "First.",
    ];
    let script = Script::new([says("Hello.")])
        .when("KEEP-THIS", [says("<summary>They asked twice.</summary>")])
        .when("am reviewing", answers.map(says));
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.w.write(
        "home/skills/tidy/SKILL.md",
        "---\nname: tidy\ndescription: Tidies up\n---\nTidy.\n",
    );
    r.say("hi").await;
    r.idle().await;
    let begun = r.w.model.asked().len();
    r.note(2, "two", "@ask /compact").await;
    let mut n = 0;
    let mut now = async |r: &mut Rig, text: &str| {
        if !text.is_empty() {
            let reply = json!({"do": "reply", "id": 1, "text": format!("@ask {text}")});
            let change = json!({"change": reply});
            r.ask("notes.change", change).await.unwrap();
        }
        n += 2;
        r.until(|e| matches!(e, Event::Notes { threads } if threads[0].stands == Stands::Answered && threads[0].said.len() == n))
            .await;
        let t = r.all().await.remove(0);
        (t.said.last().unwrap().text.clone(), t.chat)
    };
    let (told, chat) = now(&mut r, "").await;
    assert_eq!(
        (told.as_str(), chat.as_str()),
        ("_Nothing was asked here yet._", "")
    );
    assert_eq!(now(&mut r, "why one?").await.0, "One.");
    let (told, chat) = now(&mut r, "why two?").await;
    assert_eq!(told, "Two.");

    // The last question goes, and the one before stays.
    let (told, rewound) = now(&mut r, "/rewind").await;
    assert_eq!(told, "_The last question and its answer are taken back._");
    assert_ne!(rewound, chat);
    assert_eq!(now(&mut r, "why two again?").await.0, "Two again.");
    let last = |r: &Rig| r.w.model.asked().pop().unwrap().to_string();
    let all = last(&r);
    assert!(
        all.contains("why one?") && !all.contains("why two?"),
        "{all}"
    );
    assert!(all.contains("You help somebody understand code"), "{all}");

    // Another chat, which is told again where the change is.
    assert_eq!(now(&mut r, "/clear why anew?").await.0, "Anew.");
    let all = last(&r);
    assert!(
        all.contains("My question is about") && all.contains("why anew?"),
        "{all}"
    );
    assert!(!all.contains("why one?"), "{all}");

    assert_eq!(now(&mut r, "/tidy the shelf").await.0, "Tidy.");
    let user = r.w.model.last("user", None);
    assert!(
        user.contains("Use the tidy skill (") && user.contains("). the shelf"),
        "{user}"
    );

    let told = now(&mut r, "/compact KEEP-THIS").await.0;
    assert!(
        told.starts_with("_What was said here is a summary now: about "),
        "{told}"
    );
    assert_eq!(now(&mut r, "and now?").await.0, "Short.");
    let all = last(&r);
    assert!(
        all.contains("They asked twice.") && !all.contains("the shelf"),
        "{all}"
    );

    assert_eq!(
        now(&mut r, "/model other low").await.0,
        "_other low answers here from now on._"
    );
    assert_eq!(now(&mut r, "who are you?").await.0, "Quick.");
    assert_eq!(r.w.model.asked().pop().unwrap()["model"], "other");

    let told = now(&mut r, "/clear").await.0;
    assert!(told.contains("knows nothing of this"), "{told}");
    assert_eq!(now(&mut r, "why first?").await.0, "First.");
    let all = last(&r);
    assert!(
        all.contains("My question is about") && !all.contains("who are you?"),
        "{all}"
    );
    // With one question there is nothing left, and the next one begins anew.
    let (told, chat) = now(&mut r, "/undo").await;
    assert_eq!(
        (told.as_str(), chat.as_str()),
        ("_The last question and its answer are taken back._", "")
    );

    let told = now(&mut r, "/goal be done").await.0;
    assert!(
        told.starts_with("_There is no /goal in a comment. Here you have /clear"),
        "{told}"
    );
    // The session's agent heard nothing of it all.
    let all = r.w.model.asked();
    let its = all[begun..]
        .iter()
        .filter(|a| !a.to_string().contains("understand code"));
    assert_eq!(its.count(), 0);
}

#[tokio::test]
async fn a_question_is_answered_by_another_chat_at_once() {
    let look = "pwd; ls -A; git -C $HOME/work diff HEAD; cd $HOME/work && git log -1 --format=%s && rg -n two";
    let script = Script::new([says("Hello."), says("Taken out.")]).when(
        "am reviewing",
        [
            bash(look),
            says("a.txt:2 is the second of six."),
            says("Since the start."),
        ],
    );
    let begun = |w: &World| {
        let git = "git init -qb main && git add . && git -c user.name=J -c user.email=j@x commit -qm Counted && echo seven >> a.txt";
        let done = std::process::Command::new("sh")
            .args(["-c", git])
            .current_dir(w.path("work"))
            .status();
        assert!(done.unwrap().success());
    };
    let Some(mut r) = Rig::with(script, begun).await else {
        return;
    };
    r.w.write(
        "home/profiles/ask.md",
        "---\nof: ask\nmodel: quick\neffort: low\n---\n",
    );
    r.say("hi").await;
    r.idle().await;
    r.note(2, "two", "@ask why two?").await;
    let answered = |n: usize| move |e: &Event| matches!(e, Event::Notes { threads } if threads[0].stands == Stands::Answered && threads[0].said.len() == n);
    r.until(answered(2)).await;
    let all = r.all().await;
    let first = (false, "ask", "@ask why two?");
    let second = (true, "ask", "a.txt:2 is the second of six.");
    assert_eq!(told(&all[0]), [first, second]);
    assert_eq!(
        (all[0].with.as_str(), all[0].chat.is_empty()),
        ("ask", false)
    );

    // It is another model with a prompt of its own, and hears no more than it has to.
    let asked = r.w.model.asked();
    let its = asked
        .iter()
        .rfind(|a| a["model"] == "quick")
        .expect("its own model");
    let of = |role: &str| {
        let m = its["messages"].as_array().unwrap().iter();
        let m = m
            .filter(|m| m["role"] == role)
            .map(|m| m["content"].to_string());
        m.collect::<Vec<_>>().join("\n")
    };
    assert!(
        of("system").contains("You help somebody understand code"),
        "{}",
        of("system")
    );
    let user = of("user");
    let work = r.w.path("work").canonicalize().unwrap();
    let work = work.display();
    for part in [
        format!(
            "I am reviewing a change. The change is in the checkout {work}, on the branch main."
        ),
        format!("All of it: cd {work} && git diff "),
        format!("My question is about {work}/a.txt:2\\n> two\\n\\nwhy two?"),
    ] {
        assert!(user.contains(&part), "{part}: {user}");
    }
    // It works in an empty folder of its own.
    let own = r.w.path("home/spaces").canonicalize().unwrap();
    let own = std::fs::read_dir(own).unwrap().next().unwrap().unwrap();
    let own = own.path().display().to_string();
    assert!(
        of("system").contains(&format!("Working directory: {own}\\n")),
        "{}",
        of("system")
    );
    let saw = of("tool");
    assert!(
        saw.starts_with(&format!("\"{own}\\ndiff --git")) && saw.contains("Counted\\n"),
        "{saw}"
    );
    let tools: Vec<_> = its["tools"].as_array().unwrap().iter().collect();
    assert_eq!(tools.len(), 3, "{tools:?}");
    // It can look elsewhere, and has nobody to pass anything on to.
    let all = its.to_string();
    assert!(all.contains("- search-sessions: ") && !all.contains("- send-review: "));
    // The session's agent hears nothing of it, and nothing waits to be sent.
    let heard = |a: &Value| a["model"] != "quick" && a.to_string().contains("why two?");
    assert!(!r.w.model.asked().iter().any(heard));
    assert!(r.ask("notes.send", json!({})).await.is_err());

    // Another question goes to the same chat, which knows what was said.
    let reply = json!({"do": "reply", "id": 1, "text": "@ask since when?"});
    r.ask("notes.change", json!({"change": reply}))
        .await
        .unwrap();
    r.ask("notes.send", json!({"only": 1}))
        .await
        .expect("it is on its way");
    r.until(answered(4)).await;
    let last = r.w.model.asked().pop().unwrap();
    let last = last["messages"].to_string();
    assert!(
        last.contains("why two?") && last.contains("since when?"),
        "{last}"
    );

    // What nobody is named for goes to the session's agent, which gets all of it.
    let reply = json!({"do": "reply", "id": 1, "text": "then take it out"});
    r.ask("notes.change", json!({"change": reply}))
        .await
        .unwrap();
    assert_eq!(r.all().await[0].stands, Stands::Unsent);
    r.ask("notes.send", json!({"only": 1})).await.unwrap();
    r.idle().await;
    let got = r.w.model.last("user", None);
    assert!(
        got.contains("(@ask answered: Since the start.)\nthen take it out"),
        "{got}"
    );
    let all = r.all().await;
    assert_eq!(told(&all[0]).last(), Some(&(true, "", "Taken out.")));

    // A word of the code is no kind of chat, and one that nobody can take otherwise is refused.
    r.note(3, "three", "@param is missing").await;
    assert_eq!(r.all().await[1].stands, Stands::Unsent);
    let c = json!({"do": "add", "at": at(1), "code": "one", "text": "@! aks why"});
    let why = r
        .ask("notes.change", json!({"change": c}))
        .await
        .unwrap_err();
    assert!(
        why.contains("There is no @aks") && why.contains("@ask"),
        "{why}"
    );
    for text in ["@ask", "@side why?"] {
        let c = json!({"do": "add", "at": at(1), "code": "one", "text": text});
        assert!(r.ask("notes.change", json!({"change": c})).await.is_err());
    }
    // And it is no chat to begin beside the session.
    let open = OpenSession {
        beside: r.session.clone(),
        side: "ask".into(),
        ..OpenSession::default()
    };
    let why = r.client.open(&open).await.unwrap_err().to_string();
    assert!(why.contains("answers comments"), "{why}");

    // With the session its folder goes, whatever is in it.
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(format!("{own}/copy"), "x").unwrap();
    let (delete, close) = (
        json!({"sessions": [r.session]}),
        json!({"session": r.session}),
    );
    r.client.call("session.close", close).await.unwrap();
    r.client.call("session.delete", delete).await.unwrap();
    assert!(!std::path::Path::new(&own).exists());
    r.client.stop(true).await.unwrap();
}
