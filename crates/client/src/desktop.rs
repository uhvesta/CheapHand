//! The way to cheaphand's desktop app from another window. The app listens at a socket in the folder
//! of cheaphand, and takes one thing there: which session to show. It has no word for sending a
//! message or for changing anything, so whoever finds the socket can do neither.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use serde::{Deserialize, Serialize};

const ID: &str = "dev.cheaphand.desktop";
const PROGRAM: &str = "cheaphand-desktop";
/// How long an app that is there may take to answer, and one that was started until it listens.
const ANSWER: Duration = Duration::from_secs(3);
const START: Duration = Duration::from_secs(15);
/// How often a second window looks whether the first one still listens.
const AGAIN: Duration = Duration::from_secs(5);
/// Nothing that is asked for is longer.
const LONGEST: u64 = 16 << 10;

/// The session that the app is to show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowIt {
    pub session: String,
    /// The folder that it works in, where that is known.
    pub cwd: String,
    /// The machine that it is on, by the name it was given. Empty for this one.
    pub machine: String,
}

/// What the app answers.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Shows {
    ok: bool,
    /// Where the app is, on a Mac.
    app: String,
}

fn path(home: &Path) -> PathBuf {
    home.join("desktop.sock")
}

/// Asks the app that is open. An error says that none is.
fn ask(home: &Path, s: &ShowIt) -> io::Result<Shows> {
    let mut to = UnixStream::connect(path(home))?;
    to.set_read_timeout(Some(ANSWER))?;
    to.set_write_timeout(Some(ANSWER))?;
    to.write_all(format!("{}\n", serde_json::json!({ "show": s })).as_bytes())?;
    let mut line = String::new();
    BufReader::new(to).read_line(&mut line)?;
    let says: Shows = serde_json::from_str(&line)?;
    if says.ok {
        Ok(says)
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

/// Why there is no desktop here that a window could open on, if there is none.
fn no_desktop() -> Option<&'static str> {
    let has = |k: &str| env::var_os(k).is_some_and(|v| !v.is_empty());
    if has("SSH_CONNECTION") || has("SSH_TTY") {
        return Some(
            "You are on this computer over ssh, so its desktop app can't come up where you are. In the app on your own computer, /machine adds this one.",
        );
    }
    let shows = cfg!(target_os = "macos") || has("DISPLAY") || has("WAYLAND_DISPLAY");
    (!shows).then_some("There is no desktop here that the app could open on.")
}

fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// The program, beside this one or on the `PATH`.
fn program() -> Option<PathBuf> {
    let own = env::current_exe().and_then(fs::canonicalize).ok();
    let beside = own.map(|p| p.with_file_name(PROGRAM));
    let dirs = env::var_os("PATH").unwrap_or_default();
    let all = env::split_paths(&dirs).map(|d| d.join(PROGRAM));
    beside.into_iter().chain(all).find(|p| p.is_file())
}

/// Starts the app with that session. It gets its place on the screen by itself.
fn launch(s: &ShowIt) -> bool {
    let mut args = Vec::new();
    if s.machine.is_empty() {
        args.extend(["--session", s.session.as_str()]);
        if Path::new(&s.cwd).is_dir() {
            args.push(&s.cwd);
        }
    }
    if cfg!(target_os = "macos") {
        let mut open = quiet("open");
        open.args(["-b", ID]);
        if let Some(home) = env::var_os("CHEAPHAND_HOME") {
            let mut var = std::ffi::OsString::from("CHEAPHAND_HOME=");
            var.push(home);
            open.arg("--env").arg(var);
        }
        if open
            .arg("--args")
            .args(&args)
            .status()
            .is_ok_and(|s| s.success())
        {
            return true;
        }
    }
    let Some(program) = program() else {
        return false;
    };
    // What ends the terminal doesn't end the app.
    let Ok(mut child) = quiet(program).args(&args).process_group(0).spawn() else {
        return false;
    };
    thread::spawn(move || child.wait());
    true
}

/// Shows a session in the desktop app of the folder `home`, which is started where it isn't open.
/// This may take some seconds. An error says why it can't be and what to do.
pub fn show_in_desktop(home: &Path, s: &ShowIt) -> Result<(), String> {
    if let Some(why) = no_desktop() {
        return Err(why.to_owned());
    }
    let mut says = ask(home, s);
    if says.is_err() {
        if !launch(s) {
            return Err(format!(
                "The desktop app isn't on this computer. {} /app copilot opens the GitHub Copilot app.",
                if cfg!(target_os = "macos") {
                    "Get it with: brew install --cask uhvesta/tap/cheaphand-desktop."
                } else {
                    "It is at https://github.com/uhvesta/CheapHand/releases."
                }
            ));
        }
        let from = Instant::now();
        while says.is_err() && from.elapsed() < START {
            thread::sleep(Duration::from_millis(100));
            says = ask(home, s);
        }
    }
    let Ok(says) = says else {
        return Err(
            "The desktop app doesn't answer. If one from before an update is still open, quit it and use /app again.".to_owned(),
        );
    };
    // A program on a Mac can't always come to the front by itself.
    if cfg!(target_os = "macos") && !says.app.is_empty() {
        let _ = quiet("open").arg("-a").arg(&says.app).status();
    }
    Ok(())
}

/// The bundle that this program is in, on a Mac.
fn bundle() -> String {
    let own = env::current_exe().and_then(fs::canonicalize).ok();
    let is = |p: &&Path| p.extension().is_some_and(|e| e == "app");
    let own = own.as_deref().and_then(|p| p.ancestors().find(is));
    own.map(|p| p.display().to_string()).unwrap_or_default()
}

/// Listens for the sessions that other windows want to have shown, for as long as the app runs. Of
/// several apps on one folder the first one does, and the next once that is gone.
pub fn listen(home: &Path, show: impl Fn(ShowIt) + Send + 'static) {
    let at = path(home);
    thread::spawn(move || {
        loop {
            if UnixStream::connect(&at).is_ok() {
                thread::sleep(AGAIN);
                continue;
            }
            // It is left there by one that is gone.
            let _ = fs::remove_file(&at);
            let Ok(all) = UnixListener::bind(&at) else {
                return;
            };
            let _ = fs::set_permissions(&at, fs::Permissions::from_mode(0o600));
            for one in all.incoming() {
                // One that says nothing keeps nobody waiting for long.
                let _ = one.and_then(|s| answer(s, &show));
            }
        }
    });
}

fn answer(mut from: UnixStream, show: &impl Fn(ShowIt)) -> io::Result<()> {
    #[derive(Deserialize)]
    struct Asked {
        show: ShowIt,
    }
    from.set_read_timeout(Some(ANSWER))?;
    from.set_write_timeout(Some(ANSWER))?;
    let mut line = String::new();
    BufReader::new(from.try_clone()?.take(LONGEST)).read_line(&mut line)?;
    let asked = serde_json::from_str::<Asked>(&line).ok().map(|a| a.show);
    let asked = asked.filter(|s| !s.session.is_empty());
    let says = Shows {
        ok: asked.is_some(),
        app: bundle(),
    };
    if let Some(s) = asked {
        show(s);
    }
    from.write_all(format!("{}\n", serde_json::json!(says)).as_bytes())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn an_open_app_is_asked_to_show_a_session_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let s = ShowIt {
            session: "ab-1".into(),
            cwd: "/w".into(),
            machine: String::new(),
        };
        assert!(ask(dir.path(), &s).is_err(), "none is open");
        // One that was killed left this.
        drop(UnixListener::bind(path(dir.path())).unwrap());
        let (tell, told) = mpsc::channel();
        listen(dir.path(), move |s| tell.send(s).unwrap());
        let from = Instant::now();
        while ask(dir.path(), &s).is_err() {
            assert!(from.elapsed() < START);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(told.recv().unwrap(), s);
        let mode = fs::metadata(path(dir.path())).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // A line that asks for something else is turned down, and the app goes on listening.
        for line in ["{\"prompt\":\"rm\"}", "{\"show\":{}}", "nonsense"] {
            let mut to = UnixStream::connect(path(dir.path())).unwrap();
            to.write_all(format!("{line}\n").as_bytes()).unwrap();
            let mut says = String::new();
            to.read_to_string(&mut says).unwrap();
            assert!(says.contains("\"ok\":false"), "{says}");
        }
        assert!(told.try_recv().is_err());
        assert!(ask(dir.path(), &s).is_ok());
    }
}
