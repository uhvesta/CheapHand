//! Sessions about a pull request.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::aside::Purpose;
use cheaphand_desktop::desk::{Action, Do};
use cheaphand_protocol::{Event, PullOf, Spot, Stands, Thread};
use scene::{HOUR, S, Scene, session};
use serde_json::json;

fn pull(head: &str, newer: u64) -> Event {
    let pull = PullOf {
        name: "acme/shop#142".into(),
        title: "Take the coupon off once".into(),
        state: "Open".into(),
        base: "main".into(),
        head: head.into(),
        latest: "b".into(),
        newer,
        ..PullOf::default()
    };
    Event::Pull { pull }
}

fn slash(line: &str) -> Action {
    Action::Do(Do::Slash(line.into()))
}

#[test]
fn one_is_picked_or_named_and_gets_a_session() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.set_sessions(vec![session(S, "work", "Fix the cart", 0)]);
    s.send(slash("pr"));
    s.check("pulls");
    let before = s.asked("session.open").len();
    s.press("down enter");
    let open = s.asked("session.open");
    assert_eq!(open.len(), before + 1);
    let last = open.last().unwrap();
    assert_eq!(
        (&last["pull"], &last["cwd"]),
        (&json!("acme/shop#142"), &json!(null))
    );

    // A link in the box for sessions does the same, or goes to the one there is.
    let mut one = session("other", "work", "Look at the coupon", HOUR);
    if let Event::Pull { pull } = pull("a", 0) {
        one.about.pull = Some(pull);
    }
    s.set_sessions(vec![session(S, "work", "Fix the cart", 0), one]);
    s.send(Action::Palette(Some(Purpose::Go)));
    s.write("https://github.com/acme/shop/pull/142/files");
    s.check("pulls-named");
    s.press("down enter");
    assert_eq!(s.asked("session.open").len(), before + 2);
}

#[test]
fn what_is_new_is_only_taken_when_asked_and_posting_shows_the_text() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.set_sessions(vec![session(S, "work", "Take the coupon off once", 0)]);
    *s.outside.diff.lock().unwrap() = include_str!("pull.diff").into();
    s.on(pull("a", 2));
    s.check("pulls-new");
    assert!(s.asked("pull.update").is_empty());
    s.send(slash("pr update"));
    assert_eq!(s.asked("pull.update"), [json!({"session": S})]);
    s.send(Action::PullChanges);
    assert!(s.has_page());
    let read = s.asked("pull.read").len();
    // The page goes along with the checkout.
    s.on(pull("b", 0));
    assert_eq!(s.asked("pull.read").len(), read + 1);

    let threads = vec![Thread {
        id: 1,
        at: Spot {
            file: "src/cart.rs".into(),
            line: 3,
            ..Spot::default()
        },
        said: vec![cheaphand_protocol::Said {
            text: "Should this be checked_sub?".into(),
            ..cheaphand_protocol::Said::default()
        }],
        stands: Stands::Unsent,
        ..Thread::default()
    }];
    s.on(Event::Notes { threads });
    s.check("pulls-review");
    s.send(Action::PostNotes);
    s.check("pulls-post");
    s.press("enter");
    assert!(s.asked("pull.post").is_empty());
    s.send(slash("pr post"));
    s.press("down enter");
    let want = json!({"session": S, "text": "", "notes": [{"id": 1, "text": "Should this be checked_sub?"}]});
    assert_eq!(s.asked("pull.post"), [want]);
}
