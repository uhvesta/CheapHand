//! Talks to the server of a cheaphand folder, here or on another machine, and starts it where none
//! runs. Every front end is such a client.

mod app;
mod asks;
mod carry;
mod copies;
mod desktop;
mod far;
mod fleet;
mod known;
mod names;
mod said;
mod wire;

use std::future::Future;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use cheaphand_protocol::{
    BY_HAND, Command, FolderFiles, FolderInfo, Happened, OpenSession, Opened, PROTOCOL, RpcError,
    ServerInfo, SessionList, SettingsView, VERSION, request_line, socket_path,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep, timeout};

use crate::asks::Asker;
use crate::copies::other_version;
use crate::far::{After, Asks, Lost};
use crate::wire::{Link, Shared, Wire, run_far, run_here};

pub use app::open_app;
pub use asks::{ASKS, Asking, Hush, Kind as Asked, Question, pass_on};
pub use carry::{Arrived, NotMoved, Stop};
pub use copies::{compare, copies, fitting, version_at};
pub use desktop::{ShowIt, listen, show_in_desktop};
pub use far::{BRIDGE, Far, Host, NoHost, OWN_SETTINGS, Own, Place};
pub use fleet::{Fleet, Need, News, Told};
pub use names::ssh_names;
pub use said::Said;

/// There is no server to talk to; the text says what to do about it.
#[derive(Debug, Error)]
pub enum NoServer {
    #[error(
        "cheaphand {0} has a session at work here, and this is {VERSION}. Wait for it, or end it with `cheaphand stop`."
    )]
    Busy(String),
    /// The same, of the same version.
    #[error(
        "Another build of cheaphand has a session at work here. Wait for it, or end it with `cheaphand stop`."
    )]
    BusyBuild,
    /// A window started later runs it, and this one doesn't understand it.
    #[error(
        "Another version of cheaphand runs the sessions here now. Close this window and start it anew."
    )]
    Replaced,
    /// A window that was there before put its own in the place of this one's.
    #[error(
        "An open window of cheaphand {0} started its own server again, and this is {VERSION}. Close that window, then start this one anew."
    )]
    Back(String),
    #[error(
        "The server is there and doesn't answer. If that stays so, end it with `cheaphand stop`."
    )]
    Deaf,
    #[error("The server can't be started: {0}.")]
    Spawn(#[from] io::Error),
    #[error("The server doesn't start. Run `cheaphand serve` to see why.")]
    Silent,
    /// It said why it ended, more than once.
    #[error("The server doesn't start: {0}")]
    Refused(String),
    /// One on another machine; the text is for the user.
    #[error("{0}")]
    Far(String),
    /// The machine can't be reached now, and may be there again in a while.
    #[error("{0}")]
    Away(String),
    /// Nothing is called that, as far as can be seen from here.
    #[error("{0}")]
    NoName(String),
    /// Its user has to sign in, or to say that it is the right one.
    #[error("{0}")]
    Door(String),
    /// It isn't the machine that `ssh` knows, or doesn't look like it.
    #[error("{0}")]
    Changed(String),
    /// The one there and the one here don't understand each other. `older` is that one.
    #[error("{why}")]
    Version { older: bool, why: String },
    #[error(
        "cheaphand isn't on {0}, or not on the PATH there. Put the program into ~/.local/bin of {0}."
    )]
    NoProgram(String),
    #[error("The Copilot runtime isn't on {0} yet. Install it there with `cheaphand setup`.")]
    NoRuntime(String),
}

/// What happens in the sessions that this client watches, each with its session's id. It ends when
/// the server is gone.
pub type Events = mpsc::UnboundedReceiver<(String, Happened)>;

/// Lets the server go once the last copy of the client is.
#[derive(Debug)]
struct Hold {
    shared: Arc<Shared>,
    /// Open while the connection runs.
    over: watch::Receiver<()>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.shared.leave();
    }
}

/// A connection to the server. Copies of it share the connection.
#[derive(Debug, Clone)]
pub struct Client {
    hold: Arc<Hold>,
    last: Arc<AtomicU64>,
    far: Option<Arc<Far>>,
    cut: watch::Receiver<Option<String>>,
    says: Option<String>,
}

