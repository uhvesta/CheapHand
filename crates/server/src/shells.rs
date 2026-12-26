//! The user's own shells, each on a terminal of its own. No session and no model knows of them.
//! One lives until it ends by itself, is closed, or nobody has it open any more, like a window of
//! a terminal program.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc as line};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_core::{Env, name_program};
use cheaphand_protocol::{Event, RpcError, ShellInfo, event_line};
use rustix::fs::{Mode, OFlags};
use rustix::process::{Pid, Signal, ioctl_tiocsctty, kill_process_group, setsid};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcgetpgrp, tcsetwinsize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::folder::folder_of;
use crate::hub::{Hub, Note};

/// How much of what a shell wrote is kept, for one that opens it again.
const KEPT: usize = 1 << 20;
/// A program that writes faster than those who look on can take it waits when this much is on its
/// way, as it does in any terminal.
const AHEAD: u64 = 3 << 18;
/// But not longer than this for somebody who takes nothing at all.
const PATIENCE: Duration = Duration::from_secs(2);
/// How much is sent to a client before it says that it has it, and how much at once.
const ON_ITS_WAY: u64 = 1 << 19;
const PIECE: usize = 48 << 10;
/// Shells at once.
const MOST: usize = 64;

#[derive(Default)]
struct Written {
    /// The last of it.
    bytes: VecDeque<u8>,
    /// How much it ever was.
    end: u64,
    /// How much all have who keep up.
    taken: u64,
    /// The hub knows that there is more.
    told: bool,
    over: bool,
}

impl Written {
    fn begin(&self) -> u64 {
        self.end - self.bytes.len() as u64
    }

    fn add(&mut self, b: &[u8]) {
        self.bytes.extend(b);
        self.end += b.len() as u64;
        if self.bytes.len() > KEPT {
            // From the beginning of a line, so that nothing is cut in the middle.
            let from = self.bytes.len() - KEPT;
            let line = self.bytes.iter().skip(from).take(4096);
            let line = line.take_while(|b| **b != b'\n').count();
            self.bytes.drain(..(from + line + 1).min(self.bytes.len()));
        }
    }
}

