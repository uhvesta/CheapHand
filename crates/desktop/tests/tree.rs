//! The tree of sessions, by keys and by hand.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use scene::wide;
use serde_json::{Value, json};

#[test]
fn the_tree_goes_by_keys() {
    let mut s = wide();
    s.press("ctrl-0 down down");
    s.check("tree-keys");
    // Folding it hides what is under it, and opening it shows that again.
    let (_, before) = s.row("Checkout page");
    s.press("left");
    let (_, after) = s.row("Checkout page");
    assert!(after < before);
    s.press("right a");
    let asked = |s: &scene::Scene, m: &str| s.asked(m).last().cloned().unwrap_or(Value::Null);
    let away = json!({"session": "api", "on": true, "force": false});
    assert_eq!(asked(&s, "session.archive"), away);
    s.press("space");
    s.check("tree-menu");
    s.write("dele");
    s.press("enter");
    assert_eq!(asked(&s, "session.losses"), json!({"sessions": ["api"]}));
    s.press("escape ctrl-0");
    s.press("n");
    let open = asked(&s, "session.open");
    assert!(open["parent"].is_string(), "{open}");
}

#[test]
fn a_session_is_dragged_under_another() {
    let mut s = wide();
    let (x, y) = s.row("Release notes");
    let (_, to) = s.row("Checkout page");
    s.drag((x, y), (x, to));
    let last = s.asked("about.change").last().cloned();
    let want = json!({"session": "blog", "change": {"do": "move", "parent": "page"}});
    assert_eq!(last, Some(want));
    let (x, y) = s.row("Nightly benchmarks");
    s.drag((x, y), (x, to));
    assert_eq!(s.asked("about.change").len(), 1);
    s.send(Action::Archive);
}
