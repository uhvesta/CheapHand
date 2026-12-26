//! The tree of sessions, by keys and by hand.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_client::ShowIt;
use cheaphand_desktop::desk::Action;
use cheaphand_protocol::Event;
use scene::{Scene, session, wide};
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

/// The keys come to a place that shows, wherever the list was scrolled to.
#[test]
fn the_keys_come_to_a_line_in_view() {
    let mut s = Scene::ready();
    let many = |i: u64| session(&format!("a{i}"), "shop", &format!("Session {i}"), i);
    s.set_sessions((0..100).map(many).collect());
    s.press("ctrl-0");
    s.scroll_at(100., 400., -60.);
    s.point(700., 400.);
    s.calm();
    let away = s.image();
    s.press("ctrl-0");
    s.calm();
    assert!(s.image() != away);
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

/// What a line of the box leads to is another list, with another line under the mouse.
#[test]
fn a_double_click_in_the_box_picks_nothing_of_the_next_list() {
    let mut s = wide();
    let (x, y) = s.row("Release notes");
    s.right_click(x, y);
    s.write("move");
    s.clicks(450., 142., 2);
    assert!(s.has_palette());
    assert_eq!(s.asked("about.change").len(), 0);
    s.click(450., 142.);
    assert_eq!(s.asked("about.change").len(), 1);
}

/// A new session is in no list yet, and what is written there is to be found all the same.
#[test]
fn a_new_session_keeps_its_line_while_something_is_written_in_it() {
    let mut s = wide();
    s.write("A long thought");
    let (x, y) = s.row("Release notes");
    s.click(x, y);
    assert_eq!(s.drafts().0, "");
    let (x, y) = s.row("New session");
    s.click(x, y);
    assert_eq!(s.drafts().0, "A long thought");
    // The window may close with more than one of them.
    s.send(Action::New(Some("/home/me/api".into())));
    s.write("Another one");
    let kept = "A long thought\n\nAnother one";
    assert_eq!(s.left().message(""), kept);
    for _ in 0..2 {
        s.press("ctrl-a backspace");
        let (x, y) = s.row("Release notes");
        s.click(x, y);
        if s.has_row("New session") {
            let (x, y) = s.row("New session");
            s.click(x, y);
        }
    }
    assert!(!s.has_row("New session"));
}

/// It is only opened for that, which takes a moment.
#[test]
fn one_that_isnt_open_gets_its_new_name() {
    let mut s = wide();
    let (x, y) = s.row("Release notes");
    s.right_click(x, y);
    s.write("rename");
    s.press("enter");
    // The name it has is there, and marked: typing goes in its place.
    assert_eq!(s.palette().unwrap().0, "Release notes");
    s.write("News of July");
    s.press("enter");
    s.on_all("blog", [scene::ready()]);
    let to = json!({"session": "blog", "title": "News of July"});
    assert_eq!(s.asked("session.rename"), [to]);
}

#[test]
fn lines_stay_where_they_are_while_others_work() {
    let mut s = wide();
    let list = |ago: [u64; 3], asks: bool| {
        let all = [
            ("a", "One", ago[0]),
            ("b", "Two", ago[1]),
            ("c", "Three", ago[2]),
        ];
        let mut all: Vec<_> = all
            .map(|(id, title, ago)| scene::session(id, "shop", title, ago))
            .into();
        all[1].asks = asks;
        all.sort_by_key(|s| s.ago);
        all
    };
    s.set_sessions(list([1, 2, 3], false));
    let (x, y) = s.row("Two");
    s.set_sessions(list([1, 2, 3], true));
    assert_eq!(
        s.row("Two"),
        (x, y),
        "one that waits takes no line of its own"
    );
    // While the mouse is there the order stays too.
    s.point(x, y);
    s.set_sessions(list([3, 2, 1], true));
    assert_eq!(s.row("Two"), (x, y));
    let (_, one) = s.row("One");
    assert!(one < y);
    s.point(700., 300.);
    let (_, one) = s.row("One");
    assert!(one > y, "and changes once it left");
    // The one that waits is a click away.
    let (_, y) = s.row("Waiting for you");
    s.click(200., y);
    let open = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(open["resume"], "b");
}

#[test]
fn a_fresh_start_works_as_the_session_did() {
    let mut s = scene::Scene::ready();
    let opens = |s: &scene::Scene| s.asked("session.open");
    let before = opens(&s).len();
    // Nothing was said, so there is nothing to begin afresh from.
    s.write("/clear");
    s.press("enter");
    assert_eq!(opens(&s).len(), before);
    scene::done(&mut s);
    s.write("/clear");
    s.press("enter");
    let open = opens(&s).last().cloned().unwrap();
    assert_eq!(opens(&s).len(), before + 1, "{open}");
    for (key, of) in [("mode", "chat"), ("permissions", "ask")] {
        assert_eq!(open[key], of, "{open}");
    }
    assert!(
        !open["model"].as_str().unwrap_or_default().is_empty(),
        "{open}"
    );
    assert!(
        open["cwd"].is_string() && open["parent"].is_null(),
        "{open}"
    );
    // The one before goes on for itself.
    assert!(s.asked("session.close").is_empty());
}

#[test]
fn a_session_under_this_one_begins_with_what_was_said_and_this_one_goes_on() {
    let mut s = scene::Scene::ready();
    scene::done(&mut s);
    s.on(Event::Busy);
    s.write("/sub look at the tax");
    s.press("enter");
    let open = s.asked("session.open").last().cloned().unwrap();
    assert!(open["parent"].is_string(), "{open}");
    assert!(s.asked("session.close").is_empty());
}

#[test]
fn a_session_of_another_program_is_picked() {
    let mut s = wide();
    let mut one = scene::session("theirs", "shop", "The coupon", 30 * scene::HOUR);
    one.kept_by = "Copilot CLI".into();
    one.created = one.used - 900_000;
    let own = scene::session("mine", "work", "The cart", 40 * scene::HOUR);
    let far = scene::session("far", "bakery", "Bread that rises", scene::HOUR);
    let mut bad = scene::session("bad", "old", "Half a session", 90 * scene::HOUR);
    bad.kept_by = "Copilot CLI".into();
    bad.cant = "Its record is damaged.".into();
    s.set_sessions(vec![one, own, far, bad]);
    s.write("/resume");
    s.press("enter");
    s.check("resume-elsewhere");
    let list = s.asked("session.list").last().cloned().unwrap();
    assert_eq!(list["elsewhere"], true, "{list}");
    assert_ne!(list["near"], "", "{list}");
    s.press("right right right tab down");
    s.check("resume-of-copilot");
    s.press("enter");
    assert!(s.asked("session.open").iter().all(|o| o["resume"] != "bad"));
    s.press("up enter");
    let open = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(open["resume"], "theirs", "{open}");
}

/// The box over the window has them too, in the order of `/resume`.
#[test]
fn a_session_of_another_program_is_found_in_the_box() {
    let mut s = wide();
    let mut one = scene::session("theirs", "shop", "The coupon", 30 * scene::HOUR);
    one.kept_by = "Copilot CLI".into();
    one.near = 2;
    let far = scene::session("far", "bakery", "Bread that rises", scene::HOUR);
    s.set_sessions(vec![far, one]);
    s.press("ctrl-k");
    s.check("go-elsewhere");
    s.write("copilot");
    s.press("enter");
    let open = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(open["resume"], "theirs", "{open}");
}

/// The menu of a session opens it in the GitHub Copilot app, by the link that GitHub documents.
#[test]
fn a_session_opens_in_the_github_app() {
    let mut s = wide();
    s.press("ctrl-0 down down space");
    s.write("github");
    s.press("enter");
    let opened = s.outside.copied.lock().unwrap().clone();
    assert_eq!(opened, ["ghapp://sessions/api"]);
}

/// `/app` in a terminal has this window show its session, be it open here, saved, or new and empty.
#[test]
fn another_window_has_a_session_shown() {
    let mut s = wide();
    let show = |s: &mut Scene, session: &str, machine: &str| {
        s.send(Action::Show(ShowIt {
            session: session.into(),
            cwd: "/w/shop".into(),
            machine: machine.into(),
        }));
        s.calm();
    };
    let opened = |s: &Scene| s.asked("session.open").len();
    let before = opened(&s);
    show(&mut s, "just-begun", "");
    let open = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(open["resume"], "just-begun", "{open}");
    assert_eq!(opened(&s), before + 1);
    // It is there by now, so it isn't opened once more.
    let (x, y) = s.row("Release notes");
    s.click(x, y);
    let before = opened(&s);
    show(&mut s, "just-begun", "");
    assert_eq!(opened(&s), before);
    // On a machine that isn't known here nothing is reached for.
    show(&mut s, "far", "box");
    assert_eq!(opened(&s), before);
    assert!(s.asked("session.prompt").is_empty());
}

#[test]
fn a_key_that_is_held_does_one_thing() {
    let mut s = wide();
    s.press("ctrl-0 down down");
    s.hold("a", 4);
    let away = s.asked("session.archive");
    assert_eq!(away.len(), 1, "{away:?}");
    // The arrows go on.
    s.press("ctrl-0");
    s.hold("down", 1);
    s.press("a");
    assert_eq!(s.asked("session.archive").last().unwrap()["session"], "api");
}

/// What waits in the box of a session isn't sent by the key that goes there.
#[test]
fn enter_that_is_held_sends_nothing_where_it_leads() {
    let mut s = wide();
    let (x, y) = s.row("Release notes");
    s.click(x, y);
    s.on_all("blog", [scene::ready()]);
    s.write("delete all of");
    let (x, y) = s.row("Checkout page");
    s.click(x, y);
    s.press("ctrl-k");
    s.write("release notes");
    s.hold("enter", 3);
    assert_eq!(s.drafts().0, "delete all of");
    assert!(s.asked("session.prompt").is_empty());
    // Once it was let go of it sends.
    s.press("enter");
    assert_eq!(s.asked("session.prompt").len(), 1);
}

/// One that was begun under another in this window isn't tied to it.
#[test]
fn one_that_was_begun_under_another_goes_to_the_top_and_over_it() {
    let mut s = wide();
    s.send(Action::Under("blog".into()));
    let new = s.asked("session.open").last().cloned().unwrap();
    assert_eq!(new["parent"], "blog");
    let id = s.cx.update(|cx| s.shell.read(cx).in_view());
    let mut all = scene::forest();
    let mut own = session(&id, "blog", "Pictures", 1);
    own.about.parent = "-".into();
    all.push(own);
    s.set_sessions(all.clone());
    s.send(Action::Fold("blog".into()));
    assert!(s.has_row("Pictures"), "it stands at the top");
    s.send(Action::Fold("blog".into()));
    let blog = all.iter_mut().find(|e| e.id == "blog").unwrap();
    blog.about.parent = id;
    s.set_sessions(all);
    assert!(s.has_row("Pictures") && s.has_row("Release notes"));
}

#[test]
fn what_the_filter_finds_opens_by_keys() {
    let mut s = wide();
    s.click(100., 73.);
    // Nothing is looked for yet.
    let opened = s.asked("session.open").len();
    s.press("enter");
    assert_eq!(s.asked("session.open").len(), opened);
    s.write("release");
    s.press("enter");
    assert_eq!(s.asked("session.open").last().unwrap()["resume"], "blog");
    s.click(100., 73.);
    s.press("down a");
    assert_eq!(
        s.asked("session.archive").last().unwrap()["session"],
        "blog"
    );
}
