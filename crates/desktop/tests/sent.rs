//! A change that the agent sent for review: it stands in the panel, a click opens it as
//! review-base shows a pull request, and buttons turn that into its editor and back.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::{Event, Said, Sent, Stands};
use scene::{NOW, S, SAYS, Scene, answer, clock, end, permission, session, start, user};
use serde_json::json;

const SEND: &str = "cheaphand review --title \"Take the coupon off once\" --body - <<'EOF'\n`total` took it off twice.\nEOF";
const SAID: &str = "Sent to the user for review: 2 files, +12 \u{2212}3 against main.\nexit 0";

/// A session whose agent has sent a change, with a description if there is one.
fn sent(width: f32, height: f32, theme: &str, body: &str) -> Scene {
    let mut s = Scene::sized(width, height, theme).readied();
    *s.outside.diff.lock().unwrap() = include_str!("pull.diff").into();
    let mut one = session(S, "work", "Fix the coupon", 0);
    let review = Sent {
        root: "/home/me/shop".into(),
        branch: "coupon-once".into(),
        base: "main".into(),
        title: "Take the coupon off once".into(),
        body: Some(body.into()),
        files: 2,
        add: 12,
        del: 3,
        ..Sent::default()
    };
    one.about.sent(review, NOW);
    // review-base goes by the clock.
    let r = one.about.attachments[0].review.as_mut().unwrap();
    r.first = clock();
    s.set_sessions(vec![one]);
    s.all([
        user("The coupon is taken off twice. Fix it, and send me a review with a description."),
        Event::Busy,
        start("1", "bash", SEND),
        end("1", true, SAID, 40),
        answer("It is there for you to review."),
        Event::Idle { aborted: false },
    ]);
    s
}

fn press(s: &mut Scene, id: &str) {
    let (x, y) = s.middle_of(id);
    s.click(x, y);
    s.calm();
}

/// What was done with the session's things but for opening it.
fn looked(s: &Scene) -> usize {
    let all = s.asked("about.change");
    all.iter().filter(|c| c["change"]["do"] == "looked").count()
}

#[test]
fn it_opens_as_github_shows_it_and_turns_into_the_editor() {
    let mut s = sent(1440., 900., "light", SAYS);
    s.send(Action::Panel);
    s.check("sent-1-panel");
    assert_eq!(looked(&s), 0);
    s.click(1300., 107.);
    s.calm();
    assert_eq!(s.asked("review.read"), [json!({"session": S, "id": 1})]);
    assert_eq!(looked(&s), 1);
    s.check("sent-2-conversation");
    press(&mut s, "tab-files");
    s.check("sent-3-files");
    press(&mut s, "viewed-src/cart.rs");
    press(&mut s, "code-button");
    s.check("sent-4-editor");
    // What was looked at there is looked at here.
    press(&mut s, "pull-viewed-tests/cart.rs");
    press(&mut s, "pull-back");
    s.check("sent-5-back");

    // A question of the agent shows here too.
    s.all([
        user("Also round it."),
        Event::Busy,
        start("2", "bash", "cargo add rounding"),
        permission("2", "cargo add rounding", &["bash(cargo add:*)"]),
    ]);
    s.check("sent-6-asks");
}

#[test]
fn it_is_named_in_the_conversation_and_read_in_the_dark() {
    let mut s = sent(1280., 800., "dark", "");
    s.click(560., 146.);
    s.calm();
    s.check("sent-dark");
    press(&mut s, "code-button");
    s.check("sent-dark-editor");
}

#[test]
fn a_comment_on_all_of_it_waits_until_it_is_sent() {
    let mut s = sent(1280., 800., "light", SAYS);
    s.send(Action::Review(0));
    s.calm();
    for _ in 0..6 {
        s.scroll(-10.);
    }
    press(&mut s, "leave-a-comment");
    s.write("Split it in two.");
    s.calm();
    press(&mut s, "composer-send");
    assert_eq!(s.notes(), [(1, Stands::Unsent)]);
    let change = &s.asked("notes.change")[0]["change"];
    assert_eq!(
        (&change["root"], &change["at"]["file"]),
        (&json!("/home/me/shop"), &json!(""))
    );
    s.check("sent-remark");
    // It isn't forgotten back in the conversation, and leads there again.
    s.press("escape");
    s.calm();
    s.check("sent-unsent");
    s.click(1052., 692.);
    s.calm();
    assert!(s.has_page());
    s.press("escape");
    s.calm();
    s.click(1102., 692.);
    s.calm();
    assert_eq!(s.notes(), [(1, Stands::Sent)]);
}

#[test]
fn it_fits_a_narrow_window() {
    let mut s = sent(520., 800., "light", SAYS);
    s.send(Action::Review(0));
    s.calm();
    s.check("sent-narrow");
    press(&mut s, "code-button");
    s.check("sent-narrow-editor");
}

/// Nothing of a pull request is here but its diff, so its editor shows that alone.
#[test]
fn a_pull_request_that_isnt_checked_out() {
    let mut s = sent(1280., 800., "light", "");
    s.open_pull();
    s.calm();
    press(&mut s, "code-button");
    s.check("sent-pull-editor");
}

/// The editor is VS Code's look on the same change, and a comment there goes the same way.
#[test]
fn a_question_and_a_comment_in_the_editor() {
    let mut s = sent(1440., 900., "light", SAYS);
    s.send(Action::Review(0));
    s.calm();
    press(&mut s, "tab-files");
    press(&mut s, "viewed-src/cart.rs");
    press(&mut s, "code-button");
    s.point(672., 395.);
    s.calm();
    s.click(698., 395.);
    s.calm();
    s.write("@ask Can this go below zero?");
    s.calm();
    press(&mut s, "composer-send");
    // It is asked at once, while a plain comment waits for its Send.
    assert_eq!(s.notes(), [(1, Stands::Sent)]);
    let change = &s.asked("notes.change")[0]["change"];
    assert_eq!(
        (
            &change["at"]["file"],
            &change["at"]["line"],
            &change["text"]
        ),
        (
            &json!("src/cart.rs"),
            &json!(9),
            &json!("@ask Can this go below zero?")
        )
    );
    let mut threads = s.outside.notes.lock().unwrap().clone();
    threads[0].stands = Stands::Answered;
    threads[0].said.push(Said {
        agent: true,
        by: "ask".into(),
        text: "No, `saturating_sub` stops at 0.".into(),
        ..Said::default()
    });
    s.outside.notes.lock().unwrap().clone_from(&threads);
    s.on_all(S, [Event::Notes { threads }]);
    s.calm();
    s.check("sent-editor-asked");
    assert!(s.asked("notes.send").is_empty());
    // A reply without the name is for the agent, which gets it as any other reply.
    press(&mut s, "reply-button-1");
    s.write("Then say so there.");
    s.calm();
    press(&mut s, "composer-send");
    let sent = s.asked("notes.send");
    assert_eq!((sent.len(), &sent[0]["only"]), (1, &json!(1)));
}
