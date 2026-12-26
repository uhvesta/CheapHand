//! Moving a session, as far as it is talked about.

use std::collections::BTreeMap;

use cheaphand_protocol::{
    Checkout, Going, GoingFile, GoingRoot, GoingSession, Haul, How, Leg, Plot, Queued, Room,
    RoomRoot, Take, Went,
};

use super::*;
use crate::{CarryPick, CarryWish, Target};

fn haul() -> Haul {
    let plot = Plot {
        git: Some(Checkout {
            branch: "work".into(),
            ahead: 1,
            changed: 4,
            remotes: BTreeMap::default(),
            ..Checkout::default()
        }),
        ..Plot::default()
    };
    let session = |id: &str, title: &str| GoingSession {
        id: id.into(),
        title: title.into(),
        ..GoingSession::default()
    };
    Haul {
        from: String::new(),
        to: "me@box".into(),
        take: Take {
            session: S.into(),
            ..Take::default()
        },
        going: Going {
            session: S.into(),
            title: "Count".into(),
            host: "laptop".into(),
            home: "/Users/me".into(),
            sessions: vec![session(S, "Count"), session("s2", "Under it")],
            roots: vec![GoingRoot {
                path: "/Users/me/shop".into(),
                plots: vec![plot],
                ..GoingRoot::default()
            }],
            asks: vec![
                GoingFile {
                    path: "/Users/me/shop/.env".into(),
                    bytes: 40,
                    secret: true,
                },
                GoingFile {
                    path: "/Users/me/shop/data/".into(),
                    bytes: 12_345_678,
                    secret: false,
                },
            ],
            ..Going::default()
        },
        room: Room {
            host: "box".into(),
            home: "/home/me".into(),
            roots: vec![RoomRoot {
                path: "/home/me/shop-work".into(),
                how: How::Beside,
                why: "~/shop there has changes of its own".into(),
                ..RoomRoot::default()
            }],
            misses: vec!["The program cargo".into()],
            ..Room::default()
        },
        halt: false,
    }
}

fn target(name: &str, why: Option<&str>) -> Target {
    Target {
        name: name.into(),
        short: name.rsplit('@').next().unwrap().into(),
        why: why.map(str::to_owned),
    }
}

fn carries(t: &mut T) -> Vec<CarryWish> {
    let all = t.0.effects().into_iter();
    all.filter_map(|e| match e {
        Effect::Carry(w) => Some(w),
        _ => None,
    })
    .collect()
}

fn labels(t: &T) -> Vec<String> {
    let m = t.0.menu.as_ref().unwrap();
    let line = |i: &&Item| format!("{} | {}", i.label, i.hint);
    m.shown().iter().map(line).collect()
}

/// One whose user has turned it on.
fn on() -> T {
    let mut t = T::new();
    t.0.settings.settings.push(setting("move_sessions", "true"));
    t
}

fn talked() -> T {
    let mut t = on();
    t.on(Event::User { text: "hi".into() });
    t.on(Event::Title {
        text: "Count".into(),
    });
    t.0.effects();
    t
}

fn last(t: &T) -> String {
    match &t.0.entries.last().unwrap().body {
        Body::Note(x) | Body::Error(x) => x.clone(),
        b => panic!("{b:?}"),
    }
}

#[test]
fn off_there_is_nothing_of_it() {
    let shown = |t: &mut T| {
        t.0.typed("/mov", 4);
        let some = t.0.menu.as_ref().map_or(0, |m| {
            m.shown().iter().filter(|i| i.label == "/move").count()
        });
        t.0.typed("/move ", 6);
        let takes = t.0.takes();
        t.0.slash("help");
        let help = labels(t).iter().any(|l| l.starts_with("/move "));
        t.0.menu = None;
        (some, takes, help)
    };
    assert_eq!(shown(&mut on()), (1, "[MACHINE|stop]", true));
    let mut t = T::new();
    assert_eq!(shown(&mut t), (0, "", false));
    t.on(Event::User { text: "hi".into() });
    t.0.slash("move box");
    assert!(carries(&mut t).is_empty());
    assert_eq!(
        t.0.flashed(),
        Some("Moving sessions is off. /settings move_sessions on turns it on.")
    );
}

#[test]
fn a_word_names_a_machine() {
    let mut t = on();
    t.0.slash("move box");
    assert!(carries(&mut t).is_empty(), "nothing was said yet");
    let mut t = talked();
    t.0.slash("move box");
    let wish = CarryWish::Where {
        session: S.into(),
        words: "box".into(),
    };
    assert_eq!(carries(&mut t), [wish]);
    t.0.targets_are(S, "box", &[]);
    assert!(last(&t).contains("/machine user@box adds one"));
    let all = [
        target("me@box", None),
        target("me@boxer", None),
        target("gpu", Some("It is off.")),
        target("", None),
    ];
    for (words, name) in [("box", "me@box"), ("boxe", "me@boxer"), ("here", "")] {
        t.0.targets_are(S, words, &all);
        let take = Take {
            session: S.into(),
            ..Take::default()
        };
        let to = name.to_owned();
        assert_eq!(carries(&mut t), [CarryWish::Weigh { take, to }]);
    }
    t.0.targets_are(S, "bo", &all);
    assert!(
        last(&t).contains("none of the machines that it can go to: box, boxer, gpu, this computer")
    );
    t.0.targets_are(S, "gpu", &all);
    assert_eq!(
        last(&t),
        "gpu isn't there now, and the session stays here. It is off. /machine gpu shows what can be done."
    );
    t.0.targets_are(S, "", &all);
    assert_eq!(
        labels(&t),
        ["box | ", "boxer | ", "gpu | It is off.", "this computer | "]
    );
}

