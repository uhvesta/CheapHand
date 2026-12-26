//! A session goes to another machine: from its menu, by letting go of it there, and back.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_client::{Arrived, News, NotMoved};
use cheaphand_desktop::aside::Purpose;
use cheaphand_desktop::carry::Carrying;
use cheaphand_desktop::desk::Action;
use cheaphand_desktop::machines::Fleet;
use cheaphand_protocol::{
    Checkout, Event, Going, GoingFile, GoingRoot, GoingSession, Haul, How, Leg, Plot, Room,
    RoomRoot, Standing, Went,
};
use scene::{Scene, forest, wide};

/// What a session would take along, with a file that somebody has to decide about.
fn haul() -> Haul {
    let git = Checkout {
        branch: "checkout-page".into(),
        ahead: 2,
        changed: 5,
        ..Checkout::default()
    };
    Haul {
        going: Going {
            title: "Checkout page".into(),
            host: "laptop".into(),
            home: "/home/me".into(),
            sessions: vec![GoingSession::default()],
            roots: vec![GoingRoot {
                path: "/home/me/shop".into(),
                plots: vec![Plot {
                    git: Some(git),
                    ..Plot::default()
                }],
                ..GoingRoot::default()
            }],
            asks: vec![GoingFile {
                path: "/home/me/shop/.env".into(),
                bytes: 212,
                secret: true,
            }],
            ..Going::default()
        },
        room: Room {
            host: "buildbox".into(),
            home: "/home/you".into(),
            roots: vec![RoomRoot {
                path: "/home/you/shop".into(),
                how: How::New,
                ..RoomRoot::default()
            }],
            misses: vec!["The MCP server figma".into()],
            ..Room::default()
        },
        ..Haul::default()
    }
}

fn scene() -> Scene {
    let mut s = wide();
    s.set("move_sessions", "true");
    s.happened("", Event::Settings.into());
    *s.outside.haul.lock().unwrap() = haul();
    s
}

fn done(s: &Scene) -> Vec<String> {
    s.outside.hauled.lock().unwrap().clone()
}

fn arrives(s: &mut Scene) {
    let h = s.outside.haul.lock().unwrap().clone();
    let line = done(s).pop().unwrap();
    let talk = line.split(' ').nth(2).unwrap().parse().unwrap();
    let a = Arrived {
        cwd: "/home/you/shop".into(),
        notes: Vec::new(),
    };
    // The other machine says that it has it, and this one that it went.
    let mut all = forest();
    for x in all.iter_mut().filter(|x| x.id == h.take.session) {
        let mut there = x.clone();
        x.about.went = Some(Went {
            to: h.to.clone(),
            ..Went::default()
        });
        x.about.standing = Standing::Archived;
        x.asks = false;
        h.to.clone_into(&mut there.host);
        "/home/you/shop".clone_into(&mut there.cwd);
        s.outside.sessions.lock().unwrap().push(there);
    }
    for x in s.outside.sessions.lock().unwrap().iter_mut() {
        if x.host != h.to
            && let Some(new) = all.iter().find(|n| n.id == x.id)
        {
            *x = new.clone();
        }
    }
    s.send(Action::Carry(Carrying::Done(talk, Box::new(h), Ok(a))));
}

fn sent(s: &Scene, method: &str) -> String {
    let all = s.outside.sent.lock().unwrap();
    let last = all.iter().rev().find(|x| x.1 == method);
    last.map(|x| x.0.clone()).unwrap_or("-".into())
}

#[test]
fn off_there_is_nothing_of_it() {
    let mut s = wide();
    let from = s.row("Checkout page");
    s.drag_on(from, (130., 700.), |s| s.check("carry-off"));
    let to = s.row("Nightly benchmarks");
    s.drag(from, to);
    s.right_click(from.0, from.1);
    s.write("another machine");
    s.press("enter");
    s.press("escape escape");
    s.send(Action::Palette(Some(Purpose::Go)));
    s.write("/move");
    s.check("carry-unsaid");
    assert!(done(&s).is_empty());
    assert!(s.asked("about.change").is_empty());
}

