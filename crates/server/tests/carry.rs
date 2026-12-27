//! A session goes from one server to another: two homes, a connection to each, and the real runtime.

use std::path::Path;
use std::process::Command as Program;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cheaphand_client::{Client, Fleet, News, NotMoved, Place, Stop, Told, connect};
use cheaphand_protocol::{
    Command, Event, Happened, Haul, How, Leg, OpenSession, SessionEntry, Standing, Take,
};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Script, World, bash, says};
use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinHandle;
use tokio::time::timeout;

struct Rig {
    a: World,
    b: World,
    servers: Vec<JoinHandle<()>>,
    fleet: Fleet,
    told: UnboundedReceiver<Told>,
    seen: Vec<(String, String, Happened)>,
    _home: tempfile::TempDir,
}

async fn served(w: &World) -> JoinHandle<()> {
    let s = Serving {
        home: w.path("home"),
        leave: false,
        port: None,
        build: "test".into(),
    };
    let env = w.env();
    tokio::spawn(async move { serve_in(s, env).await.expect("a server") })
}

async fn reached(home: &Path) -> (Client, cheaphand_client::Events) {
    for _ in 0..500 {
        if let Ok(c) = connect(home).await {
            return c;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the server doesn't answer");
}

impl Rig {
    async fn new(a: Script, b: Script) -> Option<Self> {
        let (mut a, mut b) = (World::new(a).await?, World::new(b).await?);
        a.set("move_sessions", true.into());
        b.set("move_sessions", true.into());
        // Nothing is on the second machine yet.
        std::fs::remove_dir_all(b.path("work")).unwrap();
        let servers = vec![served(&a).await, served(&b).await];
        let home = tempfile::tempdir().unwrap();
        let (fleet, told) = Fleet::new(
            home.path().to_owned(),
            "cheaphand".into(),
            None,
            None,
            Handle::current(),
        );
        let mut r = Self {
            a,
            b,
            servers,
            fleet,
            told,
            seen: Vec::new(),
            _home: home,
        };
        for (name, w) in [("", &r.a), ("box", &r.b)] {
            let place = Place::Here {
                home: w.path("home"),
                program: "/nowhere/cheaphand".into(),
            };
            let first = reached(&w.path("home")).await;
            r.fleet.join(name, place, Some(first), false);
        }
        let mut up = 0;
        while up < 2 {
            let t = r.told.recv().await.unwrap();
            up += usize::from(matches!(t.news, News::Up(_)));
        }
        Some(r)
    }

    fn client(&self, name: &str) -> Client {
        self.fleet.client(name).unwrap()
    }

    async fn until(&mut self, machine: &str, fits: impl Fn(&Event) -> bool) -> (String, Event) {
        loop {
            let got = timeout(Duration::from_secs(30), self.told.recv()).await;
            let Ok(Some(t)) = got else {
                panic!("it never came. What did: {:#?}", self.seen)
            };
            let News::Happened(session, h) = t.news else {
                continue;
            };
            self.seen
                .push((t.machine.clone(), session.clone(), h.clone()));
            if t.machine == machine && h.agent.is_none() && fits(&h.event) {
                return (session, h.event);
            }
        }
    }

    async fn begin(&mut self, o: &OpenSession) -> String {
        let id = self.client("").open(o).await.unwrap().session;
        self.until("", |e| matches!(e, Event::Ready { .. })).await;
        id
    }

    async fn turn(&mut self, machine: &str, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client(machine).command(session, &c).await.unwrap();
        self.until(machine, |e| matches!(e, Event::Idle { .. }))
            .await;
    }

    fn new_session(&self) -> OpenSession {
        OpenSession {
            cwd: self.a.path("work").display().to_string(),
            permissions: Some(cheaphand_protocol::Permissions::All),
            ..OpenSession::default()
        }
    }

    async fn entry(&self, machine: &str, id: &str) -> Option<SessionEntry> {
        let all = self.client(machine).sessions("").await.unwrap().sessions;
        all.into_iter().find(|s| s.id == id)
    }

    async fn moves(&self, from: &str, to: &str, id: &str) -> Result<(), String> {
        let take = Take {
            session: id.into(),
            ..Take::default()
        };
        let h = self.fleet.weigh(from, to, take).await;
        let h = h.map_err(|e| e.message)?;
        let r = self.fleet.carry(h, Stop::default(), |_| {}).await;
        r.map(drop).map_err(|e| format!("{e:?}"))
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.servers.iter().for_each(JoinHandle::abort);
    }
}

fn git(at: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=Ann", "-c", "user.email=ann@example.org"];
    let out = Program::new("git")
        .args(who)
        .args(args)
        .current_dir(at)
        .output();
    let out = out.unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn a_session_goes_on_where_it_was_moved_to_and_comes_back() {
    let a = Script::new([
        bash("echo two >>a.txt"),
        says("I wrote two."),
        says("Back again."),
    ]);
    let b = Script::new([bash("echo three >>a.txt; pwd"), says("I wrote three.")]);
    let Some(mut r) = Rig::new(a, b).await else {
        return;
    };
    let work = r.a.path("work");
    git(&work, &["init", "-q", "-b", "main"]);
    r.a.write("work/a.txt", "one\n");
    git(&work, &["add", "."]);
    git(&work, &["commit", "-qm", "first"]);
    let o = r.new_session();
    let id = r.begin(&o).await;
    r.turn("", &id, "write two").await;
    let title = json!({"session": id, "title": "Counting"});
    r.client("").call("session.rename", title).await.unwrap();

    r.moves("", "box", &id).await.unwrap();
    let old = r.entry("", &id).await.unwrap();
    assert_eq!(old.about.standing, Standing::Archived);
    assert_eq!(old.about.went.unwrap().to, "box");
    let new = r.entry("box", &id).await.unwrap();
    assert_eq!((new.title.as_str(), new.about.went), ("Counting", None));
    assert_eq!(new.about.standing, Standing::Open);
    let there = Path::new(&new.cwd).to_owned();
    assert!(there.starts_with(r.b.path("")), "{}", there.display());
    assert_eq!(
        std::fs::read_to_string(there.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(git(&there, &["log", "--format=%s"]), "first");

    // The old one can't be gone on with by accident.
    let again = |machine: &str| OpenSession {
        resume: id.clone(),
        permissions: (machine == "box").then_some(cheaphand_protocol::Permissions::All),
        ..OpenSession::default()
    };
    let why = r.client("").open(&again("")).await.unwrap_err().message;
    assert!(why.contains("was moved to box"), "{why}");
    let back = json!({"session": id, "on": false});
    let why = r
        .client("")
        .call("session.archive", back)
        .await
        .unwrap_err();
    assert!(why.message.contains("was moved to box"), "{}", why.message);

    r.client("box").open(&again("box")).await.unwrap();
    r.until("box", |e| matches!(e, Event::Ready { .. })).await;
    r.turn("box", &id, "write three").await;
    let asked = r.b.model.asked()[0].to_string();
    for part in [
        "write two",
        "I wrote two.",
        "write three",
        "has moved from the machine",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    let text = std::fs::read_to_string(there.join("a.txt")).unwrap();
    assert_eq!(text, "one\ntwo\nthree\n");
    // It hears of the move once.
    let asked = r.b.model.asked();
    let last = asked.last().unwrap().to_string();
    assert_eq!(last.matches("has moved from the machine").count(), 1);

    r.moves("box", "", &id).await.unwrap();
    let home = r.entry("", &id).await.unwrap();
    assert_eq!(home.cwd, work.display().to_string());
    assert_eq!(home.about.standing, Standing::Open);
    let text = std::fs::read_to_string(work.join("a.txt")).unwrap();
    assert_eq!(text, "one\ntwo\nthree\n");
    r.client("").open(&again("")).await.unwrap();
    r.until("", |e| matches!(e, Event::Ready { .. })).await;
    r.turn("", &id, "are you back?").await;
    let last = r.a.model.asked().pop().unwrap().to_string();
    assert!(last.contains("write three") && last.contains("I wrote three."));
    assert!(r.entry("box", &id).await.unwrap().about.went.is_some());
}

#[tokio::test]
async fn one_at_work_waits_and_one_that_is_stopped_stays() {
    let a = Script::new([bash("sleep 30"), says("Done."), says("Still here.")]);
    let Some(mut r) = Rig::new(a, Script::new([])).await else {
        return;
    };
    // Enough that it takes a while.
    r.a.write("work/big.txt", &"0123456789abcdef\n".repeat(200_000));
    let o = r.new_session();
    let id = r.begin(&o).await;
    let c = Command::Prompt {
        text: "sleep".into(),
        queue: false,
    };
    r.client("").command(&id, &c).await.unwrap();
    r.until("", |e| matches!(e, Event::ToolStart { .. })).await;
    let take = Take {
        session: id.clone(),
        ..Take::default()
    };
    let h = r.fleet.weigh("", "box", take.clone()).await.unwrap();
    assert_eq!(h.going.busy, std::slice::from_ref(&id));
    let ask = json!({"take": h.take, "room": h.room, "sessions": [id]});
    let e = r.client("").call("move.pack", ask).await.unwrap_err();
    assert!(e.message.contains("at work"), "{e:?}");
    // It waits for the end of the turn, and stops that where it is told to.
    let stop = Stop::default();
    let press = stop.clone();
    let e = r.fleet.carry(h.clone(), stop, move |l| {
        assert_eq!(l, Leg::Waiting);
        press.press();
    });
    assert_eq!(e.await.unwrap_err(), NotMoved::Stopped);
    let stop = Stop::default();
    let press = stop.clone();
    let h = Haul { halt: true, ..h };
    let e = r.fleet.carry(h, stop, move |l| {
        assert_ne!(l, Leg::Waiting);
        press.press();
    });
    assert_eq!(e.await.unwrap_err(), NotMoved::Stopped);
    r.until("", |e| matches!(e, Event::Idle { .. })).await;

    // Stopped at every point where that can be.
    for at in ["Packing", "Sending", "Placing"] {
        let h = r.fleet.weigh("", "box", take.clone()).await.unwrap();
        assert_eq!(h.room.roots[0].how, How::New);
        let stop = Stop::default();
        let (press, legs) = (stop.clone(), Arc::new(Mutex::new(Vec::new())));
        let seen = legs.clone();
        let tell = move |l: Leg| {
            let name = format!("{l:?}");
            if name.starts_with(at) {
                press.press();
            }
            seen.lock().unwrap().push(name);
        };
        let e = r.fleet.carry(h, stop, tell).await.unwrap_err();
        assert_eq!(e, NotMoved::Stopped, "{at}: {legs:?}");
        // It can be gone on with at once.
        let o = OpenSession {
            resume: id.clone(),
            ..OpenSession::default()
        };
        r.client("").open(&o).await.unwrap();
        r.until("", |e| matches!(e, Event::Ready { .. })).await;
        assert!(r.entry("box", &id).await.is_none());
    }
    r.turn("", &id, "there?").await;
    let old = r.entry("", &id).await.unwrap();
    assert_eq!((old.about.went, old.about.standing), (None, Standing::Open));
    for w in [&r.a, &r.b] {
        for _ in 0..1000 {
            let left = std::fs::read_dir(w.path("home/moves"));
            if left.map_or(0, Iterator::count) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let left = std::fs::read_dir(w.path("home/moves")).map_or(0, Iterator::count);
        assert_eq!(left, 0);
    }
}

#[tokio::test]
async fn one_that_is_stopped_while_it_is_packed_can_go_at_once() {
    let Some(mut r) = Rig::new(Script::new([says("One.")]), Script::new([])).await else {
        return;
    };
    // Enough that it takes a while.
    r.a.write("work/big.txt", &"0123456789abcdef\n".repeat(200_000));
    let id = r.begin(&r.new_session()).await;
    r.turn("", &id, "one").await;
    let take = Take {
        session: id.clone(),
        ..Take::default()
    };
    let h = r.fleet.weigh("", "box", take).await.unwrap();
    let ask = json!({"take": h.take, "room": h.room, "sessions": [id]});
    let c = r.client("");
    // The first time its session has to close, and the second time it is packed at once.
    for _ in 0..2 {
        let (first, ask1) = (c.clone(), ask.clone());
        let first = tokio::spawn(async move { first.call("move.pack", ask1).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        c.call("move.drop", json!({"session": id})).await.unwrap();
        let p = c.call("move.pack", ask.clone()).await.unwrap();
        let _ = first.await.unwrap();
        for _ in 0..10 {
            let read = c.call("move.read", json!({"id": p["id"], "at": 0, "most": 10}));
            read.await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        c.call("move.drop", json!({"id": p["id"]})).await.unwrap();
    }
    for _ in 0..100 {
        let left = std::fs::read_dir(r.a.path("home/moves"));
        if left.map_or(0, Iterator::count) == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("a parcel is left");
}

#[tokio::test]
async fn one_that_was_let_go_of_is_taken_up_later() {
    let Some(mut r) = Rig::new(Script::new([says("One.")]), Script::new([])).await else {
        return;
    };
    let o = r.new_session();
    let id = r.begin(&o).await;
    r.turn("", &id, "one").await;
    // The window goes away between the two last steps: that is what is written down.
    let (a, b) = (r.client(""), r.client("box"));
    let take = json!({"session": id});
    let going = a.call("move.look", take.clone()).await.unwrap();
    let room = b.call("move.room", json!({"going": going})).await.unwrap();
    let ask = json!({"take": take, "room": room, "sessions": [id]});
    let p = a.call("move.pack", ask).await.unwrap();
    let begin = b.call("move.begin", json!({"parcel": p})).await.unwrap();
    assert_eq!(begin["at"], 0);
    let data = a.call("move.read", json!({"id": p["id"], "at": 0}));
    let data = data.await.unwrap()["data"].take();
    let put = json!({"id": p["id"], "at": 0, "data": data});
    b.call("move.write", put).await.unwrap();
    let ask = json!({"id": p["id"], "room": room});
    let placed = b.call("move.place", ask.clone()).await.unwrap();
    // An answer that got lost is given again.
    assert_eq!(b.call("move.place", ask).await.unwrap(), placed);
    assert!(r.entry("box", &id).await.is_none());
    let leave = json!({"id": p["id"], "session": id, "to": "box"});
    a.call("move.leave", leave.clone()).await.unwrap();
    a.call("move.leave", leave).await.unwrap();
    assert!(r.entry("", &id).await.unwrap().about.went.is_some());
    assert!(r.entry("box", &id).await.is_none());

    let at = r._home.path().join("machines/moves");
    std::fs::create_dir_all(&at).unwrap();
    let o = json!({"from": "", "to": "box", "session": id, "parcel": p["id"], "name": "box"});
    std::fs::write(at.join("x.json"), o.to_string()).unwrap();
    let place = Place::Here {
        home: r.b.path("home"),
        program: "/nowhere/cheaphand".into(),
    };
    r.fleet
        .join("box", place, Some(reached(&r.b.path("home")).await), false);
    for _ in 0..500 {
        if r.fleet.client("box").is_some() && r.entry("box", &id).await.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(r.entry("box", &id).await.is_some());

    // Somebody goes on with the one that stayed, on purpose.
    let back = json!({"session": id});
    r.client("").call("move.back", back).await.unwrap();
    let old = r.entry("", &id).await.unwrap();
    assert_eq!((old.about.went, old.about.standing), (None, Standing::Open));
}

#[tokio::test]
async fn all_that_stands_under_it_goes_along() {
    let a = Script::new([says("One."), says("Two."), says("Three."), says("Side.")]);
    let Some(mut r) = Rig::new(a, Script::new([])).await else {
        return;
    };
    let o = r.new_session();
    let top = r.begin(&o).await;
    r.turn("", &top, "one").await;
    let mut all = vec![top.clone()];
    for text in ["two", "three"] {
        let o = OpenSession {
            parent: all.last().unwrap().clone(),
            ..r.new_session()
        };
        let id = r.begin(&o).await;
        r.turn("", &id, text).await;
        all.push(id);
    }
    let side = OpenSession {
        beside: all[1].clone(),
        side: "side".into(),
        ..OpenSession::default()
    };
    let side = r.begin(&side).await;
    r.turn("", &side, "aside").await;
    let mut other = r.new_session();
    other.parent.clear();
    let other = r.begin(&other).await;

    r.moves("", "box", &all[0]).await.unwrap();
    for (i, id) in all.iter().enumerate() {
        let new = r.entry("box", id).await.unwrap();
        let parent = i.checked_sub(1).map(|i| all[i].as_str());
        assert_eq!(new.about.parent, parent.unwrap_or_default());
        assert!(r.entry("", id).await.unwrap().about.went.is_some());
    }
    let beside = r
        .client("box")
        .call("session.list", json!({"beside": all[1]}));
    let beside = beside.await.unwrap();
    assert_eq!(beside["sessions"][0]["id"], side);
    // One in the middle comes back alone where that is wanted.
    let take = Take {
        session: all[1].clone(),
        alone: true,
        ..Take::default()
    };
    let h = r.fleet.weigh("box", "", take).await.unwrap();
    r.fleet.carry(h, Stop::default(), |_| {}).await.unwrap();
    let went = |e: Option<SessionEntry>| e.unwrap().about.went.is_some();
    assert!(!went(r.entry("", &all[1]).await) && went(r.entry("", &all[2]).await));
    assert!(went(r.entry("box", &all[1]).await) && !went(r.entry("box", &all[2]).await));
    let open = r.client("").sessions("").await.unwrap().sessions;
    assert!(open.iter().all(|s| s.id != other || s.about.went.is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_whose_user_has_not_turned_it_on_has_no_part_in_it() {
    let Some(mut r) = Rig::new(Script::new([says("One.")]), Script::new([])).await else {
        return;
    };
    let id = r.begin(&r.new_session()).await;
    r.turn("", &id, "one").await;
    let take = Take {
        session: id,
        ..Take::default()
    };
    let h = r.fleet.weigh("", "box", take.clone()).await.unwrap();
    // The one that would take it in.
    r.b.set("move_sessions", false.into());
    let why = r.fleet.weigh("", "box", take.clone()).await.unwrap_err();
    assert!(why.message.contains("off on box"), "{}", why.message);
    let parcel = serde_json::json!({"parcel": {"session": "x", "id": "y", "bytes": 1, "sum": "z"}});
    let to = r.client("box");
    assert!(to.call("move.begin", parcel).await.is_err());
    let to = h.to.clone();
    let r2 = r.fleet.carry(h, Stop::default(), |_| {}).await;
    assert!(matches!(r2, Err(NotMoved::Failed(_))), "{to}: {r2:?}");
    assert!(!r.b.path("home/moves").exists());
    // The one that it is on.
    r.b.set("move_sessions", true.into());
    r.a.set("move_sessions", false.into());
    let why = r.fleet.weigh("", "box", take.clone()).await.unwrap_err();
    assert!(why.message.contains("/settings move_sessions on"));
    // It is as it was.
    let id = take.session;
    r.client("")
        .open(&OpenSession {
            resume: id.clone(),
            ..r.new_session()
        })
        .await
        .unwrap();
}
