//! Where a conversation stands once something in it is opened, and closed again.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use scene::{Scene, answer, delta, end, start, user};

/// The conversation goes from here to there in a window as high as `HIGH`.
const TOP: f32 = 50.;
const HIGH: f32 = 800.;

fn lines(n: usize) -> String {
    let rows: String = (1..=n).map(|i| format!("row {i}\n")).collect();
    format!("{rows}exit 0")
}

fn says(n: usize) -> Event {
    let all: Vec<_> = (0..n).map(|i| format!("Line {i} of it.")).collect();
    answer(&all.join("\n\n"))
}

/// A session with a command of `n` lines that the user ran, and what was said under it. The key of
/// the command.
fn ran(n: usize, under: usize, high: f32) -> (Scene, u64) {
    let mut s = Scene::sized(1000., high, "light").readied();
    s.all([user("Go"), says(40), start("a", "!", "ls")]);
    s.on(end("a", true, &lines(n), 5));
    if under > 0 {
        s.on(says(under));
    }
    s.front();
    s.calm();
    let key = (0..99).rfind(|k| s.top_of(*k).is_some()).unwrap();
    let key = if under > 0 { key - 1 } else { key };
    (s, key)
}

fn top(s: &mut Scene, key: u64) -> f32 {
    s.frames();
    s.top_of(key).unwrap()
}

/// Presses its own line.
fn press(s: &mut Scene, key: u64) {
    let y = top(s, key);
    s.click(500., y + 28.);
    s.frames();
}

/// How far down what stands under the command begins.
fn under(s: &mut Scene, key: u64) -> f32 {
    top(s, key + 1)
}

#[test]
fn what_fits_is_scrolled_as_far_as_it_takes() {
    let (mut s, key) = ran(20, 0, HIGH);
    let before = top(&mut s, key);
    assert!(s.follows());
    press(&mut s, key);
    let now = top(&mut s, key);
    // Its end is that of the conversation, which goes on being followed.
    assert!(now < before && now > TOP, "{before} {now}");
    assert!(s.follows());
    press(&mut s, key);
    assert_eq!(top(&mut s, key), before);
    assert!(s.follows());
    // In the middle it moves no further than its last line takes.
    let (mut s, key) = ran(12, 40, HIGH);
    s.scroll(6.);
    while s.top_of(key).is_none_or(|y| y < 480.) {
        s.scroll(4.);
        s.frames();
    }
    let before = top(&mut s, key);
    press(&mut s, key);
    let (now, end) = (top(&mut s, key), under(&mut s, key));
    assert!(now < before, "{before} {now}");
    let bottom = s.view_bottom();
    assert!((end - bottom).abs() < 2., "{end} {bottom}");
    press(&mut s, key);
    assert_eq!(top(&mut s, key), before);
    // All of it shows already.
    s.scroll(-9.);
    let before = top(&mut s, key);
    press(&mut s, key);
    assert!(under(&mut s, key) < bottom);
    assert_eq!(top(&mut s, key), before);
}

#[test]
fn what_is_too_long_begins_at_the_top() {
    for (n, after, high) in [(80, 0, HIGH), (80, 40, HIGH), (12, 0, 380.)] {
        let (mut s, key) = ran(n, after, high);
        while after > 0 && s.top_of(key).is_none_or(|y| y < 300.) {
            s.scroll(6.);
            s.frames();
        }
        let before = top(&mut s, key);
        press(&mut s, key);
        let now = top(&mut s, key);
        assert!((now - TOP).abs() < 2., "{n}, {high}: {now}");
        // By a key, and with nothing scrolled it is back where it was.
        s.press("escape");
        assert_eq!(top(&mut s, key), before, "{n}, {high}");
        // Else its line stays in view.
        press(&mut s, key);
        s.scroll(-8.);
        s.press("escape");
        let now = top(&mut s, key);
        assert!((TOP - 2. ..before + 2.).contains(&now), "{now}");
    }
}

#[test]
fn new_text_leaves_what_was_opened_in_view() {
    for n in [20, 80] {
        let (mut s, key) = ran(n, 0, HIGH);
        s.on(Event::Busy);
        let before = top(&mut s, key);
        press(&mut s, key);
        for i in 0..40 {
            s.on(delta(&format!("Said {i}.\n\n")));
            let now = top(&mut s, key);
            assert!(now > TOP - 2., "{i}: {now}");
            // As long as there is room it goes along.
            assert!(n == 80 || i > 1 || s.follows(), "{i}");
        }
        assert!(!s.follows());
        press(&mut s, key);
        assert_eq!(top(&mut s, key), before);
        press(&mut s, key);
        // The end is a key away, and is followed again.
        s.press("ctrl-end");
        s.on(delta("More.\n\n"));
        s.frames();
        assert!(s.follows());
    }
}

#[test]
fn output_that_goes_on_shows_as_far_as_there_is_room() {
    let (mut s, _) = ran(1, 0, HIGH);
    s.all([Event::Busy, start("b", "bash", "make")]);
    s.calm();
    let key = (0..99).rfind(|k| s.top_of(*k).is_some()).unwrap();
    press(&mut s, key);
    for i in 0..60 {
        s.on(Event::ToolOutput {
            id: "b".into(),
            text: format!("row {i}\n"),
        });
        let now = top(&mut s, key);
        assert!(now > TOP - 2., "{i}: {now}");
        assert!(i > 9 || s.follows(), "{i}");
    }
}

#[test]
fn a_line_that_comes_apart_shows_all_that_was_on_it() {
    let mut s = Scene::sized(1000., HIGH, "light").readied();
    s.all([user("Go"), says(40)]);
    for i in 0..9 {
        let id = format!("r{i}");
        s.on(start(&id, "read", &format!("src/f{i}.rs")));
        s.on(end(&id, true, &lines(60), 5));
    }
    s.on(says(40));
    s.front();
    s.calm();
    // The answer under them is the last thing there.
    let last = (0..99).rfind(|k| s.top_of(*k).is_some()).unwrap();
    let key = last - 9;
    while s.top_of(key).is_none_or(|y| y < 560.) {
        s.scroll(2.);
        s.frames();
    }
    let before = top(&mut s, key);
    press(&mut s, key);
    let (first, ninth) = (top(&mut s, key), top(&mut s, key + 8));
    let bottom = s.view_bottom();
    assert!(
        first < before && ninth + 30. <= bottom + 2.,
        "{first} {ninth} {bottom}"
    );
    assert!(ninth + 60. > bottom, "no further: {ninth} {bottom}");
}