#[test]
fn a_session_goes_from_its_menu() {
    let mut s = scene();
    let (x, y) = s.row("Checkout page");
    s.click(x, y);
    // It stands elsewhere once it is seen.
    let (x, y) = s.row("Checkout page");
    s.right_click(x, y);
    s.write("another machine");
    s.press("enter");
    assert!(!s.has_palette());
    s.check("carry-where");
    s.press("enter");
    assert_eq!(done(&s), ["weigh page  > buildbox"]);
    s.check("carry-what");
    s.press("enter");
    let line = done(&s).pop().unwrap();
    assert!(line.starts_with("carry page"), "{line}");
    // A file with keys in it stays unless somebody says otherwise.
    assert!(!line.contains(".env"), "{line}");
    let talk = line.split(' ').nth(2).unwrap().parse().unwrap();
    let leg = Leg::Sending(3 << 20, 8 << 20);
    s.send(Action::Carry(Carrying::Leg(talk, leg)));
    s.check("carry-way");
    arrives(&mut s);
    assert_eq!(sent(&s, "session.open"), "buildbox");
    s.check("carry-there");
    // Without that machine there is what stayed, in the archive, with where it went.
    s.send(Action::Fleet(Fleet::Remove("buildbox".into())));
    assert!(!s.has_row("Checkout page"));
    s.send(Action::Archive);
    s.check("carry-stayed");
}

#[test]
fn a_session_is_let_go_of_on_a_machine() {
    let mut s = scene();
    let from = s.row("Checkout page");
    // The machines show at the foot of the list as long as something is held.
    s.drag_on(from, (130., 700.), |s| s.check("carry-held"));
    assert_eq!(done(&s), ["weigh page  > buildbox"]);
}

#[test]
fn a_session_goes_under_one_on_another_machine() {
    let mut s = scene();
    let (from, to) = (s.row("Checkout page"), s.row("Nightly benchmarks"));
    s.drag(from, to);
    assert_eq!(done(&s), ["weigh page  > buildbox"]);
    s.press("enter");
    arrives(&mut s);
    assert_eq!(sent(&s, "about.change"), "buildbox");
    let change = s.asked("about.change").pop().unwrap();
    assert_eq!(change["session"], "page");
    assert_eq!(change["change"]["parent"], "train", "{change}");
}

#[test]
fn one_that_did_not_get_there_is_where_it_was() {
    let mut s = scene();
    let from = s.row("Checkout page");
    let to = s.row("Nightly benchmarks");
    s.drag(from, to);
    s.press("enter");
    let line = done(&s).pop().unwrap();
    let talk = line.split(' ').nth(2).unwrap().parse().unwrap();
    let h = s.outside.haul.lock().unwrap().clone();
    let why = "The connection to buildbox was cut.";
    let r = Err(NotMoved::Failed(why.into()));
    s.send(Action::Carry(Carrying::Done(talk, Box::new(h), r)));
    s.check("carry-failed");
    assert_ne!(sent(&s, "about.change"), "buildbox");
    let (x, y) = s.row("Checkout page");
    s.click(x, y);
    assert_eq!(sent(&s, "session.open"), "");
}

#[test]
fn a_machine_that_is_away_takes_none() {
    let mut s = scene();
    let it = Carrying::To {
        session: "page".into(),
        machine: "studio".into(),
        under: String::new(),
    };
    s.send(Action::Carry(it));
    assert!(done(&s).is_empty());
    // One on another machine can come here.
    s.send(Action::Far("buildbox".into(), News::Up("/home/you".into())));
    let it = Carrying::To {
        session: "train".into(),
        machine: String::new(),
        under: String::new(),
    };
    s.send(Action::Carry(it));
    assert_eq!(done(&s), ["weigh train buildbox > "]);
    s.send(Action::Palette(Some(Purpose::Go)));
    assert!(s.has_palette());
}
