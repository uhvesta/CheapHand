//! The `cheaphand` programs on this machine. One that was built by hand and one that a package
//! manager keeps may both be there, and only one of them is kept up to date.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cheaphand_protocol::VERSION;

/// How long one may take to say its version.
const SAYS: Duration = Duration::from_secs(3);

/// Every `cheaphand` in the folders of this PATH, then in the usual ones, each once.
pub fn copies(path: &str, home: &str) -> Vec<PathBuf> {
    let usual = [
        Path::new(home).join(".local/bin"),
        "/usr/local/bin".into(),
        "/opt/homebrew/bin".into(),
        "/home/linuxbrew/.linuxbrew/bin".into(),
    ];
    let mut real = Vec::new();
    std::env::split_paths(path)
        .chain(usual)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("cheaphand"))
        .filter(|p| p.is_file())
        .filter(|p| {
            let is = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            let new = !real.contains(&is);
            real.push(is);
            new
        })
        .collect()
}

/// The version that a program says it has, or nothing.
pub fn version_at(program: &Path) -> String {
    let asked = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = asked else {
        return String::new();
    };
    let from = Instant::now();
    while let Ok(None) = child.try_wait() {
        if from.elapsed() > SAYS {
            let _ = child.kill();
            let _ = child.wait();
            return String::new();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let said = child.wait_with_output().map(|o| o.stdout);
    let said = String::from_utf8_lossy(&said.unwrap_or_default()).into_owned();
    let mut words = said.split_whitespace();
    match (words.next(), words.next()) {
        (Some("cheaphand"), Some(v)) => v.to_owned(),
        _ => String::new(),
    }
}

/// Which of two versions came first. One that can't be read is older than any.
pub fn compare(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| {
        let v = v.split(['-', '+']).next().unwrap_or_default();
        let all: Option<Vec<u64>> = v.split('.').map(|n| n.parse().ok()).collect();
        all.unwrap_or_default()
    };
    parts(a).cmp(&parts(b))
}

/// The one that belongs to this program: that of the same version, or else the newest.
pub fn fitting(all: Vec<PathBuf>) -> Option<PathBuf> {
    if all.len() < 2 {
        return all.into_iter().next();
    }
    let known: Vec<_> = all.into_iter().map(|p| (version_at(&p), p)).collect();
    if let Some((_, p)) = known.iter().find(|(v, _)| v == VERSION) {
        return Some(p.clone());
    }
    // The first of several that are alike.
    let newest = known.into_iter().rev();
    newest.max_by(|a, b| compare(&a.0, &b.0)).map(|(_, p)| p)
}

/// A line on a server of another version than this program, which `stays` or made way.
pub(crate) fn other_version(is: &str, stays: bool) -> Option<String> {
    let order = compare(is, VERSION);
    if is.is_empty() || is == VERSION {
        return None;
    }
    Some(if stays {
        format!(
            "cheaphand {is} runs the sessions here now, and this window is {VERSION}. Start it anew to have the same."
        )
    } else if order == Ordering::Greater {
        format!(
            "This is cheaphand {VERSION}, and a newer one is on this machine too, {is}. `cheaphand doctor` says where."
        )
    } else {
        format!("cheaphand {is} still ran here. This one, {VERSION}, has taken its place.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_of_the_same_version_or_the_newest_is_taken() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, says: &str| {
            let d = dir.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            let p = d.join("cheaphand");
            std::fs::write(&p, format!("#!/bin/sh\necho \"{says}\"\n")).unwrap();
            std::fs::set_permissions(&p, PermissionsExt::from_mode(0o755)).unwrap();
            p
        };
        let old = put("home/.local/bin", "cheaphand 0.1.9");
        let new = put("brew", "cheaphand 0.1.10");
        let odd = put("odd", "hello");
        let linked = dir.path().join("linked");
        std::fs::create_dir(&linked).unwrap();
        symlink(&new, linked.join("cheaphand")).unwrap();
        let home = dir.path().join("home").display().to_string();
        let path = format!(
            "{}:{}:{}:.",
            odd.parent().unwrap().display(),
            linked.display(),
            new.parent().unwrap().display()
        );
        let all = copies(&path, &home);
        let there: Vec<_> = all.iter().filter(|p| p.starts_with(dir.path())).collect();
        assert_eq!(there, [&odd, &linked.join("cheaphand"), &old]);
        assert_eq!(version_at(&old), "0.1.9");
        assert_eq!(version_at(&odd), "");
        let ours = vec![odd.clone(), old.clone(), new.clone()];
        assert_eq!(fitting(ours), Some(new.clone()));
        let same = put("same", &format!("cheaphand {VERSION}"));
        let later = put("later", "cheaphand 99.0.0");
        assert_eq!(fitting(vec![old, later, same.clone(), new]), Some(same));
        assert_eq!(fitting(vec![odd.clone()]), Some(odd));
    }

    #[test]
    fn a_server_of_another_version_gets_a_line() {
        assert!(other_version(VERSION, true).is_none() && other_version("", false).is_none());
        let newer = other_version("99.0.0", false).unwrap();
        assert!(newer.contains("a newer one") && newer.contains("99.0.0"));
        assert!(
            other_version("0.0.1", false)
                .unwrap()
                .contains("0.0.1 still ran here")
        );
        assert!(
            other_version("0.0.1", true)
                .unwrap()
                .contains("Start it anew")
        );
    }
}