#[derive(Default)]
struct Shared {
    written: Mutex<Written>,
    room: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Written> {
        self.written.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Somebody who has it open.
struct Watcher {
    peer: u64,
    /// How far they were sent it, and how far they have it.
    sent: u64,
    got: u64,
    anew: bool,
}

struct Shell {
    id: String,
    session: String,
    cwd: String,
    master: Arc<OwnedFd>,
    pid: Option<Pid>,
    child: Option<Child>,
    input: line::Sender<Vec<u8>>,
    shared: Arc<Shared>,
    watchers: Vec<Watcher>,
}

#[derive(Default)]
pub(crate) struct Shells {
    list: Vec<Shell>,
    count: u64,
}

fn size(p: &Value) -> Winsize {
    let n = |key: &str, usual: u64, most: u64| {
        let n = p[key].as_u64().unwrap_or(usual).clamp(1, most);
        u16::try_from(n).unwrap_or(1)
    };
    Winsize {
        ws_col: n("cols", 80, 1000),
        ws_row: n("rows", 24, 500),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// Starts the user's shell in `cwd` on a terminal of its own.
fn spawn(cwd: &Path, env: &Env, size: Winsize) -> io::Result<(OwnedFd, Child)> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    // Nothing that is started here may hold it.
    rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let name = std::str::from_utf8(name.to_bytes()).map_err(io::Error::other)?;
    // It is the shell's to control. A server that has no terminal itself would get this one by
    // opening it, and end with it.
    let how = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
    let end = File::from(rustix::fs::open(name, how, Mode::empty())?);
    tcsetwinsize(&end, size)?;
    let shell = env.get("SHELL").filter(|s| !s.is_empty());
    let shell = shell.map_or("/bin/sh", String::as_str);
    let mut c = Command::new(shell);
    if cfg!(target_os = "macos") {
        // Terminals there begin with a shell that signs in, and people's settings count on it.
        let name = shell.rsplit('/').next().unwrap_or(shell);
        let mut login = OsString::from("-");
        login.push(name);
        c.arg0(login);
    }
    c.env_clear()
        .envs(env)
        .env_remove("NO_COLOR")
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("TERM_PROGRAM", "cheaphand")
        .env("PWD", cwd)
        .current_dir(cwd)
        .stdin(Stdio::from(end.try_clone()?))
        .stdout(Stdio::from(end.try_clone()?))
        .stderr(Stdio::from(end));
    // A terminal says that it takes more than ASCII, which nobody else may have.
    let said = |k: &&str| env.get(*k).is_some_and(|v| !v.is_empty());
    if !["LC_ALL", "LC_CTYPE", "LANG"].iter().any(said) {
        let mac = cfg!(target_os = "macos");
        c.env("LANG", if mac { "en_US.UTF-8" } else { "C.UTF-8" });
    }
    // SAFETY: only two system calls are made between the fork and the program's start.
    unsafe {
        c.pre_exec(|| {
            setsid()?;
            ioctl_tiocsctty(rustix::stdio::stdin())?;
            Ok(())
        });
    }
    Ok((master, c.spawn()?))
}

/// Takes in what the shell writes, until it is over.
fn read(master: &OwnedFd, id: String, to: &Shared, hub: &mpsc::UnboundedSender<Note>) {
    let mut buf = vec![0; 64 << 10];
    let tell = |w: &mut Written| {
        if !std::mem::replace(&mut w.told, true) {
            let _ = hub.send(Note::Shell { id: id.clone() });
        }
    };
    loop {
        let n = match rustix::io::read(master, &mut buf) {
            Err(rustix::io::Errno::INTR) => continue,
            // Linux says that it is over with an error.
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut w = to.lock();
        while w.end - w.taken.min(w.end) > AHEAD {
            let before = w.taken;
            let (now, late) = to
                .room
                .wait_timeout(w, PATIENCE)
                .unwrap_or_else(PoisonError::into_inner);
            w = now;
            if late.timed_out() && w.taken == before {
                w.taken = w.end;
            }
        }
        w.add(&buf[..n]);
        tell(&mut w);
    }
    let mut w = to.lock();
    w.over = true;
    w.told = false;
    tell(&mut w);
}

impl Shell {
    /// The program in front, if it isn't the shell itself.
    fn runs(&self) -> String {
        let front = tcgetpgrp(&*self.master).ok();
        let Some(front) = front.filter(|f| Some(*f) != self.pid) else {
            return String::new();
        };
        let front = front.as_raw_nonzero().get();
        let name = Command::new("ps")
            .args(["-o", "comm=", "-p", &front.to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let name = name.rsplit('/').next().unwrap_or_default().to_owned();
        if name.is_empty() {
            "a command".to_owned()
        } else {
            name
        }
    }

    fn info(&self) -> ShellInfo {
        ShellInfo {
            id: self.id.clone(),
            session: self.session.clone(),
            cwd: self.cwd.clone(),
            runs: self.runs(),
        }
    }

    /// Lets the program go on as far as those are who look on.
    fn make_room(&self) {
        let mut w = self.shared.lock();
        let got = self.watchers.iter().map(|w| w.got).min();
        w.taken = got.unwrap_or(w.end);
        drop(w);
        self.shared.room.notify_all();
    }

    fn watch(&mut self, peer: u64) {
        self.watchers.retain(|w| w.peer != peer);
        let from = self.shared.lock().begin();
        self.watchers.push(Watcher {
            peer,
            sent: from,
            got: from,
            anew: true,
        });
    }

    /// The next pieces for each who has it open.
    fn pieces(&mut self) -> Vec<(u64, Event)> {
        let mut out = Vec::new();
        let w = self.shared.lock();
        for to in &mut self.watchers {
            if to.sent < w.begin() {
                // They were away for too long. What is on its way comes first.
                if to.got < to.sent {
                    continue;
                }
                to.sent = w.begin();
                to.got = to.sent;
                to.anew = true;
            }
            while (to.sent < w.end || to.anew) && to.sent - to.got.min(to.sent) < ON_ITS_WAY {
                let from = usize::try_from(to.sent - w.begin()).unwrap_or(usize::MAX);
                let piece: Vec<u8> = w.bytes.iter().skip(from).take(PIECE).copied().collect();
                to.sent += piece.len() as u64;
                let e = Event::ShellOutput {
                    shell: self.id.clone(),
                    at: to.sent,
                    anew: std::mem::take(&mut to.anew),
                    data: BASE64_STANDARD.encode(&piece),
                };
                out.push((to.peer, e));
            }
        }
        out
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Those that it started go too, as when a window of a terminal program is closed.
        let front = tcgetpgrp(&*self.master).ok();
        for p in front.into_iter().chain(self.pid) {
            let _ = kill_process_group(p, Signal::HUP);
        }
        self.shared.lock().taken = u64::MAX;
        self.shared.room.notify_all();
        let (Some(mut child), pid) = (self.child.take(), self.pid) else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(50));
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
            }
            if let Some(p) = pid {
                let _ = kill_process_group(p, Signal::KILL);
            }
            let _ = child.wait();
        });
    }
}

impl Shells {
    /// Lets go of those that nobody has open. `there` says whether a client still is.
    pub fn sweep(&mut self, there: impl Fn(u64) -> bool) {
        for s in &mut self.list {
            let before = s.watchers.len();
            s.watchers.retain(|w| there(w.peer));
            if s.watchers.len() < before {
                s.make_room();
            }
        }
        self.list.retain(|s| !s.watchers.is_empty());
    }

    /// A client goes on under another number.
    pub fn moved(&mut self, old: u64, new: u64) {
        let all = self.list.iter_mut().flat_map(|s| &mut s.watchers);
        all.filter(|w| w.peer == old).for_each(|w| w.peer = new);
    }

    fn open(
        &mut self,
        session: String,
        cwd: &Path,
        env: &Env,
        size: Winsize,
        hub: mpsc::UnboundedSender<Note>,
    ) -> io::Result<&mut Shell> {
        let (master, child) = spawn(cwd, env, size)?;
        let master = Arc::new(master);
        self.count += 1;
        let id = format!("shell-{}-{}", std::process::id(), self.count);
        let shared = Arc::new(Shared::default());
        let (input, typed) = line::channel::<Vec<u8>>();
        // A program that doesn't read what is typed holds up nobody but itself.
        let to = master.clone();
        std::thread::spawn(move || {
            let mut to = &File::from(match to.try_clone() {
                Ok(fd) => fd,
                Err(_) => return,
            });
            while let Ok(bytes) = typed.recv() {
                if to.write_all(&bytes).is_err() {
                    return;
                }
            }
        });
        let (from, all, name) = (master.clone(), shared.clone(), id.clone());
        std::thread::spawn(move || read(&from, name, &all, &hub));
        self.list.push(Shell {
            id,
            session,
            cwd: cwd.display().to_string(),
            master,
            pid: i32::try_from(child.id()).ok().and_then(Pid::from_raw),
            child: Some(child),
            input,
            shared,
            watchers: Vec::new(),
        });
        let last = self.list.len() - 1;
        Ok(&mut self.list[last])
    }
}

impl Hub {
    /// What a client asks of a shell.
    pub(crate) fn in_shell(
        &mut self,
        peer: u64,
        id: &Value,
        name: &str,
        p: &Value,
    ) -> Result<(), RpcError> {
        let text = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let answer = match name {
            "open" => {
                if self.shells.list.len() >= MOST {
                    let why = format!("{MOST} terminals are open already.");
                    return Err(RpcError::failed(why));
                }
                let session = text("session");
                let live = self.live.get(&session);
                let cwd = match (p["cwd"].as_str(), live) {
                    (Some(cwd), _) => folder_of(cwd)?,
                    (None, Some(l)) => folder_of(&l.cwd)?,
                    _ => return Err(RpcError::bad("\"cwd\" is missing.")),
                };
                let mut env = live.map_or_else(|| self.env.clone(), |l| l.env.clone());
                // The window says to run it here, and brings one that is in no folder of the PATH.
                name_program(&self.s.home, &mut env);
                let s = self
                    .shells
                    .open(session, &cwd, &env, size(p), self.notes.clone());
                let s = s.map_err(|e| RpcError::failed(format!("No terminal: {e}.")))?;
                s.watch(peer);
                json_of(s.info())
            }
            "list" => {
                let of = text("session");
                let fits = |s: &&Shell| of.is_empty() || s.session == of;
                let all = self.shells.list.iter().filter(fits).map(Shell::info);
                json!({"shells": all.collect::<Vec<_>>()})
            }
            _ => {
                let shell = text("shell");
                let at = self.shells.list.iter().position(|s| s.id == shell);
                let at = at.ok_or_else(|| RpcError::failed("That terminal is closed."))?;
                let s = &mut self.shells.list[at];
                match name {
                    "watch" => s.watch(peer),
                    "got" => {
                        let got = p["at"].as_u64().unwrap_or_default();
                        for w in s.watchers.iter_mut().filter(|w| w.peer == peer) {
                            w.got = got.min(w.sent);
                        }
                        s.make_room();
                    }
                    "write" => {
                        let bytes = BASE64_STANDARD.decode(text("data"));
                        let bytes = bytes.map_err(|e| {
                            RpcError::bad(format!("\"data\" has to be Base64: {e}."))
                        })?;
                        let _ = s.input.send(bytes);
                    }
                    "size" => {
                        let _ = tcsetwinsize(&*s.master, size(p));
                    }
                    "close" => drop(self.shells.list.remove(at)),
                    _ => {
                        return Err(RpcError {
                            code: RpcError::NO_METHOD,
                            message: format!("There is no method shell.{name}."),
                        });
                    }
                }
                self.shell_wrote(&shell);
                json!({})
            }
        };
        self.reply(peer, id, Ok(answer));
        Ok(())
    }

    /// Passes on what there is of a shell.
    pub(crate) fn shell_wrote(&mut self, id: &str) {
        let Some(at) = self.shells.list.iter().position(|s| s.id == id) else {
            return;
        };
        let s = &mut self.shells.list[at];
        s.shared.lock().told = false;
        let pieces = s.pieces();
        let w = s.shared.lock();
        let sent = s.watchers.iter().all(|to| to.sent == w.end);
        let over = w.over && sent;
        drop(w);
        let session = s.session.clone();
        let mut out: Vec<_> = pieces;
        if over {
            let ended = |w: &Watcher| {
                let shell = id.to_owned();
                (w.peer, Event::ShellEnded { shell })
            };
            out.extend(s.watchers.iter().map(ended));
            self.shells.list.remove(at);
        }
        for (peer, e) in out {
            self.send(peer, event_line(&session, &e.into()));
        }
    }
}

fn json_of(i: ShellInfo) -> Value {
    serde_json::to_value(i).unwrap_or_default()
}
