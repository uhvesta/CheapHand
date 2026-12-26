//! What processes take, beside what they may take.

#![allow(dead_code, reason = "each test uses a part of it")]

use std::collections::HashMap;
use std::fmt::Write;
use std::process::Command;
use std::time::Duration;

/// How many times the limit a build that isn't optimized may take.
pub const SLOWER: u32 = if cfg!(debug_assertions) { 6 } else { 1 };
/// How much more memory it may take, in MB: its code is several times as large.
const LARGER: u64 = if cfg!(debug_assertions) { 15 } else { 0 };

#[derive(Default)]
pub struct Report {
    pub text: String,
    pub broken: usize,
}

impl Report {
    pub fn note(&mut self, name: &str, is: String, most: String, fits: bool) {
        self.broken += usize::from(!fits);
        let mark = if fits { "" } else { "   TOO MUCH" };
        let _ = writeln!(self.text, "{name:<46} {is:>10}   at most {most}{mark}");
    }

    pub fn time(&mut self, name: &str, is: Duration, most: Duration) {
        let most = most * SLOWER;
        self.note(name, format!("{is:.1?}"), format!("{most:?}"), is <= most);
    }

    pub fn size(&mut self, name: &str, kb: u64, most: u64) {
        let most = most + LARGER;
        let is = format!("{:.1} MB", kb as f64 / 1024.);
        self.note(name, is, format!("{most} MB"), kb <= most * 1024);
    }
}

pub fn ps(pid: u32, what: &str) -> String {
    let pid = pid.to_string();
    let o = Command::new("ps").args(["-o", what, "-p", &pid]).output();
    String::from_utf8_lossy(&o.unwrap().stdout)
        .trim()
        .to_owned()
}

/// The memory of a process in kilobytes.
#[cfg(not(target_os = "macos"))]
pub fn memory(pid: u32) -> u64 {
    ps(pid, "rss=").parse().unwrap()
}

/// What Activity Monitor calls its memory. `ps` also counts what the process has given back and
/// macOS hasn't needed yet, and the system's libraries, which every process shares.
#[cfg(target_os = "macos")]
pub fn memory(pid: u32) -> u64 {
    footprint(pid).unwrap_or_else(|| panic!("no word on the memory of {pid}"))
}

/// `None` where the process has ended.
#[cfg(target_os = "macos")]
fn footprint(pid: u32) -> Option<u64> {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    // The first form of it, `rusage_info_v0`: an id of 16 bytes and ten numbers, of which the
    // eighth is what the process takes.
    let mut info = [0; 12];
    // SAFETY: the buffer is as large as that form.
    let failed = unsafe { proc_pid_rusage(pid.try_into().unwrap(), 0, info.as_mut_ptr()) };
    (failed == 0).then(|| info[9] / 1024)
}

/// How long the process has kept a processor busy so far, or nothing where it has ended.
pub fn busy(pid: u32) -> Duration {
    if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let rest = s.rsplit(')').next().unwrap();
        let of = |i: usize| rest.split_whitespace().nth(i).unwrap().parse::<u64>();
        return Duration::from_millis((of(11).unwrap() + of(12).unwrap()) * 10);
    }
    // On a Mac `ps` counts hundredths: minutes, seconds.
    let t = ps(pid, "time=");
    let parts = t.split(':').map(|p| p.parse::<f64>().unwrap_or(0.));
    Duration::from_secs_f64(parts.fold(0., |all, p| all * 60. + p))
}

/// What a process has for itself, in kilobytes, without the pages of its program that others like it
/// share.
#[cfg(not(target_os = "macos"))]
pub fn own(pid: u32) -> u64 {
    let all = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap_or_default();
    let of = |k: &str| all.lines().find_map(|l| l.strip_prefix(k));
    let kb = of("Anonymous:").and_then(|l| l.split_whitespace().next());
    kb.and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// What a process has for itself, in kilobytes, or 0 where it has ended.
#[cfg(target_os = "macos")]
pub fn own(pid: u32) -> u64 {
    footprint(pid).unwrap_or(0)
}

/// The processes whose program is called this and that the one with this id has started, or one that
/// it started.
pub fn below(pid: u32, name: &str) -> Vec<u32> {
    let o = Command::new("ps")
        .args(["-axo", "pid=,ppid=,comm="])
        .output();
    let text = String::from_utf8_lossy(&o.unwrap().stdout).into_owned();
    let mut of: HashMap<u32, Vec<(u32, bool)>> = HashMap::new();
    for l in text.lines() {
        let mut w = l.split_whitespace();
        let mut id = || w.next()?.parse::<u32>().ok();
        let (Some(p), Some(parent)) = (id(), id()) else {
            continue;
        };
        // Linux tells 15 letters of it, and a Mac the whole path.
        let is = w.any(|w| w.rsplit('/').next().unwrap_or(w).starts_with(name));
        of.entry(parent).or_default().push((p, is));
    }
    let (mut all, mut next) = (Vec::new(), vec![pid]);
    while let Some(p) = next.pop() {
        for (child, is) in of.remove(&p).unwrap_or_default() {
            next.push(child);
            all.extend(is.then_some(child));
        }
    }
    all
}

/// Ends processes as nothing else does, in the middle of what they do.
pub fn kill(pids: &[u32]) {
    let ids = pids.iter().map(u32::to_string);
    let _ = Command::new("kill").arg("-9").args(ids).status();
}
