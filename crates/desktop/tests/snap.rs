//! What belongs to a session stands under it at the left: one press, or a key, goes from any of it
//! to any other, and each is found as it was left.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::{Event, Said, Sent, SessionEntry, Spot, Stands, Thread};
use scene::{HOUR, NOW, S, SAYS, Scene, answer, clock, session, start, user};
use serde_json::json;

const SHOP: &str = "/home/me/shop";

/// The keys with Cmd on a Mac, and with Ctrl elsewhere.
macro_rules! with {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// Has the agent of a session send a change for review.
fn send_in(s: &mut SessionEntry, title: &str, branch: &str, looked: bool) {
    let id = s.about.sent(
        Sent {
            root: format!("{SHOP}-{branch}"),
            branch: branch.into(),
            base: "main".into(),
            title: title.into(),
            body: Some(SAYS.into()),
            files: 2,
            add: 12,
            del: 3,
            ..Sent::default()
        },
        NOW,
    );
    let mut all = s.about.attachments.iter_mut();
    let r = all.find(|a| a.id == id).unwrap().review.as_mut().unwrap();
    // review-base goes by the clock.
    (r.first, r.new) = (clock(), !looked);
}

fn sessions() -> Vec<SessionEntry> {
    let mut coupon = session(S, "shop", "Fix the coupon", 0);
    send_in(&mut coupon, "Round prices to whole cents", "round", true);
    send_in(&mut coupon, "Take the coupon off once", "once", false);
    let mut card = session("card", "shop", "Charge a card only once", HOUR);
    send_in(&mut card, "Give each charge a key", "key", false);
    send_in(&mut card, "Retry with the same key", "retry", true);
    let mut api = session("api", "shop", "Rework the payment API", 2 * HOUR);
    send_in(&mut api, "Split the payment client", "split", true);
    let notes = session("blog", "work", "Release notes", 3 * HOUR);
    vec![coupon, card, api, notes]
}

/// Four sessions. The one in view has two reviews, one of them with a comment that its agent is at,
/// and two sub-agents.
fn shop(width: f32, height: f32, theme: &str) -> Scene {
    let mut s = Scene::sized(width, height, theme).readied();
    *s.outside.diff.lock().unwrap() = include_str!("pull.diff").into();
    s.set_sessions(sessions());
    s.all([
        user("The coupon is taken off twice. Fix it, and round to whole cents in a change of its own."),
        Event::Busy,
        answer("Both are there for you to review. I'm on your comment now."),
        start("a", "agent", "Find every place that rounds a price"),
        start("b", "agent", "Run the tests of the shop"),
    ]);
    let threads = vec![Thread {
        id: 1,
        root: format!("{SHOP}-round"),
        at: Spot {
            file: "src/cart.rs".into(),
            line: 4,
            ..Spot::default()
        },
        said: vec![Said {
            text: "Round only once, at the end.".into(),
            ..Said::default()
        }],
        stands: Stands::Sent,
        ..Thread::default()
    }];
    s.on(Event::Notes { threads });
    s
}

fn go(s: &mut Scene, title: &str) {
    let (x, y) = s.row(title);
    s.click(x, y);
    s.calm();
}

#[test]
fn what_belongs_to_a_session_is_one_press_away() {
    let mut s = shop(1280., 800., "light");
    s.check("snap-1-talk");
    // Of the others only what is new to the user shows.
    assert!(s.has_row("Give each charge a key"));
    assert!(!s.has_row("Retry with the same key") && !s.has_row("Split the payment client"));
    go(&mut s, "Take the coupon off once");
    s.check("snap-2-review");
    go(&mut s, "Run the tests of the shop");
    assert!(!s.has_page());
    s.check("snap-3-agent");
    go(&mut s, "Fix the coupon");
    s.check("snap-4-back");
}

#[test]
fn a_page_is_found_as_it_was_left() {
    let mut s = shop(1280., 800., "light");
    go(&mut s, "Take the coupon off once");
    let (x, y) = s.middle_of("tab-files");
    s.click(x, y);
    s.scroll(-6.);
    s.calm();
    s.point(900., 780.);
    s.calm();
    let left = s.image();
    go(&mut s, "Round prices to whole cents");
    go(&mut s, "Fix the coupon");
    go(&mut s, "Take the coupon off once");
    s.point(900., 780.);
    s.calm();
    assert!(left == s.image(), "the same file, as far down");
}

#[test]
fn the_editor_of_a_review_stays_open_too() {
    let mut s = shop(1440., 900., "light");
    go(&mut s, "Take the coupon off once");
    for id in ["tab-files", "code-button"] {
        let (x, y) = s.middle_of(id);
        s.click(x, y);
        s.calm();
    }
    s.point(900., 880.);
    s.calm();
    s.check("snap-9-editor");
    let left = s.image();
    go(&mut s, "Fix the coupon");
    go(&mut s, "Take the coupon off once");
    s.point(900., 880.);
    s.calm();
    assert!(left == s.image(), "the editor, with the same file");
}

#[test]
fn keys_go_from_line_to_line_and_back() {
    let mut s = shop(1280., 800., "light");
    let shows = |s: &Scene| s.asked("review.read").last().cloned();
    s.press(with!("alt-down"));
    assert_eq!(shows(&s), Some(json!({"session": S, "id": 2})));
    s.press(with!("alt-down"));
    assert_eq!(shows(&s), Some(json!({"session": S, "id": 1})));
    assert!(s.has_page());
    // Back and forth between the last two.
    s.press(with!("alt-left"));
    assert_eq!(shows(&s), Some(json!({"session": S, "id": 2})));
    s.press(with!("alt-left"));
    assert_eq!(shows(&s), Some(json!({"session": S, "id": 1})));
    s.press(with!("alt-up"));
    s.press(with!("alt-up"));
    assert!(!s.has_page(), "the session is over its first line");
    // The tree has them all for its keys.
    s.press(with!("0"));
    s.press("down down enter");
    assert_eq!(shows(&s), Some(json!({"session": S, "id": 1})));
}

#[test]
fn a_review_of_another_session_opens_with_that() {
    let mut s = shop(1280., 800., "light");
    go(&mut s, "Give each charge a key");
    let open = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(open["resume"], "card");
    let read = s.asked("review.read").last().cloned();
    assert_eq!(read, Some(json!({"session": "card", "id": 1})));
    assert!(s.has_page());
    s.check("snap-5-other");
    // By its title it is found too, also one that shows nowhere.
    s.press(with!("k"));
    s.write("split the");
    s.calm();
    s.check("snap-6-found");
    s.press("enter");
    let read = s.asked("review.read").last().cloned();
    assert_eq!(read, Some(json!({"session": "api", "id": 1})));
    // Going elsewhere closes the box.
    s.press(with!("k"));
    s.press(with!("alt-left"));
    assert!(!s.has_palette());
}

#[test]
fn one_that_is_done_with_leaves_the_list() {
    let mut s = shop(1280., 800., "dark");
    let (x, y) = s.row("Round prices to whole cents");
    s.point(x, y);
    s.calm();
    s.check("snap-7-dark");
    s.press(with!("0"));
    s.press("down down a");
    let last = s.asked("about.change").last().cloned();
    let done = json!({"session": S, "change": {"do": "dealt", "id": 1, "on": true}});
    assert_eq!(last, Some(done));
    let mut all = sessions();
    let mut mine = all[0].about.attachments.iter_mut();
    let r = mine.find(|a| a.id == 1).unwrap().review.as_mut().unwrap();
    r.done = true;
    s.point(700., 300.);
    s.set_sessions(all);
    assert!(!s.has_row("Round prices to whole cents"));
    // It is still there to be opened, and has its line while it is.
    s.send(Action::Review(1));
    s.calm();
    assert!(s.has_row("Round prices to whole cents"));
    s.check("snap-8-done");
}

#[test]
fn nothing_moves_from_under_the_mouse() {
    let mut s = shop(1280., 800., "light");
    let (x, y) = s.row("Release notes");
    s.point(x, y);
    s.click(x, y);
    s.calm();
    assert_eq!(s.row("Release notes"), (x, y), "what was over it stays");
    s.point(700., 300.);
    s.calm();
    assert!(s.row("Release notes").1 < y, "until the mouse has left");
}
