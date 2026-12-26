//! The window in a terminal of its own, with the real server and runtime and a scripted model.

mod pty;

use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use cheaphand_testkit::{Say, Script, World, bash, says};
use pty::{Window, program};
use serde_json::json;

/// What a model says could set the clipboard or the title.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_does_nothing_to_the_terminal() {
    let script = Script::new([says("a\u{1b}]52;c;ZXZpbA==\u{7}b\u{1b}]0;title\u{7}c.")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let mut t = Window::open(&w, &["-p", "go"]);
    t.sees("abc.");
    assert!(!t.raw.contains(&0x1b), "{}", t.raw.escape_ascii());
}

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
    // Whether it is taken for a change of files hangs on where the tests run.
    t.sees("this command?");
    // A key that comes with the question isn't an answer to it.
    sleep(Duration::from_millis(700));
    t.press("1");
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

/// The window has a background of its own, and the terminal has its colors back after it.
#[tokio::test(flavor = "multi_thread")]
async fn the_background_is_there_for_as_long_as_the_window() {
    let Some(mut w) = World::new(Script::default()).await else {
        return;
    };
    w.set("theme", json!("dark"));
    let shows = |w: &World| {
        let mut c = Command::new(program());
        let env = c.current_dir(w.path("work")).env_clear().envs(w.env());
        env.env("NO_COLOR", "").env("COLORTERM", "truecolor");
        let mut t = Window::of(c);
        t.sees("? keys");
        let ground = t.screen.screen().cell(12, 40).unwrap().bgcolor();
        t.press("\u{4}");
        assert!(t.child.wait().unwrap().success());
        while t.listen(Duration::from_millis(200)) {}
        (ground, String::from_utf8_lossy(&t.raw).into_owned())
    };
    let (given, back) = ("\u{1b}]11;#0d1117\u{1b}\\", "\u{1b}]111\u{1b}\\");
    let (ground, raw) = shows(&w);
    assert_eq!(ground, vt100::Color::Rgb(0x0d, 0x11, 0x17));
    assert!(raw.find(given).unwrap() < raw.rfind(back).unwrap());
    w.set("background", json!("terminal"));
    let (ground, raw) = shows(&w);
    assert_eq!(ground, vt100::Color::Default);
    assert!(!raw.contains(given) && !raw.contains(back));
}

/// The list comes first, and as much of an id as cheaphand tells opens a session right away.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_is_picked_as_the_window_opens() {
    let script = Script::new([says("The first answer."), says("Another answer.")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    for (task, answer) in [("one", "The first answer."), ("two", "Another answer.")] {
        let mut t = Window::open(&w, &[task]);
        t.sees(answer);
        t.press("\u{4}");
        assert!(t.child.wait().unwrap().success());
    }
    let mut t = Window::open(&w, &["--resume"]);
    t.sees("2 sessions");
    t.sees("  ID ");
    t.press("one");
    t.sees("1 session");
    let text = t.text();
    let id = text.split("  ID ").nth(1).unwrap();
    let id = id.split_whitespace().next().unwrap().to_owned();
    assert_eq!(id.len(), 36, "{id}");
    t.press("\r");
    t.sees("The first answer.");
    t.press("/new\r");
    t.until("a fresh one", |s| !s.contains("The first answer."));
    t.sees("scripted");
    t.press(&format!("/resume {}\r", &id[..8]));
    t.sees("The first answer.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_stays_with_its_draft_when_the_server_keeps_ending() {
    let Some(w) = World::new(Script::default()).await else {
        return;
    };
    let mut t = Window::open(&w, &[]);
    t.sees("scripted");
    t.press("half a thought");
    t.sees("half a thought");
    let home = w.path("home");
    let mut last = None;
    let from = Instant::now();
    while !t.text().contains("The server keeps ending") {
        assert!(from.elapsed() < Duration::from_secs(40), "{}", t.text());
        t.listen(Duration::from_millis(200));
        // Each one is given the time to be connected to.
        let pid = cheaphand_client::server_pid(&home).await;
        if let Some(pid) = pid.filter(|p| Some(*p) != last) {
            t.listen(Duration::from_millis(500));
            let kill = Command::new("kill").args(["-9", &pid.to_string()]).status();
            assert!(kill.unwrap().success());
            last = Some(pid);
        }
    }
    t.until("another server", |s| !s.contains("The server keeps ending"));
    assert!(t.text().contains("half a thought"), "{}", t.text());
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

/// Kills the runtime of this session, and not those of the tests beside it.
const KILL: &str = r#"for p in $(pgrep -P $PPID copilot); do ps eww $p | grep -q "CHEAPHAND_HOME=$CHEAPHAND_HOME " && kill -9 $p; done; sleep 20"#;

#[tokio::test(flavor = "multi_thread")]
async fn errors_and_the_way_on() {
    let script = Script::new([
        Say::fails(402, "Nothing left"),
        says("The first is done."),
        bash(KILL),
        bash(KILL),
        bash(KILL),
        says("The second is done."),
    ]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let mut t = Window::open(&w, &["do the first"]);
    t.sees("wants more credits: Nothing left");
    // What is being typed stays, and the error with it.
    t.press("/retry");
    t.sees("go on from where the model failed");
    t.press("\r");
    t.sees("The first is done.");
    t.press("do the second\r");
    // Twice the turn goes on by itself.
    t.sees("The turn goes on.");
    t.sees("The Copilot runtime stopped by itself. What was said is kept.");
    t.press("half a thought");
    t.sees("half a thought");
    t.press("\u{3}");
    t.press("/retry\r");
    t.sees("The second is done.");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_editor_that_is_broken_off_takes_nothing_along() {
    let Some(w) = World::new(Script::default()).await else {
        return;
    };
    let mut c = Command::new(program());
    c.current_dir(w.path("work"))
        .env_clear()
        .envs(w.env())
        // What Ctrl-C does: all that the terminal shows gets the signal.
        .env("VISUAL", "kill -INT $PPID; printf ' and more' >>");
    let mut t = Window::of(c);
    t.sees("? keys");
    t.press("half a thought\u{7}");
    t.sees("half a thought and more");
    t.press("\u{15}\u{4}");
    assert!(t.child.wait().unwrap().success());
}

#[tokio::test(flavor = "multi_thread")]
async fn much_that_is_typed_at_once_is_there_at_once() {
    let Some(w) = World::new(Script::default()).await else {
        return;
    };
    let mut t = Window::open(&w, &[]);
    t.sees("? keys");
    // No terminal marks it as a paste.
    t.press(&format!("{} the end", "word ".repeat(600)));
    t.sees("word  the end");
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_d_installs_nothing() {
    let Some(w) = World::new(Script::default()).await else {
        return;
    };
    let mut c = Command::new(program());
    c.current_dir(w.path("work"))
        .env_clear()
        .envs(w.env())
        .env("CHEAPHAND_HOME", w.path("empty"));
    let mut t = Window::of(c);
    t.sees("[Y/n]");
    t.press("\u{4}");
    t.sees("Then install it with cheaphand setup");
}