fn gone() -> RpcError {
    RpcError {
        code: RpcError::GONE,
        message: "The server is gone.".to_owned(),
    }
}

/// Connects if a server is there.
pub async fn connect(home: &Path) -> io::Result<(Client, Events)> {
    let (from, to) = UnixStream::connect(socket_path(home)).await?.into_split();
    let (tell, events) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(false));
    let run = run_here(shared.clone(), Wire::new(from, to), tell);
    let client = Client::new(shared, None, watch::channel(None).1, run);
    Ok((client, events))
}

/// How long one that leaves may take to say the last things to another machine.
const LAST_WORDS: Duration = Duration::from_secs(4);

/// Connects to the server at `place`. One on another machine is told apart by [`Client::far`]:
/// what a session does happens there, while pictures that a message names, exported conversations
/// and the settings of the window, which `own` has, are of this machine. When the wire to it is
/// cut, the client connects again by itself and nothing is lost; see [`Client::cut`]. `asks` lets
/// `ssh` ask the user on the terminal, for a password or about a machine it doesn't know.
pub async fn join(
    place: &Place,
    own: Option<Arc<dyn Own>>,
    asks: bool,
    log: Option<std::fs::File>,
) -> Result<(Client, Events), NoServer> {
    let asks = if asks { Asks::Terminal } else { Asks::Nobody };
    join_with(place, own, &asks, log, false).await
}

/// `again` says that the window had a server here before.
pub(crate) async fn join_with(
    place: &Place,
    own: Option<Arc<dyn Own>>,
    asks: &Asks,
    log: Option<std::fs::File>,
    again: bool,
) -> Result<(Client, Events), NoServer> {
    if let Place::Here { home, program } = place {
        return reach_as(home, program, log, again).await;
    }
    let link = Link::new(uuid::Uuid::new_v4().to_string());
    let (wire, made) = place.wire(&link, asks).await.map_err(|l| match l {
        Lost::Refused(why) => NoServer::Far(why),
        Lost::Cut(why) => NoServer::Away(why),
        Lost::NoName(why) => NoServer::NoName(why),
        Lost::Door(why) => NoServer::Door(why),
        Lost::Changed(why) => NoServer::Changed(why),
        Lost::Version { older, why } => NoServer::Version { older, why },
        Lost::NoProgram => NoServer::NoProgram(place.name()),
    })?;
    if !made.runtime {
        return Err(NoServer::NoRuntime(place.name()));
    }
    let (tell, events) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::new(true));
    let (is_cut, cut) = watch::channel(None);
    let far = Far::new(place.name(), made, own);
    let run = run_far(shared.clone(), link, wire, place.clone(), is_cut, tell);
    Ok((Client::new(shared, Some(Arc::new(far)), cut, run), events))
}

/// How long a server may take to start, and the pause between looks.
const START: Duration = Duration::from_secs(8);
const LOOK: Duration = Duration::from_millis(10);
/// How long one that runs may take to say who it is.
pub const WHO: Duration = Duration::from_secs(10);

/// The process that listens for this cheaphand folder, for when it says nothing itself.
pub async fn server_pid(home: &Path) -> Option<i32> {
    let s = UnixStream::connect(socket_path(home)).await.ok()?;
    s.peer_cred().ok()?.pid()
}

/// The last line that a server wrote into its log after `from`, without its own name before it.
fn last_words(log: &std::fs::File, from: u64) -> Option<String> {
    use std::os::unix::fs::FileExt;
    let mut text = vec![0; 4096];
    let n = log.read_at(&mut text, from).ok()?;
    let text = String::from_utf8_lossy(&text[..n]);
    let last = text.lines().rfind(|l| !l.trim().is_empty())?.trim();
    Some(last.strip_prefix("cheaphand: ").unwrap_or(last).to_owned())
}

/// Tells one build of the program at `path` from another, also when the version is the same.
pub fn build_of(path: &Path) -> String {
    let changed = |m: &std::fs::Metadata| {
        let t = m.modified().ok()?;
        Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos())
    };
    std::fs::metadata(path)
        .map(|m| format!("{}-{}", m.len(), changed(&m).unwrap_or_default()))
        .unwrap_or_default()
}

