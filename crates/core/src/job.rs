//! Running commands. Each writes to a file of its own, not a pipe: a process it leaves behind can
//! keep writing without holding up the turn, and output too long for the model stays whole.

use std::fs::{self, File};
use std::io::{self, Seek, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

use crate::config::Env;
use crate::core::JobDone;
use crate::leftover::AtWork;
use crate::sandbox::Sandbox;
use crate::store::{is_full, no_way_in};

/// Most a command may write before it is ended, so that a runaway one doesn't fill the disk.
const MOST_LOG: u64 = 1_073_741_824;
/// And how much of that stays then.
const KEPT_LOG: u64 = 16_777_216;
/// When output comes faster than it can be shown, the user sees its latest part.
const MOST_NEWS: u64 = 65_536;
/// How often its output is looked at.
const LOOK: Duration = Duration::from_millis(100);
/// How much of a background command's output the model is told at its end.
const LAST_WORDS: usize = 2000;

pub(crate) struct Job {
    pub command: String,
    /// What it finds on its standard input, and more variables.
    pub input: String,
    pub vars: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub env: Env,
    pub log: PathBuf,
    /// Cheaphand's folder.
    pub home: PathBuf,
    /// Seconds it may take, 0 for no limit.
    pub timeout: u64,
    /// Most bytes of its output to hand on.
    pub limit: usize,
    pub sandbox: Option<Sandbox>,
    /// It runs in the background from the start.
    pub background: bool,
}

#[derive(Debug)]
pub(crate) enum Control {
    /// End it; the text says why.
    Kill(&'static str),
    /// Let it go on in the background.
    Detach,
}

#[derive(Debug)]
pub(crate) enum News {
    Output(String),
    /// It goes on in the background; this is what it wrote so far.
    Detached(String),
    Done(JobDone),
}

/// A child that takes everything it started with it.
struct Group(Child);

impl Group {
    fn kill(&self) {
        if let Some(pid) = self.0.id().and_then(|p| Pid::from_raw(p as i32)) {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The input as a file without a name, so that a command that doesn't read it holds up nothing.
fn given(input: &str, log: &Path) -> io::Result<Stdio> {
    if input.is_empty() {
        return Ok(Stdio::null());
    }
    let path = log.with_extension("in");
    let mut f = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    fs::remove_file(&path)?;
    f.write_all(input.as_bytes())?;
    f.rewind()?;
    Ok(f.into())
}

fn spawn(job: &Job, out: &File) -> io::Result<Group> {
    let mut cmd = match &job.sandbox {
        Some(s) => s.wrap(&job.command),
        None => {
            let mut c = Command::new("bash");
            c.args(["-c", &job.command]);
            c
        }
    };
    cmd.current_dir(&job.cwd).env_clear().envs(&job.env);
    cmd.envs([("CHEAPHAND", "1"), ("PAGER", "cat"), ("GIT_PAGER", "cat")]);
    cmd.envs(job.vars.iter().map(|(n, v)| (n, v)));
    cmd.stdin(given(&job.input, &job.log)?)
        .stdout(out.try_clone()?)
        .stderr(out.try_clone()?);
    Ok(Group(cmd.process_group(0).spawn()?))
}

/// Runs the command to its end, and tells what comes of it.
pub(crate) async fn run(
    job: Job,
    mut control: mpsc::UnboundedReceiver<Control>,
    tell: impl Fn(News),
) {
    let from = Instant::now();
    let failed = |status: String| JobDone {
        text: String::new(),
        status,
        ok: false,
        ms: 0,
        ..JobDone::default()
    };
    let started = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&job.log)
        .and_then(|f| {
            // The command and all that it leaves behind have the same file open, so it stays locked
            // as long as anybody may write to it. The sweep of old output goes by that.
            let _ = f.try_lock();
            spawn(&job, &f)
        });
    let mut group = match started {
        Ok(g) => g,
        Err(e) => {
            let why = match no_way_in(&job.cwd) {
                Some(why) => format!(
                    "the folder {} {why}, so nothing can run in it",
                    job.cwd.display()
                ),
                None => format!("bash can't be started: {e}"),
            };
            return tell(News::Done(failed(why)));
        }
    };
    let _at_work = group.0.id().map(|id| AtWork::new(&job.home, id));
    let deadline = from + Duration::from_secs(job.timeout.clamp(1, 365 * 86_400));
    let mut limited = job.timeout > 0 && !job.background;
    let mut background = job.background;
    let mut too_long = false;
    let mut reader = Reader {
        log: &job.log,
        shown: 0,
    };
    let mut look = interval(LOOK);
    look.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let end = loop {
        tokio::select! {
            biased;
            status = group.0.wait() => break status.map_or_else(|e| (format!("lost: {e}"), false), |s| ended(&s)),
            c = control.recv() => match c {
                Some(Control::Detach) if !background => {
                    (background, limited) = (true, false);
                    tell(News::Detached(read_output(&job.log, job.limit).0));
                }
                Some(Control::Detach) => {}
                Some(Control::Kill(why)) => {
                    group.kill();
                    break (why.to_owned(), false);
                }
                // The engine is gone.
                None => {
                    group.kill();
                    return;
                }
            },
            () = sleep_until(deadline), if limited => {
                group.kill();
                break (format!("killed after {}s, its time limit", job.timeout), false);
            }
            _ = look.tick() => {
                let Ok(size) = fs::metadata(&job.log).map(|m| m.len()) else { continue };
                if size > MOST_LOG {
                    group.kill();
                    too_long = true;
                    break ("killed, because it wrote more than 1 GB of output, of which the file keeps the first 16 MB".to_owned(), false);
                }
                if !background && let Some(text) = reader.news(size) {
                    tell(News::Output(text));
                }
            }
        }
    };
    let ms = from.elapsed().as_millis() as u64;
    if group.0.id().is_some() {
        let _ = group.0.wait().await;
    }
    // What it left running on purpose, detached with nohup, goes on; so nothing is killed here.
    std::mem::forget(group);
    let (status, ok) = end;
    let limit = if background { LAST_WORDS } else { job.limit };
    let (mut text, whole) = read_output(&job.log, limit);
    if job.log.parent().is_some_and(is_full) {
        text.push_str("\n[The disk is full, so some of the output is missing, and the command may have failed only because of that.]");
    }
    if whole && !background {
        let _ = fs::remove_file(&job.log);
    } else if too_long && let Ok(f) = File::options().write(true).open(&job.log) {
        let _ = f.set_len(KEPT_LOG);
    }
    tell(News::Done(JobDone {
        text,
        status,
        ok,
        ms,
        ..JobDone::default()
    }));
}

fn ended(s: &ExitStatus) -> (String, bool) {
    match (s.code(), s.signal()) {
        (Some(code), _) => (format!("exit {code}"), code == 0),
        (None, Some(n)) => (format!("killed by signal {n}"), false),
        (None, None) => ("ended".to_owned(), false),
    }
}

/// Output that the user hasn't seen yet.
struct Reader<'a> {
    log: &'a Path,
    shown: u64,
}

impl Reader<'_> {
    fn news(&mut self, size: u64) -> Option<String> {
        if size <= self.shown {
            return None;
        }
        let skipped = size - self.shown > MOST_NEWS;
        if skipped {
            self.shown = size - MOST_NEWS / 4;
        }
        let mut bytes = read_at(self.log, self.shown, MOST_NEWS as usize);
        bytes.truncate(whole_chars(&bytes));
        self.shown += bytes.len() as u64;
        let text = String::from_utf8_lossy(&bytes);
        if !skipped {
            return Some(text.into_owned()).filter(|t| !t.is_empty());
        }
        Some(format!("\n…\n{}", &text[text.find('\n').unwrap_or(0)..]))
    }
}

fn read_at(path: &Path, at: u64, most: usize) -> Vec<u8> {
    let mut buf = vec![0; most];
    let mut n = 0;
    if let Ok(f) = File::open(path) {
        while let Ok(k @ 1..) = f.read_at(&mut buf[n..], at + n as u64) {
            n += k;
        }
    }
    buf.truncate(n);
    buf
}

/// How much of `b` is whole characters: one may be cut off at its end.
fn whole_chars(b: &[u8]) -> usize {
    match std::str::from_utf8(b) {
        Ok(_) => b.len(),
        // Only a character that could still be completed is held back.
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => (1..=3.min(b.len()))
            .find(|n| b[b.len() - n] >= 0xC0)
            .filter(|n| {
                std::str::from_utf8(&b[b.len() - n..]).is_err_and(|e| e.error_len().is_none())
            })
            .map_or(b.len(), |n| b.len() - n),
    }
}

/// What a command wrote or a file holds, as text. Some providers refuse a request with a zero in it, and so all that
/// come after.
pub(crate) fn text_of(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "\u{FFFD}")
}

/// The output in `log`, and whether that is all of it. Too much keeps the start and, mostly, the
/// end, and names the file.
pub(crate) fn read_output(log: &Path, limit: usize) -> (String, bool) {
    let size = fs::metadata(log).map_or(0, |m| m.len());
    if size <= limit as u64 {
        return (text_of(&read_at(log, 0, limit)), true);
    }
    let head = limit / 3;
    let tail = limit - head;
    let mut first = read_at(log, 0, head);
    first.truncate(whole_chars(&first));
    let last = read_at(log, size - tail as u64, tail);
    // The first character may have lost its start.
    let from = last
        .iter()
        .take(3)
        .take_while(|b| (0x80..0xC0).contains(*b))
        .count();
    let (a, b) = (text_of(&first), text_of(&last[from..]));
    (
        format!(
            "{a}\n[... {} bytes left out; all of it is in {} ...]\n{b}",
            size - limit as u64,
            log.display()
        ),
        false,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn job(dir: &Path, command: &str) -> Job {
        Job {
            command: command.into(),
            input: String::new(),
            vars: Vec::new(),
            cwd: dir.into(),
            env: crate::config::own_env(),
            log: dir.join("log"),
            home: dir.into(),
            timeout: 20,
            limit: 1000,
            sandbox: None,
            background: false,
        }
    }

    async fn go(job: Job, control: Option<(Duration, Control)>) -> (String, JobDone) {
        let (tx, rx) = mpsc::unbounded_channel();
        let out = Mutex::new((String::new(), None));
        let sender = async {
            if let Some((after, c)) = control {
                tokio::time::sleep(after).await;
                tx.send(c).unwrap();
            }
        };
        let running = run(job, rx, |n| match n {
            News::Output(t) => out.lock().unwrap().0.push_str(&t),
            News::Detached(t) => out.lock().unwrap().0.push_str(&format!("<detached {t}>")),
            News::Done(d) => out.lock().unwrap().1 = Some(d),
        });
        tokio::join!(running, sender);
        let (text, done) = out.into_inner().unwrap();
        (text, done.unwrap())
    }

    #[tokio::test]
    async fn a_command_ends_with_its_output_and_status() {
        let t = tempfile::tempdir().unwrap();
        let (_, d) = go(
            job(
                t.path(),
                "echo out; echo err >&2; cat; echo $CHEAPHAND; exit 3",
            ),
            None,
        )
        .await;
        assert_eq!(
            (d.text.as_str(), d.status.as_str(), d.ok),
            ("out\nerr\n1\n", "exit 3", false)
        );
        assert!(!t.path().join("log").exists());
        let (_, d) = go(
            Job {
                cwd: t.path().join("gone"),
                ..job(t.path(), "true")
            },
            None,
        )
        .await;
        assert!(d.status.contains("is gone"));
    }

    #[tokio::test]
    async fn output_shows_while_it_comes() {
        let t = tempfile::tempdir().unwrap();
        let (news, d) = go(
            job(t.path(), "echo one; sleep 0.3; echo two; sleep 0.3"),
            None,
        )
        .await;
        assert_eq!(
            (news.as_str(), d.text.as_str()),
            ("one\ntwo\n", "one\ntwo\n")
        );
        let (_, d) = go(job(t.path(), "printf 'a\\0b\\377'"), None).await;
        assert_eq!(d.text, "a\u{FFFD}b\u{FFFD}");
    }

    #[tokio::test]
    async fn a_time_limit_and_a_stop_end_everything_it_started() {
        let t = tempfile::tempdir().unwrap();
        let hold = "sleep 30 & echo $! > pid; echo early; wait";
        let gone = |dir: &Path| {
            let pid = fs::read_to_string(dir.join("pid")).unwrap();
            // Killed, though perhaps not yet collected.
            fs::read_to_string(format!("/proc/{}/stat", pid.trim()))
                .map_or(true, |s| s.contains(") Z"))
        };
        let (_, d) = go(
            Job {
                timeout: 1,
                ..job(t.path(), hold)
            },
            None,
        )
        .await;
        assert_eq!(
            (d.text.as_str(), d.status.as_str()),
            ("early\n", "killed after 1s, its time limit")
        );
        let (_, e) = go(
            job(t.path(), hold),
            Some((
                Duration::from_millis(300),
                Control::Kill("stopped by the user"),
            )),
        )
        .await;
        assert_eq!(e.status, "stopped by the user");
        if cfg!(target_os = "linux") {
            let mut left = 50;
            while !gone(t.path()) && left > 0 {
                left -= 1;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(left > 0, "what it started still runs");
        }
    }

    #[tokio::test]
    async fn one_that_goes_on_in_the_background_has_no_limit() {
        let t = tempfile::tempdir().unwrap();
        let j = Job {
            timeout: 1,
            ..job(t.path(), "echo a; sleep 1.5; echo b")
        };
        let (news, d) = go(j, Some((Duration::from_millis(400), Control::Detach))).await;
        assert_eq!(
            (news.as_str(), d.text.as_str(), d.status.as_str()),
            ("a\n<detached a\n>", "a\nb\n", "exit 0")
        );
        assert!(t.path().join("log").exists());
    }

    /// It goes by when something was written, and a command can be quiet for weeks.
    #[tokio::test]
    async fn the_output_of_what_still_runs_is_not_swept() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("sessions/s");
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("output-1-1.txt");
        let age = |log: &Path| {
            let long_ago = std::time::SystemTime::now() - Duration::from_secs(90 * 86_400);
            let f = File::options().write(true).open(log).unwrap();
            f.set_modified(long_ago).unwrap();
        };
        // The command is over, and what it left behind has the file.
        let left = Job {
            log: log.clone(),
            background: true,
            ..job(t.path(), "echo a; sleep 30 & echo $! > pid")
        };
        go(left, None).await;
        age(&log);
        crate::store::sweep_output(t.path());
        assert!(log.exists());
        let pid = fs::read_to_string(t.path().join("pid")).unwrap();
        let pid = Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        rustix::process::kill_process(pid, Signal::KILL).unwrap();
        let mut tries = 0;
        while log.exists() && tries < 200 {
            tries += 1;
            tokio::time::sleep(Duration::from_millis(10)).await;
            crate::store::sweep_output(t.path());
        }
        assert!(!log.exists());
    }

    #[tokio::test]
    async fn output_without_end_is_ended_and_fills_no_disk() {
        let t = tempfile::tempdir().unwrap();
        // A file with a hole, which takes no room.
        let j = job(
            t.path(),
            "echo a; dd if=/dev/zero bs=1 count=1 seek=1100000000 2>/dev/null; sleep 30",
        );
        let (_, d) = go(j, None).await;
        assert!(d.status.contains("the first 16 MB"), "{}", d.status);
        assert!(d.text.starts_with("a\n"));
        assert_eq!(fs::metadata(t.path().join("log")).unwrap().len(), KEPT_LOG);
        assert_eq!(fs::read_dir(t.path().join("running")).unwrap().count(), 0);
    }

    #[test]
    fn long_output_keeps_its_start_and_end() {
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join("log");
        fs::write(&log, "é".repeat(1000)).unwrap();
        let (text, whole) = read_output(&log, 100);
        assert!(
            !whole && text.starts_with("éé") && text.ends_with("éé") && !text.contains('\u{FFFD}')
        );
        assert!(text.contains("[... 1900 bytes left out; all of it is in "));
    }

    #[test]
    fn characters_arent_cut_in_two() {
        for (b, n) in [
            (&b"abc"[..], 3),
            (b"ab\xe2\x82", 2),
            (b"ab\xe2\x82\xac", 5),
            (b"\xff\x80\x80\x80\x80", 5),
            (b"\xffa\xc3", 2),
        ] {
            assert_eq!(whole_chars(b), n, "{b:?}");
        }
    }
}