#[test]
fn what_goes_and_what_stays_is_said_before() {
    let mut t = talked();
    t.0.weighed(Ok(haul()));
    let m = t.0.menu.clone().unwrap();
    assert_eq!(m.title, "Move \"Count\" to box?");
    assert_eq!(
        m.about,
        [
            "The session under it goes along.",
            "~/shop goes to ~/shop-work on box, with the branch work, 1 commit that no remote has, 4 changed files.",
            "~/shop there has changes of its own, and stays as it is.",
            "Stays here, as Git ignores them or keys may be in them: .env, data/.",
            "Not on box:",
            "  The program cargo",
        ]
    );
    assert_eq!(
        labels(&t),
        [
            "Move it | the whole conversation and what is named here",
            "Choose what else goes along | 2 files or folders stay here",
            "Only this session | what is under it stays",
            "Only the conversation | all files stay",
            "Leave it here | ",
        ]
    );
    // One file is marked, and the other isn't.
    t.0.pick(Pick::Carry(CarryPick::Files));
    t.0.pick(Pick::Carry(CarryPick::File(0)));
    t.0.pick(Pick::Carry(CarryPick::File(1)));
    t.0.pick(Pick::Carry(CarryPick::File(1)));
    assert_eq!(
        labels(&t),
        [
            "Go on | with those that are marked",
            "[x] .env | 40 bytes, keys may be in it",
            "[ ] data/ | 12 MB",
        ]
    );
    t.0.pick(Pick::Carry(CarryPick::Back));
    assert_eq!(
        labels(&t)[1],
        "Choose what else goes along | 1 of 2 go along"
    );
    t.0.effects();
    t.0.pick(Pick::Carry(CarryPick::Go { halt: false }));
    let all = carries(&mut t);
    let [CarryWish::Go(h)] = &all[..] else {
        panic!("{all:?}")
    };
    assert_eq!(h.take.files, ["/Users/me/shop/.env"]);

    t.0.weighed(Ok(haul()));
    t.0.effects();
    t.0.pick(Pick::Carry(CarryPick::Alone));
    let all = carries(&mut t);
    assert!(matches!(&all[..], [CarryWish::Weigh { take, .. }] if take.alone));
}

#[test]
fn one_on_its_way_tells_how_far_it_is() {
    let mut t = talked();
    t.on(Event::Busy);
    let queued = Queued {
        id: 3,
        text: "and this".into(),
        ..Queued::default()
    };
    t.on(Event::Queue {
        list: vec![queued],
        held: false,
    });
    let mut h = haul();
    h.going.busy = vec![S.into()];
    t.0.weighed(Ok(h));
    assert!(labels(&t)[0].starts_with("Move it when its turn is over"));
    t.0.pick(Pick::Carry(CarryPick::Go { halt: true }));
    assert_eq!(t.0.draft(), "and this");
    let count = t.0.entries.len();
    t.0.leg(&Leg::Sending(5_000_000, 20_000_000));
    assert_eq!(
        last(&t),
        "Moving \"Count\" to box: 25% of 20 MB. /move stop keeps it here."
    );
    // It is closed for that, and nothing can be said in it.
    t.on(Event::Stopped);
    assert_eq!(t.0.entries.len(), count);
    t.0.fill("more");
    t.0.submit(false);
    assert_eq!(t.0.draft(), "more");
    t.0.effects();
    t.0.slash("move stop");
    assert_eq!(carries(&mut t), [CarryWish::Stop]);
    assert_eq!(t.0.carried(Err(None)), None);
    let opens = |e: &Effect| matches!(e, Effect::Ask(Ask::Open(o)) if o.resume == S);
    assert!(t.0.effects().iter().any(opens));

    let mut t = talked();
    t.0.weighed(Ok(haul()));
    t.0.pick(Pick::Carry(CarryPick::Go { halt: false }));
    t.on(Event::Stopped);
    let said = t.0.carried(Ok(vec!["x stays.".into()]));
    assert_eq!(
        said.unwrap(),
        "Moved here from laptop, with the whole conversation. x stays."
    );
}

#[test]
fn one_that_went_is_gone_to_and_not_brought_back() {
    let mut t = T::new();
    let mut s = SessionEntry {
        id: "s9".into(),
        title: "Old".into(),
        ..SessionEntry::default()
    };
    s.about.standing = cheaphand_protocol::Standing::Archived;
    s.about.went = Some(Went {
        to: "me@box".into(),
        ..Went::default()
    });
    t.0.offer_archived(&[s]);
    assert_eq!(labels(&t), ["Old | moved to box"]);
    let pick = t.0.menu.as_ref().unwrap().chosen().unwrap().pick.clone();
    t.0.pick(pick);
    assert_eq!(
        labels(&t),
        [
            "Go to it on box | ",
            "Go on with the copy here all the same | as it was when it went; the other one goes its own way",
            "Leave it | ",
        ]
    );
}
