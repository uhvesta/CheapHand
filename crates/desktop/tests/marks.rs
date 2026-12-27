//! Text that can only be read is marked with the mouse and the keys, and copied, wherever it stands.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use image::RgbaImage;
use scene::{S, Scene, answer, delta, end, start, user};

const MAC: bool = cfg!(target_os = "macos");

fn with(key: &str) -> &'static str {
    let first = if MAC { "cmd" } else { "ctrl" };
    format!("{first}-{key}").leak()
}

fn copied(s: &mut Scene) -> String {
    s.copy("");
    s.press(with("c"));
    s.copied()
}

const ANSWER: &str = "First of all, it is **taken off twice**.\n\n```rust\nlet sum = 1;\nlet more = 2;\n```\n\n- One\n- Two\n\nAnd that is it.";

fn told_in(theme: &str) -> Scene {
    let mut s = Scene::sized(1000., 800., theme).readied();
    s.all([
        user("What is wrong with the coupon?"),
        Event::Busy,
        start("1", "bash", "cargo test"),
        end(
            "1",
            false,
            "test one ... ok\ntest two ... FAILED\nexit 101",
            5,
        ),
        answer(ANSWER),
        Event::Idle { aborted: false },
    ]);
    s.front();
    s.calm();
    s
}

fn told() -> Scene {
    told_in("light")
}

fn changed(a: &RgbaImage, b: &RgbaImage) -> usize {
    let far = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| {
        let d = a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b) as usize);
        d.sum::<usize>() > 60
    };
    { a.pixels().zip(b.pixels()) }
        .filter(|(a, b)| far(a, b))
        .count()
}

#[test]
fn a_drag_goes_from_one_block_to_the_next() {
    for theme in ["light", "dark"] {
        let mut s = told_in(theme);
        let before = s.image();
        // It begins and ends beside the text, as it does when nobody looks closely.
        s.drag((262., 92.), (800., 420.));
        assert!(changed(&before, &s.image()) > 9_000, "{theme}");
        let t = copied(&mut s);
        for part in [
            "What is wrong with the coupon?",
            "cargo test",
            "First of all, it is taken off twice.",
            "let sum = 1;\nlet more = 2;",
            ".\n\nlet sum",
            "\n\n- One\n- Two\n\nAnd",
            "And that is it.",
        ] {
            assert!(t.contains(part), "{theme}, {part}: {t}");
        }
        assert!(!t.contains("**") && !t.contains("```"), "{t}");
    }
}

#[test]
fn all_of_a_conversation_is_marked() {
    let mut s = told();
    s.click(600., 500.);
    s.press(with("a"));
    let t = copied(&mut s);
    assert!(
        t.starts_with("What is wrong") && t.ends_with("And that is it."),
        "{t}"
    );
    // What is typed goes to the message box, and Command-A there means that alone.
    s.write("hello");
    assert_eq!(s.drafts().0, "hello");
    s.press(with("a"));
    assert_eq!(copied(&mut s), "hello");
}

