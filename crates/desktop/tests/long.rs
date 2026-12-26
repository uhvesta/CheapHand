//! A long answer is made of parts, which nobody should see.

extern crate gpui_kit as gpui;

mod scene;

use std::fmt::Write;

use cheaphand_protocol::Event;
use scene::{Scene, answer, user};

fn long() -> String {
    let mut t = String::new();
    for i in 0..12 {
        let _ = write!(
            t,
            "The word is w{i}a, {}with `code` in it.\n\n{} Part {i}\n\nAnd then **this** one, w{i}b.\n\n```rust\nlet a = {i};\n\nlet b = 2;\n```\n\n- One\n- Two\n\nAfter it w{i}c.\n\n| a | b |\n|--|--|\n| {i} | 2 |\n\n",
            "which goes on and on, ".repeat(20 + i % 5),
            "#".repeat(1 + i % 4),
        );
    }
    t
}

fn told(t: &str) -> Scene {
    let mut s = Scene::sized(900., 800., "light").readied();
    s.all([
        user("Go"),
        Event::Busy,
        answer(t),
        Event::Idle { aborted: false },
    ]);
    s.calm();
    s
}

#[test]
fn parts_look_like_one() {
    let mut parts = told(&long());
    // With a definition in it, it stays whole.
    let mut whole = told(&format!("[x]: https://example.com\n\n{}", long()));
    for step in 0..12 {
        // The bar can't know how long what was never in view is.
        let shot = |s: &mut Scene| image::imageops::crop_imm(&s.image(), 0, 0, 885, 800).to_image();
        let (a, b) = (shot(&mut parts), shot(&mut whole));
        if a != b {
            let dir = std::env::temp_dir();
            a.save(dir.join("parts.png")).unwrap();
            b.save(dir.join("whole.png")).unwrap();
            panic!("they differ {step} steps up, see {}", dir.display());
        }
        parts.scroll(6.);
        whole.scroll(6.);
    }
}

/// What is found shows, however long the answer is that has it.
#[test]
fn words_are_found_in_their_part() {
    let mut s = told(&long());
    s.write("/find w5b");
    s.press("enter");
    s.calm();
    s.check("found-in-long");
}

#[test]
fn what_is_marked_across_parts_is_copied() {
    let copied = |t: &str| {
        let mut s = told(t);
        s.scroll(30.);
        s.image();
        // Down through several windows of it, with the wheel.
        s.drag_on((300., 60.), (500., 600.), |s| {
            for _ in 0..8 {
                s.scroll(-4.);
                s.draw();
                s.pull(500., 600.);
                s.draw();
            }
        });
        s.press(if cfg!(target_os = "macos") {
            "cmd-c"
        } else {
            "ctrl-c"
        });
        s.copied()
    };
    let parts = copied(&long());
    assert!(parts.contains("w9c") && parts.contains("w11c"), "{parts}");
    let whole = copied(&format!("[x]: https://example.com\n\n{}", long()));
    // There may be an empty line more between two parts.
    let words = |t: &str| t.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(words(&parts), words(&whole));
}
