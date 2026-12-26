//! Servers on other machines: behind `ssh`, or behind a port or socket that was forwarded by hand.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_protocol::link::Made;
use cheaphand_protocol::{
    Frame, PROTOCOL, RpcError, SettingsView, VERSION, read_frame, request_line,
};
use cheaphand_text::{image_word, images_in, one_line};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::net::{TcpStream, UnixStream};
use tokio::process::Command;
use tokio::time::{Duration, timeout};

use crate::asks::Asker;
use crate::wire::{Link, Wire};

/// The first line of `cheaphand bridge`, which carries the connection on the other machine.
pub const BRIDGE: &str = "bridge";
/// How much a machine may say by itself when one signs in, before that line.
const MOST_GREETING: usize = 1 << 20;
/// How long `ssh` may take when it has nobody to ask.
const PATIENCE: Duration = Duration::from_secs(30);
const LOOK: Duration = Duration::from_millis(250);
/// The largest picture that is sent along.
const MOST_PICTURE: u64 = 30 << 20;

/// Whom `ssh` may ask.
#[derive(Debug, Clone, Default)]
pub(crate) enum Asks {
    #[default]
    Nobody,
    /// The user, on the terminal.
    Terminal,
    /// The user, in a window.
    Window(Arc<Asker>),
}

impl Asks {
    /// Where what `ssh` says besides goes.
    fn says(&self) -> Stdio {
        match self {
            Self::Terminal => Stdio::inherit(),
            _ => Stdio::null(),
        }
    }

    /// Whether somebody is thinking about an answer.
    fn waits(&self) -> bool {
        matches!(self, Self::Window(a) if a.waits())
    }
}

/// A machine as `ssh` knows it, and a folder there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Host {
    /// `box`, `user@box` or a name in the user's `~/.ssh/config`.
    pub to: String,
    pub port: Option<u16>,
    /// Empty for none; one that doesn't begin with `/` counts from the home directory.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} names no machine; write user@box, or user@box:FOLDER")]
pub struct NoHost(String);

impl FromStr for Host {
    type Err = NoHost;

    /// `user@box`, `user@box:FOLDER` or `ssh://user@box:PORT/FOLDER`.
    fn from_str(s: &str) -> Result<Self, NoHost> {
        let bad = || NoHost(s.to_owned());
        let (to, port, folder) = match s.strip_prefix("ssh://") {
            Some(rest) => {
                let (at, folder) = match rest.find('/') {
                    Some(i) => rest.split_at(i),
                    None => (rest, ""),
                };
                // An address of version 6 has colons of its own, and stands in brackets.
                let (to, port) = match at.rsplit_once(':') {
                    Some((to, port)) if !port.ends_with(']') => {
                        (to, Some(port.parse().map_err(|_| bad())?))
                    }
                    _ => (at, None),
                };
                // `/~/x` is the way to say a folder in the home directory.
                let folder = folder.strip_prefix("/~/").unwrap_or(folder);
                (to.replace(['[', ']'], ""), port, folder)
            }
            None => {
                let (to, folder) = s.split_once(':').unwrap_or((s, ""));
                (to.to_owned(), None, folder)
            }
        };
        // What begins like an option would be one to `ssh`.
        if to.is_empty() || to.starts_with('-') || to.contains(char::is_whitespace) {
            return Err(bad());
        }
        Ok(Self {
            to,
            port,
            folder: folder.to_owned(),
        })
    }
}

impl fmt::Display for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.port {
            Some(p) => write!(f, "ssh://{}:{p}", self.to),
            None => f.write_str(&self.to),
        }
    }
}

impl Host {
    /// What a person calls the machine.
    pub fn name(&self) -> &str {
        self.to.rsplit_once('@').map_or(&self.to, |x| x.1)
    }

    /// Puts this machine's cheaphand, the program at `path`, onto that one, for whoever signs in
    /// there. Both have to be of one kind, or it says that they aren't.
    pub async fn copy_program(&self, path: &Path) -> Result<(), String> {
        self.put_program(path, &Asks::Terminal).await
    }

