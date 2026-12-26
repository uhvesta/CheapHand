//! A long session, of which the window has only the end until it is scrolled up.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Happened;
use scene::{Scene, answer, ready, session, user};

/// The key of the first thing that was there when the session opened is a little above this.
const FIRST: u64 = 1 << 40;

fn turn(i: usize) -> [cheaphand_protocol::Event; 2] {
    [user(&format!("Go {i}")), answer("A line.\n\nAnother.")]
}

fn long() -> Scene {
    let mut s = Scene::sized(1280., 760., "light").readied();
    let past = (0..400).flat_map(turn).map(Happened::from);
    *s.outside.earlier.lock().unwrap() = past.collect();
    s.set_sessions(vec![session("long", "shop", "A long one", 60_000)]);
    s.settle();
    let (x, y) = s.row("A long one");
    s.click(x, y);
    s.calm();
    s.on_all("long", (400..420).flat_map(turn).chain([ready()]));
    s.calm();
    s
}

/// The keys of the entries in view, from the top.
fn shown(s: &mut Scene, near: u64) -> Vec<u64> {
    let all = near.saturating_sub(60)..near + 60;
    all.filter(|k| s.top_of(*k).is_some_and(|y| (60. ..700.).contains(&y)))
        .collect()
}

#[test]
fn it_goes_on_upwards_without_a_gap_or_a_jump() {
    let mut s = long();
    assert!(s.follows());
    let mut last = shown(&mut s, FIRST + 30);
    assert!(!last.is_empty());
    for i in 0..40 {
        s.press("pageup");
        s.frames();
        let now = shown(&mut s, last[0]);
        assert!(now.is_sorted_by(|a, b| a + 1 == *b), "{i}: {now:?}");
        let (from, to) = (now[0], *now.last().unwrap());
        assert!(from < last[0], "{i}: it goes on");
        assert!(
            to + 2 >= last[0],
            "{i}: nothing is left out: {now:?} {last:?}"
        );
        last = now;
    }
    assert!(last[0] < FIRST - 100, "{last:?}");
    let asked = s.asked("session.earlier").len();
    assert!((3..12).contains(&asked), "{asked}");
}

#[test]
fn its_begin_is_a_key_away() {
    let mut s = long();
    s.press("ctrl-home");
    for _ in 0..4 {
        s.frames();
    }
    let all = s.asked("session.earlier");
    assert!(all.last().unwrap()["before"] == 40 && all[5]["size"].as_u64() > Some(0));
    // All 800 things are before what was there, and the first of them is on top.
    let first = shown(&mut s, FIRST - 800);
    assert!(
        first[0] <= FIRST - 797 && first[0] >= FIRST - 801,
        "{}",
        FIRST - first[0]
    );
    s.press("ctrl-end");
    s.frames();
    assert!(s.follows());
    assert!(shown(&mut s, FIRST + 40).last() > Some(&(FIRST + 38)));
}
