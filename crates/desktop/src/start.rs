//! What the program begins with: where it was started, the `cheaphand` program that is the server,
//! and the place of the window the last time.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use cheaphand_client::{copies, fitting};
use serde_json::{Value, json};

pub type Env = HashMap<String, String>;

/// How long the shell may take to tell its environment.
const SHELL: Duration = Duration::from_secs(4);
/// What stands around the environment in all that a shell may say when it starts.
const MARK: &str = "=cheaphand=";

/// What the command line asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Asked {
    /// The folder of the first session, or empty.
    pub cwd: String,
    /// Another machine, as `--host` of `cheaphand` takes it.
    pub host: String,
    /// The session to begin with, in place of a new one.
    pub session: String,
    pub version: bool,
}

pub fn read_args(args: impl IntoIterator<Item = String>) -> Result<Asked, String> {
    let mut a = Asked::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => a.version = true,
            "--host" => a.host = args.next().ok_or("--host needs a machine")?,
            "--session" => a.session = args.next().ok_or("--session needs its ID")?,
            // The Finder gives a number to what it starts.
            a if a.starts_with("-psn_") => {}
            o if o.starts_with('-') => return Err(format!("There is no option {o}")),
            _ if a.cwd.is_empty() => a.cwd = arg,
            _ => return Err("One folder at most".to_owned()),
        }
    }
    Ok(a)
}

fn own_env() -> Env {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// The environment that commands are to run in. A program that the desktop started has none of what
/// the user's shell sets up, such as the PATH, so the shell is asked.
pub fn environment() -> Env {
    let env = own_env();
    if io::stdin().is_terminal() || env.contains_key("TERM") {
        return env;
    }
    let mut out = env.clone();
    if let Some(told) = env.get("SHELL").and_then(|s| ask_shell(s)) {
        out.extend(told);
        // Those of the shell that was asked.
        for k in ["SHLVL", "_", "PWD", "OLDPWD"] {
            out.remove(k);
        }
    }
    out
}

fn ask_shell(shell: &str) -> Option<Env> {
    let script = format!("printf '%s' {MARK}; env -0; printf '%s' {MARK}");
    let mut child = Command::new(shell)
        .args(["-ilc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut from = child.stdout.take()?;
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = from.read_to_end(&mut all);
        let _ = tell.send(all);
    });
    let all = told.recv_timeout(SHELL);
    if all.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    read_env(&String::from_utf8_lossy(&all.ok()?))
}

fn read_env(said: &str) -> Option<Env> {
    // The mark may also be in there, as the last word that the shell said.
    let env = said.split_once(MARK)?.1.rsplit_once(MARK)?.0;
    let pairs = env.split('\0').filter_map(|l| l.split_once('='));
    Some(pairs.map(|(k, v)| (k.to_owned(), v.to_owned())).collect())
}

/// The folder of cheaphand's settings and sessions.
pub fn home_dir(env: &Env) -> PathBuf {
    match env.get("CHEAPHAND_HOME").filter(|h| !h.is_empty()) {
        Some(h) => PathBuf::from(h),
        None => Path::new(&user_home(env)).join(".cheaphand"),
    }
}

pub fn user_home(env: &Env) -> String {
    env.get("HOME").cloned().unwrap_or_else(|| "/".to_owned())
}

/// The folder that the first session works in. What the desktop starts begins at the root, which is
/// no place to work in.
pub fn first_folder(asked: &str, env: &Env) -> Result<String, String> {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    if asked.is_empty() {
        let nowhere = here == Path::new("/");
        return Ok(if nowhere {
            user_home(env)
        } else {
            here.display().to_string()
        });
    }
    match fs::canonicalize(here.join(asked)) {
        Ok(dir) if dir.is_dir() => Ok(dir.display().to_string()),
        _ => Err(format!("There is no folder {asked}")),
    }
}

/// The `cheaphand` program: the one that came along with this one, or else the user's. Of several
/// it is that of the same version, or else the newest.
pub fn find_program(env: &Env) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok();
    let beside = beside.and_then(|p| fs::canonicalize(p).ok());
    let beside = beside.map(|p| p.with_file_name("cheaphand"));
    let path = env.get("PATH").map_or("", String::as_str);
    beside
        .filter(|p| p.is_file())
        .or_else(|| fitting(copies(path, &user_home(env))))
}

/// Where the server's complaints go.
pub fn open_log(home: &Path) -> io::Result<File> {
    let dir = home.join("logs");
    fs::create_dir_all(&dir)?;
    File::options()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join("server.log"))
}

/// Where the window stood, in the screen's own measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub large: bool,
}

fn spot_file(home: &Path) -> PathBuf {
    home.join("window.json")
}

impl Spot {
    pub fn load(home: &Path) -> Option<Self> {
        let v: Value = serde_json::from_slice(&fs::read(spot_file(home)).ok()?).ok()?;
        let n = |k: &str| v[k].as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        let s = Self {
            x: n("x")?,
            y: n("y")?,
            width: n("width")?,
            height: n("height")?,
            large: v["large"] == true,
        };
        (s.width >= 300. && s.height >= 200.).then_some(s)
    }

    pub fn save(self, home: &Path) -> io::Result<()> {
        let v = json!({
            "x": self.x,
            "y": self.y,
            "width": self.width,
            "height": self.height,
            "large": self.large,
        });
        let at = spot_file(home);
        let new = at.with_extension("json.new");
        fs::write(&new, v.to_string())?;
        fs::rename(new, at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Result<Asked, String> {
        read_args(a.iter().map(|a| (*a).to_owned()))
    }

    #[test]
    fn the_command_line() {
        assert_eq!(args(&["shop"]).unwrap().cwd, "shop");
        assert_eq!(args(&["--host", "box:shop"]).unwrap().host, "box:shop");
        let one = args(&["--session", "ab-1", "shop"]).unwrap();
        assert_eq!((one.session.as_str(), one.cwd.as_str()), ("ab-1", "shop"));
        assert_eq!(args(&["-psn_0_1234"]), Ok(Asked::default()));
        assert!(args(&["--host"]).is_err());
        assert!(args(&["--what"]).is_err());
        assert!(args(&["a", "b"]).is_err());
    }

    #[test]
    fn a_shell_may_say_more_than_it_is_asked() {
        let said = format!("Welcome!\n{MARK}_={MARK}\0PATH=/a:/b\0TWO=a\nb=c\0{MARK}bye");
        let env = read_env(&said).unwrap();
        assert_eq!(env["PATH"], "/a:/b");
        assert_eq!(env["TWO"], "a\nb=c");
        assert_eq!(read_env("nothing"), None);
        assert_eq!(read_env(&format!("{MARK}PATH=/a")), None);
    }

    #[test]
    fn the_shell_tells_its_environment() {
        // It isn't printed: it may hold what nobody else is to see.
        let env = ask_shell("/bin/sh").unwrap();
        assert!(env.contains_key("PATH"), "one of {} lines", env.len());
        assert_eq!(ask_shell("/no/such/shell"), None);
    }

    #[test]
    fn the_window_keeps_its_place() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Spot::load(dir.path()), None);
        let s = Spot {
            x: -10.,
            y: 20.,
            width: 1200.,
            height: 800.,
            large: true,
        };
        s.save(dir.path()).unwrap();
        assert_eq!(Spot::load(dir.path()), Some(s));
        fs::write(dir.path().join("window.json"), "{\"x\": 1}").unwrap();
        assert_eq!(Spot::load(dir.path()), None);
    }
}
