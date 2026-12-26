//! The commands at work, written down while they run: a server that is killed can't end its own,
//! so the next one does.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};

use crate::store::now_ms;

/// How far off the time may be that a process says it began at.
const ABOUT: u64 = 2_000;

/// The note that a command runs, which goes with it.
pub(crate) struct AtWork(PathBuf);

impl AtWork {
    pub fn new(home: &Path, group: u32) -> Self {
        let at = home.join("running").join(group.to_string());
        let _ = fs::create_dir_all(home.join("running"));
        let _ = fs::write(&at, format!("{} {}", std::process::id(), now_ms()));
        Self(at)
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Ends the commands of a server that isn't there any more, and takes its temporary folders away.
pub fn end_leftovers(home: &Path) {
    let temp = std::env::temp_dir();
    std::thread::spawn(move || crate::runtime::sweep_temp(&temp));
    let notes = fs::read_dir(home.join("running"));
    for note in notes.into_iter().flatten().flatten() {
        let group = note.file_name().to_string_lossy().parse().ok();
        let text = fs::read_to_string(note.path()).unwrap_or_default();
        let (owner, since) = text.split_once(' ').unwrap_or_default();
        // `cheaphand -p` has no server, and its commands are its own. Another process may have the
        // number of one that is gone, but none that was there when the command began.
        let owner = owner.parse().ok().and_then(Pid::from_raw).and_then(age);
        let began = |age: Duration| now_ms().saturating_sub(age.as_millis() as u64);
        if owner.is_some_and(|a| began(a) < since.parse().unwrap_or(u64::MAX).saturating_add(ABOUT))
        {
            continue;
        }
        if let (Some(group), Ok(since)) = (group.and_then(Pid::from_raw), since.parse::<u64>())
            && let Some(age) = age(group)
            // Another process may have its number by now.
            && now_ms().saturating_sub(age.as_millis() as u64).abs_diff(since) < ABOUT
        {
            let _ = kill_process_group(group, Signal::KILL);
        }
        let _ = fs::remove_file(note.path());
    }
}

/// How long a process runs already. One that ended has no age, though nobody asked how it did.
#[cfg(target_os = "linux")]
fn age(pid: Pid) -> Option<Duration> {
    let stat = fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero())).ok()?;
    // Its name is in brackets and may hold anything.
    let (_, fields) = stat.rsplit_once(')')?;
    if fields.trim_start().starts_with('Z') {
        return None;
    }
    let ticks: f64 = fields.split_whitespace().nth(19)?.parse().ok()?;
    let up = fs::read_to_string("/proc/uptime").ok()?;
    let up: f64 = up.split_whitespace().next()?.parse().ok()?;
    // Linux tells it in hundredths of a second, whatever its clock runs at.
    Some(Duration::from_secs_f64((up - ticks / 100.0).max(0.0)))
}

#[cfg(not(target_os = "linux"))]
fn age(pid: Pid) -> Option<Duration> {
    let mut ps = std::process::Command::new("ps");
    ps.args([
        "-o",
        "stat=,etime=",
        "-p",
        &pid.as_raw_nonzero().to_string(),
    ]);
    let told = ps.output().ok().filter(|o| o.status.success())?;
    age_of(&String::from_utf8_lossy(&told.stdout))
}

/// Reads what `ps` says: a state, and an age as `[[days-]hours:]minutes:seconds`.
#[cfg(any(test, not(target_os = "linux")))]
fn age_of(told: &str) -> Option<Duration> {
    let (state, age) = told.trim().split_once(' ')?;
    if state.starts_with('Z') {
        return None;
    }
    let (days, rest) = age.trim().split_once('-').unwrap_or(("0", age.trim()));
    let days = days.parse::<u64>().ok()?;
    let secs = rest
        .split(':')
        .try_fold(0, |all, n| n.parse::<u64>().ok().map(|n| all * 60 + n))?;
    Some(Duration::from_secs(days * 86_400 + secs))
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::CommandExt;

    use super::*;

    #[test]
    fn what_a_killed_server_left_running_is_ended_and_nothing_else() {
        let t = tempfile::tempdir().unwrap();
        let start = || {
            let mut c = std::process::Command::new("sleep");
            c.arg("60").process_group(0).spawn().unwrap()
        };
        let (mut left, mut other, mut done) = (start(), start(), start());
        std::mem::forget(AtWork::new(t.path(), left.id()));
        end_leftovers(t.path());
        assert!(left.try_wait().unwrap().is_none(), "its owner is there");
        let note = t.path().join("running").join(left.id().to_string());
        // Its owner ended, though nobody asked how.
        let mut owner = std::process::Command::new("true").spawn().unwrap();
        while age(Pid::from_child(&owner)).is_some() {
            std::thread::yield_now();
        }
        fs::write(&note, format!("{} {}", owner.id(), now_ms())).unwrap();
        drop(AtWork::new(t.path(), done.id()));
        // One with the number of a command from long ago.
        let old = t.path().join("running").join(other.id().to_string());
        fs::write(&old, format!("{} 1000", i32::MAX)).unwrap();
        fs::write(t.path().join("running/x"), "").unwrap();
        end_leftovers(t.path());
        assert!(!left.wait().unwrap().success());
        owner.wait().unwrap();
        for c in [&mut other, &mut done] {
            assert!(c.try_wait().unwrap().is_none());
            c.kill().unwrap();
            c.wait().unwrap();
        }
        assert_eq!(fs::read_dir(t.path().join("running")).unwrap().count(), 0);
    }

    #[test]
    fn the_temporary_folder_of_a_killed_server_goes_and_no_other() {
        let t = tempfile::tempdir().unwrap();
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let make = |name: &str, at| {
            let at_ = t.path().join(name);
            fs::create_dir(&at_).unwrap();
            let f = fs::File::open(&at_).unwrap();
            f.set_modified(at).unwrap();
            f
        };
        let used = make("cheaphand-rt-used", long_ago);
        used.try_lock().unwrap();
        make("cheaphand-rt-left", long_ago);
        make("cheaphand-rt-new", std::time::SystemTime::now());
        make("cheaphand-output", long_ago);
        crate::runtime::sweep_temp(t.path());
        let mut names: Vec<_> = { fs::read_dir(t.path()).unwrap().flatten() }
            .map(|e| e.file_name())
            .collect();
        names.sort();
        let kept = ["cheaphand-output", "cheaphand-rt-new", "cheaphand-rt-used"];
        assert_eq!(names, kept);
    }

    #[test]
    fn the_age_of_a_process_is_read() {
        for (told, secs) in [
            ("Ss 00:05\n", 5),
            ("S  01:02:03", 3723),
            ("R+ 2-00:00:01", 172_801),
        ] {
            assert_eq!(age_of(told), Some(Duration::from_secs(secs)));
        }
        assert_eq!((age_of(""), age_of("Z 00:05")), (None, None));
    }
}
