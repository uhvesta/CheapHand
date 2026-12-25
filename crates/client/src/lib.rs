//! Talks to the server of a cheaphand folder, and starts it where none runs. Every front end is
//! such a client.

mod said;

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cheaphand_protocol::{
    Command, FolderFiles, FolderInfo, Frame, Happened, Lines, OpenSession, Opened, PROTOCOL,
    RpcError, ServerInfo, SessionList, SettingsView, read_frame, request_line, socket_path,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep};

pub use said::Said;

/// There is no server to talk to; the text says what to do about it.
#[derive(Debug, Error)]
pub enum NoServer {
    #[error(
        "Another version of cheaphand has a session at work here. Wait for it, or end it with `cheaphand stop`."
    )]
    Busy,
    #[error("The server can't be started: {0}.")]
    Spawn(#[from] io::Error),
    #[error("The server doesn't start. Run `cheaphand serve` to see why.")]
    Silent,
}

/// What happens in the sessions that this client watches, each with its session's id. It ends when
/// the server is gone.
pub type Events = mpsc::UnboundedReceiver<(String, Happened)>;

type Back = oneshot::Sender<Result<Value, RpcError>>;

/// Who waits for the answer to which request, or nothing once the server is gone.
type Waiting = Arc<Mutex<Option<HashMap<u64, Back>>>>;

/// A connection to the server. Copies of it share the connection.
#[derive(Debug, Clone)]
pub struct Client {
    lines: mpsc::UnboundedSender<String>,
    waiting: Waiting,
    last: Arc<AtomicU64>,
}

fn whole(w: &Waiting) -> MutexGuard<'_, Option<HashMap<u64, Back>>> {
    w.lock().unwrap_or_else(PoisonError::into_inner)
}

fn gone() -> RpcError {
    RpcError::failed("The server is gone.")
}

/// Connects if a server is there.
pub async fn connect(home: &Path) -> io::Result<(Client, Events)> {
    let (from, to) = UnixStream::connect(socket_path(home)).await?.into_split();
    let (lines, out) = mpsc::unbounded_channel();
    let (tell, events) = mpsc::unbounded_channel();
    let waiting = Waiting::new(Mutex::new(Some(HashMap::new())));
    tokio::spawn(write(to, out));
    tokio::spawn(read(from, waiting.clone(), tell));
    let client = Client {
        lines,
        waiting,
        last: Arc::default(),
    };
    Ok((client, events))
}

/// How long a server may take to start, and the pause between looks.
const START: Duration = Duration::from_secs(8);
const LOOK: Duration = Duration::from_millis(10);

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

/// Connects to the server of this cheaphand folder. Where none runs, starts `program serve` in the
/// background; it leaves by itself once nobody needs it. A server of another build is asked to
/// make way, which it does unless a session is at work there. `log` takes what the server says.
pub async fn reach(
    home: &Path,
    program: &Path,
    log: Option<std::fs::File>,
) -> Result<(Client, Events), NoServer> {
    if let Ok((client, events)) = connect(home).await {
        let info = client.info().await.unwrap_or_default();
        if info.build == build_of(program) && info.protocol == PROTOCOL {
            return Ok((client, events));
        }
        if !client.stop(false).await.unwrap_or(true) {
            return Err(NoServer::Busy);
        }
    }
    let start = || -> io::Result<()> {
        let mut c = tokio::process::Command::new(program);
        c.args(["serve", "--leave"]);
        c.stdin(Stdio::null()).stdout(Stdio::null());
        c.stderr(match &log {
            Some(f) => Stdio::from(f.try_clone()?),
            None => Stdio::null(),
        });
        c.spawn().map(drop)
    };
    let from = Instant::now();
    let mut started: Option<Instant> = None;
    while from.elapsed() < START {
        // An old server may still be on its way out, holding the lock, so start again now and then.
        if started.is_none_or(|s| s.elapsed() > Duration::from_millis(500)) {
            start()?;
            started = Some(Instant::now());
        }
        if let Ok(c) = connect(home).await {
            return Ok(c);
        }
        sleep(LOOK).await;
    }
    Err(NoServer::Silent)
}

async fn write(mut to: OwnedWriteHalf, mut lines: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = lines.recv().await {
        if to.write_all(line.as_bytes()).await.is_err() {
            return;
        }
    }
}

async fn read(
    mut from: OwnedReadHalf,
    waiting: Waiting,
    tell: mpsc::UnboundedSender<(String, Happened)>,
) {
    let mut lines = Lines::default();
    let mut buf = vec![0; 65_536];
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        lines.feed(&buf[..n]);
        for frame in lines.take().iter().filter_map(|l| read_frame(l).ok()) {
            let (id, answer) = match frame {
                Frame::Event { session, happened } => {
                    let _ = tell.send((session, happened));
                    continue;
                }
                Frame::Reply { id, result } => (id, Ok(result)),
                Frame::Fault { id, error } => (id, Err(error)),
                Frame::Request { .. } | Frame::Other => continue,
            };
            let asked = whole(&waiting).as_mut().and_then(|w| w.remove(&id));
            if let Some(back) = asked {
                let _ = back.send(answer);
            }
        }
    }
    whole(&waiting).take();
}

impl Client {
    /// Sends a request. It is on its way before this returns, so requests keep their order whether
    /// or not anyone waits for the answers.
    pub fn call(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + use<> {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (back, answer) = oneshot::channel();
        if let Some(w) = whole(&self.waiting).as_mut() {
            w.insert(id, back);
        }
        let sent = self.lines.send(request_line(id, method, params)).is_ok();
        async move {
            if sent {
                answer.await.unwrap_or_else(|_| Err(gone()))
            } else {
                Err(gone())
            }
        }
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

    /// Closes the session for everybody.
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
