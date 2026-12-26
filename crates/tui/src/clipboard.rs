//! The clipboard. Over SSH only the terminal can reach the user's, through the OSC 52 sequence; on
//! this machine a program can, and some terminals don't know the sequence. Inside tmux, tmux keeps
//! the text and hands it to its terminal.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_text::FROM_CLIPBOARD;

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

/// Asks a Mac for the files that were copied, or writes the picture that was to the path it is
/// given. Each line that it prints is the path of one.
const MAC: &str = r#"
function run(argv) {
  ObjC.import("AppKit");
  const board = $.NSPasteboard.generalPasteboard;
  const kinds = $.NSArray.arrayWithObject($.NSClassFromString("NSURL"));
  const only = $.NSDictionary.dictionaryWithObjectForKey(true, $.NSPasteboardURLReadingFileURLsOnlyKey);
  const files = board.readObjectsForClassesOptions(kinds, only);
  if (!files.isNil() && files.count > 0) {
    const all = [];
    for (let i = 0; i < files.count; i++) all.push(ObjC.unwrap(files.objectAtIndex(i).path));
    return all.join("\n");
  }
  let data = board.dataForType("public.png");
  if (data.isNil()) {
    const other = board.dataForType("public.tiff");
    const image = $.NSBitmapImageRep.imageRepWithData(other.isNil() ? $.NSData.data : other);
    if (image.isNil()) return "";
    data = image.representationUsingTypeProperties(4, $.NSDictionary.dictionary);
  }
  return data.writeToFileAtomically(argv[0], true) ? argv[0] : "";
}
"#;

/// The files that a list of addresses names, as file managers copy them.
fn files_of(list: &str) -> Vec<PathBuf> {
    let lines = list
        .lines()
        .filter_map(|l| l.trim().strip_prefix("file://"));
    lines.map(|p| unescaped(p).into()).collect()
}

/// The path in an address, where `%20` is a blank.
fn unescaped(path: &str) -> String {
    let mut out = Vec::new();
    let mut rest = path.as_bytes();
    let byte = |h: &[u8]| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok();
    while let [first, more @ ..] = rest {
        if *first == b'%'
            && let Some(b) = more.get(..2).and_then(byte)
        {
            out.push(b);
            rest = &more[2..];
        } else {
            out.push(*first);
            rest = more;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a program says, if it is there and has something to say.
fn hear(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut c = Command::new(program);
    let o = c.args(args).stderr(Stdio::null()).output().ok()?;
    (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
}

/// The files that are on the clipboard, or a new one with the picture that is.
pub(crate) fn files() -> Vec<PathBuf> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let name = format!(
        "{FROM_CLIPBOARD}{}.png",
        now.unwrap_or_default().as_millis()
    );
    let to = std::env::temp_dir().join(name);
    if cfg!(target_os = "macos") {
        let to = to.display().to_string();
        let said = hear("osascript", &["-l", "JavaScript", "-e", MAC, &to]);
        let said = String::from_utf8(said.unwrap_or_default()).unwrap_or_default();
        return said
            .lines()
            .filter(|l| !l.is_empty())
            .map(Into::into)
            .collect();
    }
    let ask = |kind: &str| {
        hear("wl-paste", &["-n", "-t", kind])
            .or_else(|| hear("xclip", &["-selection", "clipboard", "-t", kind, "-o"]))
    };
    let copied = ask("text/uri-list").and_then(|l| Some(files_of(&String::from_utf8(l).ok()?)));
    if let Some(all) = copied.filter(|all| !all.is_empty()) {
        return all;
    }
    let picture = ask("image/png").filter(|d| d.starts_with(b"\x89PNG"));
    let keep = |data: Vec<u8>| {
        use std::os::unix::fs::OpenOptionsExt;
        let mut new = std::fs::OpenOptions::new();
        // Others use the folder too.
        let mut f = new.write(true).create_new(true).mode(0o600).open(&to)?;
        f.write_all(&data)
    };
    match picture.map(keep) {
        Some(Ok(())) => vec![to],
        _ => Vec::new(),
    }
}

/// Why there are none.
pub(crate) fn no_files() -> &'static str {
    if set("SSH_CONNECTION") || set("SSH_TTY") {
        "Over ssh your clipboard isn't in reach. With cheaphand --host it is."
    } else {
        "There is no picture or file on the clipboard."
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_files_are_named_as_they_are() {
        let list =
            "copy\r\nfile:///tmp/my%20shot.png\r\nfile:///tmp/%C3%A4%.txt\r\nhttps://a.b/c.png\r\n";
        assert_eq!(
            files_of(list),
            [PathBuf::from("/tmp/my shot.png"), "/tmp/ä%.txt".into()]
        );
    }
}