#[test]
fn a_part_of_it_is_marked() {
    let mut s = told();
    // Two clicks take a word, three the line, also in code.
    s.clicks(300., 185., 2);
    assert_eq!(copied(&mut s), "First");
    s.clicks(300., 185., 3);
    assert_eq!(copied(&mut s), "First of all, it is taken off twice.");
    s.clicks(335., 233., 2);
    assert_eq!(copied(&mut s), "sum");
    s.clicks(335., 233., 3);
    assert_eq!(copied(&mut s), "let sum = 1;");
    // More with Shift.
    s.clicks(300., 185., 2);
    s.shift_click(334., 185.);
    assert_eq!(copied(&mut s), "First of all");
    // Backwards as well.
    s.drag((390., 233.), (296., 233.));
    assert_eq!(copied(&mut s), "let sum = 1;");
    // A click takes it back, wherever it is, and so does Escape.
    for click in [(600., 500.), (600., 728.), (100., 600.)] {
        s.drag((296., 233.), (390., 233.));
        s.click(click.0, click.1);
        assert_eq!(copied(&mut s), "", "{click:?}");
    }
    s.drag((296., 233.), (390., 233.));
    s.press("escape");
    assert_eq!(copied(&mut s), "");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn an_answer_keeps_its_lines() {
    // It comes in pieces that end anywhere, and looks the same as one that is there at once.
    let text = "[A] 1\n[A] 2\n[A] 3\n\n- One\n  more\n- Two costs $5\nand $6\n\nThe end\n\n```\na\nb\n```\n\n> Said\n> so";
    let reads =
        "[A] 1\n[A] 2\n[A] 3\n\n- One\nmore\n- Two costs $5\nand $6\n\nThe end\n\na\nb\n\nSaid\nso";
    let mut pictures = Vec::new();
    for size in [3, text.len()] {
        let mut s = Scene::sized(1000., 800., "light").readied();
        s.all([user("Go"), Event::Busy]);
        for piece in text.as_bytes().chunks(size) {
            s.on(delta(std::str::from_utf8(piece).unwrap()));
        }
        s.all([answer(text), Event::Idle { aborted: false }]);
        s.front();
        s.calm();
        s.click(600., 700.);
        s.press(with("a"));
        assert_eq!(copied(&mut s), format!("Go\n\n{reads}"));
        // Three clicks take one of its lines.
        s.clicks(270., 150., 3);
        pictures.push(s.image());
        let line = copied(&mut s);
        assert!(line.starts_with("[A] ") && line.len() == 5, "{line}");
    }
    assert_eq!(changed(&pictures[0], &pictures[1]), 0);
}

#[test]
fn a_very_long_one_does_too() {
    let mut s = Scene::sized(1000., 800., "light").readied();
    let text: Vec<_> = (0..1200).map(|i| format!("[A] line {i}")).collect();
    let text = text.join("\n");
    s.all([user("Go"), answer(&text)]);
    s.front();
    s.calm();
    s.click(600., 700.);
    s.press(with("a"));
    assert_eq!(copied(&mut s), format!("Go\n\n{text}"));
}

fn turn(i: usize) -> Vec<Event> {
    let id = i.to_string();
    vec![
        user(&format!("Ask {i}")),
        Event::Busy,
        start(&id, "bash", &format!("echo {i}")),
        end(&id, true, &format!("{i}\nexit 0"), 5),
        answer(&format!("Said {i}, **well**.\n\nAnd more.")),
        Event::Idle { aborted: false },
    ]
}

/// Lets the mouse be held where it is for so long.
fn hold(s: &mut Scene, steps: usize) {
    for _ in 0..steps {
        s.cx.advance_clock(std::time::Duration::from_millis(16));
        s.settle();
        s.draw();
    }
}

#[test]
fn what_is_out_of_view_is_marked_too() {
    let mut s = Scene::sized(900., 700., "light").readied();
    s.pour(S, (0..200).flat_map(turn).collect());
    s.front();
    s.calm();
    s.click(600., 300.);
    s.press(with("a"));
    let t = copied(&mut s);
    for i in 0..200 {
        let is = format!("Ask {i}\n\necho {i}");
        assert!(t.contains(&is), "{is}: {}", &t[..400]);
        let is = format!("Said {i}, well.\n\nAnd more.");
        assert!(t.contains(&is), "{is}: {}", &t[..400]);
    }
}

#[test]
fn it_scrolls_while_the_mouse_is_held_at_the_edge() {
    let mut s = Scene::sized(900., 700., "light").readied();
    s.pour(S, (0..30).flat_map(turn).collect());
    s.front();
    s.calm();
    // Up from the end, with the mouse over the bar of the window.
    s.drag_on((500., 560.), (400., 20.), |s| hold(s, 350));
    let t = copied(&mut s);
    assert!(t.contains("Ask 2\n") && t.contains("Said 28"), "{t}");
    // And down again, with the mouse over the message box.
    s.scroll(1000.);
    s.calm();
    s.drag_on((500., 100.), (400., 690.), |s| hold(s, 350));
    let t = copied(&mut s);
    assert!(t.contains("Said 1,") && t.contains("Said 27"), "{t}");
    // Nothing moves once the button is up.
    let at = s.top_of(120);
    hold(&mut s, 20);
    assert_eq!(s.top_of(120), at);
}

#[test]
fn a_line_that_opens_is_marked_or_pressed() {
    let mut s = told();
    let y = 146.;
    s.drag((308., y), (384., y));
    assert_eq!(copied(&mut s), "cargo test");
    s.calm();
    let closed = s.image();
    s.click(600., 600.);
    s.click(340., y);
    s.calm();
    assert!(changed(&closed, &s.image()) > 2_000, "it opened");
    // What it says is there now.
    s.click(600., 600.);
    s.press(with("a"));
    let t = copied(&mut s);
    assert!(
        t.contains("\ntest one ... ok\ntest two ... FAILED\n"),
        "{t}"
    );
}

#[test]
fn a_diff_is_copied_as_it_stands() {
    let mut s = Scene::sized(1000., 800., "dark").readied();
    let diff = "@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n";
    s.all([
        start("1", "edit", "src/a.rs"),
        end("1", true, diff, 5),
        Event::Idle { aborted: false },
    ]);
    s.front();
    s.calm();
    s.click(340., 80.);
    s.calm();
    s.click(600., 600.);
    s.press(with("a"));
    s.calm();
    let t = copied(&mut s);
    assert!(t.ends_with(diff.trim_end()), "{t}");
}

#[test]
fn the_chat_beside_is_marked_by_itself() {
    use cheaphand_desktop::beside::What;
    use cheaphand_desktop::desk::Action;
    let mut s = told();
    s.resize(1280., 800.);
    s.send(Action::Beside(Some(What::Side)));
    s.on_all(
        "s2",
        [
            scene::ready(),
            user("Why twice?"),
            answer("Because of the *last* line."),
            Event::Idle { aborted: false },
        ],
    );
    s.calm();
    s.click(1000., 400.);
    s.press(with("a"));
    s.calm();
    assert_eq!(copied(&mut s), "Why twice?\n\nBecause of the last line.");
    s.click(500., 560.);
    s.press(with("a"));
    assert!(copied(&mut s).starts_with("What is wrong with the coupon?"));
}

#[test]
fn a_question_is_marked() {
    let mut s = Scene::sized(1000., 800., "light").readied();
    s.all([
        user("Run the tests"),
        Event::Busy,
        start("1", "bash", "cargo test"),
        scene::permission("1", "cargo test --all", &[]),
    ]);
    s.front();
    s.pass(1_000);
    s.calm();
    s.click(700., 559.);
    s.press(with("a"));
    assert_eq!(copied(&mut s), "cargo test --all");
    s.clicks(320., 559., 2);
    assert_eq!(copied(&mut s), "cargo");
    // It is answered all the same.
    s.press("1");
    assert_eq!(s.asked("session.answer").len(), 1);
}

#[test]
fn the_code_beside_is_marked() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::pair::Pairing;
    let mut s = told();
    s.resize(1280., 800.);
    let text: String = (0..400).map(|i| format!("let a{i} = {i};\n\n")).collect();
    s.send(Action::Pair(Pairing::Toggle));
    s.send(Action::Pair(Pairing::File {
        path: "src/a.rs".into(),
        text: text.clone(),
    }));
    s.calm();
    s.clicks(844., 98., 2);
    assert_eq!(copied(&mut s), "a0");
    // From beside one line to beside another.
    s.drag((1200., 98.), (1200., 178.));
    assert_eq!(copied(&mut s), "\n\nlet a1 = 1;\n\nlet a2 = 2;");
    s.press(with("a"));
    assert_eq!(copied(&mut s).trim_end(), text.trim_end());
    // Once it is shut, the conversation is what is meant.
    s.send(Action::Pair(Pairing::Toggle));
    s.calm();
    s.press(with("a"));
    assert!(copied(&mut s).starts_with("What is wrong with the coupon?"));
}