/// Whether a server is what `program` would start here: the very same file, or the same release. The
/// desktop app brings a `cheaphand` of its own, which is another file than that of a terminal.
pub fn is_same(server: &ServerInfo, program: &Path) -> bool {
    same_as(server, program, VERSION)
}

fn same_as(server: &ServerInfo, program: &Path, version: &str) -> bool {
    server.build == build_of(program) || version != BY_HAND && server.version == version
}

/// Connects to the server of this cheaphand folder. Where none runs, starts `program serve` in the
/// background; it leaves by itself once nobody needs it. A server of another build is asked to
/// make way, which it does unless a session is at work there. `log` takes what the server says.
pub async fn reach(
    home: &Path,
    program: &Path,
    log: Option<std::fs::File>,
) -> Result<(Client, Events), NoServer> {
    reach_as(home, program, log, false).await
}

/// A window that had a server before (`again`) doesn't put its own in the place of one that
/// another window has started since: two windows of different builds would do so in turns.
async fn reach_as(
    home: &Path,
    program: &Path,
    log: Option<std::fs::File>,
    again: bool,
) -> Result<(Client, Events), NoServer> {
    let mut says = None;
    if let Ok((mut client, events)) = connect(home).await {
        let Ok(info) = timeout(WHO, client.info()).await else {
            return Err(NoServer::Deaf);
        };
        let info = info.unwrap_or_default();
        let known = info.protocol == PROTOCOL;
        if known && (again || is_same(&info, program)) {
            client.says = other_version(&info.version, true);
            return Ok((client, events));
        }
        if again && !info.version.is_empty() {
            return Err(NoServer::Replaced);
        }
        if !client.stop(false).await.unwrap_or(true) {
            return Err(match info.version {
                v if v.is_empty() || v == VERSION => NoServer::BusyBuild,
                v => NoServer::Busy(v),
            });
        }
        says = other_version(&info.version, false);
    }
    let start = || -> io::Result<(tokio::process::Child, u64)> {
        let mut c = tokio::process::Command::new(program);
        c.args(["serve", "--leave"]);
        // It runs for days and holds long conversations only for a moment. Without these the C
        // library of Linux keeps ten times the memory that is in use. Sessions don't get them.
        for (name, value) in [
            ("MALLOC_ARENA_MAX", "2"),
            ("MALLOC_TRIM_THRESHOLD_", "262144"),
        ] {
            if std::env::var_os(name).is_none() {
                c.env(name, value);
            }
        }
        c.stdin(Stdio::null()).stdout(Stdio::null());
        c.stderr(match &log {
            Some(f) => Stdio::from(f.try_clone()?),
            None => Stdio::null(),
        });
        let said = log
            .as_ref()
            .map_or(0, |l| l.metadata().map_or(0, |m| m.len()));
        Ok((c.spawn()?, said))
    };
    let from = Instant::now();
    let mut started: Option<Instant> = None;
    let mut child = None;
    let mut why = String::new();
    while from.elapsed() < START {
        // An old server may still be on its way out, holding the lock, so start again now and then.
        if started.is_none_or(|s| s.elapsed() > Duration::from_millis(500)) {
            child = Some(start()?);
            started = Some(Instant::now());
        }
        if let Ok((mut client, events)) = connect(home).await {
            // Another window may have been faster with its own.
            match client.info().await {
                Ok(i) if i.protocol == PROTOCOL => {
                    let own = i.version == VERSION;
                    client.says = if own {
                        says
                    } else {
                        other_version(&i.version, true)
                    };
                    return Ok((client, events));
                }
                Ok(_) if again => return Err(NoServer::Replaced),
                Ok(i) => return Err(NoServer::Back(i.version)),
                Err(_) => {}
            }
        }
        if let Some((c, said)) = &mut child
            && let Ok(Some(end)) = c.try_wait()
        {
            let now = log.as_ref().and_then(|l| last_words(l, *said));
            child = None;
            // One that ends because another still runs is only too early.
            if let Some(now) = now.filter(|w| !end.success() && !w.contains("running already")) {
                if why == now {
                    return Err(NoServer::Refused(why));
                }
                why = now;
            }
        }
        sleep(LOOK).await;
    }
    Err(NoServer::Silent)
}

