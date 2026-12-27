//! The window by its keys alone: what Tab goes to, what Escape leaves, and where typing goes.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use scene::{Scene, answer, delta, end, start, user, wide};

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

/// As in the terminal, with the keys in the message box.
#[test]
fn a_conversation_scrolls_with_the_keys() {
    let mut s = worked(1280.);
    let first = |s: &mut Scene| (0..20).find(|k| s.top_of(*k).is_some_and(|y| y > 0.));
    let end = first(&mut s);
    assert!(s.follows());
    s.press("pageup");
    s.calm();
    assert!(!s.follows(), "it stays where it was scrolled to");
    s.press("pagedown pagedown");
    s.frames();
    s.frames();
    assert!(s.follows());
    s.press("ctrl-home");
    s.calm();
    assert!(first(&mut s) < end, "its begin shows");
    // With a message in the box Home and End are for that.
    s.write("on");
    s.press("ctrl-end");
    s.calm();
    assert!(!s.follows());
    s.press("ctrl-a backspace ctrl-end");
    s.calm();
    assert!(s.follows());
    assert_eq!(s.keys_at(), "Message");
}

/// How high what was never in view is, nobody knows.
#[test]
fn a_page_is_a_page_in_a_long_conversation() {
    let mut s = Scene::sized(1280., 760., "light").readied();
    let turn = |i| [user(&format!("Go {i}")), answer("A line.\n\nAnother.")];
    s.pour("s1", (0..80).flat_map(turn).collect());
    s.calm();
    let shown = |s: &mut Scene| {
        let all = (0..400).filter(|k| s.top_of(*k).is_some_and(|y| (60. ..700.).contains(&y)));
        all.collect::<Vec<_>>()
    };
    let end = shown(&mut s);
    s.press("pageup");
    s.frames();
    let before = shown(&mut s);
    assert!(before[0] < end[0], "{before:?} {end:?}");
    assert!(
        before.last().unwrap() + 2 >= end[0],
        "nothing is left out: {before:?} {end:?}"
    );
    // Nor where the keys come faster than the pictures.
    s.press("pageup pageup");
    s.frames();
    s.frames();
    let up = shown(&mut s);
    let size = before.len();
    let far = before[0] - up[0];
    assert!(
        (size as u64..=3 * size as u64).contains(&far),
        "{up:?} {before:?}"
    );
    s.press("pagedown pagedown pagedown");
    s.frames();
    s.frames();
    s.press("pagedown");
    s.frames();
    assert_eq!(shown(&mut s).last(), end.last());
}

/// A box that was opened from another one goes back to it, at the line that led on.
#[test]
fn escape_in_a_box_goes_back_to_the_one_before() {
    let mut s = wide();
    let (x, y) = s.row("Release notes");
    s.right_click(x, y);
    let first = s.palette();
    s.write("move");
    let found = s.palette();
    assert_ne!(first, found);
    s.press("enter");
    let list = s.palette();
    assert_ne!(list, found);
    s.press("down escape");
    // What was looked for is there again, too.
    assert_eq!(s.palette(), found);
    s.press("enter");
    assert_eq!(s.palette(), list);
    s.press("escape escape");
    assert!(!s.has_palette());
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
    // Before it stands the way to write one, which opens the box and leads into it.
    s.press("shift-tab");
    assert_eq!(s.keys_at(), "Thing");
    s.press("enter");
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
fn opening_the_last_command_shows_it_from_its_line() {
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
    let now = s.top_of(key).unwrap();
    assert!((50. ..y).contains(&now), "not all of it fits: {now}");
    s.check("keys-opened");
    // Folded again, the end shows and is followed.
    s.click(400., now + 28.);
    s.calm();
    assert_eq!(s.top_of(key), Some(y), "it is back where it was");
    s.on(user("More"));
    s.on(Event::Busy);
    s.on(answer(&"Another line.\n\n".repeat(80)));
    s.on(answer("The very end."));
    s.calm();
    assert!(s.follows());
}

#[test]
fn what_is_marked_stays_marked_while_words_come_in() {
    let mut s = Scene::sized(900., 800., "light").readied();
    s.all([user("Go"), Event::Busy, answer("The first line stays.")]);
    s.calm();
    let more = |s: &mut Scene, n: usize| {
        for i in 0..n {
            s.on(delta(&format!("line {i} of it\n\n")));
            s.wait(30);
            s.image();
        }
    };
    s.image();
    // Words come in before the button is let go of, and after.
    s.drag_on((281., 143.), (600., 143.), |s| more(s, 3));
    more(&mut s, 5);
    s.press(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    assert_eq!(s.copied(), "The first line stays.");
    // What is typed then is for the message box, and not lost.
    s.press("h");
    s.settle();
    assert_eq!(s.keys_at(), "Message");
    // Scrolled up, it stays there however much comes.
    more(&mut s, 40);
    s.scroll(6.);
    s.image();
    assert!(!s.follows());
    let tops = |s: &mut Scene| (0..9).map(|k| s.top_of(k)).collect::<Vec<_>>();
    let at = tops(&mut s);
    assert!(at.iter().any(Option::is_some));
    more(&mut s, 10);
    assert_eq!(tops(&mut s), at);
}

#[test]
fn a_long_session_has_many_blocks() {
    let mut s = Scene::sized(900., 760., "light").readied();
    s.all((0..400).flat_map(|i| {
        let id = i.to_string();
        [
            answer("And."),
            start(&id, "bash", "cargo test"),
            end(&id, true, "tested\nexit 0", 900),
        ]
    }));
    s.calm();
    s.press("tab");
    assert!(s.keys_at().starts_with("Block"));
    // All of them come into view, and once the one with the keys is far away they aren't lost.
    for _ in 0..90 {
        s.scroll(12.);
        s.image();
    }
    assert_eq!(s.keys_at(), "Message");
    s.press("tab");
    assert!(s.keys_at().starts_with("Block"));
}
