//! The window in a terminal of its own.

#![allow(dead_code, reason = "each test uses a part of it")]

use std::fs::File;
use std::io::{Read, Write};
use std::num::NonZero;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use cheaphand_testkit::World;
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

const ROWS: NonZero<u16> = NonZero::new(30).unwrap();
const COLS: NonZero<u16> = NonZero::new(90).unwrap();
const PATIENCE: Duration = Duration::from_secs(20);

/// The program's path from anywhere.
pub fn program() -> std::path::PathBuf {
    std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap()
}

pub struct Window {
    pub child: Child,
    keys: File,
    output: Receiver<Vec<u8>>,
    pub screen: vt100::Parser,
    /// All that was written to the terminal.
    pub raw: Vec<u8>,
}

impl Window {
    pub fn open(w: &World, args: &[&str]) -> Self {
        let mut c = Command::new(program());
        c.args(args)
            .current_dir(w.path("work"))
            .env_clear()
            .envs(w.env())
            // What is copied then goes to the terminal, and not to the clipboard of this machine.
            .env("SSH_CONNECTION", "there");
        Self::of(c)
    }

    /// Runs a program in a new terminal.
    pub fn of(mut c: Command) -> Self {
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
        // The colors tell nothing here, but for a test that is about them.
        if !c.get_envs().any(|(k, _)| k == "NO_COLOR") {
            c.env("NO_COLOR", "1");
        }
        let child = c
            .env("TERM", "xterm-256color")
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

    pub fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
    }

    pub fn text(&self) -> String {
        self.screen.screen().contents()
    }

    /// Waits until the window looks as `fits` wants it.
    pub fn until(&mut self, what: &str, fits: impl Fn(&str) -> bool) {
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

    pub fn sees(&mut self, text: &str) {
        self.until(text, |t| t.contains(text));
    }

    /// The row that begins with this, counted from 1 as terminals do.
    pub fn row(&self, begin: &str) -> usize {
        let t = self.text();
        t.lines().position(|l| l.starts_with(begin)).unwrap() + 1
    }

    pub fn click(&mut self, row: usize) {
        self.press(&format!("\u{1b}[<0;5;{row}M\u{1b}[<0;5;{row}m"));
    }
}

impl Window {
    /// Takes in what is written within `most`, and says whether anything was.
    pub fn listen(&mut self, most: Duration) -> bool {
        let Ok(b) = self.output.recv_timeout(most) else {
            return false;
        };
        self.screen.process(&b);
        self.raw.extend(b);
        true
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
