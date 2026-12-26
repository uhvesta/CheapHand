//! What a front end shows beside a session: the agent's writing as it goes, files, and the user's
//! own shells.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_client::{Client, Events, Place, connect, join};
use cheaphand_protocol::{Command, Event, FileText, Happened, OpenSession, ShellInfo};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

struct Front {
    client: Client,
    events: Events,
    seen: Vec<Happened>,
}

fn serve_at(home: PathBuf, port: Option<u16>, env: cheaphand_core::Env) {
    let s = Serving {
        home,
        leave: false,
        port,
        build: "test".into(),
    };
    tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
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
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the server doesn't answer");
}

impl Front {
    async fn until(&mut self, fits: impl Fn(&Event) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((_, h))) = got else {
                panic!("it never came. What did: {:#?}", self.seen)
            };
            self.seen.push(h.clone());
            if fits(&h.event) {
                return h.event;
            }
        }
    }

    async fn open(&mut self, w: &World) -> String {
        let o = OpenSession {
            cwd: w.path("work").display().to_string(),
            env: w.env().into(),
            ..OpenSession::default()
        };
        let s = self.client.open(&o).await.unwrap().session;
        self.until(|e| matches!(e, Event::Ready { .. })).await;
        s
    }

    async fn turn(&mut self, session: &str, text: &str) {
        self.seen.clear();
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
        self.until(|e| matches!(e, Event::Idle { .. })).await;
    }

    async fn pair(&self, session: &str, on: bool) {
        let p = json!({"session": session, "on": on});
        self.client.call("session.pair", p).await.unwrap();
    }

    fn written(&self, call: &str) -> String {
        let piece = |h: &Happened| match &h.event {
            Event::Writing { call: c, piece, .. } if c == call => Some(piece.clone()),
            _ => None,
        };
        self.seen.iter().filter_map(piece).collect()
    }

    fn at(&self, fits: impl Fn(&Event) -> bool) -> Option<usize> {
        self.seen.iter().position(|h| fits(&h.event))
    }
}

/// A profile whose agent has the tools that work on files.
const WRITER: &str =
    "---\ndescription: d\ntools: bash, read, edit, write\n---\nDo what you are asked.\n";