#[test]
fn a_review_is_marked() {
    use cheaphand_desktop::desk::Action;
    let mut s = told();
    s.resize(1280., 800.);
    *s.outside.checkouts.lock().unwrap() = vec!["/home/me/shop".into()];
    *s.outside.diff.lock().unwrap() = include_str!("pull.diff").into();
    s.send(Action::AllChanges);
    s.calm();
    let before = s.image();
    s.drag((706., 449.), (900., 489.));
    assert!(changed(&before, &s.image()) > 9_000);
    assert_eq!(
        copied(&mut s),
        "total(items: &[u32], coupon: &Coupon) -> u32 {\n    let sum: u32 = items.iter().sum();\n    let sum = sum - coupon.worth;"
    );
    // All of it, with what is out of view.
    let some = s.image();
    s.press(with("a"));
    let all = s.image();
    assert!(changed(&some, &all) > 30_000);
    let _ = all.save("/tmp/rev-all.png");
    let t = copied(&mut s);
    assert!(
        t.contains("src/cart.rs\n") && t.contains("tests/cart.rs\n"),
        "{t}"
    );
    assert!(t.contains("fn a_coupon_comes_off_once() {"), "{t}");
    // Escape takes that back, and so does a click anywhere. The page stays.
    s.press("escape");
    assert_eq!(copied(&mut s), "");
    assert!(s.has_page());
    s.press(with("a"));
    s.click(100., 600.);
    assert_eq!(copied(&mut s), "");
    s.press(with("a"));
    assert_eq!(copied(&mut s), t);
    s.press("escape");
    s.press("escape");
    assert!(!s.has_page());
}

#[test]
fn what_is_pasted_after_marking_goes_to_the_message_box() {
    let mut s = told();
    s.clicks(300., 185., 2);
    assert_eq!(copied(&mut s), "First");
    s.press(with("v"));
    assert_eq!(s.drafts().0, "First");
}
