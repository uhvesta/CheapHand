//! The server with real sessions: the Copilot runtime and a scripted model.

use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

use cheaphand_client::{Client, Events, NoServer, Place, connect, join};
use cheaphand_protocol::{
    Command, Decision, Event, Happened, IntentState, IntentTo, Keep, OpenSession, PROTOCOL,
    Permissions, RpcError, Verdict, socket_path,
};
use cheaphand_server::{Serving, serve, serve_in};
use cheaphand_testkit::{Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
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
        Self::with(script, None).await
    }

    async fn with(script: Script, port: Option<u16>) -> Option<Self> {
        let w = World::new(script).await?;
        let s = Serving {
            home: w.path("home"),
            leave: false,
            port,
            build: "test".into(),
        };
        let env = w.env();
        let server = tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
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
            env: self.w.env().into(),
            ..OpenSession::default()
        }
    }

    fn again(&self, id: &str) -> OpenSession {
        OpenSession {
            resume: id.into(),
            env: self.w.env().into(),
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
        loop {
            let (session, _) = self.until(|e| matches!(e, Event::Idle { .. })).await;
            if self.seen.last().is_some_and(|(_, h)| h.agent.is_none()) {
                return session;
            }
        }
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
async fn a_new_server_ends_what_a_killed_one_left_running() {
    use std::os::unix::process::CommandExt;
    let mut left = std::process::Command::new("sleep");
    let mut left = left.arg("60").process_group(0).spawn().unwrap();
    let t = tempfile::tempdir().unwrap();
    let home = t.path().to_owned();
    std::fs::create_dir(home.join("running")).unwrap();
    let note = home.join("running").join(left.id().to_string());
    let now = cheaphand_core::now_ms();
    std::fs::write(&note, format!("{} {now}", i32::MAX)).unwrap();
    let s = Serving {
        home: home.clone(),
        leave: false,
        port: None,
        build: String::new(),
    };
    let server = tokio::spawn(serve(s));
    let end = tokio::task::spawn_blocking(move || left.wait().unwrap());
    let end = timeout(Duration::from_secs(20), end).await;
    assert!(!end.expect("it is ended").unwrap().success());
    while connect(&home).await.is_err() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    server.abort();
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

/// Who leaves doesn't take the session, nor its turn, from another window.
#[tokio::test]
async fn closing_one_window_leaves_the_other_alone() {
    let Some(r) = Rig::new(Script::new([bash("sleep 1"), says("done"), says("two")])).await else {
        return;
    };
    let mut f = r.front().await;
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    let mut g = r.front().await;
    assert!(g.client.open(&r.again(&id)).await.unwrap().joined);
    f.say(&id, "go").await;
    g.until(|e| matches!(e, Event::ToolStart { .. })).await;
    f.client.close(&id).await.unwrap();
    let (_, e) = g
        .until(|e| matches!(e, Event::Stopped | Event::Idle { .. }))
        .await;
    assert_eq!(e, Event::Idle { aborted: false });
    g.client.close(&id).await.unwrap();
    g.until(|e| matches!(e, Event::Stopped)).await;
    r.end(&g).await;
}

/// What waits shows in both windows. Each takes back into its own, and does what it was asked itself.
#[tokio::test]
async fn two_windows_share_what_waits() {
    let script = Script::new([bash("sleep 1"), says("ok"), bash("sleep 1"), says("fine")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    let mut g = r.front().await;
    g.client.open(&r.again(&id)).await.unwrap();
    let list =
        |n: usize| move |e: &Event| matches!(e, Event::Queue { list, .. } if list.len() == n);
    let later = |line: &str| Command::Later {
        line: line.into(),
        then: vec![],
        to: 0,
    };
    f.say(&id, "go").await;
    f.until(|e| matches!(e, Event::ToolStart { .. })).await;
    f.say(&id, "paint it").await;
    g.say(&id, "red").await;
    let joined =
        |e: &Event| matches!(e, Event::Queue { list, .. } if list[0].text == "paint it\nred");
    f.until(joined).await;
    g.until(joined).await;
    let back = Command::TakeBack { id: 0, to: 0 };
    g.client.command(&id, &back).await.unwrap();
    let (_, e) = g.until(|e| matches!(e, Event::TakenBack { .. })).await;
    assert!(matches!(e, Event::TakenBack { text, .. } if text == "paint it\nred"));
    f.until(list(0)).await;
    // Each has a command that it does itself. The one of a window that leaves holds nobody up.
    f.client.command(&id, &later("/rewind")).await.unwrap();
    g.client.command(&id, &later("/undo")).await.unwrap();
    f.say(&id, "go on").await;
    g.until(list(3)).await;
    g.client.leave(&id).await.unwrap();
    f.until(list(2)).await;
    let (_, e) = f.until(|e| matches!(e, Event::Due { .. })).await;
    let Event::Due { id: due, line, .. } = e else {
        unreachable!()
    };
    assert_eq!(line, "/rewind");
    f.client
        .command(&id, &Command::Done { id: due })
        .await
        .unwrap();
    f.until(|e| matches!(e, Event::User { text } if text == "go on"))
        .await;
    f.idle().await;
    let others = |(_, h): &(String, Happened)| {
        matches!(h.event, Event::TakenBack { .. })
            || matches!(&h.event, Event::Due { line, .. } if line != "/rewind")
    };
    assert!(!f.seen.iter().any(others));
    r.end(&f).await;
}

/// It works on what waits when its only window leaves, but for what that was to do.
#[tokio::test]
async fn what_waits_is_done_without_a_window() {
    let script = Script::new([bash("sleep 1"), says("ok"), says("fine")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&id, "go").await;
    f.until(|e| matches!(e, Event::ToolStart { .. })).await;
    let new = Command::Later {
        line: "/clear".into(),
        then: vec![],
        to: 0,
    };
    f.client.command(&id, &new).await.unwrap();
    f.client
        .command(
            &id,
            &Command::Prompt {
                text: "and then".into(),
                queue: true,
            },
        )
        .await
        .unwrap();
    f.client.leave(&id).await.unwrap();
    let from = std::time::Instant::now();
    while r.w.model.asked().len() < 3 {
        assert!(from.elapsed() < Duration::from_secs(20), "it wasn't said");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(r.w.model.last("user", None).contains("and then"));
    r.end(&f).await;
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
            (trusted, true, 4 + usize::from(trusted))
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
        port: None,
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
    // Somebody else looks at it.
    let g = r.front().await;
    assert!(g.client.open(&r.again(&a)).await.unwrap().joined);
    let e = f.client.call("session.delete", delete.clone()).await;
    let e = e.unwrap_err().message;
    assert!(
        e.ends_with("is open in another window. Close it there first."),
        "{e}"
    );
    assert!(!e.contains(&a), "{e}");
    g.client.leave(&a).await.unwrap();
    f.client.call("session.delete", delete).await.unwrap();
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

/// A port that nobody has.
async fn free_port() -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    l.local_addr().unwrap().port()
}

/// Whoever finds the port gets nowhere without the token, a page in a browser included.
#[tokio::test]
async fn a_port_wants_the_token() {
    let port = free_port().await;
    let Some(r) = Rig::with(Script::new([says("Hi.")]), Some(port)).await else {
        return;
    };
    let f = r.front().await;
    let at = r.w.path("home/token");
    assert!(at.exists(), "it is there as soon as the server is");
    // It has the port once it answers.
    f.client.sessions("").await.unwrap();
    let mode = std::fs::metadata(&at).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let token = r.w.read("home/token").trim().to_owned();
    let to = |token: &str| Place::Port {
        port,
        token: token.to_owned(),
    };
    for wrong in ["x", &token[1..], &format!("{token}x")] {
        let Err(NoServer::Far(why)) = join(&to(wrong), None, false, None).await else {
            panic!("{wrong} got in")
        };
        assert_eq!(why, "The token is wrong.");
    }
    let begin = "{\"jsonrpc\":\"2.0\",\"method\":\"link.begin\",\"params\":{\"link\":\"x\"}}\n";
    let ask = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"server.info\"}\n";
    for said in [
        "POST / HTTP/1.1\r\nHost: localhost\r\n\r\n",
        ask,
        begin,
        &format!("{{\"jsonrpc\":\"2.0\",\"method\":\"link.ping\"}}\n{ask}"),
        &"x".repeat(100_000),
    ] {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let _ = s.write_all(said.as_bytes()).await;
        let mut got = Vec::new();
        let _ = timeout(Duration::from_secs(5), s.read_to_end(&mut got))
            .await
            .expect("it is let go of");
        assert!(
            !String::from_utf8_lossy(&got).contains("version"),
            "{said:.40}"
        );
    }
    let (client, events) = join(&to(&token), None, false, None).await.unwrap();
    assert_eq!(client.far().unwrap().name, format!("localhost:{port}"));
    let mut g = Front {
        client,
        events,
        seen: Vec::new(),
    };
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    assert!(g.client.open(&r.again(&id)).await.unwrap().joined);
    g.ready().await;
    g.say(&id, "hello").await;
    g.idle().await;
    // The conversation comes as text, and is written where the client is.
    let dir = tempfile::tempdir().unwrap();
    let talk = dir.path().join("talk.md").display().to_string();
    assert_eq!(g.client.export(&id, &talk).await.unwrap(), talk);
    assert!(std::fs::read_to_string(&talk).unwrap().contains("Hi."));

    // A new server knows nothing of the client, which is told by the end of its events.
    let home = r.w.path("home");
    let Rig { w, server } = r;
    assert_eq!(f.client.stop(true).await, Ok(true));
    server.await.unwrap();
    let s = Serving {
        home,
        leave: false,
        port: Some(port),
        build: "test".into(),
    };
    let mut again = tokio::spawn(serve(s));
    let over = async { while g.events.recv().await.is_some() {} };
    tokio::select! {
        r = timeout(Duration::from_secs(20), over) => r.expect("its events end"),
        r = &mut again => panic!("the server doesn't start again: {r:?}"),
    }
    assert!(g.client.info().await.is_err());
    // The token is the same one, so the way in still is.
    let (client, _events) = join(&to(&token), None, false, None).await.unwrap();
    assert_eq!(client.stop(true).await, Ok(true));
    again.await.unwrap().unwrap();
    drop(w);
}

/// The wire is cut again and again, and the client sees all that one with a whole wire does.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_lost_or_doubled_by_a_cut() {
    let talk = says(&"word ".repeat(400)).paced(Duration::from_millis(5));
    let Some(r) = Rig::new(Script::new([bash("seq 200"), talk])).await else {
        return;
    };
    let mut f = r.front().await;
    // Somebody between the two who hangs up.
    let there = tempfile::tempdir().unwrap();
    let between = there.path().join("s");
    let l = tokio::net::UnixListener::bind(&between).unwrap();
    let to = socket_path(&r.w.path("home"));
    let cuts = tokio::spawn(async move {
        let mut n = 0;
        loop {
            let (mut near, _) = l.accept().await.unwrap();
            let mut far = tokio::net::UnixStream::connect(&to).await.unwrap();
            let both = tokio::io::copy_bidirectional_with_sizes(&mut near, &mut far, 700, 700);
            if n < 6 {
                n += 1;
                let _ = timeout(Duration::from_millis(400), both).await;
            } else {
                let _ = both.await;
            }
        }
    });
    let (client, events) = join(&Place::Socket(between), None, false, None)
        .await
        .unwrap();
    let cut = client.cut();
    let mut g = Front {
        client,
        events,
        seen: Vec::new(),
    };
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    assert!(g.client.open(&r.again(&id)).await.unwrap().joined);
    f.ready().await;
    g.ready().await;
    g.say(&id, "go").await;
    f.idle().await;
    g.idle().await;
    assert!(cut.has_changed().unwrap());
    let of = |f: &Front| {
        let all = f.seen.iter().map(|(_, h)| h.clone());
        let from = all.skip_while(|h| !matches!(h.event, Event::User { .. }));
        from.collect::<Vec<_>>()
    };
    assert_eq!(of(&f), of(&g));
    r.end(&f).await;
    cuts.abort();
}

#[tokio::test]
async fn plugins_are_managed_from_afar() {
    let Some(r) = Rig::new(Script::new([says("hi"), says("hi")])).await else {
        return;
    };
    let put = |f: &str, text: &str| r.w.write(f, text);
    put(
        "market/marketplace.json",
        r#"{"plugins": [{"name": "kit", "description": "For work", "source": "./kit"}]}"#,
    );
    put(
        "market/kit/plugin.json",
        r#"{"name": "kit", "version": "1"}"#,
    );
    put(
        "market/kit/skills/tidy/SKILL.md",
        "---\ndescription: Tidies up\n---\nTidy.\n",
    );
    put(
        "market/kit/tools/t.json",
        r#"{"description": "d", "command": "c"}"#,
    );
    put(
        "market/kit/hooks.json",
        r#"{"hooks": {"stop": [{"type": "command", "bash": "true"}]}}"#,
    );
    let mut f = r.front().await;
    let cwd = r.new_session().cwd;
    let call = |method: &str, mut params: Value| {
        params["cwd"] = json!(cwd);
        f.client.call(method, params)
    };
    let got = call("plugin.add", json!({"source": "../market"})).await;
    assert_eq!(
        got.unwrap(),
        json!({"plugin": null, "offers": [{"name": "kit", "description": "For work"}], "notes": []})
    );
    let added = call("plugin.add", json!({"source": "kit@../market"}))
        .await
        .unwrap();
    assert_eq!(added["plugin"]["brings"], "1 skill, 1 tool, 1 hook file");
    assert!(added["notes"][0].as_str().unwrap().contains("run as you"));
    let e = call("plugin.add", json!({"source": "kit@../market"})).await;
    assert!(e.unwrap_err().message.contains("already"));

    let list = call("plugin.list", json!({})).await.unwrap();
    let kit = &list["plugins"][0];
    assert_eq!(
        (
            &kit["on"],
            &kit["own"],
            &kit["skills"],
            &kit["tools"],
            &kit["hooks"]
        ),
        (
            &json!(true),
            &json!(true),
            &json!(["tidy"]),
            &json!(["t"]),
            &json!(1)
        )
    );
    let skills = call("skill.list", json!({})).await.unwrap();
    let tidy = skills["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "tidy");
    let tidy = tidy.unwrap();
    assert_eq!(
        (&tidy["from"], &tidy["plugin"], &tidy["on"]),
        (&json!("plugin"), &json!("kit"), &json!(true))
    );

    call("skill.switch", json!({"name": "tidy", "on": false}))
        .await
        .unwrap();
    let has = |i: cheaphand_protocol::FolderInfo| {
        (i.skills.iter().any(|s| s.name == "tidy"), i.plugins.len())
    };
    assert_eq!(has(f.client.folder(&cwd).await.unwrap()), (false, 1));
    call("skill.switch", json!({"name": "tidy", "on": true}))
        .await
        .unwrap();
    call("plugin.switch", json!({"name": "kit", "on": false}))
        .await
        .unwrap();
    assert_eq!(has(f.client.folder(&cwd).await.unwrap()), (false, 0));
    let list = call("plugin.list", json!({})).await.unwrap();
    assert_eq!(list["plugins"][0]["on"], false);
    call("plugin.switch", json!({"name": "kit", "on": true}))
        .await
        .unwrap();
    assert!(call("plugin.switch", json!({"name": "kit"})).await.is_err());

    let same = call("plugin.update", json!({})).await.unwrap();
    assert_eq!(same, json!({"updated": [], "same": ["kit"], "failed": {}}));
    put(
        "market/kit/plugin.json",
        r#"{"name": "kit", "version": "2"}"#,
    );
    let new = call("plugin.update", json!({"name": "kit"})).await.unwrap();
    assert_eq!(new["updated"], json!(["kit"]));
    call("plugin.remove", json!({"name": "kit"})).await.unwrap();
    assert!(call("plugin.remove", json!({"name": "kit"})).await.is_err());
    let list = call("plugin.list", json!({})).await.unwrap();
    assert_eq!(list["plugins"], json!([]));

    // What an open session began with it keeps, and one that is new goes by what there is.
    let id = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&id, "hello").await;
    f.idle().await;
    assert!(!r.w.model.last("system", None).contains("- tidy: "));
    r.end(&f).await;
}

/// What the model reads of who sent a message.
const OTHER: &str = "This message is from another session";

fn errand(session: &str, task: &str) -> cheaphand_testkit::Say {
    call("agent", json!({"task": task, "session": session}))
}

fn once(id: String, decision: Decision) -> Command {
    Command::Answer {
        id,
        decision,
        feedback: String::new(),
        rule: String::new(),
        keep: Keep::Session,
    }
}

fn asks(e: &Event) -> bool {
    matches!(e, Event::Permission { .. })
}

fn with(r: &Rig, permissions: Permissions) -> OpenSession {
    OpenSession {
        permissions: Some(permissions),
        ..r.new_session()
    }
}

/// The agent starts a session, which stands in the tree under its own and goes its own way: its
/// answer, what it used and a stop above don't pass between the two.
/// A session that rests hears of it from the server, whoever turned the servers off.
#[tokio::test]
async fn servers_go_off_in_every_open_session_at_once() {
    let Some(mut r) = Rig::new(Script::new([])).await else {
        return;
    };
    r.w.set("mcp_servers", json!({"kb": {"command": "false"}}));
    let (mut a, mut b) = (r.front().await, r.front().await);
    let one = a.client.open(&r.new_session()).await.unwrap().session;
    a.ready().await;
    let two = b.client.open(&r.new_session()).await.unwrap().session;
    b.ready().await;
    let is = |list: &[cheaphand_protocol::McpServer], own: bool| {
        list.iter()
            .any(|m| m.name == "kb" && m.off == own && m.status == "disabled")
    };
    let off = Command::McpSwitch {
        name: "kb".into(),
        on: false,
    };
    a.client.command(&one, &off).await.unwrap();
    let (s, _) = b
        .until(|e| matches!(e, Event::Mcp { list, off } if !off && is(list, true)))
        .await;
    assert_eq!(s, two);
    let on = Command::McpSwitch {
        name: "kb".into(),
        on: true,
    };
    b.client.command(&two, &on).await.unwrap();
    // The switch for all, as the settings page has it.
    let all = json!({"key": "mcp", "value": "false"});
    a.client.call("settings.set", all).await.unwrap();
    for f in [&mut a, &mut b] {
        f.until(|e| matches!(e, Event::Mcp { list, off } if *off && is(list, false)))
            .await;
    }
    // And as another program does it, or the user in the file.
    r.w.set("mcp", json!(true));
    r.w.set("mcp_off", json!(["kb"]));
    b.until(|e| matches!(e, Event::Mcp { list, off } if !off && is(list, true)))
        .await;
    let f = r.front().await;
    r.end(&f).await;
}

#[tokio::test]
async fn a_session_that_an_agent_starts_goes_its_own_way() {
    let script = Script::new([
        errand("new", "Look around."),
        says("It's on its way."),
        bash("sleep 9"),
    ])
    .when(OTHER, [bash("sleep 0.6; echo seen"), says("all quiet")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = f.client.open(&with(&r, Permissions::All)).await.unwrap();
    let main = main.session;
    f.ready().await;
    f.say(&main, "start a session that looks around").await;
    let (_, e) = f.until(|e| matches!(e, Event::Child { .. })).await;
    let Event::Child {
        child: session,
        title,
        ..
    } = e
    else {
        unreachable!()
    };
    assert_eq!(title, "Look around.");
    assert_eq!(f.idle().await, main, "it didn't wait");
    assert!(
        r.w.model
            .last("tool", None)
            .contains("don't come back here")
    );
    f.client.open(&r.again(&session)).await.unwrap();
    f.say(&main, "and now something long").await;
    f.until(|e| matches!(e, Event::ToolStart { args, .. } if args == "sleep 9"))
        .await;
    f.client.command(&main, &Command::Abort).await.unwrap();
    let done = |e: &Event| matches!(e, Event::Answer { text } if text == "all quiet");
    f.until(done).await;

    let of = |id: &str, fits: fn(&Event) -> bool| {
        let has = |(s, h): &&(String, Happened)| s == id && fits(&h.event);
        f.seen.iter().filter(has).count()
    };
    assert_eq!(of(&main, |e| matches!(e, Event::Told { .. })), 0);
    assert_eq!(of(&session, |e| matches!(e, Event::Told { .. })), 1);
    assert_eq!(
        of(
            &main,
            |e| matches!(e, Event::Answer { text } if text == "all quiet")
        ),
        0
    );
    let used = f.seen.iter().rev().find_map(|(s, h)| match h.event {
        Event::Usage { input, .. } if *s == main => Some(input),
        _ => None,
    });
    assert_eq!(used, Some(300), "only its own three requests count");
    let list = f.client.sessions("").await.unwrap().sessions;
    let entry = list.iter().find(|s| s.id == session).unwrap();
    assert_eq!(
        (
            entry.title.as_str(),
            entry.how.as_str(),
            &entry.about.parent
        ),
        ("Look around.", "agent", &main)
    );
    assert!(!r.w.model.asked().iter().any(|a| {
        let a = a.to_string();
        a.contains("something long") && a.contains("all quiet")
    }));
    r.end(&f).await;
}

/// Asked by its user, an agent finds any session by its title, tells it something and reads it.
#[tokio::test]
async fn a_session_is_told_by_its_title() {
    let script = Script::new([
        says("Noted."),
        errand("the docs", "Use v2."),
        says("Told."),
        errand("the docs", ""),
        says("Hm."),
        errand("nowhere", "x"),
        says("Hm."),
    ])
    .when(OTHER, [says("v2 it is")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let open = with(&r, Permissions::Ask);
    let docs = f.client.open(&open).await.unwrap().session;
    f.ready().await;
    f.say(&docs, "Write the docs").await;
    f.idle().await;
    let main = f.client.open(&open).await.unwrap().session;
    f.ready().await;
    f.say(&main, "tell the docs session to use v2").await;
    let (
        _,
        Event::Permission {
            id, tool, detail, ..
        },
    ) = f.until(asks).await
    else {
        unreachable!()
    };
    assert_eq!(tool, "session");
    assert_eq!(
        detail,
        "\"tell the docs session to use v2\" tells \"Write the docs\":\n\nUse v2."
    );
    f.client
        .command(&main, &once(id, Decision::Once))
        .await
        .unwrap();
    let mut idle = [f.idle().await, f.idle().await];
    idle.sort();
    let mut both = [docs.clone(), main.clone()];
    both.sort();
    assert_eq!(idle, both);

    f.say(&main, "tell it nothing").await;
    f.idle().await;
    let told = r.w.model.last("tool", None);
    assert!(told.contains("task is empty"), "{told}");

    f.say(&main, "tell nowhere").await;
    f.idle().await;
    let read = r.w.model.last("tool", None);
    assert!(
        read.starts_with("No session is called that.") && read.contains(&docs),
        "{read}"
    );
    r.end(&f).await;
}

/// A refusal starts nothing. What another session says isn't the user's word: it leads no further,
/// whatever runs without asking.
#[tokio::test]
async fn a_message_of_another_session_leads_no_further_by_itself() {
    let script = Script::new([
        errand("new", "Go."),
        errand("new", "Tell the others."),
        says("Good."),
    ])
    .when(OTHER, [errand("new", "Spread.")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = f.client.open(&with(&r, Permissions::Ask)).await.unwrap();
    let main = main.session;
    f.ready().await;
    f.say(&main, "start one").await;
    let (_, Event::Permission { id, .. }) = f.until(asks).await else {
        unreachable!()
    };
    f.client
        .command(&main, &once(id, Decision::Deny))
        .await
        .unwrap();
    f.idle().await;
    assert_eq!(f.client.sessions("").await.unwrap().sessions.len(), 1);

    let mode = Permissions::All;
    f.client
        .command(&main, &Command::Permissions { mode })
        .await
        .unwrap();
    f.say(&main, "start one").await;
    let (_, e) = f.until(|e| matches!(e, Event::Child { .. })).await;
    let Event::Child { child: session, .. } = e else {
        unreachable!()
    };
    f.client.open(&r.again(&session)).await.unwrap();
    let (who, Event::Permission { id, why, .. }) = f.until(asks).await else {
        unreachable!()
    };
    assert_eq!(who, session);
    assert!(why.starts_with("Another session's message"), "{why}");
    f.client
        .command(&session, &once(id, Decision::Deny))
        .await
        .unwrap();
    while f.idle().await != session {}
    assert_eq!(f.client.sessions("").await.unwrap().sessions.len(), 2);
    r.end(&f).await;
}

/// Nor by a sub-agent, whose task isn't the user's word either.
#[tokio::test]
async fn a_message_of_another_session_leads_no_further_by_a_sub_agent() {
    let look = "cheaphand sessions find tap";
    let script = Script::new([])
        .when(
            OTHER,
            [call("agent", json!({"task": "Find it."})), says("No.")],
        )
        .when("Find it.", [bash(look), says("Nothing.")])
        .when("start", [errand("new", "Go."), says("Good.")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = f.client.open(&with(&r, Permissions::All)).await.unwrap();
    f.ready().await;
    f.say(&main.session, "start one").await;
    let (_, e) = f.until(|e| matches!(e, Event::Child { .. })).await;
    let Event::Child { child, .. } = e else {
        unreachable!()
    };
    f.client.open(&r.again(&child)).await.unwrap();
    let (_, Event::Permission { detail, why, .. }) = f.until(asks).await else {
        unreachable!()
    };
    assert_eq!(detail, look);
    assert!(why.starts_with("Another session's message"), "{why}");
    r.end(&f).await;
}

/// A person puts an empty session under another. It works in the same folder, at any depth.
#[tokio::test]
async fn a_person_puts_a_session_under_another() {
    let Some(r) = Rig::new(Script::new([says("a"), says("b"), says("c")])).await else {
        return;
    };
    let mut f = r.front().await;
    let mut parent = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    f.say(&parent, "one").await;
    f.idle().await;
    for text in ["two", "three"] {
        let o = OpenSession {
            cwd: String::new(),
            parent: parent.clone(),
            ..r.new_session()
        };
        let id = f.client.open(&o).await.unwrap().session;
        f.ready().await;
        f.say(&id, text).await;
        f.idle().await;
        let list = f.client.sessions("").await.unwrap().sessions;
        let new = list.iter().find(|s| s.id == id).unwrap();
        let above = list.iter().find(|s| s.id == parent).unwrap();
        assert_eq!(
            (&new.about.parent, new.how.as_str(), &new.cwd),
            (&parent, "", &above.cwd)
        );
        parent = id;
    }
    let o = OpenSession {
        parent: "gone".into(),
        ..r.new_session()
    };
    assert!(f.client.open(&o).await.is_err());
    r.end(&f).await;
}

/// What a session with a turn behind it is called.
async fn talked(r: &Rig, f: &mut Front, o: &OpenSession, text: &str) -> String {
    let id = f.client.open(o).await.unwrap().session;
    f.until(|e| matches!(e, Event::Ready { .. })).await;
    f.say(&id, text).await;
    assert_eq!(f.idle().await, id);
    let _ = r;
    id
}

async fn entry(f: &Front, id: &str) -> cheaphand_protocol::SessionEntry {
    let all = f.client.sessions("").await.unwrap().sessions;
    all.into_iter().find(|s| s.id == id).expect("it is listed")
}

/// Looking at one that was put away changes nothing, and writing in it does.
#[tokio::test]
async fn an_archived_session_comes_back_with_what_is_said_in_it() {
    use cheaphand_protocol::Standing::{Archived, Open};
    let Some(r) = Rig::new(Script::new((0..3).map(|_| says("ok")))).await else {
        return;
    };
    let mut f = r.front().await;
    let plain = r.new_session();
    let id = talked(&r, &mut f, &plain, "hello").await;
    let away = json!({"session": id, "on": true});
    f.client.call("session.archive", away).await.unwrap();
    let mut other = r.front().await;
    let again = OpenSession {
        resume: id.clone(),
        ..plain
    };
    assert_eq!(other.client.open(&again).await.unwrap().session, id);
    assert_eq!(entry(&f, &id).await.about.standing, Archived);
    other.say(&id, "one more thing").await;
    let back = |e: &Event| matches!(e, Event::Note { text } if text.contains("It is back"));
    other.until(back).await;
    other.idle().await;
    assert_eq!(entry(&f, &id).await.about.standing, Open);
    r.end(&f).await;
}

/// The tree is its owner's: it is kept, it says no to what can't be, other windows hear of it, and
/// the model gets not a word of it.
#[tokio::test]
async fn what_is_kept_about_a_session_stays_with_people() {
    let Some(r) = Rig::new(Script::new((0..5).map(|_| says("ok")))).await else {
        return;
    };
    let mut f = r.front().await;
    let plain = r.new_session();
    let a = talked(&r, &mut f, &plain, "same words").await;
    // The next one has all there is before it is asked anything.
    let b = f.client.open(&plain).await.unwrap().session;
    f.ready().await;
    let mut other = r.front().await;
    other.client.sessions("").await.unwrap();
    let client = f.client.clone();
    let change = |id: &str, c: Value| {
        let p = json!({"session": id, "change": c});
        client.call("about.change", p)
    };
    for c in [
        json!({"do": "tag", "tag": "zebra", "on": true}),
        json!({"do": "attach", "target": "https://example.com/zebra"}),
        json!({"do": "attach", "target": "/tmp/zebra.log"}),
        json!({"do": "link", "session": a, "label": "zebra"}),
        json!({"do": "move", "parent": a}),
        json!({"do": "pin", "on": true}),
        json!({"do": "stand", "standing": "shelved"}),
    ] {
        change(&b, c).await.unwrap();
    }
    other.until(|e| matches!(e, Event::Sessions)).await;
    f.say(&b, "same words").await;
    f.idle().await;
    let asked = r.w.model.asked();
    // The time of the message is all that may differ.
    let timeless = |v: &Value, id: &str| {
        let t = v.to_string().replace(id, "ID");
        let (a, b) = t.split_once("<current_datetime>").expect("a time");
        format!("{a}{}", b.split_once('<').expect("its end").1)
    };
    assert_eq!(timeless(&asked[0], &a), timeless(&asked[1], &b));
    assert!(!asked[1].to_string().contains("zebra"));
    let kept = entry(&f, &b).await.about;
    assert_eq!(
        (kept.parent.as_str(), kept.tags.len(), kept.links.len()),
        (a.as_str(), 1, 1)
    );
    assert_eq!(
        (kept.attachments.len(), kept.past.len(), kept.pinned),
        (2, 6, true)
    );
    for (id, c, part) in [
        (&a, json!({"do": "move", "parent": b}), "under itself"),
        (&a, json!({"do": "move", "parent": a}), "under itself"),
        (&a, json!({"do": "move", "parent": "x"}), "no session x"),
        (
            &a,
            json!({"do": "link", "session": a, "label": ""}),
            "to itself",
        ),
        (
            &a,
            json!({"do": "attach", "target": "two words"}),
            "neither a link",
        ),
        (
            &"../x".to_owned(),
            json!({"do": "pin", "on": true}),
            "no session",
        ),
        (&a, json!({"do": "dance"}), "change"),
    ] {
        let e = change(id, c).await.unwrap_err();
        assert!(e.message.contains(part), "{part}: {}", e.message);
    }
    // Putting one away takes along what is under it, and it comes back as it was.
    let archive = |id: &str, on: bool| {
        f.client
            .call("session.archive", json!({"session": id, "on": on}))
    };
    let away = archive(&a, true).await.unwrap();
    assert_eq!(away["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(
        entry(&f, &b).await.about.standing,
        cheaphand_protocol::Standing::Archived
    );
    let back = archive(&a, false).await.unwrap();
    assert_eq!(back["sessions"].as_array().unwrap().len(), 2);
    let s = [
        entry(&f, &a).await.about.standing,
        entry(&f, &b).await.about.standing,
    ];
    use cheaphand_protocol::Standing::{Archived, Open, Shelved};
    assert_eq!(s, [Open, Shelved]);
    // One that went before stays when the other comes back.
    archive(&b, true).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    archive(&a, true).await.unwrap();
    archive(&a, false).await.unwrap();
    assert_eq!(entry(&f, &b).await.about.standing, Archived);
    r.end(&f).await;
}

/// A session with no folder gets one, those under it share it, and it goes with the last of them,
/// but not with work in it that is nowhere else.
#[tokio::test]
async fn a_session_gets_a_folder_of_its_own() {
    let script = Script::new([bash("pwd > here; pwd"), says("1"), says("2"), says("3")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let nowhere = || OpenSession {
        env: r.w.env().into(),
        ..OpenSession::default()
    };
    // One that nothing is said in leaves nothing behind.
    let spaces = std::fs::canonicalize(r.w.path("home"))
        .unwrap()
        .join("spaces");
    let count = || std::fs::read_dir(&spaces).map_or(0, Iterator::count);
    let id = f.client.open(&nowhere()).await.unwrap().session;
    f.ready().await;
    assert_eq!(count(), 1);
    f.client.close(&id).await.unwrap();
    while count() > 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let a = talked(&r, &mut f, &nowhere(), "go").await;
    let cwd = entry(&f, &a).await.cwd;
    assert!(cwd.starts_with(&spaces.display().to_string()), "{cwd}");
    assert_eq!(
        std::fs::read_to_string(format!("{cwd}/here"))
            .unwrap()
            .trim(),
        cwd
    );
    let info = f.client.folder(&cwd).await.unwrap();
    assert!(info.space);
    let under = OpenSession {
        parent: a.clone(),
        ..nowhere()
    };
    let b = talked(&r, &mut f, &under, "go").await;
    let b_is = entry(&f, &b).await;
    assert_eq!(
        (b_is.cwd.as_str(), b_is.about.parent.as_str()),
        (cwd.as_str(), a.as_str())
    );
    let losses = |ids: Vec<&String>| f.client.call("session.losses", json!({"sessions": ids}));
    assert_eq!(losses(vec![&a]).await.unwrap()["folders"], json!([]));
    let l = losses(vec![&a, &b]).await.unwrap();
    assert_eq!(l["folders"], json!([cwd]));
    assert!(l["losses"][0].as_str().unwrap().starts_with("here"));
    let delete = |id: &String, force: bool| {
        f.client
            .call("session.delete", json!({"sessions": [id], "force": force}))
    };
    delete(&a, false).await.unwrap();
    assert!(std::path::Path::new(&cwd).exists());
    let e = delete(&b, false).await.unwrap_err();
    assert!(e.message.contains("would be lost: here"), "{}", e.message);
    // One that nothing was said in yet is in no list, and works there all the same.
    let quiet = OpenSession {
        cwd: cwd.clone(),
        ..nowhere()
    };
    let quiet = f.client.open(&quiet).await.unwrap().session;
    assert_eq!(losses(vec![&b]).await.unwrap()["folders"], json!([]));
    f.client.close(&quiet).await.unwrap();
    while losses(vec![&b]).await.unwrap()["folders"] == json!([]) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    delete(&b, true).await.unwrap();
    assert!(!std::path::Path::new(&cwd).exists());
    r.end(&f).await;
}

/// How a session began: its model and what runs without asking.
async fn began(f: &mut Front, o: &OpenSession) -> (String, String, Permissions) {
    let id = f.client.open(o).await.unwrap().session;
    let (_, e) = f.until(|e| matches!(e, Event::Ready { .. })).await;
    let Event::Ready {
        model, permissions, ..
    } = e
    else {
        unreachable!()
    };
    (id, model, permissions)
}

/// What is set for new sessions holds for each of them, wherever it comes from, and those that are
/// open keep theirs. One that an agent starts is never freer than the session of that agent.
#[tokio::test]
async fn new_sessions_begin_as_the_settings_say() {
    let script = Script::new([
        errand("new", "Look around."),
        says("on its way"),
        errand("new", "Look around."),
        says("on its way"),
    ])
    .when(OTHER, [says("quiet"), says("quiet")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let client = f.client.clone();
    let set =
        |key: &str, value: &str| client.call("settings.set", json!({"key": key, "value": value}));
    // Another window looks as it is told to look here.
    let mut other = r.front().await;
    other.client.sessions("").await.unwrap();
    set("permissions", "ask").await.unwrap();
    other.until(|e| matches!(e, Event::Settings)).await;
    let (old, was, asks) = began(&mut f, &r.new_session()).await;
    assert_eq!(asks, Permissions::Ask);
    set("permissions", "edits").await.unwrap();
    set("model", "another").await.unwrap();
    let begins = ("another".to_owned(), Permissions::Edits);
    let (free, model, may) = began(&mut f, &with(&r, Permissions::All)).await;
    assert_eq!(
        (model.as_str(), may),
        ("another", Permissions::All),
        "what is asked for wins"
    );
    let (new, model, may) = began(&mut f, &r.new_session()).await;
    assert_eq!((model, may), begins);
    let under = OpenSession {
        parent: new.clone(),
        ..r.new_session()
    };
    let (_, model, may) = began(&mut f, &under).await;
    assert_eq!((model, may), begins, "one that a person starts under it");

    // A file that can't be read stays as it is, and whoever would change it hears so.
    let good = r.w.read("home/config.json");
    r.w.write("home/config.json", "{ \"model\": ");
    let why = set("model", "third").await.unwrap_err().message;
    assert!(why.starts_with("Nothing was changed"), "{why}");
    assert!(why.contains("config.json: it isn't valid JSON"), "{why}");
    assert_eq!(r.w.read("home/config.json"), "{ \"model\": ");
    r.w.write("home/config.json", &good);

    // Those that agents start: from a freer session, and from a stricter one.
    for (by, want) in [(&free, Permissions::Edits), (&old, Permissions::Ask)] {
        f.say(by, "start a session that looks around").await;
        let e = f
            .until(|e| matches!(e, Event::Child { .. } | Event::Permission { .. }))
            .await;
        let e = if let (s, Event::Permission { id, .. }) = &e {
            let yes = Command::Answer {
                id: id.clone(),
                decision: Decision::Once,
                feedback: String::new(),
                rule: String::new(),
                keep: Keep::Session,
            };
            f.client.command(s, &yes).await.unwrap();
            f.until(|e| matches!(e, Event::Child { .. })).await
        } else {
            e
        };
        let (_, Event::Child { child, .. }) = e else {
            unreachable!()
        };
        f.idle().await;
        let (_, model, may) = began(&mut f, &r.again(&child)).await;
        assert_eq!((model.as_str(), may), ("another", want));
    }
    // One that was open before is as it was, also when it is opened again.
    let (_, model, may) = began(&mut f, &r.again(&old)).await;
    assert_eq!((model, may), (was, Permissions::Ask));
    r.end(&f).await;
}

/// A session whose turn ends while nobody looks is unread until somebody does, and as long as its
/// user says so.
#[tokio::test]
async fn a_session_is_unread_until_it_was_looked_at() {
    let Some(r) = Rig::new(Script::new((0..6).map(|_| says("ok")))).await else {
        return;
    };
    let mut f = r.front().await;
    let a = talked(&r, &mut f, &r.new_session(), "one").await;
    let e = entry(&f, &a).await;
    assert!(e.about.unread >= e.created && e.created > 0);
    assert_eq!(e.about.turns, 1);
    f.say(&a, "two").await;
    f.idle().await;
    let other = r.front().await;
    let o = other.client.open(&r.again(&a)).await.unwrap();
    assert_eq!((o.joined, o.turns), (true, 2));
    let client = other.client.clone();
    let look = |on: bool| client.call("session.look", json!({"session": a, "on": on}));
    let mark = |on: bool| {
        let change = json!({"do": "unread", "on": on});
        client.call("about.change", json!({"session": a, "change": change}))
    };
    look(true).await.unwrap();
    assert_eq!(entry(&f, &a).await.about.unread, 0);
    f.say(&a, "three").await;
    f.idle().await;
    assert_eq!(
        entry(&f, &a).await.about.unread,
        0,
        "it is before their eyes"
    );
    mark(true).await.unwrap();
    look(true).await.unwrap();
    let about = entry(&f, &a).await.about;
    assert!(about.unread > 0 && about.turns == 0 && about.past.is_empty());
    look(false).await.unwrap();
    look(true).await.unwrap();
    assert_eq!(entry(&f, &a).await.about.unread, 0, "they came back to it");
    mark(true).await.unwrap();
    mark(false).await.unwrap();
    assert_eq!(entry(&f, &a).await.about.unread, 0);
    // One that is gone sees nothing more.
    drop(client);
    drop(other);
    f.client
        .call("session.look", json!({"session": "x", "on": true}))
        .await
        .unwrap();
    f.say(&a, "four").await;
    f.idle().await;
    r.end(&f).await;
}

/// Whoever joins a session at work hears for how long that has gone on.
#[tokio::test]
async fn a_turn_says_how_long_it_has_gone_on() {
    let Some(r) = Rig::new(Script::new([bash("sleep 9"), says("done")])).await else {
        return;
    };
    let mut f = r.front().await;
    let s = f.client.open(&r.new_session()).await.unwrap();
    assert_eq!(s.works, 0);
    f.ready().await;
    let from = Instant::now();
    f.say(&s.session, "one").await;
    f.until(|e| matches!(e, Event::Busy)).await;
    let seen = Instant::now();
    f.until(|e| matches!(e, Event::ToolStart { .. })).await;
    let (least, other) = (seen.elapsed(), r.front().await);
    let o = other.client.open(&r.again(&s.session)).await.unwrap();
    let works = Duration::from_millis(o.works);
    assert!(
        works + Duration::from_millis(1) >= least && works <= from.elapsed(),
        "{works:?}"
    );
    f.client.command(&s.session, &Command::Abort).await.unwrap();
    f.idle().await;
    let o = other.client.open(&r.again(&s.session)).await.unwrap();
    assert_eq!(o.works, 0);
    drop(other);
    r.end(&f).await;
}

/// The chat beside a session, as a front end asks for it.
fn beside(r: &Rig, main: &str, side: &str) -> OpenSession {
    OpenSession {
        beside: main.into(),
        side: side.into(),
        env: r.w.env().into(),
        ..OpenSession::default()
    }
}

fn pinned(e: &Event) -> bool {
    matches!(
        e,
        Event::Intent {
            state: IntentState::Pinned,
            ..
        }
    )
}

fn requests(r: &Rig, with: &str) -> Vec<String> {
    let all = r.w.model.asked().into_iter().map(|v| v.to_string());
    all.filter(|t| t.contains(with)).collect()
}

const SIDE: &str = "This is a chat beside";

/// What the user forbids in the session doesn't run by way of a chat beside it.
#[tokio::test]
async fn a_chat_beside_a_session_may_do_no_more_than_it() {
    let script = Script::new([says("Hello.")]).when(SIDE, [bash("touch made"), says("Tried.")]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.w.set("permissions", json!("all"));
    let mut f = r.front().await;
    let main = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    let is = |p| move |e: &Event| matches!(e, Event::Mode { permissions, .. } if *permissions == p);
    let mode = Command::Permissions {
        mode: Permissions::Ask,
    };
    f.client.command(&main, &mode).await.unwrap();
    f.until(is(Permissions::Ask)).await;
    // Nothing was said there yet, so no file tells of it.
    let o = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    let (_, ready) = f.until(|e| matches!(e, Event::Ready { .. })).await;
    let asks_first = |e: &Event| matches!(e, Event::Ready { permissions, .. } if *permissions == Permissions::Ask);
    assert!(asks_first(&ready), "{ready:?}");
    f.client.leave(&o.session).await.unwrap();

    let mode = Command::Permissions {
        mode: Permissions::All,
    };
    f.client.command(&main, &mode).await.unwrap();
    f.say(&main, "hi").await;
    f.idle().await;
    let deny = Command::Rule {
        verdict: Verdict::Deny,
        rule: "bash(touch:*)".into(),
        keep: Keep::Session,
        remove: false,
    };
    f.client.command(&main, &deny).await.unwrap();
    f.until(|e| matches!(e, Event::Rules { .. })).await;
    let new = OpenSession {
        anew: true,
        ..beside(&r, &main, "side")
    };
    let o = f.client.open(&new).await.unwrap();
    f.ready().await;
    f.say(&o.session, "make it").await;
    assert_eq!(f.idle().await, o.session);
    assert!(!r.w.path("work/made").exists());
    r.end(&f).await;
}

/// It goes by the rules of the session as they are, before anything was said there, and while it is
/// open itself, and they stay that session's.
#[tokio::test]
async fn a_chat_beside_a_session_follows_what_is_forbidden_there() {
    let tries = [bash("touch made"), says("Tried.")];
    let script =
        Script::new([says("Hello.")]).when(SIDE, [tries.clone(), tries.clone(), tries].concat());
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.w.set("permissions", json!("all"));
    let mut f = r.front().await;
    let main = f.client.open(&r.new_session()).await.unwrap().session;
    f.ready().await;
    let made = r.w.path("work/made");
    let deny = |keep, remove| Command::Rule {
        verdict: Verdict::Deny,
        rule: "bash(touch:*)".into(),
        keep,
        remove,
    };
    let rules = |e: &Event| matches!(e, Event::Rules { .. });
    let is = |p| move |e: &Event| matches!(e, Event::Mode { permissions, .. } if *permissions == p);
    let mode = |mode| Command::Permissions { mode };

    // Nothing was said there yet, so no file tells of it.
    f.client
        .command(&main, &deny(Keep::Session, false))
        .await
        .unwrap();
    f.until(rules).await;
    let side = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    let side = side.session;
    f.ready().await;
    f.say(&side, "make it").await;
    assert_eq!(f.idle().await, side);
    assert!(!made.exists());

    // It isn't lifted by the chat, and is there once it is in the session.
    f.client
        .command(&side, &deny(Keep::Session, true))
        .await
        .unwrap();
    f.until(|e| matches!(e, Event::Note { text } if text.contains("Lift it there")))
        .await;
    let saved = cheaphand_core::load_session(&r.w.path("home"), &side).unwrap();
    assert_eq!(saved.rules, []);
    f.client
        .command(&main, &deny(Keep::Session, true))
        .await
        .unwrap();
    f.until(rules).await;
    f.say(&side, "make it").await;
    f.idle().await;
    assert!(made.exists());

    // What is forbidden for all, and how much is asked about, holds there at once too.
    std::fs::remove_file(&made).unwrap();
    f.client
        .command(&main, &deny(Keep::User, false))
        .await
        .unwrap();
    f.until(rules).await;
    f.say(&side, "make it").await;
    f.idle().await;
    assert!(!made.exists());
    f.client
        .command(&main, &mode(Permissions::Ask))
        .await
        .unwrap();
    for _ in 0..2 {
        f.until(is(Permissions::Ask)).await;
    }
    f.client
        .command(&side, &mode(Permissions::All))
        .await
        .unwrap();
    f.until(|e| matches!(e, Event::Note { text } if text.contains("no more than the session")))
        .await;
    r.end(&f).await;
}

/// Opened again, it asks as the session does by then.
#[tokio::test]
async fn a_chat_beside_a_session_isnt_looser_when_it_is_opened_again() {
    let script = Script::new([says("Hello.")]).when(SIDE, [says("Aside.")]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.w.set("permissions", json!("all"));
    let mut f = r.front().await;
    let main = talked(&r, &mut f, &r.new_session(), "hi").await;
    let side = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    f.ready().await;
    f.say(&side.session, "and?").await;
    f.idle().await;
    f.client.close(&side.session).await.unwrap();
    f.until(|e| matches!(e, Event::Stopped)).await;
    let mode = Command::Permissions {
        mode: Permissions::Ask,
    };
    f.client.command(&main, &mode).await.unwrap();
    f.until(|e| matches!(e, Event::Mode { .. })).await;
    let again = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    assert_eq!((&again.session, again.joined), (&side.session, false));
    let (_, ready) = f.until(|e| matches!(e, Event::Ready { .. })).await;
    let asks = matches!(ready, Event::Ready { permissions, .. } if permissions == Permissions::Ask);
    assert!(asks, "{ready:?}");
    r.end(&f).await;
}

#[tokio::test]
async fn a_chat_beside_a_session_reads_it_and_leaves_it_alone() {
    let script = Script::new([
        bash("seq 1 6000"),
        says("Counted to 6000."),
        says("Main again."),
    ])
    .when(
        SIDE,
        [
            says("It counted."),
            bash("grep -c 2999 $SAID"),
            says("Looked."),
            says("Third."),
            says("Fourth."),
        ],
    );
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = talked(&r, &mut f, &r.new_session(), "count, please").await;
    let whole = r.w.model.asked().pop().unwrap().to_string().len();

    let o = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    assert!(!o.joined && o.session != main);
    f.ready().await;
    f.say(&o.session, "what did it do?").await;
    assert_eq!(f.idle().await, o.session);
    let first = requests(&r, SIDE).pop().unwrap();
    assert!(
        first.contains("Counted to 6000.") && !first.contains("2999") && first.len() < 4_500,
        "{first}"
    );
    println!("whole {whole}, side {}", first.len());
    assert!(first.len() < whole, "{} of {whole}", first.len());

    // It can look up the rest without a question.
    f.say(&o.session, "was 2999 there?").await;
    assert_eq!(f.idle().await, o.session);
    assert!(!f.seen.iter().any(|(_, h)| asks(&h.event)));
    assert!(
        r.w.model.last("tool", None).starts_with('1'),
        "{}",
        r.w.model.last("tool", None)
    );

    // Nobody lists it, and the session heard nothing.
    let list = f.client.sessions("").await.unwrap();
    assert_eq!(list.sessions.len(), 1);
    f.say(&main, "go on").await;
    assert_eq!(f.idle().await, main);
    let last = r.w.model.asked().pop().unwrap().to_string();
    assert!(!last.contains("It counted.") && !last.contains(SIDE));

    // Closed and opened again it is the same, with all that was said, also by another window and
    // after a restart.
    f.client.leave(&o.session).await.unwrap();
    let mut g = r.front().await;
    let again = g.client.open(&beside(&r, &main, "side")).await.unwrap();
    g.until(|e| matches!(e, Event::Answer { text } if text == "Looked."))
        .await;
    if !again.joined {
        g.ready().await;
    }
    assert_eq!(again.session, o.session);
    g.say(&o.session, "and now?").await;
    g.idle().await;
    let last = r.w.model.asked().pop().unwrap().to_string();
    assert_eq!(last.matches(SIDE).count(), 1, "it is told once where it is");
    assert!(last.contains(" lines now."), "{last}");

    // Another one is begun only when it is asked for, and an intent has a chat of its own.
    let new = OpenSession {
        anew: true,
        ..beside(&r, &main, "side")
    };
    let new = g.client.open(&new).await.unwrap();
    assert_ne!(new.session, o.session);
    let i = g.client.open(&beside(&r, &main, "intent")).await.unwrap();
    assert!(i.session != new.session && i.session != o.session);
    assert!(
        g.client
            .open(&beside(&r, &i.session, "side"))
            .await
            .is_err()
    );
    assert!(g.client.open(&beside(&r, "nobody", "side")).await.is_err());

    // They go with it.
    drop(g);
    f.client.leave(&main).await.unwrap();
    let ids = [main.clone()];
    for _ in 0..100 {
        if f.client
            .call("session.delete", json!({"sessions": ids, "force": true}))
            .await
            .is_ok()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let left = std::fs::read_dir(r.w.path("home/sessions"))
        .unwrap()
        .count();
    assert_eq!(left, 0);
    r.end(&f).await;
}

async fn chats(f: &Front, main: &str) -> Vec<cheaphand_protocol::SessionEntry> {
    let v = f.client.call("session.list", json!({"beside": main})).await;
    let list: cheaphand_protocol::SessionList = serde_json::from_value(v.unwrap()).unwrap();
    list.sessions
}

/// Several chats beside a session, each with its own model, that are closed, found again, emptied,
/// summarized and deleted, while the session hears of none of it.
#[tokio::test]
async fn side_chats_are_kept_apart_from_the_session_and_found_again() {
    let script = Script::new([says("Main one."), says("Main two.")]).when(
        SIDE,
        [
            says("First."),
            says("Second."),
            says("Third."),
            says("Fourth."),
            says("Fifth."),
        ],
    );
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = talked(&r, &mut f, &r.new_session(), "begin").await;
    let model = r.w.model.asked()[0]["model"].clone();
    assert!(chats(&f, &main).await.is_empty());

    // Another model answers there, and the session keeps its own.
    let first = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    f.ready().await;
    let quick = Command::Model {
        id: "quick".into(),
        effort: String::new(),
    };
    f.client.command(&first.session, &quick).await.unwrap();
    f.until(|e| matches!(e, Event::ModelChanged { .. })).await;
    f.say(&first.session, "the first question").await;
    assert_eq!(f.idle().await, first.session);
    assert_eq!(r.w.model.asked().last().unwrap()["model"], "quick");
    f.say(&main, "go on").await;
    assert_eq!(f.idle().await, main);
    assert_eq!(r.w.model.asked().last().unwrap()["model"], model);

    // Emptied: another with nothing of the first.
    f.client.leave(&first.session).await.unwrap();
    let anew = OpenSession {
        anew: true,
        model: "deep".into(),
        ..beside(&r, &main, "side")
    };
    let second = f.client.open(&anew).await.unwrap();
    f.ready().await;
    assert_ne!(second.session, first.session);
    let known: Vec<_> = chats(&f, &main).await.into_iter().map(|s| s.id).collect();
    assert_eq!(known, [first.session.as_str()], "an empty one isn't listed");
    f.say(&second.session, "the second question").await;
    assert_eq!(f.idle().await, second.session);
    let asked = r.w.model.asked().pop().unwrap();
    assert_eq!(asked["model"], "deep");
    assert!(!asked.to_string().contains("the first question"));

    // Summarized with words of one's own, there alone.
    let compact = Command::Compact {
        focus: String::new(),
        with: "it was the second".into(),
        label: String::new(),
        from: String::new(),
        to: String::new(),
        show: false,
    };
    let main_log = std::fs::read(r.w.path("home/sessions").join(&main).join("context.jsonl"));
    f.client.command(&second.session, &compact).await.unwrap();
    let (of, _) = f.until(|e| matches!(e, Event::Pill { .. })).await;
    assert_eq!(of, second.session);
    f.say(&second.session, "and then?").await;
    assert_eq!(f.idle().await, second.session);
    let asked = r.w.model.asked().pop().unwrap().to_string();
    assert!(
        asked.contains("it was the second") && !asked.contains("Second."),
        "{asked}"
    );
    assert_eq!(
        std::fs::read(r.w.path("home/sessions").join(&main).join("context.jsonl")).ok(),
        main_log.ok()
    );

    // Both are found again by another window after a restart of theirs, each with its model.
    f.client.leave(&second.session).await.unwrap();
    let mut g = r.front().await;
    let known: Vec<_> = chats(&g, &main)
        .await
        .into_iter()
        .map(|s| (s.title, s.model, s.how))
        .collect();
    let want = [
        ("the second question", "deep"),
        ("the first question", "quick"),
    ];
    let want = want.map(|(t, m)| (t.to_owned(), m.to_owned(), "side".to_owned()));
    assert_eq!(known, want);
    let earlier = |id: &str, main: &str| OpenSession {
        resume: id.into(),
        ..beside(&r, main, "side")
    };
    let back = g
        .client
        .open(&earlier(&first.session, &main))
        .await
        .unwrap();
    assert_eq!(back.session, first.session);
    g.until(|e| matches!(e, Event::Answer { text } if text == "First."))
        .await;
    if !back.joined {
        g.ready().await;
    }
    g.say(&first.session, "again").await;
    g.idle().await;
    let asked = r.w.model.asked().pop().unwrap();
    assert_eq!(asked["model"], "quick");
    assert!(asked.to_string().contains("the first question"));
    // One that is another session's isn't this one's, and neither is the session itself.
    let other = talked(&r, &mut g, &r.new_session(), "other").await;
    for (id, main) in [(&first.session, &other), (&main, &main)] {
        assert!(g.client.open(&earlier(id, main)).await.is_err());
    }

    // One that another window has open isn't deleted under it, and one that goes takes nothing
    // along.
    let gone = json!({"sessions": [first.session], "force": true});
    let why = f.client.call("session.delete", gone.clone()).await;
    assert!(why.unwrap_err().message.contains("another window"));
    g.client.call("session.delete", gone).await.unwrap();
    let left: Vec<_> = chats(&g, &main).await.into_iter().map(|s| s.id).collect();
    assert_eq!(left, [second.session.as_str()]);
    assert_eq!(g.client.sessions("").await.unwrap().sessions.len(), 2);
    drop(g);
    r.end(&f).await;
}

/// A rewind goes on as another session, which has the chats that were beside it.
#[tokio::test]
async fn side_chats_go_along_with_a_rewind() {
    let script = Script::new([says("One."), says("Two.")]).when(SIDE, [says("Aside.")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = talked(&r, &mut f, &r.new_session(), "one").await;
    f.say(&main, "two").await;
    f.idle().await;
    let side = f.client.open(&beside(&r, &main, "side")).await.unwrap();
    f.ready().await;
    f.say(&side.session, "what was it?").await;
    f.idle().await;
    f.client.command(&main, &Command::Points).await.unwrap();
    let (_, e) = f.until(|e| matches!(e, Event::Points { .. })).await;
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
    let (_, e) = f.until(|e| matches!(e, Event::Moved { .. })).await;
    let Event::Moved { to: now, .. } = e else {
        unreachable!()
    };
    assert_ne!(now, main);
    f.client.open(&r.again(&now)).await.unwrap();
    f.ready().await;
    let there = f.client.open(&beside(&r, &now, "side")).await.unwrap();
    assert_eq!(there.session, side.session);
    let ids: Vec<_> = chats(&f, &now).await.into_iter().map(|s| s.id).collect();
    assert_eq!(ids, [side.session]);
    assert!(chats(&f, &main).await.is_empty());
    r.end(&f).await;
}

#[tokio::test]
async fn an_intent_is_worked_out_beside_and_pinned() {
    let one = "Is this it?\n\n```intent\nWhat: bills for shops\nDone when: they print\n```";
    let two = "Then so:\n\n```intent\nWhat: bills for all\nDone when: they print\n```";
    let script = Script::new([says("Hello."), says("On it."), says("More.")]).when(
        SIDE,
        [
            says("What is it for?"),
            says(one),
            says("Fine."),
            says(two),
            cheaphand_testkit::Say::fails(400, "no such thing"),
        ],
    );
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let main = talked(&r, &mut f, &r.new_session(), "hello").await;
    let i = f
        .client
        .open(&beside(&r, &main, "intent"))
        .await
        .unwrap()
        .session;
    f.ready().await;
    f.say(&i, "bills, I think").await;
    f.idle().await;
    let spec = |args: &str| Command::Run {
        name: "intent".into(),
        args: args.into(),
    };
    f.client.command(&i, &spec("for shops")).await.unwrap();
    let of_main = |f: &Front| f.seen.last().is_some_and(|(s, _)| *s == main);
    // The session keeps the draft, and its agent hears nothing of it. The chat may be done before
    // or after that.
    let (mut kept, mut done) = (false, false);
    while !(kept && done) {
        let (_, e) = f
            .until(|e| matches!(e, Event::Intent { .. } | Event::Idle { .. }))
            .await;
        match e {
            Event::Intent { state, draft, .. } if of_main(&f) => {
                assert_eq!(state, IntentState::None);
                assert_eq!(draft, "What: bills for shops\nDone when: they print");
                kept = true;
            }
            Event::Idle { .. } => done |= f.seen.last().is_some_and(|(s, _)| *s == i),
            _ => {}
        }
    }
    let intent = |to, text: &str| Command::Intent {
        to,
        text: text.into(),
    };
    // By hand something else, which the chat goes on from.
    let mine = "What: bills for MY shops\nDone when: they print";
    f.client
        .command(&main, &intent(IntentTo::Draft, mine))
        .await
        .unwrap();
    f.until(|e| matches!(e, Event::Intent { draft, .. } if draft == mine))
        .await;
    f.say(&i, "I changed it").await;
    while f.idle().await != i {}
    let last = requests(&r, SIDE).pop().unwrap();
    assert!(
        last.contains("bills for MY shops") && last.contains("by the user's hand"),
        "{last}"
    );
    f.client
        .command(&main, &intent(IntentTo::Pin, ""))
        .await
        .unwrap();
    f.until(pinned).await;
    f.say(&main, "begin").await;
    while f.idle().await != main {}
    let last = r.w.model.asked().pop().unwrap().to_string();
    assert_eq!(last.matches("bills for MY shops").count(), 1);
    assert!(
        !last.contains("What is it for?"),
        "only the intent gets there"
    );

    // Another version is a draft until it is pinned.
    f.client.command(&i, &spec("for all, then")).await.unwrap();
    f.until(|e| matches!(e, Event::Intent { state: IntentState::Pinned, draft, .. } if draft.contains("for all"))).await;
    // When the model fails it says so there, and the draft stays.
    f.say(&i, "and?").await;
    f.until(|e| matches!(e, Event::Error { .. })).await;
    assert_eq!(f.seen.last().unwrap().0, i);
    f.client
        .command(&main, &intent(IntentTo::Pin, ""))
        .await
        .unwrap();
    f.until(|e| matches!(e, Event::Intent { text, state: IntentState::Pinned, .. } if text.contains("for all"))).await;
    r.end(&f).await;
}

#[tokio::test]
async fn a_damaged_record_is_not_a_lost_session() {
    let Some(r) = Rig::new(Script::new([says("One."), says("Two.")])).await else {
        return;
    };
    let mut f = r.front().await;
    let id = talked(&r, &mut f, &r.new_session(), "first").await;
    f.client.leave(&id).await.unwrap();
    let record = format!("home/sessions/{id}/session.json");
    r.w.write(&record, "rubbish");
    let e = entry(&f, &id).await;
    assert_eq!(e.title, format!("Damaged session {}", &id[..8]));
    // It shows in every folder, since nobody knows its own.
    let here = f.client.sessions("/no/such").await.unwrap();
    assert_eq!(here.sessions.len(), 1);
    f.client.open(&r.again(&id)).await.unwrap();
    f.until(|e| matches!(e, Event::Note { text } if text.contains("can't be read") && text.contains(&id)))
        .await;
    f.until(|e| matches!(e, Event::Answer { text } if text == "One."))
        .await;
    f.say(&id, "second").await;
    f.until(|e| matches!(e, Event::Answer { text } if text == "Two."))
        .await;
    f.idle().await;
    assert!(r.w.read(&record).starts_with('{'));
    assert_eq!(r.w.read(&format!("{record}.damaged")), "rubbish");
}

/// Every file under a folder with what is in it.
fn files_in(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(files_in(&e.path()));
        } else {
            out.push((e.path(), std::fs::read(e.path()).unwrap()));
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn a_session_of_copilot_cli_goes_on_here_in_a_copy() {
    let script = Script::new([says("Twice, as I said."), says("Still twice.")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let id = "e7ed0988-3ade-4331-9ef7-1fd34f9749e7";
    let work = std::fs::canonicalize(r.w.path("work")).unwrap();
    let event = |kind: &str, n: u32, data: Value| {
        let of = (n > 0).then(|| format!("00000000-0000-4000-8000-{:012}", n - 1));
        let e = json!({"type": kind, "data": data, "id": format!("00000000-0000-4000-8000-{n:012}"), "timestamp": "2026-12-25T10:00:00.000Z", "parentId": of});
        format!("{e}\n")
    };
    let path = work.join("cart.rs");
    let events = [
        event(
            "session.start",
            0,
            json!({"sessionId": id, "version": 1, "producer": "copilot-agent", "copilotVersion": "1.0.129", "startTime": "2026-12-25T10:00:00.000Z", "selectedModel": "scripted", "context": {"cwd": work}}),
        ),
        event(
            "user.message",
            1,
            json!({"content": "What is wrong in the cart?", "messageId": "m1", "delivery": "idle"}),
        ),
        event(
            "system.message",
            2,
            json!({"role": "system", "content": "You are another program."}),
        ),
        event("assistant.turn_start", 3, json!({"turnId": "0"})),
        event(
            "assistant.message",
            4,
            json!({"messageId": "a1", "content": "I look.", "model": "scripted", "toolRequests": [{"toolCallId": "c1", "name": "view", "arguments": {"path": path}, "type": "function"}]}),
        ),
        event(
            "tool.execution_start",
            5,
            json!({"toolCallId": "c1", "toolName": "view", "arguments": {"path": path}, "turnId": "0"}),
        ),
        event(
            "tool.execution_complete",
            6,
            json!({"toolCallId": "c1", "success": true, "turnId": "0", "result": {"content": "sum - coupon"}}),
        ),
        event("assistant.turn_end", 7, json!({"turnId": "0"})),
        event("assistant.turn_start", 8, json!({"turnId": "1"})),
        event(
            "assistant.message",
            9,
            json!({"messageId": "a2", "content": "The coupon comes off twice.", "model": "scripted", "toolRequests": []}),
        ),
        event("assistant.turn_end", 10, json!({"turnId": "1"})),
        // The CLI is writing at this moment.
        "{\"type\":\"session.shut".to_owned(),
    ];
    let at = format!("copilot/session-state/{id}");
    r.w.write(&format!("{at}/events.jsonl"), &events.concat());
    r.w.write(&format!("{at}/workspace.yaml"), &format!("id: {id}\ncwd: {}\nclient_name: github/cli\nname: What is wrong in the cart?\ncreated_at: 2026-12-25T10:00:00.000Z\n", work.display()));
    r.w.write(&format!("{at}/inuse.1.lock"), "1");
    r.w.write("copilot/session-state/broken/events.jsonl", "?\n");
    let before = files_in(&r.w.path(&at));

    let mut f = r.front().await;
    let list = async |f: &Front, more: Value| {
        let mut p = json!({"cwd": work});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().cloned().unwrap());
        let v = f.client.call("session.list", p).await.unwrap();
        serde_json::from_value::<cheaphand_protocol::SessionList>(v).unwrap()
    };
    // Nobody hears of them who doesn't ask.
    assert_eq!(list(&f, json!({})).await.sessions, []);
    let l = list(&f, json!({"elsewhere": true})).await;
    assert_eq!(l.sessions.len(), 1, "{l:?}");
    let s = l.sessions.iter().find(|s| s.id == id).unwrap();
    assert_eq!((s.near, &*s.cant), (0, ""));
    let near = list(&f, json!({"cwd": "", "elsewhere": true, "near": work})).await;
    assert!(near.sessions.iter().any(|s| s.id == id && s.near == 2));
    // One that can't be read says why.
    let bad = near.sessions.iter().find(|s| s.id == "broken").unwrap();
    assert!(!bad.cant.is_empty(), "{near:?}");
    let find = json!({"text": "comes off twice"});
    let found = f.client.call("session.find", find).await.unwrap();
    assert_eq!(found["sessions"][0]["id"], id, "{found}");
    assert!(
        found["sessions"][0]["text"]
            .as_str()
            .unwrap()
            .contains("comes off twice")
    );
    assert_eq!(
        (&*s.id, &*s.kept_by, &*s.title),
        (id, "Copilot CLI", "What is wrong in the cart?")
    );

    let new = f.client.open(&r.again(id)).await.unwrap().session;
    assert_ne!(new, id);
    f.ready().await;
    f.say(&new, "How often?").await;
    f.idle().await;
    let told: Vec<_> = f.seen.iter().map(|(_, h)| &h.event).collect();
    assert!(told.iter().any(|e| matches!(e, Event::ToolStart { tool, args, .. } if tool == "read" && *args == path.display().to_string())), "{told:#?}");
    assert!(
        told.iter()
            .any(|e| matches!(e, Event::Answer { text } if text == "The coupon comes off twice."))
    );
    let sent = r.w.model.asked().pop().unwrap().to_string();
    assert!(
        sent.contains("The coupon comes off twice.")
            && sent.contains("held in Copilot CLI until here")
    );
    assert!(!sent.contains("You are another program."), "{sent}");
    f.say(&new, "And now?").await;
    f.idle().await;

    // It is in no list twice, and what the CLI has is as it was.
    let l = list(&f, json!({"elsewhere": true})).await;
    let all: Vec<_> = l
        .sessions
        .iter()
        .map(|s| (&*s.id, &*s.how, &*s.from))
        .collect();
    assert_eq!(all, [(&*new, "copilot", id)]);
    assert_eq!(files_in(&r.w.path(&at)), before);
    // And the CLI lists the copy, once something was said in it.
    let events = format!("copilot/session-state/{new}/events.jsonl");
    let listed = || {
        let text = r.w.read(&events);
        let first = text.lines().next().unwrap_or_default();
        first.contains(&new) && !first.contains("detachedFromSpawningParentSessionId")
    };
    let since = std::time::Instant::now();
    while !listed() {
        assert!(
            since.elapsed() < Duration::from_secs(9),
            "{}",
            r.w.read(&events)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let gone = f.client.open(&r.again("no-such")).await.unwrap_err();
    assert!(gone.message.contains("There is no session no-such"));
    r.end(&f).await;
}

#[tokio::test]
async fn what_an_agent_didnt_hear_before_its_session_was_closed_it_hears_after() {
    let background = call(
        "bash",
        json!({"command": "echo one; sleep 60", "background": true}),
    );
    let script = Script::new([background, bash("sleep 60"), says("All in blue.")]);
    let Some(r) = Rig::new(script).await else {
        return;
    };
    let mut f = r.front().await;
    let o = OpenSession {
        permissions: Some(Permissions::All),
        ..r.new_session()
    };
    let id = f.client.open(&o).await.unwrap().session;
    f.ready().await;
    f.say(&id, "go").await;
    f.until(|e| matches!(e, Event::ToolStart { args, .. } if args == "sleep 60"))
        .await;
    f.say(&id, "in blue").await;
    let waits = |e: &Event| matches!(e, Event::Queue { list, .. } if list.iter().any(|q| q.text == "in blue"));
    f.until(waits).await;
    f.client.close(&id).await.unwrap();
    f.until(|e| matches!(e, Event::Stopped)).await;

    f.seen.clear();
    f.client.open(&r.again(&id)).await.unwrap();
    // Nobody stopped it, so what waited goes by itself.
    f.idle().await;
    // The runtime may have come to it while the session was closed.
    let sent = r.w.model.asked().pop().unwrap()["messages"].clone();
    let sent = sent.to_string();
    assert_eq!(sent.matches("in blue").count(), 1, "{sent}");
    assert!(sent.contains("`echo one; sleep 60`, ended when the session was closed"));
    r.end(&f).await;
}

/// A session of many turns as the runtime keeps it.
fn long_session(r: &Rig, id: &str, turns: usize) {
    let mut n = 0;
    let mut event = |kind: &str, data: Value| {
        let of = (n > 0).then(|| format!("00000000-0000-4000-8000-{:012}", n - 1));
        let e = json!({"type": kind, "data": data, "id": format!("00000000-0000-4000-8000-{n:012}"), "timestamp": "2026-12-25T10:00:00.000Z", "parentId": of});
        n += 1;
        format!("{e}\n")
    };
    let work = r.w.path("work");
    let mut all = event(
        "session.start",
        json!({"sessionId": id, "version": 1, "producer": "copilot-agent", "copilotVersion": "1.0.129", "startTime": "2026-12-25T10:00:00.000Z", "selectedModel": "scripted", "context": {"cwd": work}}),
    );
    for i in 0..turns {
        let (call, output) = (format!("c{i}"), "one more line\n".repeat(200));
        for (kind, data) in [
            (
                "user.message",
                json!({"content": format!("ask {i}"), "messageId": format!("m{i}"), "delivery": "idle"}),
            ),
            ("assistant.turn_start", json!({"turnId": "0"})),
            (
                "assistant.message",
                json!({"messageId": format!("a{i}"), "content": "", "model": "scripted", "toolRequests": [{"toolCallId": call, "name": "bash", "arguments": {"command": "ls"}, "type": "function"}]}),
            ),
            (
                "tool.execution_start",
                json!({"toolCallId": call, "toolName": "bash", "arguments": {"command": "ls"}, "turnId": "0"}),
            ),
            (
                "tool.execution_complete",
                json!({"toolCallId": call, "success": true, "turnId": "0", "result": {"content": output}}),
            ),
            (
                "assistant.message",
                json!({"messageId": format!("b{i}"), "content": format!("answer {i}"), "model": "scripted", "toolRequests": []}),
            ),
            ("assistant.turn_end", json!({"turnId": "0"})),
        ] {
            all += &event(kind, data);
        }
    }
    r.w.write(&format!("copilot/session-state/{id}/events.jsonl"), &all);
    let about = format!(
        "id: {id}\ncwd: {}\nclient_name: cheaphand\nname: long\ncreated_at: 2026-12-25T10:00:00.000Z\n",
        work.display()
    );
    r.w.write(
        &format!("copilot/session-state/{id}/workspace.yaml"),
        &about,
    );
    let own = json!({"cwd": work, "title": "long", "model": "scripted", "mode": "chat", "permissions": "all", "used": 1, "created": 1});
    r.w.write(
        &format!("home/sessions/{id}/session.json"),
        &own.to_string(),
    );
}

impl Front {
    /// Opens a session, and tells what was sent of what was said by the time that it is ready.
    async fn opened(&mut self, o: &OpenSession) -> (cheaphand_protocol::Opened, Vec<Event>) {
        let opened = self.client.open(o).await.unwrap();
        self.seen.clear();
        self.ready().await;
        // A word that comes after all of it.
        let c = Command::Points;
        self.client.command(&opened.session, &c).await.unwrap();
        self.until(|e| matches!(e, Event::Points { .. })).await;
        let seen = self.seen.iter().map(|(_, h)| h.event.clone());
        (opened, seen.filter(was_said).collect())
    }

    async fn page(&self, id: &str, before: u64) -> (Vec<Event>, u64) {
        let p = json!({"session": id, "before": before, "size": 0});
        let v = self.client.call("session.earlier", p).await.unwrap();
        let page = cheaphand_protocol::Earlier::read(v);
        assert!(page.before < before);
        let events = page.events.into_iter().map(|h| h.event);
        (events.filter(was_said).collect(), page.before)
    }

    /// All that comes before.
    async fn rest(&self, id: &str, mut before: u64) -> Vec<Event> {
        let mut all = Vec::new();
        while before > 0 {
            let (mut page, next) = self.page(id, before).await;
            page.append(&mut all);
            (all, before) = (page, next);
        }
        all
    }
}

fn was_said(e: &Event) -> bool {
    matches!(
        e,
        Event::User { .. }
            | Event::Answer { .. }
            | Event::ToolStart { .. }
            | Event::ToolEnd { .. }
            | Event::Earlier { .. }
    )
}

/// The end of a long session is there before the runtime is, and the rest is asked for page by page.
/// A client that knows nothing of that gets everything, as ever.
#[tokio::test]
async fn a_long_session_comes_from_its_end() {
    let Some(r) = Rig::new(Script::new([says("Compacted."), says("Yes.")])).await else {
        return;
    };
    let id = "e7ed0988-3ade-4331-9ef7-1fd34f9749e7";
    long_session(&r, id, 400);
    let last = OpenSession {
        last: Some(0),
        ..r.again(id)
    };
    let mut f = r.front().await;
    let opened = f.client.open(&last).await.unwrap();
    assert!(opened.glance && !opened.joined && opened.before > 0);
    // This was asked before anybody knew how many there are.
    let (more, before) = f.page(id, opened.before).await;
    f.ready().await;
    let end: Vec<_> = f.seen.iter().map(|(_, h)| h.event.clone()).collect();
    let end: Vec<_> = end.into_iter().filter(was_said).collect();
    assert!(!end.iter().any(|e| matches!(e, Event::Earlier { .. })));
    assert!(end.len() < 200 && more.len() < 200, "{}", end.len());
    let last_one = Event::Answer {
        text: "answer 399".into(),
    };
    assert_eq!(end.last(), Some(&last_one));
    let got = [f.rest(id, before).await, more, end].concat();

    // One that is there already.
    let mut g = r.front().await;
    let (opened, all) = g.opened(&r.again(id)).await;
    assert!(!opened.glance && opened.before == 0);
    assert_eq!(all.len(), 1600);
    assert_eq!(got, all);
    let mut h = r.front().await;
    let (opened, end) = h.opened(&last).await;
    assert!(!opened.glance && opened.joined && end.len() < 200);
    assert_eq!([h.rest(id, opened.before).await, end].concat(), all);
    // As much as somebody had.
    let many = OpenSession {
        last: Some(1000),
        ..last.clone()
    };
    let mut h = r.front().await;
    assert!(h.opened(&many).await.1.len() >= 1000);

    // What is said now reaches all of them, and moves nothing, though it is compacted before that.
    f.say(id, "And now?").await;
    for w in [&mut f, &mut g, &mut h] {
        w.until(|e| matches!(e, Event::Answer { text } if text == "Yes."))
            .await;
    }
    let again = h.rest(id, opened.before).await;
    assert_eq!(again[..], all[..again.len()]);
    r.end(&f).await;
}

/// Nothing can be read, so that the runtime says it once it is there.
#[tokio::test]
async fn what_cant_be_seen_at_a_glance_comes_from_the_runtime() {
    let Some(r) = Rig::new(Script::new([])).await else {
        return;
    };
    let id = "e7ed0988-3ade-4331-9ef7-1fd34f9749e7";
    long_session(&r, id, 60);
    // As the runtime wrote it, but not in the way that is read here.
    let path = format!("copilot/session-state/{id}/events.jsonl");
    let odd = r.w.read(&path).replace("{\"data\"", "{ \"data\"");
    let odd = odd.replace(
        "{\"type\":\"user.message\",",
        "{\"type\" : \"user.message\",",
    );
    r.w.write(&path, &odd);
    let last = OpenSession {
        last: Some(0),
        ..r.again(id)
    };
    let mut f = r.front().await;
    let (opened, seen) = f.opened(&last).await;
    let mut g = r.front().await;
    let (_, all) = g.opened(&r.again(id)).await;
    let at = seen.iter().position(|e| matches!(e, Event::Earlier { .. }));
    let (end, before) = match at {
        Some(at) => {
            let Event::Earlier { before } = seen[at] else {
                unreachable!()
            };
            (seen[at + 1..].to_vec(), before)
        }
        None => (seen, opened.before),
    };
    assert_eq!([f.rest(id, before).await, end].concat(), all);
    r.end(&f).await;
}
