//! Sessions of several computers in one tree.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_client::{Asked, Asking, Need, News, Question};
use cheaphand_desktop::aside::Purpose;
use cheaphand_desktop::beside::What;
use cheaphand_desktop::desk::Action;
use cheaphand_desktop::machines::Fleet;
use cheaphand_protocol::Happened;
use scene::{Scene, forest, ready, session, wide};
use serde_json::json;

fn far(s: &mut Scene, name: &str, news: News) {
    s.send(Action::Far(name.into(), news));
}

/// The last request with this name, and the machine that it went to.
fn sent(s: &Scene, method: &str) -> String {
    let all = s.outside.sent.lock().unwrap();
    let last = all.iter().rev().find(|x| x.1 == method);
    last.map(|x| x.0.clone()).unwrap_or("-".into())
}

fn reached(s: &Scene) -> Vec<String> {
    s.outside.reached.lock().unwrap().clone()
}

fn go(id: &str) -> Action {
    Action::Go {
        session: id.into(),
        cwd: "/srv/train".into(),
    }
}

#[test]
fn a_machine_is_added_and_its_sessions_stand_among_the_others() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.set_sessions(forest());
    // Without one there is nothing about machines but a line at the end of the box.
    s.send(Action::Add);
    assert!(!s.has_palette());
    s.send(Action::Places {
        last: String::new(),
        names: vec!["buildbox".into(), "studio".into()],
    });
    s.send(Action::Palette(Some(Purpose::Go)));
    s.write("add a");
    s.press("enter");
    s.write("bu");
    s.check("machine-add");
    s.press("enter");
    let list = s.asked("settings.set").last().cloned();
    assert_eq!(list, Some(json!({"key": "machines", "value": "buildbox"})));
    assert_eq!(sent(&s, "settings.set"), "");
    assert_eq!(reached(&s), ["machines buildbox new buildbox"]);

    let text = "The authenticity of host 'buildbox (10.0.0.7)' can't be established.\nED25519 key fingerprint is SHA256:x1k9TqS0m3h4shThatStandsHere0fA8s3KzQ.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])?";
    let q = |id, text: &str, kind| {
        News::Asks(Asking::Asks(Question {
            id,
            text: text.into(),
            kind,
        }))
    };
    far(&mut s, "buildbox", q(7, text, Asked::YesOrNo));
    s.check("machine-new");
    // Enter alone is no yes.
    s.press("enter");
    assert_eq!(reached(&s).len(), 1);
    s.press("ctrl-enter");
    assert_eq!(reached(&s)[1], "answer 7 yes");
    let asks = "me@buildbox's password:";
    far(&mut s, "buildbox", q(8, asks, Asked::Secret));
    s.write("hunter2");
    s.check("machine-secret");
    s.press("enter");
    assert_eq!(reached(&s)[2], "answer 8 hunter2");
    far(&mut s, "buildbox", q(9, asks, Asked::Secret));
    s.press("escape");
    assert_eq!(reached(&s)[3], "answer 9 -");

    far(&mut s, "buildbox", News::Up("/home/you".into()));
    assert_eq!(sent(&s, "session.list"), "buildbox");
    s.row("Nightly benchmarks");
    // What is asked of a session goes to its machine.
    s.send(go("train"));
    assert_eq!(sent(&s, "session.open"), "buildbox");
    far(
        &mut s,
        "buildbox",
        News::Happened("train".into(), Happened::from(ready())),
    );
    s.write("go on");
    s.press("enter");
    assert_eq!(sent(&s, "session.prompt"), "buildbox");
    // A chat beside it is there too, with all that is done in it.
    s.send(Action::Beside(Some(What::Side)));
    assert_eq!(s.asked("session.open").pop().unwrap()["beside"], "train");
    let side = News::Happened("s2".into(), Happened::from(ready()));
    far(&mut s, "buildbox", side);
    s.write("/resume");
    s.press("enter");
    let list = s.asked("session.list").pop().unwrap();
    assert_eq!(list, json!({"beside": "train"}));
    s.write("/compact");
    s.press("enter");
    for method in ["session.open", "session.list", "session.compact"] {
        assert_eq!(sent(&s, method), "buildbox", "{method}");
    }
    s.send(Action::Beside(None));
    s.send(Action::Terminals);
    assert_eq!(sent(&s, "shell.open"), "buildbox");
    s.send(Action::Terminals);
    s.send(Action::AllChanges);
    assert_eq!(sent(&s, "review.list"), "buildbox");
    s.send(Action::Unread {
        session: "flaky".into(),
        on: true,
    });
    assert_eq!(sent(&s, "about.change"), "");
    // One under it is there too, and + asks where.
    s.send(Action::Under("train".into()));
    assert_eq!(sent(&s, "session.open"), "buildbox");
    s.send(Action::Add);
    s.check("machine-where");
    s.send(Action::Palette(None));

    s.send(Action::Fleet(Fleet::Remove("buildbox".into())));
    assert_eq!(reached(&s).last().unwrap(), "machines  new -");
    assert!(!s.has_row("Nightly benchmarks"));
}

#[test]
fn a_machine_that_is_away_keeps_its_place() {
    let mut s = wide();
    s.send(go("train"));
    far(
        &mut s,
        "buildbox",
        News::Happened("train".into(), Happened::from(ready())),
    );
    let mut old = session("cut", "work", "Cut the trailer", 7_200_000);
    old.working = true;
    far(&mut s, "studio", News::Known(vec![old]));
    let why = "buildbox can't be reached: Connection timed out.";
    far(&mut s, "buildbox", News::Cut(Some(why.into()), false));
    s.check("machine-away");
    // Nothing is asked of it meanwhile, and what is wanted of another session there is said.
    let n = s.outside.sent.lock().unwrap().len();
    s.send(Action::Away {
        session: "cut".into(),
        on: true,
    });
    assert_eq!(s.outside.sent.lock().unwrap().len(), n);
    // What is said in a session waits on the connection, which gives it there once it can.
    s.write("go on");
    s.wait(10_000);
    s.check("machine-waits");
    s.press("enter");
    assert_eq!(sent(&s, "session.prompt"), "buildbox");
    far(&mut s, "buildbox", News::Cut(None, false));
    far(
        &mut s,
        "studio",
        News::Stuck(
            Need::Program,
            "cheaphand isn't on studio, or not on the PATH there.".into(),
        ),
    );
    s.send(Action::Fleet(Fleet::Menu("studio".into())));
    s.check("machine-menu");
    s.press("enter");
    assert_eq!(reached(&s).last().unwrap(), "reach studio true");
}

#[test]
fn a_name_that_is_wrong_is_corrected() {
    let mut s = wide();
    s.send(Action::Fleet(Fleet::Add("me@gat".into())));
    let why = "ssh finds no machine called gat. Check how that is written, and that this computer is online.";
    far(&mut s, "me@gat", News::Stuck(Need::Name, why.into()));
    s.send(Action::Fleet(Fleet::Menu("me@gat".into())));
    s.check("machine-nameless");
    s.press("enter");
    let last = |s: &Scene| reached(s).last().unwrap().clone();
    assert!(!last(&s).contains("gat"), "{}", last(&s));
    // It is still there to go on with.
    s.write("e");
    s.press("enter");
    assert!(last(&s).ends_with("new me@gate"), "{}", last(&s));
}