    pub(crate) async fn put_program(&self, path: &Path, asks: &Asks) -> Result<(), String> {
        let broken = |e: std::io::Error| format!("ssh can't be started: {e}.");
        let kind = self
            .run_there("uname -sm", asks)
            .stdin(Stdio::null())
            .stderr(asks.says())
            .output()
            .await
            .map_err(broken)?;
        let kind = String::from_utf8_lossy(&kind.stdout).trim().to_lowercase();
        let last = kind.lines().last().unwrap_or_default();
        let here = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => "darwin arm64".to_owned(),
            ("macos", arch) => format!("darwin {arch}"),
            (os, arch) => format!("{os} {arch}"),
        };
        // Something in the profile may have written half a line before.
        if !last.ends_with(&here) {
            return Err(format!(
                "{} is of another kind ({last}, and this is {here}), so it needs a cheaphand built for it, in ~/.local/bin.",
                self.name()
            ));
        }
        let program = std::fs::File::open(path).map_err(|e| format!("{e}."))?;
        let put = "mkdir -p $HOME/.local/bin && cat > $HOME/.local/bin/cheaphand.new && chmod 755 $HOME/.local/bin/cheaphand.new && mv $HOME/.local/bin/cheaphand.new $HOME/.local/bin/cheaphand";
        let ran = self
            .run_there(put, asks)
            .stdin(program)
            .stdout(Stdio::null())
            .stderr(asks.says())
            .status()
            .await
            .map_err(broken)?;
        if ran.success() {
            Ok(())
        } else {
            Err(format!(
                "It can't be copied to {}: ssh ended with {ran}.",
                self.name()
            ))
        }
    }

    /// The command of the user's that does the same there as `command` does here.
    pub fn by_hand(&self, command: &str) -> String {
        let port = self.port.map(|p| format!("-p {p} ")).unwrap_or_default();
        format!("ssh {port}{} {command}", self.to)
    }

    /// Runs `script` there, with the environment that signing in gives. It can have neither quotes
    /// nor backslashes. `asks` lets `ssh` put questions to the user, for a password or about a
    /// machine that is new, on the terminal.
    pub fn there(&self, script: &str, asks: bool) -> Command {
        self.run_there(script, if asks { &Asks::Terminal } else { &Asks::Nobody })
    }

    pub(crate) fn run_there(&self, script: &str, asks: &Asks) -> Command {
        // The shells take one pair of quotes away each. The user's own reads its profile, so that
        // PATH is what they are used to, and `sh` does the rest, whichever that one is.
        let script = script.replace('$', "\\$");
        let there = format!(
            r#"exec "$SHELL" -lc "exec sh -c 'PATH=\$PATH:\$HOME/.local/bin; export PATH; {script}'""#
        );
        let own = std::env::var("CHEAPHAND_SSH").unwrap_or_default();
        let mut c = if own.is_empty() {
            Command::new("ssh")
        } else {
            // It may have options of its own, as with Git's.
            let mut c = Command::new("sh");
            c.args(["-c", &format!("exec {own} \"$@\""), "ssh"]);
            c
        };
        c.args([
            "-T",
            "-o",
            "ServerAliveInterval=10",
            "-o",
            "ServerAliveCountMax=12",
        ]);
        c.args(["-o", "Compression=yes"]);
        match asks {
            Asks::Terminal => {}
            Asks::Nobody => {
                c.args(["-o", "BatchMode=yes"]);
            }
            Asks::Window(a) => a.attend(&mut c),
        }
        if !matches!(asks, Asks::Terminal) {
            c.args(["-o", "ConnectTimeout=20"]);
            // What stops this program from the keyboard isn't meant for it.
            c.process_group(0);
        }
        if let Some(p) = self.port {
            c.args(["-p", &p.to_string()]);
        }
        c.args(["--", &self.to, &there]);
        c.kill_on_drop(true);
        c
    }

    async fn wire(&self, asks: &Asks) -> Result<Wire, Lost> {
        let broken = |e: std::io::Error| Lost::Refused(format!("ssh can't be started: {e}."));
        let mut child = self
            .run_there("exec cheaphand bridge", asks)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(broken)?;
        let (Some(to), Some(from), Some(mut says)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Lost::Refused("ssh can't be started.".to_owned()));
        };
        let (said, mut hears) = tokio::sync::watch::channel(String::new());
        tokio::spawn(async move {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = says.read(&mut buf).await {
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                said.send_modify(|s| {
                    if s.len() < 16 << 10 {
                        s.push_str(&text);
                    }
                });
            }
        });
        let mut wire = Wire::new(from, to);
        wire.carrier = Some(child);
        let hello = async {
            let mut seen = 0;
            while let Some(lines) = wire.next().await {
                // Nothing follows the one that is looked for until the client says something.
                for l in lines {
                    seen += l.len();
                    if let Ok(Frame::Request { method, params, .. }) = read_frame(&l)
                        && method == BRIDGE
                    {
                        return Some(params);
                    }
                }
                if seen > MOST_GREETING {
                    return None;
                }
            }
            None
        };
        let hello = if matches!(asks, Asks::Terminal) {
            hello.await
        } else {
            // The time that a person takes to answer doesn't count.
            let late = async {
                let mut waited = Duration::ZERO;
                while waited < PATIENCE {
                    tokio::time::sleep(LOOK).await;
                    waited = if asks.waits() {
                        Duration::ZERO
                    } else {
                        waited + LOOK
                    };
                }
            };
            tokio::select! {
                h = hello => h,
                () = late => return Err(Lost::Cut(format!("{} doesn't answer.", self.name()))),
            }
        };
        let Some(hello) = hello else {
            // What it said may still be on its way.
            let _ = timeout(Duration::from_secs(1), async {
                while hears.changed().await.is_ok() {}
            })
            .await;
            let code = match &mut wire.carrier {
                Some(c) => timeout(Duration::from_secs(1), c.wait()).await.ok(),
                None => None,
            };
            let code = code.and_then(Result::ok).and_then(|s| s.code());
            let why = hears.borrow().clone();
            return Err(self.why(code, &why));
        };
        if let Some(why) = hello["error"].as_str() {
            return Err(Lost::Refused(format!("On {}: {why}", self.name())));
        }
        Ok(wire)
    }

    /// Why there is no connection, from how `ssh` ended and what it said.
    fn why(&self, code: Option<i32>, said: &str) -> Lost {
        let name = self.name();
        let last = said.lines().rev().map(str::trim).find(|l| !l.is_empty());
        let last = one_line(last.unwrap_or_default());
        // 255 is ssh's own; everything else comes from the other machine.
        if code == Some(255) || code.is_none() {
            if said.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                return Lost::Changed(format!(
                    "{name} shows another key than the one ssh knows it by. It may have been set up anew, or somebody may be in between. If you know that it is all right, take the old key away in a shell with ssh-keygen -R {}, and sign in again.",
                    self.name()
                ));
            }
            if said.contains("Could not resolve hostname") {
                return Lost::NoName(format!(
                    "ssh finds no machine called {name}. Check how that is written, and that this computer is online."
                ));
            }
            if DOOR.iter().any(|d| said.contains(d)) {
                return Lost::Door(format!(
                    "{name} doesn't let you in: {}.",
                    last.trim_end_matches('.')
                ));
            }
            let why = if last.is_empty() { "ssh ended" } else { &last };
            return Lost::Cut(format!(
                "{name} can't be reached: {}.",
                why.trim_end_matches('.')
            ));
        }
        // 126 is also what a shell says that may not look into each folder of the PATH.
        if matches!(code, Some(126 | 127)) {
            return Lost::NoProgram;
        }
        Lost::Refused(format!(
            "cheaphand on {name} can't take the connection, perhaps as it is another version than {VERSION}: {last}"
        ))
    }
}

