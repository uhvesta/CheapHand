//! A window with little room, and one with more than it needs.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::Event;
use scene::{Scene, answer, end, file, permission, start, usage, user};

const PULL: &str = include_str!("pull.diff");

fn busy(width: f32, theme: &str) -> Scene {
    let mut s = Scene::sized(width, 760., theme).readied();
    *s.outside.diff.lock().unwrap() = PULL.to_owned();
    s.all([
        user("The coupon is taken off twice. Fix it, and check who else uses the total."),
        Event::Busy,
        start("1", "bash", "cat src/coupon.rs tests/cart.rs tests/other_things_about_the_cart.rs"),
        end("1", true, "pub struct Coupon;\nexit 0", 12),
        start("2", "bash", "cargo test -q cart 2>&1 | tail -20"),
        end("2", false, "test result: FAILED. 11 passed; 1 failed\nexit 101", 4200),
        answer("It comes off **twice**, in `src/cart.rs`:\n\n```rust\nlet sum = items.iter().map(|i| i.price * i.count).sum::<u32>() - coupon;\n```\n\n| Cart | Coupon | Before | Now |\n|---|--:|--:|--:|\n| 20 | 5 | 10 | 15 |"),
        Event::Changed {
            turn: "t".into(),
            files: vec![
                file("src/cart.rs", "modified", 1, 2),
                file("tests/cart.rs", "modified", 9, 0),
            ],
        },
        usage(118_200),
    ]);
    s
}

fn asks(s: &mut Scene) {
    s.all([
        start("6", "bash", "git push origin coupon-once"),
        permission("6", "git push origin coupon-once", &["bash(git push:*)"]),
    ]);
}

#[test]
fn the_sessions_lie_over_a_narrow_window() {
    let mut s = busy(520., "light");
    assert_eq!(s.stands().1, "");
    s.check("narrow-520");
    s.press("ctrl-b");
    assert_eq!(s.stands().1, "Sessions");
    s.check("narrow-sessions");
    s.press("escape");
    assert_eq!(
        (s.stands().1.as_str(), s.keys_at().as_str()),
        ("", "Message")
    );
    // Going to one closes it, and so does a click beside it.
    s.press("ctrl-b");
    let (x, y) = s.row("Search in titles");
    s.click(x, y);
    assert_eq!(s.stands().1, "");
    s.press("ctrl-0");
    assert_eq!(
        (s.stands().1.as_str(), s.keys_at().as_str()),
        ("Sessions", "Tree")
    );
    s.click(480., 400.);
    assert_eq!(s.stands().1, "");
    s.press("ctrl-shift-i");
    assert_eq!(s.stands().1, "Panel");
    s.check("narrow-panel");
    // With room again they stand where they did.
    s.resize(1180., 760.);
    assert_eq!(s.stands().1, "");
    s.check("narrow-wide-again");
}

#[test]
fn nothing_sticks_out() {
    for (width, name) in [(520., "narrow-asks"), (360., "narrow-360")] {
        let mut s = busy(width, "dark");
        asks(&mut s);
        s.check(name);
    }
    let mut s = busy(360., "light");
    s.on(Event::Idle { aborted: false });
    s.on(Event::Diff {
        turn: "t".into(),
        since: false,
        text: PULL.into(),
    });
    s.check("narrow-360-done");
    s.write("/permissions");
    s.press("enter");
    s.on(Event::Rules { list: Vec::new() });
    s.check("narrow-picker");
    s.press("escape ctrl-k");
    s.write("se");
    s.check("narrow-palette");
    s.press("escape");
    s.write("/intent");
    s.press("enter");
    s.calm();
    s.check("narrow-intent");
    s.press("escape");
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.calm();
    s.check("narrow-review");
}

#[test]
fn panes_side_by_side() {
    let mut s = busy(1000., "light");
    asks(&mut s);
    s.write("/side");
    s.press("enter");
    s.calm();
    s.check("panes-1000");
    let mut s = busy(1920., "light");
    asks(&mut s);
    s.write("/side what else?");
    s.press("enter ctrl-shift-i");
    s.calm();
    s.check("panes-1920");
}

/// What there is to pick from goes under its name where both have no room beside each other.
#[test]
fn settings_have_room_everywhere() {
    let mut s = Scene::sized(360., 700., "light").readied();
    s.send(Action::Settings);
    s.check("narrow-settings");
    s.resize(760., 700.);
    s.check("narrow-settings-760");
}

/// What the agent writes takes the place of the conversation where there is no room for both.
#[test]
fn the_keys_work_while_the_conversation_is_covered() {
    let mut s = busy(640., "light");
    s.write("wait");
    s.press("ctrl-shift-e");
    assert_eq!(s.keys_at(), "Nowhere");
    // Nobody sees where a letter would go.
    s.press("x");
    s.press("ctrl-k");
    assert_eq!(s.keys_at(), "Palette");
    s.press("escape ctrl-shift-e");
    assert_eq!(s.keys_at(), "Message");
    s.press("!");
    assert_eq!(s.drafts().0, "wait!");

    // It makes room for a question, and is back after it.
    s.press("ctrl-a backspace ctrl-shift-e");
    asks(&mut s);
    s.calm();
    assert_eq!(s.keys_at(), "Message");
    s.pass(1000);
    s.press("1");
    assert!(s.asked("session.answer").len() == 1);
}

/// All answers and the message box are there in a low window, and the rest of what it is about.
#[test]
fn a_low_window_has_room_for_a_question_and_for_lists() {
    let mut s = Scene::sized(620., 420., "light").readied();
    let many: Vec<_> = (0..30).map(|i| format!("echo {i} >> out")).collect();
    s.all([
        user("write a lot"),
        Event::Busy,
        start("1", "bash", &many.join("\n")),
        permission("1", &many.join("\n"), &["bash(echo:*)"]),
    ]);
    s.calm();
    s.check("low-asks");
    // It takes a key once it was there for a moment.
    s.wait(1000);
    s.press("1");
    assert_eq!(s.asked("session.answer").len(), 1);
    let choices = (0..12).map(|i| cheaphand_protocol::Choice {
        label: format!("The way with number {i}"),
        about: "It has a reason".into(),
        value: String::new(),
    });
    s.on(Event::Question {
        id: "q".into(),
        text: "Which way?".into(),
        choices: choices.collect(),
        fields: Vec::new(),
        server: String::new(),
    });
    s.press("up up up");
    s.calm();
    s.check("low-question");
    s.press("escape");
    s.on(Event::Idle { aborted: true });
    s.write("/");
    s.calm();
    s.check("low-commands");
}

/// An open terminal leaves room for the message box in a low window.
#[test]
fn a_terminal_gives_way_in_a_low_window() {
    use cheaphand_desktop::desk::Action;
    let mut s = Scene::sized(700., 400., "light").readied();
    s.all([user("run the tests"), Event::Idle { aborted: false }]);
    s.send(Action::NewTerminal);
    let id = s.terminals()[0];
    s.send(Action::Shell {
        id,
        bytes: b"$ ls\r\nCargo.toml  src\r\n$ ".to_vec(),
    });
    s.calm();
    s.check("low-terminal");
}

/// An empty session has its folder and the way to change it in view, and lies over nothing.
#[test]
fn a_new_session_fits_a_small_window() {
    for (width, high, name) in [(400., 700., "narrow-new"), (900., 330., "low-new")] {
        let mut s = Scene::sized(width, high, "light").readied();
        s.send(Action::InFolder(Some(scene::OWN.into())));
        s.on(scene::ready());
        s.calm();
        s.check(name);
    }
}
