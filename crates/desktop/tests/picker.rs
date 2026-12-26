//! The list of models and of what runs without asking, which open from the message box; and what is
//! unread.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::beside::What;
use cheaphand_desktop::desk::{Action, Do};
use cheaphand_protocol::{Event, ModelInfo, Permissions};
use scene::{Scene, answer, user, wide};
use serde_json::json;

fn models(failed: &str) -> Event {
    let one = |id: &str, name: &str, efforts: &[&str], cost: &str| ModelInfo {
        id: id.into(),
        name: name.into(),
        context: 400_000,
        long: if id == "tiny" { 0 } else { 1_050_000 },
        long_in: if id == "tiny" { "" } else { "2x" }.into(),
        long_out: if id == "tiny" { "" } else { "1.5x" }.into(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        effort: if efforts.is_empty() { "" } else { "medium" }.into(),
        cost: cost.into(),
        ..ModelInfo::default()
    };
    let levels = &["low", "medium", "high"];
    Event::Models {
        list: if failed.is_empty() {
            vec![
                one("deep", "Deep", levels, "3x"),
                one("quick", "Quick", levels, "1x"),
                one("tiny", "Tiny", &[], "0.33x"),
            ]
        } else {
            Vec::new()
        },
        failed: failed.into(),
        more: false,
    }
}

#[test]
fn a_model_is_picked_from_the_message_box() {
    let mut s = Scene::ready();
    s.press("ctrl-shift-m");
    assert_eq!(s.asked("session.models").len(), 1);
    s.on(models(""));
    s.write("quick");
    s.press("right tab");
    s.check("models");
    s.press("enter");
    let last = s.asked("session.model").last().cloned().unwrap();
    assert_eq!(
        (&last["id"], &last["effort"]),
        (&json!("quick:long"), &json!("high"))
    );
    s.on(Event::ModelChanged {
        id: "quick:long".into(),
        effort: "high".into(),
        waited: false,
    });
    assert!(s.asked("settings.set").is_empty(), "it is for this session");
    // The keys are back in the message box.
    s.write("go on");
    s.press("enter");
    assert_eq!(s.asked("session.prompt").last().unwrap()["text"], "go on");
}

#[test]
fn models_that_cant_be_had_leave_a_way_on() {
    let mut s = Scene::ready();
    s.press("ctrl-shift-m");
    s.on(models("The network is down."));
    s.press("enter");
    assert_eq!(s.asked("session.models").len(), 2, "it tries again");
    s.on(models(""));
    s.press("escape");
    s.write("hello");
    s.press("enter");
    assert_eq!(s.asked("session.prompt").len(), 1);
}

#[test]
fn what_runs_without_asking_is_picked_for_this_session() {
    let mut s = Scene::ready();
    s.send(Action::Do(Do::Slash("permissions".into())));
    s.on(Event::Rules { list: Vec::new() });
    s.press("down");
    s.check("permissions");
    s.press("enter");
    assert_eq!(
        s.asked("session.permissions").last().unwrap()["mode"],
        "edits"
    );
    assert!(s.asked("settings.set").is_empty());
    // By name it goes at once.
    s.write("/allow all");
    s.press("enter");
    let last = s.asked("session.permissions").last().cloned().unwrap();
    assert_eq!(last["mode"], "all");
}

/// A side chat has its own, and picking there leaves the session as it is.
#[test]
fn a_pane_has_its_own() {
    let mut s = wide();
    s.on(scene::ready());
    s.send(Action::Beside(Some(What::Side)));
    s.happened("s2", scene::ready().into());
    s.send(Action::DoBeside(Do::Slash("permissions".into())));
    s.happened("s2", Event::Rules { list: Vec::new() }.into());
    s.press("down enter");
    let last = s.asked("session.permissions").last().cloned().unwrap();
    assert_eq!(last["mode"], json!(Permissions::Edits));
    assert_eq!(last["session"], "s2");
}

#[test]
fn escape_in_a_list_of_a_pane_goes_back_to_its_box() {
    for list in ["/permissions", "/model"] {
        let mut s = wide();
        s.on(scene::ready());
        s.send(Action::Beside(Some(What::Side)));
        s.happened("s2", scene::ready().into());
        s.write(list);
        s.press("enter");
        s.happened("s2", Event::Rules { list: Vec::new() }.into());
        s.happened("s2", models("").into());
        s.press("escape");
        s.write("hello");
        assert_eq!(s.drafts().0, "", "{list}");
        s.press("enter");
        let last = s.asked("session.prompt").pop().unwrap();
        assert_eq!(
            (&last["session"], &last["text"]),
            (&json!("s2"), &json!("hello")),
            "{list}"
        );
    }
}

#[test]
fn a_session_is_unread_until_its_end_was_seen() {
    let mut s = wide();
    s.on(scene::ready());
    let looks = |s: &Scene| s.asked("session.look");
    s.image();
    s.settle();
    assert_eq!(looks(&s).last().unwrap()["on"], true, "it is in view");
    s.unread("page", 1);
    s.check("unread");
    // Folded, the one over it says so.
    s.press("ctrl-0 down left");
    s.check("unread-folded");
    s.press("right");
    s.press("escape");
    // By hand, from the tree.
    s.send(Action::Row("blog".into()));
    s.write("unread");
    s.press("enter");
    let last = s.asked("about.change").last().cloned();
    let want = json!({"session": "blog", "change": {"do": "unread", "on": true}});
    assert_eq!(last, Some(want));
}

/// Opening one goes to what is new, which has a line over it until something is said.
#[test]
fn what_is_new_has_a_line_over_it() {
    let mut s = Scene::ready();
    let long = (0..60)
        .map(|n| format!("Line {n}.\n\n"))
        .collect::<String>();
    s.all([user("Fix the cart"), Event::Busy, answer(&long)]);
    s.send(Action::Active(false));
    s.all([
        answer("The rounding is right now, and a test holds it."),
        Event::Idle { aborted: false },
    ]);
    assert_eq!(s.asked("session.look").last().unwrap()["on"], false);
    s.send(Action::Active(true));
    s.image();
    s.settle();
    s.check("news");
    assert_eq!(s.asked("session.look").last().unwrap()["on"], true);
    assert!(s.news().is_some());
    s.on(user("Thanks"));
    assert!(s.news().is_none());
}

/// After a click on a button, or beside everything, the keys still go to the message box.
#[test]
fn what_is_typed_after_a_click_is_written() {
    let mut s = Scene::ready();
    s.click(700., 200.);
    s.write("h");
    // The list of sessions goes and comes back.
    s.click(234., 24.);
    s.click(234., 24.);
    s.write("i");
    s.press("enter");
    let said = s.asked("session.prompt").last().cloned();
    assert_eq!(said.unwrap()["text"], "hi");
}

/// Nor does the button for a new session keep them, or the tree around it.
#[test]
fn a_new_session_is_written_to_at_once() {
    let mut s = Scene::ready();
    s.click(234., 74.);
    s.on_all("s2", [scene::ready()]);
    s.write("hello");
    s.press("enter");
    let said = s.asked("session.prompt").last().cloned().unwrap();
    assert_eq!(
        (&said["session"], &said["text"]),
        (&json!("s2"), &json!("hello"))
    );
}

/// Whoever writes in the message box while a list is open wants no more of it, and Enter sends.
#[test]
fn writing_leaves_a_list_that_was_open() {
    let mut s = Scene::ready();
    s.press("ctrl-shift-p");
    s.send(Action::Do(Do::Slash("allow".into())));
    s.on(Event::Rules { list: Vec::new() });
    s.press("down");
    let was = s.asked("session.mode").len();
    s.click(600., 690.);
    s.write("go on");
    s.press("enter");
    assert_eq!(s.asked("session.mode").len(), was, "nothing is picked");
    assert_eq!(s.asked("session.prompt").last().unwrap()["text"], "go on");
}