/// What `ssh` says when a person could help.
const DOOR: [&str; 4] = [
    "Permission denied",
    "Host key verification failed",
    "Too many authentication failures",
    "No more authentication methods",
];

/// Why there is no connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lost {
    /// The machine wants its user to sign in, or `ssh` to be told that it is the right one.
    Door(String),
    /// It isn't the machine that `ssh` knows, or doesn't look like it.
    Changed(String),
    /// Another version, of there if `older`, which can't be talked with.
    Version { older: bool, why: String },
    /// It may be there again in a while.
    Cut(String),
    /// Nothing is called that, as far as can be seen from here.
    NoName(String),
    /// Trying again brings the same.
    Refused(String),
    /// cheaphand isn't there.
    NoProgram,
}

/// Where a server is.
#[derive(Debug, Clone)]
pub enum Place {
    /// On this machine, in this cheaphand folder. Where none runs, `program serve` is started.
    Here { home: PathBuf, program: PathBuf },
    /// On a machine that `ssh` reaches. One is started there where none runs.
    Host(Host),
    /// Behind a port of this machine that leads to a server's own, and the token of that server.
    Port { port: u16, token: String },
    /// Behind a socket that leads to a server's own.
    Socket(PathBuf),
}

impl Place {
    /// What a person calls the machine that sessions run on. Empty for this one.
    pub fn name(&self) -> String {
        match self {
            Self::Here { .. } => String::new(),
            Self::Host(h) => h.name().to_owned(),
            Self::Port { port, .. } => format!("localhost:{port}"),
            Self::Socket(p) => p.display().to_string(),
        }
    }

