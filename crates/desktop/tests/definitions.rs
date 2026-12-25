//! Going to where a name is defined: from the changes, from a file, and from what the agent
//! writes. The code is only read once somebody does.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::Event;
use scene::{Scene, file, user};
use serde_json::json;

const DIFF: &str = "diff --git a/src/cart.rs b/src/cart.rs
--- a/src/cart.rs
+++ b/src/cart.rs
@@ -1,3 +1,3 @@
 let a = 1;
-let c = old(a);
+let b = 2;
 let d = 4;
";

/// `a` on the third line is defined in another file, and `old` was in this one.
fn shop(diff: &str) -> Scene {
    let s = Scene::sized(1280., 800., "light").readied();
    *s.outside.checkouts.lock().unwrap() = vec!["/home/me/shop".into()];
    diff.clone_into(&mut s.outside.diff.lock().unwrap());
    let names = json!({
        "names": {
            "places": [["src/card.rs", 2, 4, "variable", "b"]],
            "files": {"src/cart.rs": [[2, 4, 1, 0, [0]]], "src/card.rs": [[2, 4, 1, 0, [0]]]},
        },
        "uses": {"count": 1, "uses": [
            {"path": "src/cart.rs", "line": 2, "col": 4, "len": 1, "text": "let b = 2;"},
        ]},
    });
    *s.outside.names.lock().unwrap() = names.as_object().unwrap().clone();
    s
}

fn open(s: &mut Scene) {
    s.send(Action::AllChanges);
    s.calm();
    s.image();
}

/// The fifth letter of the code of a line, which is the name there.
fn name(s: &mut Scene, line: &str) -> (f32, f32) {
    (690., s.middle_of(line).1)
}

#[test]
fn a_press_with_the_key_goes_to_the_definition_and_back() {
    let mut s = shop(DIFF);
    open(&mut s);
    // It asks for nothing until somebody wants to go somewhere.
    assert!(s.asked("code.names").is_empty());
    let (x, y) = name(&mut s, "line-src/cart.rs-head-2");
    s.point_at_name(x, y);
    s.calm();
    let asked = s.asked("code.names");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["root"], "/home/me/shop");
    assert_eq!(asked[0]["paths"], json!(["src/cart.rs"]));
    assert_eq!(asked[0]["over"], json!({}));
    s.check("definition-marked");
    s.click_name(x, y);
    s.calm();
    s.check("definition-there");
    // Its own uses, from the keys alone.
    s.press("f12");
    s.calm();
    s.press("alt-left");
    s.calm();
    s.check("definition-back");
}

#[test]
fn a_line_that_is_gone_means_what_it_did() {
    let mut s = shop(DIFF);
    open(&mut s);
    let (x, y) = name(&mut s, "line-src/cart.rs-base-2");
    s.click_name(x, y);
    s.calm();
    let asked = s.asked("code.names");
    let then = asked.iter().find(|a| a["over"] != json!({})).unwrap();
    let was = "let a = 1;\nlet c = old(a);\nlet d = 4;\n";
    assert_eq!(then["over"]["src/cart.rs"], was);
}

#[test]
fn the_files_of_a_checkout_without_changes_can_be_looked_at() {
    let mut s = shop("");
    open(&mut s);
    s.click(330., 155.);
    assert!(s.asked("code.names").is_empty());
    s.calm();
    s.check("definition-files");
}

#[test]
fn a_name_that_the_agent_wrote_leads_on() {
    let mut s = shop(DIFF);
    s.press("ctrl-shift-e");
    s.all([user("go"), Event::Busy]);
    s.on(Event::Wrote {
        root: "/home/me/shop".into(),
        files: vec![file("src/cart.rs", "modified", 1, 1)],
    });
    s.calm();
    // The name on the second line of the file in the pane.
    s.point_at_name(845., 117.);
    s.check("definition-written");
    s.click_name(845., 117.);
    s.calm();
    assert_eq!(s.asked("review.list").len(), 1);
    assert!(s.has_page());
    s.check("definition-from-writing");
}
