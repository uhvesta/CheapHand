//! Comments on what a session changed, and a shell under its conversation.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use scene::{Scene, answer, done, file, forest, user, wide};

const PULL: &str = include_str!("pull.diff");

/// The changes of a session, opened in place of its conversation.
fn reviewed() -> Scene {
    use cheaphand_desktop::desk::Action;
    let mut s = wide();
    s.send(Action::Go {
        session: "api".into(),
        cwd: "/home/me/work".into(),
    });
    s.on_all(
        "api",
        [
            scene::ready(),
            user("The coupon is taken off twice. Fix it."),
            Event::Busy,
            answer("The coupon now comes off **once**. All tests pass."),
            Event::Changed {
                turn: "t".into(),
                files: vec![
                    file("src/cart.rs", "modified", 4, 3),
                    file("tests/cart.rs", "modified", 9, 0),
                ],
            },
            Event::Idle { aborted: false },
            Event::Diff {
                turn: "t".into(),
                text: PULL.into(),
            },
        ],
    );
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s
}

/// The number of the diff's line that says this.
fn line(what: &str) -> usize {
    let c = cheaphand_desktop::changes::Changes::read(PULL);
    c.lines.iter().position(|l| l.text.contains(what)).unwrap()
}

#[test]
fn comments_on_a_change() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::notes::{Place, Side};
    let mut s = reviewed();
    s.send(Action::Comment(line("Taken off here")));
    s.write("Say why it is only taken off here, not that it is.");
    s.send(Action::KeepNote);
    s.send(Action::Comment(line("Coupon { worth: 5 }), 15")));
    s.write("Also test a coupon of 0?");
    s.check("review-write");

    s.send(Action::SendNotes);
    assert_eq!(s.asked("notes.send").len(), 1);
    s.send(Action::NoteSaid {
        id: 1,
        text: "Done: it now says that the invoice takes off nothing itself.".into(),
        changed: Some(Place {
            file: "src/cart.rs".into(),
            side: Side::New,
            line: 8,
        }),
    });
    s.scroll(-4.);
    s.check("review-answered");
}

#[test]
fn a_shell_of_ones_own() {
    use cheaphand_desktop::desk::Action;
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.set_sessions(forest());
    done(&mut s);
    s.send(Action::NewTerminal);
    s.send(Action::NewTerminal);
    let id = s.terminals()[1];
    let bytes = "\x1b[32m~/shop\x1b[0m \x1b[35mcoupon-once\x1b[0m $ cargo test cart\r\n   \x1b[1;32mCompiling\x1b[0m shop v0.3.0\r\n    \x1b[1;32mFinished\x1b[0m test in 1.82s\r\n\r\nrunning 3 tests\r\ntest a_coupon_comes_off_once ... \x1b[32mok\x1b[0m\r\ntest a_coupon_worth_more_than_the_cart ... \x1b[32mok\x1b[0m\r\ntest rounding ... \x1b[31mFAILED\x1b[0m\r\n\r\ntest result: \x1b[31mFAILED\x1b[0m. 2 passed; 1 failed\r\n\x1b[32m~/shop\x1b[0m \x1b[35mcoupon-once\x1b[0m $ ";
    s.send(Action::Shell {
        id,
        bytes: bytes.into(),
    });
    s.check("terminal");
}

#[test]
fn a_shell_is_asked_for_and_typed_into() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::world::Link;
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.press("ctrl-`");
    let open = s.asked("shell.open");
    assert_eq!(open.len(), 1);
    // It is as large as the room that it has.
    let size = s.asked("shell.size").pop().unwrap_or_default();
    assert!(size["cols"].as_u64() > Some(100), "{size}");
    s.write("ls");
    s.press("enter ctrl-c up");
    let sent: Vec<_> = s.asked("shell.write");
    let sent = sent.iter().map(|p| p["data"].as_str().unwrap().to_owned());
    assert_eq!(
        sent.collect::<Vec<_>>(),
        ["bA==", "cw==", "DQ==", "Aw==", "G1tB"]
    );
    let out = Event::ShellOutput {
        shell: "shell-1".into(),
        at: 5,
        anew: true,
        data: "aGVsbG8gd29ybGQ=".into(),
    };
    s.send(Action::Link(Link::Happened(String::new(), out.into())));
    assert_eq!(s.asked("shell.got")[0]["at"], 5);
    // Marking with the mouse, and copying.
    let y = 800. - 268. + 36. + 9.;
    s.drag((256. + 16., y), (256. + 16. + 7.2 * 5., y));
    let shell = s.shell.clone();
    assert_eq!(s.cx.update(|cx| shell.read(cx).marked_text()), "hello");
    // Something runs in it, so it isn't closed by accident.
    let id = s.terminals()[0];
    s.send(Action::CloseTerminal(id));
    assert_eq!(s.terminals().len(), 1);
    s.check("terminal-runs");
    s.send(Action::Terminal(cheaphand_desktop::shells::Typing::Close(
        true,
    )));
    assert_eq!((s.terminals().len(), s.asked("shell.close").len()), (0, 1));
}

#[test]
fn the_writing_is_followed_only_while_it_shows() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::pair::Pairing;
    let mut s = Scene::sized(1280., 800., "light").readied();
    let writing = |piece: &str| Event::Writing {
        call: "1".into(),
        tool: "edit".into(),
        piece: piece.into(),
    };
    s.on(writing("{"));
    s.press("ctrl-shift-e");
    assert_eq!(s.asked("session.pair")[0]["on"], true);
    s.all([user("go"), Event::Busy]);
    s.on(writing(
        r#"{"path":"src/cart.rs","edits":[{"old":"let b = 2;","new":"let b = 3;\nlet c"#,
    ));
    assert_eq!(s.asked("file.read")[0]["path"], "src/cart.rs");
    s.check("pair-live");
    s.on(scene::end("1", false, "refused", 1));
    s.on(Event::Wrote {
        root: "/home/me/shop".into(),
        files: vec![file("src/card.rs", "added", 1, 0)],
    });
    assert_eq!(s.asked("file.read").pop().unwrap()["path"], "src/card.rs");
    s.send(Action::Pair(Pairing::Toggle));
    assert_eq!(s.asked("session.pair").pop().unwrap()["on"], false);
}