impl Client {
    fn new(
        shared: Arc<Shared>,
        far: Option<Arc<Far>>,
        cut: watch::Receiver<Option<String>>,
        run: impl Future<Output = ()> + Send + 'static,
    ) -> Self {
        let (running, over) = watch::channel(());
        tokio::spawn(async move {
            run.await;
            drop(running);
        });
        Self {
            hold: Arc::new(Hold { shared, over }),
            last: Arc::default(),
            far,
            cut,
            says: None,
        }
    }

    /// What the user should know of the server that was found, such as that it was of another
    /// version.
    pub fn says(&self) -> Option<&str> {
        self.says.as_deref()
    }

    /// The machine that the server is on, if it isn't this one.
    pub fn far(&self) -> Option<&Far> {
        self.far.as_deref()
    }

    /// Whether the wire to another machine is cut at the moment, and why, as far as that is known.
    /// Requests wait meanwhile, and what happens there comes later.
    pub fn cut(&self) -> watch::Receiver<Option<String>> {
        self.cut.clone()
    }

    /// Tries now to take up a wire that is cut, for which `ssh` may ask in the window.
    pub(crate) fn knock(&self, asker: Option<Arc<Asker>>) {
        self.hold.shared.knock(asker);
    }

    /// Whether the wire is only taken up again once the user signs in.
    pub(crate) fn at_the_door(&self) -> bool {
        self.hold.shared.at_the_door()
    }

    /// Leaves, after all that was asked for is said. Dropping the client does the same, but a
    /// program that ends right after that may be faster than the wire.
    pub async fn end(self) {
        let mut over = self.hold.over.clone();
        drop(self);
        let _ = timeout(LAST_WORDS, async { while over.changed().await.is_ok() {} }).await;
    }

