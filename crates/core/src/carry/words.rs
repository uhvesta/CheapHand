//! What has to be another in the record of a session once it is on another machine. What was said
//! stays word for word, but for the places that cheaphand itself pointed to.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use cheaphand_protocol::Thread;
use serde_json::Value;

use crate::json::Json;

/// Where folders of the other machine are here.
#[derive(Debug, Default)]
pub(super) struct Moved {
    /// The deepest come first.
    pairs: Vec<(String, String)>,
    /// cheaphand's own folder there and here.
    folder: (String, String),
}

impl Moved {
    pub fn new(mut pairs: Vec<(String, String)>, folder: (String, String)) -> Self {
        pairs.push(folder.clone());
        pairs.retain(|p| p.0.len() > 1 && !p.1.is_empty());
        pairs.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
        Self { pairs, folder }
    }

    /// Where a path of the other machine is here.
    pub fn path(&self, path: &str) -> String {
        for (from, to) in &self.pairs {
            if let Some(rest) = path.strip_prefix(from.as_str())
                && (rest.is_empty() || rest.starts_with('/'))
            {
                return format!("{to}{rest}");
            }
        }
        path.to_owned()
    }

    /// The same text with what cheaphand keeps for the session where it is now: summaries point to
    /// what they stand for, and long output is in a file.
    pub fn kept(&self, text: &[u8]) -> Vec<u8> {
        let mut out = text.to_vec();
        for within in ["/sessions/", "/received/"] {
            let from = format!("{}{within}", self.folder.0);
            let to = format!("{}{within}", self.folder.1);
            if from != to {
                out = replaced(&out, from.as_bytes(), to.as_bytes());
            }
        }
        out
    }
}

fn replaced(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while let Some(i) = find(&text[at..], from) {
        out.extend(&text[at..at + i]);
        out.extend(to);
        at += i + from.len();
    }
    out.extend(&text[at..]);
    out
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    let first = *what.first()?;
    let mut at = 0;
    while let Some(i) = text[at..].iter().position(|b| *b == first) {
        if text[at + i..].starts_with(what) {
            return Some(at + i);
        }
        at += i + 1;
    }
    None
}

/// Copies the runtime's record of a conversation, a line at a time.
pub(super) fn copy_talk(from: impl io::Read, to: &Path, m: &Moved) -> io::Result<()> {
    let mut read = BufReader::with_capacity(1 << 20, from);
    let mut open = File::options();
    let out = open.write(true).create_new(true).mode(0o600).open(to)?;
    let mut out = BufWriter::with_capacity(1 << 20, out);
    let mut line = Vec::new();
    while read.read_until(b'\n', &mut line)? > 0 {
        // The model may have signed what it said itself.
        if line.starts_with(b"{\"type\":\"assistant.") {
            out.write_all(&line)?;
        } else if line.starts_with(b"{\"type\":\"user.message\"") {
            out.write_all(&with_files(&m.kept(&line), m))?;
        } else {
            out.write_all(&m.kept(&line))?;
        }
        line.clear();
    }
    out.flush()
}

/// The files that a message has with it are looked up again by where they are.
fn with_files(line: &[u8], m: &Moved) -> Vec<u8> {
    if find(line, b"\"attachments\":[{").is_none() {
        return line.to_vec();
    }
    let Ok(mut v) = serde_json::from_slice::<Value>(line) else {
        return line.to_vec();
    };
    if let Some(all) = v["data"]["attachments"].as_array_mut() {
        for a in all {
            let path = m.path(a.text("path"));
            if !path.is_empty() {
                a["path"] = path.into();
            }
        }
    }
    let mut out = serde_json::to_vec(&v).unwrap_or_else(|_| line.to_vec());
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    out
}

/// The lines of the runtime's record of a session that name its folder.
pub(super) fn workspace(text: &str, m: &Moved) -> String {
    let line = |l: &str| match l.split_once(": ") {
        Some((k @ ("cwd" | "git_root" | "workspace_path"), v)) => {
            let old: String = serde_yaml_ng::from_str(v).unwrap_or_else(|_| v.to_owned());
            // As JSON, which is YAML too, whatever is in it.
            let new = serde_json::to_string(&m.path(&old)).unwrap_or_default();
            format!("{k}: {new}\n")
        }
        _ => format!("{l}\n"),
    };
    text.lines().map(line).collect()
}

/// Comments on lines, each of which may name its checkout.
pub(super) fn notes(text: &[u8], m: &Moved) -> Option<Vec<u8>> {
    let mut all: Vec<Thread> = serde_json::from_slice(text).ok()?;
    for t in all.iter_mut().filter(|t| !t.root.is_empty()) {
        t.root = m.path(&t.root);
    }
    serde_json::to_vec(&all).ok()
}

/// Writes a file that wasn't there, for its owner alone.
pub(super) fn put(to: &Path, text: &[u8]) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut open = File::options();
    open.write(true).create_new(true).mode(0o600);
    open.open(to)?.write_all(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_where_they_are_here() {
        let m = Moved::new(
            vec![
                ("/Users/ann/shop".into(), "/home/ann/shop-2".into()),
                ("/Users/ann".into(), "/home/ann".into()),
            ],
            ("/Users/ann/.cheaphand".into(), "/srv/hand".into()),
        );
        for (from, to) in [
            ("/Users/ann/shop", "/home/ann/shop-2"),
            ("/Users/ann/shop/src/a.rs", "/home/ann/shop-2/src/a.rs"),
            ("/Users/ann/shopping", "/home/ann/shopping"),
            (
                "/Users/ann/.cheaphand/received/x.png",
                "/srv/hand/received/x.png",
            ),
            ("/etc/hosts", "/etc/hosts"),
        ] {
            assert_eq!(m.path(from), to);
        }
        let line = br#"{"type":"user.message","data":{"content":"see /Users/ann/.cheaphand/sessions/1/pills/a.md and /Users/ann/shop","attachments":[{"type":"file","path":"/Users/ann/shop/x.png"}]}}"#;
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("events");
        let own = br#"{"type":"assistant.message","data":{"content":"/Users/ann/.cheaphand/sessions/1"}}"#;
        let text = [&line[..], b"\n", &own[..], b"\n"].concat();
        copy_talk(&text[..], &to, &m).unwrap();
        let text = fs::read_to_string(&to).unwrap();
        let (first, second) = text.trim_end().split_once('\n').unwrap();
        assert_eq!(
            first,
            r#"{"type":"user.message","data":{"content":"see /srv/hand/sessions/1/pills/a.md and /Users/ann/shop","attachments":[{"type":"file","path":"/home/ann/shop-2/x.png"}]}}"#
        );
        assert_eq!(second.as_bytes(), own);
        assert_eq!(
            workspace("id: 1\ncwd: /Users/ann/shop\nname: a: b\n", &m),
            "id: 1\ncwd: \"/home/ann/shop-2\"\nname: a: b\n"
        );
    }
}