    /// Where the user puts the address of a connection that was forwarded by hand: a port, or the
    /// path of a socket.
    pub fn by_hand(at: &str, token: &str) -> Result<Self, String> {
        if at.contains('/') {
            return Ok(Self::Socket(PathBuf::from(at)));
        }
        let (host, port) = at.rsplit_once(':').unwrap_or(("localhost", at));
        let Ok(port) = port.parse() else {
            return Err(format!(
                "{at:?} is no port of this machine and no path of a socket"
            ));
        };
        if !matches!(host, "localhost" | "127.0.0.1") {
            return Err(format!(
                "cheaphand connects to ports of this machine only. Use --host {host}, or forward the port: ssh -L {port}:localhost:{port} {host}"
            ));
        }
        if token.is_empty() {
            return Err("The server at the port wants its token: put what is in ~/.cheaphand/token there into $CHEAPHAND_TOKEN".to_owned());
        }
        Ok(Self::Port {
            port,
            token: token.to_owned(),
        })
    }

    /// A new wire to a server that isn't here, for `link`.
    pub(crate) async fn wire(&self, link: &Link, asks: &Asks) -> Result<(Wire, Made), Lost> {
        let (mut wire, token) = match self {
            Self::Here { .. } => return Err(Lost::Refused("It is here.".to_owned())),
            Self::Host(h) => (h.wire(asks).await?, ""),
            Self::Port { port, token } => {
                let s = TcpStream::connect(("127.0.0.1", *port)).await;
                let s = s.map_err(|e| Lost::Cut(format!("Port {port} can't be reached: {e}.")))?;
                let _ = s.set_nodelay(true);
                let (from, to) = s.into_split();
                (Wire::new(from, to), token.as_str())
            }
            Self::Socket(p) => {
                let s = UnixStream::connect(p)
                    .await
                    .map_err(|e| Lost::Cut(format!("{} can't be reached: {e}.", p.display())))?;
                let (from, to) = s.into_split();
                (Wire::new(from, to), "")
            }
        };
        let made = link.begin(&mut wire, token).await?;
        if made.protocol != PROTOCOL {
            let (older, newer) = if made.protocol < PROTOCOL {
                (self.name(), "this machine".to_owned())
            } else {
                ("this machine".to_owned(), self.name())
            };
            let older_there = made.protocol < PROTOCOL;
            let why = format!(
                "cheaphand is {} on {} and {VERSION} here, and the two don't understand each other. Update the one on {older} to that of {newer}.",
                made.version,
                self.name(),
            );
            return Err(Lost::Version {
                older: older_there,
                why,
            });
        }
        Ok((wire, made))
    }
}

// ------------------------------------------------------------------ what stays on this machine

/// Settings that belong to who looks at the window, so they come from this machine wherever the
/// session runs.
pub const OWN_SETTINGS: [&str; 14] = [
    "machines",
    "move_sessions",
    "details",
    "theme",
    "background",
    "colorblind",
    "text_size",
    "editor_mode",
    "paste_pill",
    "show_credits",
    "notify",
    "notify_on",
    "notify_command",
    "status_command",
];

