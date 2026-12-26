//! Text in the boxes that take it is marked and changed as in any other program of the system.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::aside::Purpose;
use cheaphand_desktop::beside::What;
use cheaphand_desktop::desk::Action;
use image::RgbaImage;
use scene::Scene;

const MAC: bool = cfg!(target_os = "macos");

/// The key that does something with Cmd on a Mac, and with Ctrl elsewhere.
fn with(key: &str) -> &'static str {
    let first = if MAC { "cmd" } else { "ctrl" };
    format!("{first}-{key}").leak()
}

/// How many pixels are clearly another color than before.
fn changed(a: &RgbaImage, b: &RgbaImage) -> usize {
    let far = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| {
        let d = a.0.iter().zip(b.0).map(|(a, b)| a.abs_diff(b) as usize);
        d.sum::<usize>() > 60
    };
    a.pixels()
        .zip(b.pixels())
        .filter(|(a, b)| far(a, b))
        .count()
}

/// Goes to a box of the window.
type Go = fn(&mut Scene);

const BOXES: [(&str, Go); 6] = [
    ("message", |_| {}),
    ("sessions", |s| {
        s.click(80., 74.);
    }),
    ("palette", |s| s.send(Action::Palette(Some(Purpose::Go)))),
    ("side", |s| s.send(Action::Beside(Some(What::Side)))),
    ("archive", |s| {
        s.send(Action::Archive);
        s.click(500., 85.);
    }),
    ("setting", |s| {
        s.press(with(","));
        s.send(Action::MoreSettings);
        s.scroll(-60.);
        s.calm();
        s.click(1044., 664.);
        s.press(with("a"));
        s.press("backspace");
    }),
];

#[test]
fn what_is_marked_in_a_box_shows() {
    for theme in ["light", "dark"] {
        for (name, go) in BOXES {
            let mut s = Scene::sized(1180., 760., theme).readied();
            s.front();
            go(&mut s);
            s.write("mmmmmmmmmm");
            s.calm();
            let before = s.image();
            s.press(with("a"));
            s.calm();
            let n = changed(&before, &s.image());
            assert!(n > 700, "{name}, {theme}: only {n} pixels show it");
            s.press(with("c"));
            assert_eq!(s.copied(), "mmmmmmmmmm", "{name}, {theme}");
        }
    }
}

#[test]
fn a_box_takes_the_keys_of_the_system() {
    let mut s = Scene::ready();
    s.front();
    let text = "one two three";
    s.write(text);
    let word = if MAC {
        "alt-shift-left"
    } else {
        "ctrl-shift-left"
    };
    let line = if MAC { "cmd-shift-left" } else { "shift-home" };
    let start = if MAC {
        "cmd-shift-up"
    } else {
        "ctrl-shift-home"
    };
    for (keys, marks) in [
        ("shift-left shift-left", "ee"),
        (word, "three"),
        (line, text),
        (start, text),
        (with("a"), text),
    ] {
        s.press(keys);
        s.press(with("c"));
        assert_eq!(s.copied(), marks, "{keys}");
        // To its end again.
        s.press("right");
    }
    s.press(word);
    s.press(with("x"));
    assert_eq!(s.drafts().0, "one two ");
    s.press(with("v"));
    s.press(with("v"));
    assert_eq!(s.drafts().0, "one two threethree");
    s.press(with("z"));
    assert_eq!(s.drafts().0, "one two three");
    s.press(if MAC { "cmd-shift-z" } else { "ctrl-y" });
    assert_eq!(s.drafts().0, "one two threethree");
    s.press(with("a"));
    s.write("n");
    assert_eq!(s.drafts().0, "n");
    // Words and lines without marking them.
    s.press(with("a"));
    s.write("one two");
    s.press(if MAC { "alt-left" } else { "ctrl-left" });
    s.write("a");
    s.press(if MAC { "cmd-left" } else { "home" });
    s.write("b");
    s.press(if MAC { "cmd-right" } else { "end" });
    s.write("c");
    assert_eq!(s.drafts().0, "bone atwoc");
}

#[test]
fn a_box_is_marked_with_the_mouse() {
    let mut s = Scene::ready();
    s.front();
    s.write("one two three");
    s.calm();
    // Its text begins here, and is about 90 wide.
    let (x, y) = (365., 688.);
    let copied = |s: &mut Scene| {
        s.press(with("c"));
        s.copied()
    };
    s.clicks(x + 35., y, 2);
    assert_eq!(copied(&mut s), "two");
    s.clicks(x + 35., y, 3);
    assert_eq!(copied(&mut s), "one two three");
    s.drag((x, y), (x + 300., y));
    assert_eq!(copied(&mut s), "one two three");
    s.click(x, y);
    s.shift_click(x + 300., y);
    assert_eq!(copied(&mut s), "one two three");
    s.write("x");
    assert_eq!(s.drafts().0, "x");
}