#[tokio::test]
async fn what_the_agent_writes_is_seen_by_who_asks() {
    let long = "let a = 1;\n".repeat(4000);
    let script = Script::new([
        call("write", json!({"path": "a.rs", "content": long})).in_pieces(20),
        bash("printf 'b\\n' > b.txt; sed -i.x 1d a.rs; rm a.rs.x"),
        says("done"),
        call("write", json!({"path": "a.rs", "content": "all of it"})),
        says("it was changed"),
        says("quiet"),
    ]);
    let Some(mut w) = World::new(script).await else {
        return;
    };
    w.write("home/profiles/writer.md", WRITER);
    w.set("profile", json!("writer"));
    serve_at(w.path("home"), None, w.env());
    let mut f = front(&w.path("home")).await;
    let mut other = front(&w.path("home")).await;
    let s = f.open(&w).await;
    let o = OpenSession {
        resume: s.clone(),
        ..OpenSession::default()
    };
    other.client.open(&o).await.unwrap();
    f.pair(&s, true).await;
    f.turn(&s, "write it").await;
    let Some(Event::ToolStart { id, .. }) = f
        .seen
        .iter()
        .map(|h| &h.event)
        .find(|e| matches!(e, Event::ToolStart { tool, .. } if tool == "write"))
    else {
        panic!("{:#?}", f.seen)
    };
    let args: Value = serde_json::from_str(&f.written(id)).expect("all of the arguments");
    assert_eq!(args["content"], long.as_str());
    let pieces = f
        .seen
        .iter()
        .filter(|h| matches!(h.event, Event::Writing { .. }))
        .count();
    assert!(pieces < 1000, "{pieces} pieces for 2200 of the model's");
    assert!(
        f.at(|e| matches!(e, Event::Writing { .. }))
            < f.at(|e| matches!(e, Event::ToolStart { .. }))
    );
    // What the commands changed is known without the turn's whole list.
    f.until(|e| matches!(e, Event::Changed { .. })).await;
    let mut wrote: Vec<_> = f
        .seen
        .iter()
        .filter_map(|h| match &h.event {
            Event::Wrote { files, .. } => Some(files.iter().map(|f| f.path.clone())),
            _ => None,
        })
        .flatten()
        .collect();
    wrote.sort();
    wrote.dedup();
    assert_eq!(wrote, ["a.rs", "b.txt"]);
    other.until(|e| matches!(e, Event::Idle { .. })).await;
    let odd = |e: &Event| matches!(e, Event::Writing { .. } | Event::Wrote { .. });
    assert!(other.at(odd).is_none());

    // The user changes the file, and the agent doesn't write over it.
    let cwd = w.path("work").display().to_string();
    let read = f
        .client
        .call("file.read", json!({"cwd": cwd, "path": "a.rs"}))
        .await
        .unwrap();
    let read: FileText = serde_json::from_value(read).unwrap();
    let mine = json!({"cwd": cwd, "path": "a.rs", "text": "mine\n", "stamp": read.stamp});
    let wrote = f.client.call("file.write", mine.clone()).await.unwrap();
    assert_eq!(wrote["changed"], false);
    let late = f.client.call("file.write", mine).await.unwrap();
    assert_eq!(
        (&late["changed"], &late["text"]),
        (&json!(true), &json!("mine\n"))
    );
    f.turn(&s, "again").await;
    assert!(
        w.model
            .last("tool", None)
            .contains("was changed since you last read it")
    );
    assert_eq!(w.read("work/a.rs"), "mine\n");

    f.pair(&s, false).await;
    f.turn(&s, "and now nobody looks").await;
    assert!(f.at(odd).is_none());
    f.client.stop(true).await.unwrap();
}

/// A terminal as a front end has it: it takes what comes, says so, and shows it.
struct Screen {
    id: String,
    vt: vt100::Parser,
    all: Vec<u8>,
    anew: usize,
    ended: bool,
}

impl Front {
    async fn shell(&self, cwd: &Path) -> Screen {
        let p = json!({"cwd": cwd.display().to_string(), "cols": 60, "rows": 10});
        let i = self.client.call("shell.open", p).await.unwrap();
        let i: ShellInfo = serde_json::from_value(i).unwrap();
        Screen::new(&i.id)
    }

    async fn shells(&self) -> Vec<ShellInfo> {
        let v = self.client.call("shell.list", json!({})).await.unwrap();
        serde_json::from_value(v["shells"].clone()).unwrap()
    }

    async fn kind(&self, s: &Screen, text: &str) {
        let p = json!({"shell": s.id, "data": BASE64_STANDARD.encode(text)});
        self.client.call("shell.write", p).await.unwrap();
    }

    /// Goes on until the screen fits.
    async fn see(&mut self, s: &mut Screen, fits: impl Fn(&Screen) -> bool) {
        let until = Instant::now() + Duration::from_secs(90);
        while !fits(s) {
            let left = until.saturating_duration_since(Instant::now());
            let Ok(Some((_, h))) = timeout(left, self.events.recv()).await else {
                panic!("it never came: {}", s.text())
            };
            match h.event {
                Event::ShellOutput {
                    shell,
                    at,
                    anew,
                    data,
                } if shell == s.id => {
                    if anew {
                        s.anew += 1;
                        s.vt =
                            vt100::Parser::new(10.try_into().unwrap(), 60.try_into().unwrap(), 100);
                    }
                    let b = BASE64_STANDARD.decode(data).unwrap();
                    s.vt.process(&b);
                    s.all.extend(b);
                    drop(
                        self.client
                            .call("shell.got", json!({"shell": shell, "at": at})),
                    );
                }
                Event::ShellEnded { shell } if shell == s.id => s.ended = true,
                _ => {}
            }
        }
    }
}

