//! Files that the user looks at and changes beside a session.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use cheaphand_core::{replace_file, stamp};
use cheaphand_protocol::{FileText, RpcError};

/// The longest file that is shown: a longer one takes long to send, and nobody reads it.
const MOST: u64 = 8 << 20;

fn at(cwd: &str, path: &str) -> Result<PathBuf, RpcError> {
    let at = Path::new(cwd).join(path);
    if path.is_empty() || path.contains('\0') || !at.is_absolute() {
        return Err(RpcError::bad(
            "\"path\" has to name a file, with \"cwd\" as the full path of the folder it is in.",
        ));
    }
    Ok(at)
}

/// What the file holds now.
fn now(at: &Path) -> Result<FileText, RpcError> {
    let failed = |why: String| RpcError::failed(format!("{}: {why}.", at.display()));
    let mut f = FileText {
        path: at.display().to_string(),
        ..FileText::default()
    };
    let meta = match fs::metadata(at) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            f.gone = true;
            return Ok(f);
        }
        m => m.map_err(|e| failed(e.to_string()))?,
    };
    // Reading a pipe or a device could take forever.
    if !meta.is_file() {
        return Err(failed("it isn't a file".to_owned()));
    }
    if meta.len() > MOST {
        return Err(failed("it is too long to show".to_owned()));
    }
    let bytes = fs::read(at).map_err(|e| failed(e.to_string()))?;
    f.stamp = format!("{:016x}", stamp(&bytes));
    f.text = String::from_utf8(bytes).map_err(|_| failed("it isn't text".to_owned()))?;
    if f.text.contains('\0') {
        return Err(failed("it isn't text".to_owned()));
    }
    Ok(f)
}

pub(crate) fn read(cwd: &str, path: &str) -> Result<FileText, RpcError> {
    now(&at(cwd, path)?)
}

/// Writes the file if it still is what `was` stands for: the stamp it was read with, or nothing for
/// one that wasn't there. Otherwise it stays, and the answer has what it holds now.
pub(crate) fn write(cwd: &str, path: &str, text: &str, was: &str) -> Result<FileText, RpcError> {
    let at = at(cwd, path)?;
    let f = now(&at)?;
    if f.stamp != was {
        return Ok(FileText { changed: true, ..f });
    }
    let failed = |e: std::io::Error| RpcError::failed(format!("{}: {e}.", at.display()));
    if f.gone
        && let Some(dir) = at.parent()
    {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    let still = || now(&at).is_ok_and(|f| f.stamp == was);
    let wrote = replace_file(&at, text, still).map_err(failed)?;
    let f = now(&at)?;
    Ok(FileText {
        changed: !wrote,
        ..f
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_written_only_as_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().display().to_string();
        assert!(read(&cwd, "a/b").unwrap().gone);
        let f = write(&cwd, "a/b", "one\n", "").unwrap();
        assert!(!f.changed && f.text == "one\n");
        let again = write(&cwd, "a/b", "two\n", "").unwrap();
        assert!(again.changed && again.stamp == f.stamp);
        fs::write(dir.path().join("a/b"), "theirs\n").unwrap();
        let lost = write(&cwd, "a/b", "two\n", &f.stamp).unwrap();
        assert!(lost.changed && lost.text == "theirs\n");
        assert!(!write(&cwd, "a/b", "both\n", &lost.stamp).unwrap().changed);
        assert_eq!(read(&cwd, "a/b").unwrap().text, "both\n");
    }

    #[test]
    fn a_file_is_never_half_written() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().display().to_string();
        let at = dir.path().join("a");
        let (one, two) = ("1".repeat(4 << 20), "2".repeat(4 << 20));
        fs::write(&at, &one).unwrap();
        let mut was = read(&cwd, "a").unwrap().stamp;
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    assert_eq!(fs::read(&at).unwrap().len(), 4 << 20);
                }
            });
            for text in [&two, &one].into_iter().cycle().take(20) {
                was = write(&cwd, "a", text, &was).unwrap().stamp;
            }
            done.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    }

    #[test]
    fn what_isnt_text_isnt_shown() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().display().to_string();
        fs::write(dir.path().join("x"), b"\xff\xfe\0").unwrap();
        for p in ["x", ".", "", "/dev/zero"] {
            assert!(read(&cwd, p).is_err(), "{p}");
        }
        assert!(read("relative", "x").is_err());
    }
}
