//! The Copilot runtime, which is killed when a call comes that the file `cut` beside the home names:
//! `METHOD N` lets N of them through first.

use std::io::{BufRead, BufReader, Write, stdin};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The next message as it came, or `None` at the end.
fn next(from: &mut impl BufRead) -> Option<Vec<u8>> {
    let (mut all, mut len) = (Vec::new(), 0);
    loop {
        let begins = all.len();
        if from.read_until(b'\n', &mut all).ok()? == 0 {
            return None;
        }
        let line = String::from_utf8_lossy(&all[begins..]).to_lowercase();
        if let Some(n) = line.strip_prefix("content-length:") {
            len = n.trim().parse().ok()?;
        } else if line.trim().is_empty() {
            break;
        }
    }
    let begins = all.len();
    all.resize(begins + len, 0);
    from.read_exact(&mut all[begins..]).ok()?;
    Some(all)
}

/// Whether this is the call that ends it.
fn ends(cut: &Path, message: &[u8]) -> bool {
    let Ok(text) = std::fs::read_to_string(cut) else {
        return false;
    };
    let (method, left) = text.split_once(' ').unwrap_or((&text, "0"));
    if !String::from_utf8_lossy(message).contains(&format!("\"{method}\"")) {
        return false;
    }
    let left: u32 = left.trim().parse().unwrap_or_default();
    if left > 0 {
        let _ = std::fs::write(cut, format!("{method} {}", left - 1));
    }
    left == 0
}

fn main() {
    let home = PathBuf::from(std::env::var_os("CHEAPHAND_HOME").expect("a home"));
    let beside = home.parent().expect("a folder");
    let mut runtime = Command::new(beside.join("real"))
        .args(std::env::args_os().skip(1))
        .stdin(Stdio::piped())
        .spawn()
        .expect("the runtime");
    let mut to = runtime.stdin.take().expect("its input");
    let mut from = BufReader::new(stdin().lock());
    while let Some(m) = next(&mut from) {
        if ends(&beside.join("cut"), &m) {
            runtime.kill().expect("its end");
            let _ = std::fs::remove_file(beside.join("cut"));
            break;
        }
        if to.write_all(&m).and_then(|()| to.flush()).is_err() {
            break;
        }
    }
    drop(to);
    let _ = runtime.wait();
}
