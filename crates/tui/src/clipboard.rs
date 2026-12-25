//! The clipboard. Over SSH only the terminal can reach the user's, through the OSC 52 sequence; on
//! this machine a program can, and some terminals don't know the sequence. Inside tmux, tmux keeps
//! the text and hands it to its terminal.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;

pub(crate) fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Wraps an escape sequence so that tmux hands it on to its terminal.
pub(crate) fn through_tmux(sequence: &str) -> String {
    if set("TMUX") {
        format!(
            "\u{1b}Ptmux;{}\u{1b}\\",
            sequence.replace('\u{1b}', "\u{1b}\u{1b}")
        )
    } else {
        sequence.to_owned()
    }
}

/// Runs a program with `text` as its input. `false` when it isn't there or fails.
fn feed(program: &str, args: &[&str], text: &str) -> bool {
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let sent = child
        .stdin
        .take()
        .is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok());
    sent && child.wait().is_ok_and(|s| s.success())
}

/// Puts `text` on the clipboard. `false` when it was only sent to the terminal, which may not take
/// it.
pub(crate) fn put(text: &str) -> io::Result<bool> {
    if set("TMUX") && feed("tmux", &["load-buffer", "-w", "-"], text) {
        return Ok(true);
    }
    if !set("SSH_CONNECTION") && !set("SSH_TTY") {
        let own = (cfg!(target_os = "macos") && feed("pbcopy", &[], text))
            || (set("WAYLAND_DISPLAY") && feed("wl-copy", &[], text))
            || (set("DISPLAY")
                && (feed("xclip", &["-selection", "clipboard"], text)
                    || feed("xsel", &["--clipboard", "--input"], text)));
        if own {
            return Ok(true);
        }
    }
    let sequence = format!("\u{1b}]52;c;{}\u{7}", BASE64_STANDARD.encode(text));
    let mut out = io::stdout().lock();
    out.write_all(through_tmux(&sequence).as_bytes())?;
    out.flush()?;
    Ok(false)
}

/// Writes the picture that is on the clipboard to a file, if there is one.
pub(crate) fn picture(n: u64) -> Option<PathBuf> {
    let to = std::env::temp_dir().join(format!("cheaphand-{}-{n}.png", std::process::id()));
    if cfg!(target_os = "macos") {
        let script = format!(
            "set f to open for access POSIX file \"{}\" with write permission\ntry\nwrite (the clipboard as «class PNGf») to f\nclose access f\non error\nclose access f\nerror number 1\nend try",
            to.display()
        );
        let done = Command::new("osascript")
            .args(["-e", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if done.is_ok_and(|s| s.success()) {
            return Some(to);
        }
        let _ = std::fs::remove_file(&to);
        return None;
    }
    let tools: [(&str, &[&str]); 2] = [
        ("wl-paste", &["-t", "image/png"]),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
    ];
    let data = tools.into_iter().find_map(|(program, args)| {
        let mut c = Command::new(program);
        let o = c.args(args).stderr(Stdio::null()).output().ok()?;
        (o.status.success() && o.stdout.starts_with(b"\x89PNG")).then_some(o.stdout)
    })?;
    std::fs::write(&to, data).ok()?;
    Some(to)
}
