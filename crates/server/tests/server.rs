//! The server with real sessions: the Copilot runtime and a scripted model.

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{
    Command, Decision, Event, Happened, Keep, OpenSession, PROTOCOL, RpcError, socket_path,
};
use cheaphand_server::{Serving, serve};
use cheaphand_testkit::{Script, World, bash, says};
use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::timeout;

struct Rig {
    w: World,
    server: JoinHandle<()>,
}

/// A client and what it has seen.
struct Front {
    client: Client,
    events: Events,
    seen: Vec<(String, Happened)>,
}

impl Rig {
    async fn new(script: Script) -> Option<Self> {
        let w = World::new(script).await?;
        let s = Serving {
            home: w.path("home"),
            leave: false,
            build: "test".into(),
        };
        let server = tokio::spawn(async move { serve(s).await.expect("a server") });
        Some(Self { w, server })
    }

    async fn front(&self) -> Front {
        for _ in 0..500 {
            if let Ok((client, events)) = connect(&self.w.path("home")).await {
                return Front {
                    client,
                    events,
                    seen: Vec::new(),
                };
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the server doesn't answer");
    }

    fn new_session(&self) -> OpenSession {
        let cwd = self.w.path("work").display().to_string();
        OpenSession {
            cwd,
            env: self.w.env(),
            ..OpenSession::default()
        }
    }

    fn again(&self, id: &str) -> OpenSession {
        OpenSession {
            resume: id.into(),
            env: self.w.env(),
            ..OpenSession::default()
        }
    }

    async fn end(self, f: &Front) {
        assert_eq!(f.client.stop(true).await, Ok(true));
        timeout(Duration::from_secs(15), self.server)
            .await
            .expect("it ends")
            .unwrap();
        assert!(!socket_path(&self.w.path("home")).exists());
    }
}

impl Front {
    async fn until(&mut self, fits: impl Fn(&Event) -> bool) -> (String, Event) {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((s, h))) = got else {
                panic!("it never came. What did: {:#?}", self.seen)
            };
            self.seen.push((s.clone(), h.clone()));
            if fits(&h.event) {
                return (s, h.event);
            }
        }
    }

    async fn ready(&mut self) {
        self.until(|e| matches!(e, Event::Ready { .. })).await;
    }

    async fn idle(&mut self) -> String {
        self.until(|e| matches!(e, Event::Idle { .. })).await.0
    }

    async fn say(&self, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
    }
}

#[tokio::test]
async fn two_sessions_keep_apart() {
    let Some(r) = Rig::new(Script::new([says("1"), says("2"), says("3")])).await else {
        return;
    };
    let mut f = r.front().await;
    let a = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&a, "apple").await;
    f.idle().await;
    let b = f.client.open(&r.new_session()).await.unwrap().session;
    assert_ne!(a, b);
    f.ready().await;
    f.say(&b, "banana").await;
    f.idle().await;
    f.say(&a, "cherry").await;
    assert_eq!(f.idle().await, a);
    let asked = r.w.model.asked();
    assert!(!asked[1].to_string().contains("apple"));
    let last = asked[2].to_string();
    assert!(last.contains("apple") && last.contains("cherry") && !last.contains("banana"));
    let list = f.client.sessions("").await.unwrap().sessions;
    assert_eq!(
        list.iter()
            .map(|s| (s.title.as_str(), s.open))
            .collect::<Vec<_>>(),
        [("apple", true), ("banana", true)]
    );
    r.end(&f).await;
}

/// A client that joins a session at work sees what happened, and the session outlives the client
/// that opened it.
#[tokio::test]
async fn joining_a_session_at_work() {
    let Some(mut r) = Rig::new(Script::new([bash("echo joined"), says("ok")])).await else {
        return;
    };
    r.w.set("permissions", json!("ask"));
    r.w.set("ask", json!(["bash(echo:*)"]));
    let mut f = r.front().await;
    let mode = std::fs::metadata(socket_path(&r.w.path("home")))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&id, "go").await;
    f.until(|e| matches!(e, Event::Permission { .. })).await;
    drop(f);
    let mut g = r.front().await;
    assert!(g.client.open(&r.again(&id)).await.unwrap().joined);
    let (_, user) = g.until(|e| matches!(e, Event::User { .. })).await;
    assert_eq!(user, Event::User { text: "go".into() });
    let (_, p) = g.until(|e| matches!(e, Event::Permission { .. })).await;
    let Event::Permission { id: question, .. } = p else {
        unreachable!()
    };
    let yes = Command::Answer {
        id: question,
        decision: Decision::Once,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    };
    g.client.command(&id, &yes).await.unwrap();
    let (_, end) = g.until(|e| matches!(e, Event::ToolEnd { .. })).await;
    assert!(matches!(end, Event::ToolEnd { output, .. } if output.starts_with("joined")));
    g.idle().await;
    r.end(&g).await;
}

