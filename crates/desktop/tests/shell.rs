//! Shell mode: a `!` in front of what is written is the mode of the message box and not text.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::{Action, Do};
use cheaphand_protocol::Event;
use scene::{Scene, user};
use serde_json::json;

fn main_box(s: &mut Scene) -> String {
    s.drafts().0
}

#[test]
fn a_mark_at_the_begin_is_a_mode() {
    let mut s = Scene::sized(900., 640., "dark").readied();
    s.write("!");
    s.calm();
    s.check("shell-empty");
    s.write("!");
    s.calm();
    s.check("shell-kept");
    s.press("backspace");
    s.write("make test");
    assert_eq!(main_box(&mut s), "!make test");
    s.calm();
    s.check("shell-written");
    // The caret begins behind the mark, and a letter there goes in front of the command.
    s.press("home");
    s.write("x");
    assert_eq!(main_box(&mut s), "!xmake test");
    s.press("backspace enter");
    let ran = s.asked("session.shell");
    assert_eq!(ran[0]["command"], json!("make test"));
    assert_eq!(ran[0]["share"], json!(true));
    assert_eq!(main_box(&mut s), "");
    // It comes back with its mode.
    s.press("up end");
    s.write("s");
    assert_eq!(main_box(&mut s), "!make tests");
}

#[test]
fn escape_and_backspace_leave_it() {
    let mut s = Scene::sized(900., 640., "light").readied();
    s.on(user("go on"));
    s.on(Event::Busy);
    s.write("!!ls");
    s.press("escape");
    assert_eq!(main_box(&mut s), "ls");
    assert!(s.asked("session.abort").is_empty());
    // In front of a text that is there already it is the mode too.
    s.press("home");
    s.write("!");
    s.write("a");
    assert_eq!(main_box(&mut s), "!als");
    s.press("backspace backspace");
    assert_eq!(main_box(&mut s), "ls");
    s.write("b");
    assert_eq!(main_box(&mut s), "bls");
    s.calm();
    // Nothing is taken from what is marked but that.
    s.press("home");
    s.write("!");
    s.press("shift-end backspace");
    assert_eq!(main_box(&mut s), "!");
    s.press("backspace");
    assert_eq!(main_box(&mut s), "");
}

#[test]
fn a_command_that_is_pasted_is_one() {
    let mut s = Scene::sized(900., 640., "light").readied();
    s.copy("!!git log\n--oneline");
    s.press("ctrl-v");
    assert_eq!(main_box(&mut s), "!!git log\n--oneline");
    s.write("!");
    assert_eq!(main_box(&mut s), "!!git log\n--oneline!");
    s.press("backspace");
    s.calm();
    s.check("shell-lines");
}

/// A long text in it is a pill as elsewhere, and opens in its place.
#[test]
fn a_command_with_a_pill() {
    let mut s = Scene::sized(900., 640., "light").readied();
    let long: String = (0..60).map(|i| format!("line {i}\n")).collect();
    s.write("!cat ");
    s.copy(&long);
    s.press("ctrl-v");
    assert!(main_box(&mut s).starts_with("!cat [Pasted\u{a0}60"));
    s.press("tab");
    s.send(Action::Do(Do::PutPaste { whole: true }));
    assert_eq!(main_box(&mut s), format!("!cat {long}"));
}

#[test]
fn the_box_beside_has_it_too() {
    let mut s = Scene::sized(1200., 700., "dark").readied();
    s.on(user("go on"));
    s.write("/side");
    s.press("enter");
    s.write("!ls");
    assert_eq!(s.drafts().1, "!ls");
    s.calm();
    s.check("shell-beside");
    s.press("escape");
    assert_eq!(s.drafts().1, "ls");
    s.press("home");
    s.write("!");
    s.press("backspace backspace");
    assert_eq!(s.drafts().1, "ls");
}