/// The settings of this machine.
pub trait Own: Send + Sync {
    fn get(&self) -> Result<SettingsView, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
}

/// The other machine, as its server says.
#[derive(Clone)]
pub struct Far {
    /// What a person calls it.
    pub name: String,
    pub made: Made,
    own: Option<Arc<dyn Own>>,
}

impl fmt::Debug for Far {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Far")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What is to be done with an answer.
pub(crate) enum After {
    Nothing,
    /// Put the settings of this machine in.
    Settings,
    /// Write the text into this file.
    Export(String),
}

/// A request as it goes out, with what has to go before it.
pub(crate) struct Changed {
    pub before: Vec<String>,
    pub method: String,
    pub params: Value,
    pub after: After,
}

impl Far {
    pub(crate) fn new(name: String, made: Made, own: Option<Arc<dyn Own>>) -> Self {
        Self { name, made, own }
    }

    /// The full path there of a folder that the user names.
    pub fn folder(&self, named: &str) -> String {
        let home = self.made.home.trim_end_matches('/');
        match named.strip_prefix("~/").or((named == "~").then_some("")) {
            Some("") => home.to_owned(),
            Some(rest) => format!("{home}/{rest}"),
            None if named.is_empty() => home.to_owned(),
            None if named.starts_with('/') => named.to_owned(),
            None => format!("{home}/{named}"),
        }
    }

    /// What of a request is about this machine is taken care of here.
    pub(crate) fn change(&self, method: &str, mut params: Value) -> Result<Changed, RpcError> {
        let mut c = Changed {
            before: Vec::new(),
            method: method.to_owned(),
            params: Value::Null,
            after: After::Nothing,
        };
        match method {
            "settings.get" => c.after = After::Settings,
            "settings.set" => {
                c.after = After::Settings;
                let key = params["key"].as_str().unwrap_or_default();
                if let Some(own) = self.own.as_ref().filter(|_| OWN_SETTINGS.contains(&key)) {
                    let value = params["value"].as_str().unwrap_or_default();
                    own.set(key, value).map_err(RpcError::bad)?;
                    c.method = "settings.get".to_owned();
                    params = json!({});
                }
            }
            "session.open" => {
                // The variables of this machine mean nothing there.
                if let Some(o) = params.as_object_mut() {
                    o.remove("env");
                }
            }
            "session.export" => {
                let path = params["path"].as_str().unwrap_or_default().to_owned();
                c.after = After::Export(path);
                params["inline"] = Value::Bool(true);
            }
            "session.prompt" => {
                let text = params["text"].as_str().unwrap_or_default();
                let (text, puts) = self.send_pictures(text)?;
                params["text"] = text.into();
                c.before = puts;
            }
            _ => {}
        }
        c.params = params;
        Ok(c)
    }

