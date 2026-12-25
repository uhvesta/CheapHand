//! The window in a terminal of its own, with the real server and runtime and a scripted model.

use std::fs::File;
use std::io::{Read, Write};
use std::num::NonZero;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use cheaphand_testkit::{Script, World, bash, says};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};
use serde_json::json;

const ROWS: NonZero<u16> = NonZero::new(30).unwrap();
const COLS: NonZero<u16> = NonZero::new(90).unwrap();
const PATIENCE: Duration = Duration::from_secs(20);

/// Its path from anywhere.
fn program() -> std::path::PathBuf {
    std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap()
}

struct Window {
    child: Child,
    keys: File,
    output: Receiver<Vec<u8>>,
    screen: vt100::Parser,
    /// All that was written to the terminal.
    raw: Vec<u8>,
}

impl Window {
    fn open(w: &World, args: &[&str]) -> Self {
        let at = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&at).unwrap();
        unlockpt(&at).unwrap();
        let name = ptsname(&at, Vec::new()).unwrap();
        let there = || {
            let mut how = File::options();
            how.read(true).write(true);
            how.open(name.to_str().unwrap()).unwrap()
        };
        let size = Winsize {
            ws_row: ROWS.get(),
            ws_col: COLS.get(),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let terminal = there();
        tcsetwinsize(&terminal, size).unwrap();
        let child = Command::new(program())
            .args(args)
            .current_dir(w.path("work"))
            .env_clear()
            .envs(w.env())
            .env("TERM", "xterm-256color")
            .env("NO_COLOR", "1")
            .stdin(Stdio::from(terminal))
            .stdout(Stdio::from(there()))
            .stderr(Stdio::from(there()))
            .spawn()
            .unwrap();
        let keys = File::from(at);
        let mut from = keys.try_clone().unwrap();
        let (tell, output) = channel();
        std::thread::spawn(move || {
            let mut b = [0; 4096];
            while let Ok(n @ 1..) = from.read(&mut b) {
                if tell.send(b[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            keys,
            output,
            screen: vt100::Parser::new(ROWS, COLS, 0),
            raw: Vec::new(),
        }
    }

    fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    fn text(&self) -> String {
        self.screen.screen().contents()
    }

    /// Waits until the window looks as `fits` wants it.
    fn until(&mut self, what: &str, fits: impl Fn(&str) -> bool) {
        let from = Instant::now();
        while !fits(&self.text()) {
            assert!(
                from.elapsed() < PATIENCE,
                "{what} never came:\n{}",
                self.text()
            );
            if let Ok(b) = self.output.recv_timeout(Duration::from_millis(50)) {
                self.screen.process(&b);
                self.raw.extend(b);
            }
        }
    }

    fn sees(&mut self, text: &str) {
        self.until(text, |t| t.contains(text));
    }

    /// The row that begins with this, counted from 1 as terminals do.
    fn row(&self, begin: &str) -> usize {
        let t = self.text();
        t.lines().position(|l| l.starts_with(begin)).unwrap() + 1
    }

    fn click(&mut self, row: usize) {
        self.press(&format!("\u{1b}[<0;5;{row}M\u{1b}[<0;5;{row}m"));
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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