/// It is closed for good before it is opened again, however soon that is asked for.
#[tokio::test]
async fn closing_and_opening_again_at_once() {
    let Some(r) = Rig::new(Script::new([bash("echo 1 > a"), says("one"), says("two")])).await
    else {
        return;
    };
    let mut f = r.front().await;
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&id, "first").await;
    f.idle().await;
    f.client.close(&id).await.unwrap();
    let o = f.client.open(&r.again(&id)).await.unwrap();
    assert_eq!((o.session.as_str(), o.joined), (id.as_str(), false));
    f.ready().await;
    f.say(&id, "second").await;
    f.idle().await;
    assert!(
        r.w.model
            .asked()
            .last()
            .unwrap()
            .to_string()
            .contains("first")
    );
    let stops = f
        .seen
        .iter()
        .filter(|(_, h)| h.event == Event::Stopped)
        .count();
    assert_eq!(stops, 1);
    let path = f.client.export(&id, "").await.unwrap();
    assert!(path.ends_with("work/first.md"), "{path}");
    assert!(
        f.client
            .export(&id, "")
            .await
            .unwrap_err()
            .message
            .contains("already")
    );
    r.end(&f).await;
}

#[tokio::test]
async fn a_folder_has_to_be_trusted() {
    let Some(r) = Rig::new(Script::new([says("hi"), says("hi")])).await else {
        return;
    };
    r.w.write(
        "work/.agents/skills/greet/SKILL.md",
        "---\nname: greet\ndescription: How to greet\n---\nBe kind.\n",
    );
    r.w.write("work/AGENTS.md", "Always say please.\n");
    let mut f = r.front().await;
    let cwd = r.new_session().cwd;
    for trusted in [false, true] {
        let info = if trusted {
            f.client.trust(&cwd).await
        } else {
            f.client.folder(&cwd).await
        }
        .unwrap();
        assert_eq!(
            (info.trusted, info.has_files, info.skills.len()),
            (trusted, true, usize::from(trusted))
        );
        let id = f.client.open(&r.new_session()).await.unwrap().session;
        f.ready().await;
        f.say(&id, "hello").await;
        f.idle().await;
        let system = r.w.model.last("system", None);
        assert_eq!(system.contains("- greet: How to greet"), trusted);
        assert_eq!(system.contains("Always say please."), trusted);
    }
    r.end(&f).await;
}

#[tokio::test]
async fn requests_that_cant_be_done_say_why() {
    let t = tempfile::tempdir().unwrap();
    let s = Serving {
        home: t.path().into(),
        leave: true,
        build: "test".into(),
    };
    let server = tokio::spawn(serve(s.clone()));
    let mut there = None;
    while there.is_none() {
        there = connect(t.path()).await.ok();
        tokio::task::yield_now().await;
    }
    let (client, mut events) = there.unwrap();
    for (method, code, part) in [
        ("server.dance", RpcError::NO_METHOD, "no method"),
        (
            "session.prompt",
            RpcError::BAD_PARAMS,
            "\"session\" is missing",
        ),
        ("session.open", RpcError::BAD_PARAMS, "full path"),
        ("folder.info", RpcError::BAD_PARAMS, "full path"),
    ] {
        let e = client.call(method, json!({})).await.unwrap_err();
        assert!(
            e.code == code && e.message.contains(part),
            "{method}: {e:?}"
        );
    }
    let e = client.leave("nobody").await.unwrap_err();
    assert_eq!(e.message, "The session nobody isn't open.");
    let info = client.info().await.unwrap();
    assert_eq!(
        (info.protocol, info.sessions, info.build.as_str()),
        (PROTOCOL, 0, "test")
    );
    assert!(matches!(
        serve(s).await,
        Err(cheaphand_server::ServeError::Running)
    ));
    assert_eq!(client.stop(false).await, Ok(true));
    assert!(events.recv().await.is_none());
    server.await.unwrap().unwrap();
    assert!(client.info().await.is_err());
}

#[tokio::test]
async fn sessions_are_deleted_and_branches_get_a_folder() {
    let Some(r) = Rig::new(Script::new([says("1")])).await else {
        return;
    };
    let mut f = r.front().await;
    let a = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&a, "apple").await;
    f.idle().await;
    let delete = json!({"sessions": [a]});
    let e = f.client.call("session.delete", delete.clone()).await;
    assert!(e.unwrap_err().message.contains("is open"));
    f.client.close(&a).await.unwrap();
    // It takes a moment to write its files.
    let gone = async {
        while f
            .client
            .call("session.delete", delete.clone())
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(20), gone)
        .await
        .expect("it can be deleted");
    assert!(f.client.sessions("").await.unwrap().sessions.is_empty());
    let tree = json!({"cwd": r.w.path("work").display().to_string(), "name": "x"});
    let e = f.client.call("folder.worktree", tree).await.unwrap_err();
    assert!(
        e.message.contains("isn't in a Git repository"),
        "{}",
        e.message
    );
    r.end(&f).await;
}
