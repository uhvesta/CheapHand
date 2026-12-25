//! uh, which knows more languages. It comes built into review-base's `rb`, and is asked where that
//! is installed. It would make cheaphand several times as large.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::scan::Symbol;

const LONGEST: Duration = Duration::from_secs(60);

/// A name on a line that uh resolved, to definitions by their place in the list.
#[derive(Debug, Serialize, Deserialize)]
pub struct Ref {
    pub file: String,
    pub line: u32,
    pub name: String,
    pub to: Vec<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    pub symbols: Vec<Symbol>,
    pub refs: Vec<Ref>,
}

/// Whether it is one of the languages that only uh reads.
pub fn reads(path: &str) -> bool {
    let end = path.rsplit_once('.').map_or("", |p| p.1);
    [
        "java", "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "swift", "zig", "proto", "bzl",
    ]
    .contains(&end)
}

pub fn index(root: &Path) -> Result<Found, String> {
    let child = Command::new("rb")
        .arg("uh-index")
        .arg(root)
        // Not in the checkout, where a program of that name could lie.
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = child.map_err(|_| {
        "uh, which reads this language, comes with review-base's rb, and that isn't installed"
            .to_owned()
    })?;
    let mut out = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut all = Vec::new();
        out.as_mut()
            .map(|o| o.read_to_end(&mut all))
            .transpose()
            .map(|_| all)
    });
    let since = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if since.elapsed() < LONGEST => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("uh took too long".to_owned());
            }
        }
    };
    let all = reader.join().ok().and_then(Result::ok).unwrap_or_default();
    // Another program is called rb as well.
    let found = serde_json::from_slice(&all).ok().filter(|_| done);
    found.ok_or_else(|| "uh couldn't read this checkout".to_owned())
}
