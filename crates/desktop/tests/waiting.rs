//! What was said while the model works stands over the message box until it is its turn.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::beside::What;
use cheaphand_desktop::desk::Action;
use cheaphand_protocol::{Event, Queued, Waits};
use scene::{Scene, answer, user};
use serde_json::json;

fn one(id: u64, text: &str, what: Waits) -> Queued {
    Queued {
        id,
        text: text.into(),
        what,
        comes: false,
    }
}

fn queue(list: Vec<Queued>, held: bool) -> Event {
    Event::Queue { list, held }
}

fn works() -> Scene {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.all([
        user("Rename the parser"),
        Event::Busy,
        answer("Looking at who uses it."),
    ]);
    s
}

fn all() -> Vec<Queued> {
    let quick = Waits::Model {
        model: "quick".into(),
        effort: "low".into(),
    };
    vec![
        one(
            1,
            "Leave the tests alone\nand the README\n\nand the docs\nand what is made",
            Waits::Step,
        ),
        one(2, "/compact the parser", Waits::Command),
        one(3, "/model quick low", quick),
        one(4, "Then make it faster", Waits::Message),
    ]
}

#[test]
fn what_waits_is_seen_taken_back_and_sent_now() {
    let mut s = works();
    s.on(queue(all(), false));
    s.check("waits");
    // The arrow brings the last one back into the empty box.
    s.press("up");
    // Which that is, the server knows best.
    assert_eq!(s.asked("session.take_back").pop().unwrap()["id"], 0);
    // With words in the box they stay, and go now with what waits.
    s.write("One more thing");
    s.press("alt-m");
    assert_eq!(s.asked("session.prompt").len(), 1);
    assert_eq!(s.asked("session.force").len(), 1);
    assert_eq!(s.drafts().0, "");
    // The cross of one takes that one.
    s.click(1116., 614.);
    assert_eq!(s.asked("session.take_back").last().unwrap()["id"], 2);
    s.click(1093., 690.);
    assert_eq!(s.asked("session.force").len(), 2);
    // After a stop it is held.
    s.on(Event::Idle { aborted: true });
    s.on(queue(all(), true));
    s.check("waits-held");
}

#[test]
fn what_waits_in_a_side_chat_is_there() {
    let mut s = works();
    s.send(Action::Beside(Some(What::Side)));
    s.happened("s2", scene::ready().into());
    s.write("why?");
    s.press("enter");
    s.happened("s2", Event::Busy.into());
    s.happened(
        "s2",
        scene::start("1", "agent", "Look for the reason").into(),
    );
    s.write("and how?");
    s.press("enter");
    let list = vec![one(1, "and how?", Waits::Step)];
    s.happened("s2", queue(list, false).into());
    s.check("waits-beside");
    s.press("up");
    assert_eq!(s.asked("session.take_back").pop().unwrap()["session"], "s2");
    s.press("alt-m");
    assert_eq!(s.asked("session.force"), [json!({"session": "s2"})]);
}

/// The word stands with what waits, and what is being written isn't part of that yet.
#[test]
fn a_click_sends_what_waits_and_not_what_is_being_written() {
    let mut s = works();
    s.on(queue(
        vec![one(1, "Leave the tests alone", Waits::Step)],
        false,
    ));
    s.write("And while you are at");
    s.clicks(1093., 690., 2);
    assert_eq!(s.asked("session.force"), [json!({"session": scene::S})]);
    assert_eq!(s.asked("session.prompt").len(), 0);
    assert_eq!(s.drafts().0, "And while you are at");
}

/// The button that sends stops the turn from then on.
#[test]
fn a_double_click_doesnt_stop_what_it_just_sent() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.write("Rename the parser");
    s.click(1113., 759.);
    s.on(Event::Busy);
    s.click_again(1113., 759.);
    assert_eq!(s.asked("session.prompt").len(), 1);
    assert_eq!(s.asked("session.abort").len(), 0);
    s.click(1113., 759.);
    assert_eq!(s.asked("session.abort").len(), 1);
}

#[test]
fn what_waits_and_the_line_over_it_can_be_copied() {
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    let mut s = works();
    s.on(queue(all(), false));
    s.clicks(500., 666., 3);
    s.press(copy);
    assert_eq!(s.copied(), "Then make it faster");
    s.drag((462., 640.), (860., 690.));
    s.press(copy);
    let all =
        "the model quick with low effort\nThen make it faster\nWaits for the model's next step.";
    assert!(s.copied().starts_with(all), "{}", s.copied());
    // What goes on is said in a line that can be marked too, and its buttons still do something.
    s.clicks(440., 522., 2);
    s.press(copy);
    assert_eq!(s.copied(), "Working");
    s.click(1093., 690.);
    assert_eq!(s.asked("session.force").len(), 1);
}