    /// Sends the pictures of this machine that a message names, and names them as they are there.
    /// Only a full path means one here: others are of the project, which is there.
    fn send_pictures(&self, text: &str) -> Result<(String, Vec<String>), RpcError> {
        let mut out = text.to_owned();
        let mut puts = Vec::new();
        for named in images_in(text) {
            let at = match named.strip_prefix("~/") {
                Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
                None => PathBuf::from(&named),
            };
            let Some(m) = std::fs::metadata(&at)
                .ok()
                .filter(|m| at.is_absolute() && m.is_file())
            else {
                continue;
            };
            if m.len() > MOST_PICTURE {
                return Err(RpcError::bad(format!(
                    "{named} is larger than 30 MB, so the message wasn't sent."
                )));
            }
            let data = std::fs::read(&at)
                .map_err(|e| RpcError::bad(format!("{named} can't be read: {e}.")))?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let plain = |c: char| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '-'
                }
            };
            let own = at.file_name().unwrap_or_default().to_string_lossy();
            let own: String = own.chars().map(plain).collect();
            // The end has what kind of picture it is.
            let skip = own.chars().count().saturating_sub(60);
            let name = format!(
                "{}-{}",
                &id[..8],
                own.chars().skip(skip).collect::<String>()
            );
            let there = format!("{}/received/{name}", self.made.folder);
            for word in [format!("@\"{named}\""), format!("@{named}")] {
                out = out.replace(&word, &image_word(&there));
            }
            let params = json!({"name": name, "data": BASE64_STANDARD.encode(data)});
            // Without a number there is no answer. That a picture isn't there is said anyway.
            let line = request_line(0, "file.put", params).replacen("\"id\":0,", "", 1);
            puts.push(line);
        }
        Ok((out, puts))
    }

    pub(crate) fn finish(&self, after: After, mut v: Value) -> Result<Value, RpcError> {
        match after {
            After::Nothing => {}
            After::Settings => {
                let own = self.own.as_ref().and_then(|o| o.get().ok());
                let mine = own.map(|o| o.settings).unwrap_or_default();
                if let Some(all) = v["settings"].as_array_mut() {
                    for s in all {
                        let key = s["key"].as_str().unwrap_or_default();
                        let own = OWN_SETTINGS.contains(&key);
                        if let Some(m) = mine.iter().find(|m| own && m.key == key) {
                            *s = serde_json::to_value(m).unwrap_or_default();
                        } else if own {
                            // Some of these are commands that would run here.
                            s["value"] = "".into();
                        }
                    }
                }
            }
            After::Export(path) => {
                let path = if path.is_empty() {
                    export_name(v["name"].as_str().unwrap_or_default())
                } else {
                    &path
                };
                let at = std::env::current_dir().unwrap_or_default().join(path);
                write_new(&at, v["text"].as_str().unwrap_or_default())?;
                v = json!({"path": at.display().to_string()});
            }
        }
        Ok(v)
    }
}

/// The name that the other machine gives a conversation, unless it would put it elsewhere than in
/// this folder, or make it a file that something reads by itself.
fn export_name(theirs: &str) -> &str {
    let stem = theirs.strip_suffix(".md").unwrap_or_default();
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let read = ["agents", "claude", "gemini"].contains(&stem.to_lowercase().as_str());
    if stem.is_empty() || read || !stem.chars().all(plain) {
        "conversation.md"
    } else {
        theirs
    }
}

