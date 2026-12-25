//! The window by its keys alone: what Tab goes to, what Escape leaves, and where typing goes.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use scene::{Scene, answer, end, start, user, wide};

/// Three commands, a long answer between two of them, and nothing else that opens.
fn worked(width: f32) -> Scene {
    let mut s = Scene::sized(width, 760., "light").readied();
    s.all([
        user("Go"),
        Event::Busy,
        start("1", "bash", "cargo build"),
        end("1", true, "built\nexit 0", 900),
        start("2", "bash", "cargo test"),
        end("2", true, "tested\nexit 0", 900),
        answer(&"A line that says little.\n\n".repeat(60)),
        start("3", "bash", "cargo doc"),
        end("3", true, "written\nexit 0", 900),
        answer("Done."),
        Event::Idle { aborted: false },
    ]);
    s.calm();
    s
}

fn key_of(at: &str) -> u64 {
    at.rsplit(' ').next().unwrap().parse().unwrap()
}

#[test]
fn a_menu_by_the_right_button_takes_the_keys() {
    let mut s = wide();
    let (x, y) = s.row("Checkout page");
    s.right_click(x, y);
    assert_eq!(s.keys_at(), "Palette");
    s.press("down tab up");
    assert_eq!(s.keys_at(), "Palette");
    s.write("arch");
    s.press("enter");
    let archived = s.asked("session.archive");
    assert_eq!(archived.last().unwrap()["session"], "page");
    assert_eq!(s.keys_at(), "Message");
    let (x, y) = s.row("Release notes");
    s.right_click(x, y);
    s.press("escape");
    assert!(!s.has_palette());
    s.write("x");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn tab_goes_from_block_to_block() {
    let mut s = worked(1180.);
    // First what is right above the message box.
    s.press("tab");
    let last = s.keys_at();
    assert!(last.starts_with("Block"), "{last}");
    s.check("keys-block");
    // The one before is far out of view, and comes into it.
    s.press("shift-tab");
    let second = s.keys_at();
    assert!(second.starts_with("Block") && second != last, "{second}");
    let key = key_of(&second);
    let at = s.top_of(key).unwrap();
    assert!((50. ..700.).contains(&at), "{at:?}");
    s.press("up");
    let first = s.keys_at();
    assert!(first != second, "{first}");
    // Enter opens it, where it is, and Enter again folds it.
    let key = key_of(&first);
    let before = s.top_of(key).unwrap();
    let next = key_of(&second);
    let under = s.top_of(next).unwrap();
    s.press("enter");
    s.calm();
    assert_eq!(s.top_of(key).unwrap(), before);
    assert!(s.top_of(next).unwrap() > under + 20.);
    s.press("space");
    s.calm();
    assert_eq!(s.top_of(next).unwrap(), under);
    s.press("down");
    assert_eq!(s.keys_at(), second);
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
    // Typing at a block goes on in the message box... once that has the keys.
    s.write("hello");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn tab_comes_around_to_everything() {
    let mut s = worked(1180.);
    let mut seen = Vec::new();
    for _ in 0..40 {
        s.press("tab");
        seen.push(s.keys_at());
        if seen.len() > 3 && seen.last() == seen.first() {
            break;
        }
    }
    for want in ["Tree", "Sessions(false)", "Message", "Thing"] {
        assert!(seen.iter().any(|s| s == want), "{want}: {seen:?}");
    }
    assert_eq!(seen.last(), seen.first(), "{seen:?}");
}

#[test]
fn escape_does_the_nearest() {
    let mut s = worked(1280.);
    // The words of a filter first, and then the box.
    s.click(90., 74.);
    s.write("zzz");
    assert_eq!(s.keys_at(), "Sessions(true)");
    s.press("escape");
    assert_eq!(s.keys_at(), "Sessions(false)");
    assert!(s.has_row("Release notes") || s.has_row("Search in titles"));
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
    assert!(!s.hints(), "it only left the filter");
    // The intent, from the box with its text.
    s.write("/intent");
    s.press("enter");
    s.calm();
    assert_eq!(s.keys_at(), "Beside");
    s.press("shift-tab");
    assert_eq!(s.keys_at(), "Beside");
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
    assert!(!s.stands().0);
}

#[test]
fn a_hint_goes_once_it_is_no_longer_true() {
    let mut s = worked(1180.);
    s.press("escape");
    assert!(s.hints());
    s.write("a");
    assert!(!s.hints());
    s.press("backspace escape");
    assert!(s.hints());
    s.wait(1_600);
    assert!(!s.hints());
}

#[test]
fn opening_the_last_command_stays_at_it() {
    let mut s = Scene::ready();
    let lines: String = (0..300).map(|i| format!("line {i}\n")).collect();
    s.all([
        user("Go"),
        Event::Busy,
        start("1", "bash", "seq 300"),
        end("1", true, &format!("{lines}exit 0"), 900),
        answer("Done."),
        Event::Idle { aborted: false },
    ]);
    s.calm();
    s.press("tab");
    let key = key_of(&s.keys_at());
    let y = s.top_of(key).unwrap();
    s.press("escape");
    s.click(400., y + 28.);
    s.calm();
    assert_eq!(s.top_of(key), Some(y), "what was clicked stays there");
    s.check("keys-opened");
    // Folded again, the end shows and is followed.
    s.click(400., y + 28.);
    s.calm();
    s.on(user("More"));
    s.on(Event::Busy);
    s.on(answer(&"Another line.\n\n".repeat(80)));
    s.on(answer("The very end."));
    s.calm();
    assert!(s.follows());
}