    /// Sends a request. It is on its way before this returns, so requests keep their order whether
    /// or not anyone waits for the answers.
    pub fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        let far = self.far.clone();
        let asked = match &far {
            Some(f) => f.change(method, params).map(|c| {
                for l in c.before {
                    self.hold.shared.send(l, None);
                }
                (self.ask(&c.method, c.params), c.after)
            }),
            None => Ok((self.ask(method, params), After::Nothing)),
        };
        async move {
            let (answer, after) = asked?;
            let v = answer.await.unwrap_or_else(|_| Err(gone()))?;
            match far {
                Some(f) => f.finish(after, v),
                None => Ok(v),
            }
        }
    }

    fn ask(&self, method: &str, params: Value) -> oneshot::Receiver<Result<Value, RpcError>> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (back, answer) = oneshot::channel();
        let line = request_line(id, method, params);
        // Where the server is gone, nobody keeps the other end, which is an answer too.
        self.hold.shared.send(line, Some((id, back)));
        answer
    }

    async fn call_for<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T, RpcError> {
        let v = self.call(method, params).await?;
        serde_json::from_value(v)
            .map_err(|e| RpcError::failed(format!("The server's answer can't be read: {e}.")))
    }

    /// Gives a session a command. What comes of it arrives as events.
    pub fn command(
        &self,
        session: &str,
        c: &Command,
    ) -> impl Future<Output = Result<(), RpcError>> + Send + use<> {
        let (name, mut params) = c.to_params();
        params["session"] = Value::from(session);
        let answer = self.call(&format!("session.{name}"), params);
        async move { answer.await.map(drop) }
    }

    pub async fn info(&self) -> Result<ServerInfo, RpcError> {
        self.call_for("server.info", json!({})).await
    }

    /// Asks the server to end. Without `force` it stays while a session is at work, and this is
    /// `false`.
    pub async fn stop(&self, force: bool) -> Result<bool, RpcError> {
        let v = self.call("server.stop", json!({"force": force})).await?;
        Ok(v["stopped"] == true)
    }

    pub async fn open(&self, o: &OpenSession) -> Result<Opened, RpcError> {
        self.call_for("session.open", serde_json::to_value(o).unwrap_or_default())
            .await
    }

    /// Stops this client's events. A session that nobody watches finishes its turn and is closed.
    pub async fn leave(&self, session: &str) -> Result<(), RpcError> {
        self.call("session.leave", json!({"session": session}))
            .await
            .map(drop)
    }

    /// Closes the session, with what it does, unless another window has it open.
    pub async fn close(&self, session: &str) -> Result<(), RpcError> {
        self.call("session.close", json!({"session": session}))
            .await
            .map(drop)
    }

    /// The saved sessions of one folder, or of all with an empty `cwd`.
    pub async fn sessions(&self, cwd: &str) -> Result<SessionList, RpcError> {
        self.call_for("session.list", json!({"cwd": cwd})).await
    }

    /// Writes the conversation to a file, and gives its path.
    pub async fn export(&self, session: &str, path: &str) -> Result<String, RpcError> {
        let v = self
            .call("session.export", json!({"session": session, "path": path}))
            .await?;
        Ok(v["path"].as_str().unwrap_or_default().to_owned())
    }

    pub async fn folder(&self, cwd: &str) -> Result<FolderInfo, RpcError> {
        self.call_for("folder.info", json!({"cwd": cwd})).await
    }

    pub async fn trust(&self, cwd: &str) -> Result<FolderInfo, RpcError> {
        self.call_for("folder.trust", json!({"cwd": cwd})).await
    }

    pub async fn files(&self, cwd: &str) -> Result<FolderFiles, RpcError> {
        self.call_for("folder.files", json!({"cwd": cwd})).await
    }

    pub async fn settings(&self) -> Result<SettingsView, RpcError> {
        self.call_for("settings.get", json!({})).await
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<SettingsView, RpcError> {
        self.call_for("settings.set", json!({"key": key, "value": value}))
            .await
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::link::{MADE, Made, link_line};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    use super::*;

    /// What a client says to a server that answers its first line with this.
    async fn met(answer: String) -> String {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("s");
        let l = UnixListener::bind(&at).unwrap();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s.read(&mut [0; 1000]).await;
            let _ = s.write_all(answer.as_bytes()).await;
        });
        match join(&Place::Socket(at.clone()), None, false, None).await {
            Ok(_) => String::new(),
            Err(e) => e.to_string().replace(&at.display().to_string(), "THERE"),
        }
    }

    /// What comes of asking a server of this generation, which won't stop.
    async fn found(protocol: u64, again: bool) -> String {
        use cheaphand_protocol::reply_line;
        use tokio::io::{AsyncBufReadExt, BufReader};

        let dir = tempfile::tempdir().unwrap();
        let l = UnixListener::bind(socket_path(dir.path())).unwrap();
        tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let (from, mut to) = s.into_split();
            let mut lines = BufReader::new(from).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let v: Value = serde_json::from_str(&l).unwrap();
                let info = json!({"version": "9", "build": "x", "protocol": protocol});
                let answer = match v["method"].as_str() {
                    Some("server.info") => info,
                    _ => json!({"stopped": false}),
                };
                let line = reply_line(&v["id"], answer);
                to.write_all(line.as_bytes()).await.unwrap();
            }
        });
        match reach_as(dir.path(), Path::new("/nowhere"), None, again).await {
            Ok((c, _)) => format!("taken: {}", c.says().unwrap_or_default()),
            Err(e) => e.to_string(),
        }
    }

    #[tokio::test]
    async fn a_window_leaves_the_server_of_a_later_one() {
        // A new window wants its own, which has to wait for what is at work.
        let busy = found(PROTOCOL, false).await;
        assert!(busy.contains("cheaphand 9 has a session at work here"));
        // One that was there before goes on with it, if the two understand each other.
        let taken = found(PROTOCOL, true).await;
        assert!(taken.starts_with("taken: cheaphand 9 runs the sessions here now"));
        assert!(found(PROTOCOL + 1, true).await.contains("start it anew"));
    }

    /// The desktop's window ends on a thread that is no part of the runtime.
    #[test]
    fn the_same_release_is_one_whatever_file_it_is_in() {
        let dir = tempfile::tempdir().unwrap();
        let (one, other) = (dir.path().join("one"), dir.path().join("other"));
        std::fs::write(&one, "for this Mac").unwrap();
        std::fs::write(&other, "for both kinds of Mac").unwrap();
        let server = |version: &str| ServerInfo {
            version: version.into(),
            build: build_of(&one),
            ..ServerInfo::default()
        };
        assert!(same_as(&server(BY_HAND), &one, BY_HAND));
        assert!(!same_as(&server(BY_HAND), &other, BY_HAND));
        assert!(same_as(&server("0.2.7"), &other, "0.2.7"));
        assert!(!same_as(&server("0.2.7"), &other, "0.2.8"));
        assert!(!same_as(&server("0.2.7"), &other, BY_HAND));
    }

    #[test]
    fn what_was_said_last_gets_there_whoever_waits() {
        use cheaphand_protocol::reply_line;
        use tokio::io::{AsyncBufReadExt, BufReader};

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        let fleet = runtime.block_on(async {
            let l = UnixListener::bind(socket_path(dir.path())).unwrap();
            tokio::spawn(async move {
                let (s, _) = l.accept().await.unwrap();
                let (from, mut to) = s.into_split();
                let mut lines = BufReader::new(from).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let v: Value = serde_json::from_str(&l).unwrap();
                    let _ = tell.send(v["method"].as_str().unwrap_or_default().to_owned());
                    let info = json!({"version": "9", "build": "x", "protocol": PROTOCOL});
                    let _ = to.write_all(reply_line(&v["id"], info).as_bytes()).await;
                }
            });
            let first = connect(dir.path()).await.unwrap();
            let on = tokio::runtime::Handle::current();
            let (fleet, _) = Fleet::new(dir.path().into(), "/nowhere".into(), None, None, on);
            let place = Place::Socket(socket_path(dir.path()));
            fleet.join("", place, Some(first), false);
            while fleet.client("").is_none() {
                tokio::task::yield_now().await;
            }
            fleet
        });
        drop(fleet.call("", "the.last", json!({})));
        let mut end = std::pin::pin!(fleet.end());
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        while end.as_mut().poll(&mut cx).is_pending() {
            std::thread::yield_now();
        }
        assert!(told.try_iter().any(|m| m == "the.last"));
    }

    /// A server that can't start is told of in its own words, and long before it is given up.
    #[tokio::test]
    async fn a_server_that_ends_says_why() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("cheaphand");
        let text =
            "#!/bin/sh\necho 'cheaphand: config.json: it is broken at line 3.' >&2\nexit 1\n";
        std::fs::write(&program, text).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let open = || {
            let mut o = std::fs::OpenOptions::new();
            o.read(true).append(true).create(true);
            o.open(dir.path().join("log")).unwrap()
        };
        let from = Instant::now();
        let Err(why) = reach(dir.path(), &program, Some(open())).await else {
            panic!("there is no server");
        };
        assert!(from.elapsed() < START / 2);
        assert_eq!(
            why.to_string(),
            "The server doesn't start: config.json: it is broken at line 3."
        );
    }

    #[tokio::test]
    async fn two_versions_that_dont_understand_each_other() {
        let made = |protocol, runtime| {
            let version = "0.1.0".to_owned();
            link_line(
                MADE,
                Made {
                    version,
                    protocol,
                    runtime,
                    ..Made::default()
                },
            )
        };
        let older = met(made(PROTOCOL - 1, true)).await;
        assert!(
            older.starts_with("cheaphand is 0.1.0 on THERE and")
                && older.ends_with("Update the one on THERE to that of this machine."),
            "{older}"
        );
        let newer = met(made(PROTOCOL + 1, true)).await;
        assert!(
            newer.ends_with("Update the one on this machine to that of THERE."),
            "{newer}"
        );
        assert_eq!(met(made(PROTOCOL, true)).await, "");
        let bare = met(made(PROTOCOL, false)).await;
        assert!(bare.contains("runtime isn't on THERE yet"), "{bare}");
        assert_eq!(
            met("HTTP/1.1 400 Bad Request\n".into()).await,
            "What answers there isn't cheaphand's server."
        );
        assert_eq!(met(String::new()).await, "The connection was closed.");
    }
}