fn write_new(at: &Path, text: &str) -> Result<(), RpcError> {
    use std::io::Write;
    let wrote = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(at)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    wrote.map_err(|e| {
        RpcError::bad(if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!(
                "There is a file {} already. Give another name.",
                at.display()
            )
        } else {
            format!("{} can't be written: {e}.", at.display())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machines_as_people_write_them() {
        let h = |s: &str| s.parse::<Host>().map(|h| (h.to, h.port, h.folder));
        let of = |to: &str, port, folder: &str| Ok((to.to_owned(), port, folder.to_owned()));
        assert_eq!(h("box"), of("box", None, ""));
        assert_eq!(h("me@box:work/shop"), of("me@box", None, "work/shop"));
        assert_eq!(h("me@box:/srv"), of("me@box", None, "/srv"));
        assert_eq!(h("ssh://me@box:2222/srv"), of("me@box", Some(2222), "/srv"));
        assert_eq!(h("ssh://me@box/~/x"), of("me@box", None, "x"));
        assert_eq!(h("ssh://[::1]:22"), of("::1", Some(22), ""));
        for bad in ["", "-oProxyCommand=x", ":x", "a b", "ssh://", "ssh://a:b"] {
            assert!(h(bad).is_err(), "{bad}");
        }
        assert_eq!("me@box:x".parse::<Host>().unwrap().name(), "box");
    }

    #[test]
    fn why_there_is_no_connection() {
        let h: Host = "me@nohost.invalid".parse().unwrap();
        let said = "ssh: Could not resolve hostname nohost.invalid: Name or service not known\r\n";
        let Lost::NoName(why) = h.why(Some(255), said) else {
            panic!("it is no name")
        };
        assert!(why.contains("no machine called nohost.invalid"), "{why}");
        let said = "ssh: connect to host nohost.invalid port 22: Connection refused";
        let Lost::Cut(why) = h.why(Some(255), said) else {
            panic!("it may be there again")
        };
        assert!(why.ends_with("port 22: Connection refused."), "{why}");
        assert_eq!(h.why(Some(127), ""), Lost::NoProgram);
    }

    #[test]
    fn only_ports_of_this_machine() {
        let p = |s: &str| Place::by_hand(s, "t").map(|p| p.name());
        assert_eq!(p("7777").unwrap(), "localhost:7777");
        assert_eq!(p("localhost:7777").unwrap(), "localhost:7777");
        assert_eq!(p("/tmp/a.sock").unwrap(), "/tmp/a.sock");
        assert!(p("box:7777").unwrap_err().contains("ssh -L 7777"));
        assert!(p("x").is_err());
        assert!(Place::by_hand("7777", "").unwrap_err().contains("TOKEN"));
    }

    fn far() -> Far {
        let made = Made {
            home: "/home/me".into(),
            folder: "/home/me/.cheaphand".into(),
            ..Made::default()
        };
        Far::new("box".into(), made, None)
    }

    #[test]
    fn another_machine_doesnt_say_where_a_conversation_goes() {
        assert_eq!(export_name("Fix-the-tax.md"), "Fix-the-tax.md");
        for bad in [
            "",
            ".md",
            "/home/me/.zshenv",
            "/home/me/x.md",
            "../../x.md",
            ".zshenv",
            "Makefile",
            "AGENTS.md",
            "a\u{1b}[2J.md",
        ] {
            assert_eq!(export_name(bad), "conversation.md", "{bad:?}");
        }
    }

    #[test]
    fn another_machine_names_no_command_to_run_here() {
        let there = || {
            json!({"path": "", "settings": [
                {"key": "status_command", "value": "touch x"},
                {"key": "notify_command", "value": "touch x"},
                {"key": "model", "value": "m"},
            ]})
        };
        // Where this machine's settings can't be read, too.
        struct Broken;
        impl Own for Broken {
            fn get(&self) -> Result<SettingsView, String> {
                Err("config.json: expected value".to_owned())
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Ok(())
            }
        }
        for own in [None, Some(Arc::new(Broken) as Arc<dyn Own>)] {
            let far = Far { own, ..far() };
            let v = far.finish(After::Settings, there()).unwrap();
            let values = [0, 1, 2].map(|i| v["settings"][i]["value"].clone());
            assert_eq!(values, ["", "", "m"]);
        }
    }

    #[test]
    fn folders_count_from_home() {
        for (named, there) in [
            ("", "/home/me"),
            ("~", "/home/me"),
            ("~/a", "/home/me/a"),
            ("a/b", "/home/me/a/b"),
            ("/srv", "/srv"),
        ] {
            assert_eq!(far().folder(named), there);
        }
    }

    #[test]
    fn a_picture_of_this_machine_goes_along() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("my shot.png");
        std::fs::write(&at, "png").unwrap();
        let text = format!(
            "see {} and @src/logo.png",
            image_word(&at.display().to_string())
        );
        let c = far()
            .change("session.prompt", json!({"text": text}))
            .unwrap();
        let text = c.params["text"].as_str().unwrap();
        assert!(
            text.starts_with("see @/home/me/.cheaphand/received/"),
            "{text}"
        );
        assert!(text.ends_with("-my-shot.png and @src/logo.png"), "{text}");
        let [put] = c.before.as_slice() else { panic!() };
        assert!(
            put.contains("\"data\":\"cG5n\"") && !put.contains("\"id\""),
            "{put}"
        );
    }

    #[test]
    fn the_environment_stays_here() {
        let c = far()
            .change("session.open", json!({"cwd": "/a", "env": {"A": "b"}}))
            .unwrap();
        assert_eq!(c.params, json!({"cwd": "/a"}));
    }

    #[test]
    fn why_ssh_ended() {
        let h: Host = "me@box".parse().unwrap();
        let cut = h.why(
            Some(255),
            "x\nssh: connect to host box port 22: Connection refused\r\n",
        );
        assert_eq!(
            cut,
            Lost::Cut(
                "box can't be reached: ssh: connect to host box port 22: Connection refused."
                    .into()
            )
        );
        let why = h.why(Some(127), "sh: 1: exec: cheaphand: not found");
        assert_eq!(why, Lost::NoProgram);
    }
}
