//! The window in a terminal of its own, with the real server and runtime and a scripted model.

mod pty;

use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use cheaphand_testkit::{Script, World, bash, says};
use pty::{Window, program};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn a_task_in_the_window() {
    let script = Script::new([
        bash("seq 40 > n.txt && cat n.txt"),
        says("There are **40** numbers."),
        says("Here again."),
    ]);
    let Some(mut w) = World::new(script).await else {
        return;
    };
    w.set("permissions", json!("ask"));
    let mut t = Window::open(&w, &["count", "to", "forty"]);
    t.sees("Run bash?");
    // A key that comes with the question isn't an answer to it.
    sleep(Duration::from_millis(700));
    t.press("y");
    t.sees("There are 40 numbers.");
    t.sees("n.txt (new)");
    t.sees("$ seq 40");
    t.sees("40 lines");
    // A click opens the output, and another one closes it.
    t.click(t.row("$ seq 40"));
    t.until("all of the output", |s| !s.contains("40 lines"));
    t.press("\u{1b}[F");
    t.press("\u{f}");
    t.press("\u{f}");
    t.sees("40 lines");
    // Copying goes to the terminal, where no program can take it.
    t.press("\u{19}");
    t.sees("Sent to the terminal");
    let copied = String::from_utf8_lossy(&t.raw)
        .contains("\u{1b}]52;c;VGhlcmUgYXJlICoqNDAqKiBudW1iZXJzLg==");
    assert!(copied);
    // Without its server it goes on in a new one.
    let done = Command::new(program())
        .arg("stop")
        .env_clear()
        .envs(w.env())
        .status();
    assert!(done.unwrap().success());
    t.sees("was started again");
    t.press("again\r");
    t.sees("Here again.");
    t.press("\u{4}");
    t.sees("To go on with this session: cheaphand -r");
    assert!(t.child.wait().unwrap().success());
    let raw = String::from_utf8_lossy(&t.raw).into_owned();
    for left in ["\u{1b}[?1049l", "\u{1b}[?1006l", "\u{1b}[?2004l"] {
        assert!(raw.contains(left), "{left:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_needs_a_terminal() {
    let Some(w) = World::new(Script::default()).await else {
        return;
    };
    let o = Command::new(program())
        .env_clear()
        .envs(w.env())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("use cheaphand -p"));
}