impl Screen {
    fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            vt: vt100::Parser::new(10.try_into().unwrap(), 60.try_into().unwrap(), 100),
            all: Vec::new(),
            anew: 0,
            ended: false,
        }
    }

    fn text(&self) -> String {
        self.vt.screen().contents()
    }

    fn has(&self, t: &str) -> bool {
        self.text().contains(t)
    }
}

/// A folder with a server in it that needs no runtime.
fn bare(port: Option<u16>) -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    std::fs::create_dir(dir.path().join("work")).unwrap();
    std::fs::create_dir(dir.path().join("home")).unwrap();
    std::fs::write(
        dir.path().join("home/config.json"),
        r#"{"runtime": "/bin/sh"}"#,
    )
    .unwrap();
    let env = [
        ("HOME", dir.path().display().to_string()),
        ("SHELL", "/bin/sh".to_owned()),
        ("PS1", "$ ".to_owned()),
        ("PATH", std::env::var("PATH").unwrap_or_default()),
    ];
    let env = env.map(|(k, v)| (k.to_owned(), v)).into();
    serve_at(dir.path().join("home"), port, env);
    dir
}

#[tokio::test]
async fn a_shell_of_ones_own() {
    let dir = bare(None);
    let (home, work) = (dir.path().join("home"), dir.path().join("work"));
    let mut f = front(&home).await;
    let mut s = f.shell(&work).await;
    f.see(&mut s, |s| s.has("$")).await;
    f.kind(&s, "pwd; tty; echo 'wide 漢字'\n").await;
    f.see(&mut s, |s| s.has("wide 漢字\n")).await;
    assert!(s.has("/work\n") && s.has("/dev/"), "{}", s.text());
    assert_eq!(f.shells().await[0].runs, "");

    // Its size, and Ctrl-C.
    let size = json!({"shell": s.id, "cols": 50, "rows": 9});
    f.client.call("shell.size", size).await.unwrap();
    f.kind(&s, "stty size\n").await;
    f.see(&mut s, |s| s.has("9 50")).await;
    f.kind(&s, "clear; sleep 100\n").await;
    for _ in 0..200 {
        if f.shells().await[0].runs == "sleep" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(f.shells().await[0].runs, "sleep");
    f.kind(&s, "\x03").await;
    f.kind(&s, "echo back-$((1+1))\n").await;
    f.see(&mut s, |s| s.has("back-2")).await;

    // A program that takes the whole screen, and gives it back.
    f.kind(&s, "clear; echo before; printf '\\033[?1049h\\033[2J\\033[H'; echo full; read x; printf '\\033[?1049l'\n").await;
    f.see(&mut s, |s| {
        s.vt.screen().alternate_screen() && s.has("full")
    })
    .await;
    assert!(!s.has("before"));
    f.kind(&s, "\n").await;
    f.see(&mut s, |s| {
        !s.vt.screen().alternate_screen() && s.has("before")
    })
    .await;

    // Another that is there at the same time knows nothing of this one's.
    let mut t = f.shell(&work).await;
    assert_eq!(f.shells().await.len(), 2);
    f.kind(&t, "echo two\n").await;
    f.see(&mut t, |s| s.has("two\n")).await;
    f.kind(&t, "exit\n").await;
    f.see(&mut t, |s| s.ended).await;
    assert_eq!(f.shells().await.len(), 1);

    // What it started ends with it.
    f.kind(&s, "clear; sh -c 'echo $$ > pid; sleep 100'\n")
        .await;
    let pid = loop {
        let pid = std::fs::read_to_string(work.join("pid")).unwrap_or_default();
        if pid.ends_with('\n') {
            break pid.trim().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    f.client
        .call("shell.close", json!({"shell": s.id}))
        .await
        .unwrap();
    let there = || {
        let o = std::process::Command::new("ps").args(["-p", &pid]).output();
        o.unwrap().status.success()
    };
    for _ in 0..200 {
        if !there() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!there());
    let late = f
        .client
        .call("shell.write", json!({"shell": s.id, "data": ""}))
        .await;
    assert!(late.unwrap_err().message.contains("closed"));
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_flood_neither_stops_nor_fills_it() {
    let dir = bare(None);
    let mut f = front(&dir.path().join("home")).await;
    let mut s = f.shell(&dir.path().join("work")).await;
    f.kind(
        &s,
        "yes 0123456789012345678901234567890123456789 | head -400000; echo over-$((1+1))\n",
    )
    .await;
    f.see(&mut s, |s| s.has("over-2")).await;
    // Nothing is left out for one who keeps up.
    let lines = s
        .all
        .split(|b| *b == b'\n')
        .filter(|l| {
            l.trim_ascii_end()
                .ends_with(b"0123456789012345678901234567890123456789")
        })
        .count();
    assert_eq!((lines, s.anew), (400_000, 1));

    // One who takes nothing holds the program up for a moment only, and then gets the end.
    f.kind(
        &s,
        "yes 01234567890123456789 | head -400000; echo > done; echo late-$((1+1))\n",
    )
    .await;
    let done = dir.path().join("work/done");
    let from = Instant::now();
    while !done.exists() {
        assert!(from.elapsed() < Duration::from_secs(60));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    s.all.clear();
    f.see(&mut s, |s| s.has("late-2")).await;
    assert!(
        s.anew == 2 && s.all.len() < 3 << 20,
        "{} {}",
        s.anew,
        s.all.len()
    );
    // Stopping something that floods.
    f.kind(&s, "yes\n").await;
    f.see(&mut s, |s| s.has("y\ny")).await;
    f.kind(&s, "\x03").await;
    f.kind(&s, "clear; echo free-$((1+1))\n").await;
    f.see(&mut s, |s| s.has("free-2")).await;
    f.client.stop(true).await.unwrap();
}

#[tokio::test]
async fn a_shell_outlives_a_cut() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let dir = bare(Some(port));
    let home = dir.path().join("home");
    let near = front(&home).await;
    let kept = home.join("token");
    let token = std::fs::read_to_string(&kept).unwrap().trim().to_owned();
    assert_eq!(kept.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    // The wire goes through here, where it is cut.
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = l.local_addr().unwrap().port();
    let (cut, mut cuts) = tokio::sync::mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        while let Ok((mut a, _)) = l.accept().await {
            let mut b = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tokio::select! {
                _ = copy_bidirectional(&mut a, &mut b) => {}
                _ = cuts.recv() => {}
            }
        }
    });
    let place = Place::Port { port: at, token };
    let Ok((client, events)) = join(&place, None, false, None).await else {
        panic!("it can't be reached");
    };
    let mut f = Front {
        client,
        events,
        seen: Vec::new(),
    };
    let mut s = f.shell(&dir.path().join("work")).await;
    f.kind(
        &s,
        "x=kept; for i in 1 2 3 4 5; do echo n$i; sleep 0.3; done\n",
    )
    .await;
    f.see(&mut s, |s| s.has("n1\n")).await;
    cut.send(()).unwrap();
    f.see(&mut s, |s| s.has("n5\n")).await;
    f.kind(&s, "clear; echo $x\n").await;
    f.see(&mut s, |s| s.has("kept\n")).await;
    assert_eq!(s.anew, 1);
    // Another who opens it gets what was there. It is over once nobody has it any more.
    let mut near = near;
    let mut t = Screen::new(&s.id);
    near.client
        .call("shell.watch", json!({"shell": s.id}))
        .await
        .unwrap();
    near.see(&mut t, |s| s.has("kept\n")).await;
    f.client.end().await;
    drop(f.events);
    near.kind(&t, "echo still\n").await;
    near.see(&mut t, |s| s.has("still\n")).await;
    drop(near);
    let near = front(&home).await;
    for _ in 0..200 {
        if near.shells().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(near.shells().await, []);
    near.client.stop(true).await.unwrap();
}
