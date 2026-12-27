//! The local server: sessions that any number of front ends can watch, behind a socket that only
//! the user can open.

mod beside;
mod between;
mod carry;
mod files;
mod folder;
mod handed;
mod hub;
mod intents;
mod live;
mod names;
mod notes;
mod pages;
mod peer;
mod plugins;
mod pulls;
mod questions;
mod reviews;
mod shells;
mod tree;

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use cheaphand_core::{
    Env, delete_copies, end_leftovers, make_home, own_env, settle_all, sweep_moves, sweep_output,
};
use cheaphand_protocol::socket_path;
use rustix::fs::Mode;
use rustix::process::{Resource, getrlimit, setrlimit, setsid, umask};
use thiserror::Error;
use tokio::net::{TcpListener, UnixListener};
use tokio::signal::unix::{SignalKind, signal};
use uuid::Uuid;

use crate::folder::RECEIVED;
use crate::hub::Port;

/// How often what is no longer needed is looked for.
const SWEEP: Duration = Duration::from_secs(86_400 / 4);

#[derive(Debug, Clone)]
pub struct Serving {
    pub home: PathBuf,
    /// Leave once nobody is connected and nothing is at work, as a server that a front end started
    /// for itself does.
    pub leave: bool,
    /// Listen on this port of the machine's own address as well, for one that is forwarded by hand.
    /// 0 takes any that is free.
    pub port: Option<u16>,
    /// What `server.info` says of this program, for a front end to tell another build by.
    pub build: String,
}

#[derive(Debug, Error)]
pub enum ServeError {
    #[error("A server is running already.")]
    Running,
    #[error("The port {port} can't be opened: {source}.")]
    Port { port: u16, source: io::Error },
    /// A system allows the path of a socket about a hundred bytes, macOS a few less than Linux.
    #[error(
        "{} has too long a path for the server's socket. Set $CHEAPHAND_HOME to a shorter one.", home.display()
    )]
    TooLong { home: PathBuf },
    #[error("{}: {source}.", path.display())]
    Io { path: PathBuf, source: io::Error },
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> ServeError {
    let path = path.to_owned();
    |source| ServeError::Io { path, source }
}

/// Removes the socket at the end.
struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Where the token for the port is kept. It stays the same from one start to the next.
pub fn token_path(home: &Path) -> PathBuf {
    home.join(cheaphand_core::TOKEN)
}

/// Whoever is on this machine can reach a port, so only one who knows the token gets in.
fn token_of(home: &Path) -> Result<String, ServeError> {
    let path = token_path(home);
    let kept = fs::read_to_string(&path).unwrap_or_default();
    let mut token = kept.trim().to_owned();
    if token.len() < 32 {
        token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let _ = fs::remove_file(&path);
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(format!("{token}\n").as_bytes()))
            .map_err(at(&path))?;
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(at(&path))?;
    Ok(token)
}

async fn open_port(home: &Path, n: u16, token: String) -> Result<Port, ServeError> {
    // Connections of a server that just left may hold it for a moment, on a Mac above all.
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, n)).await {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && tries < 30 => tries += 1,
            r => break r,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let listener = listener.map_err(|source| ServeError::Port { port: n, source })?;
    if let Ok(a) = listener.local_addr() {
        eprintln!(
            "Port {}, for whoever has the token in {}.",
            a.port(),
            token_path(home).display()
        );
    }
    Ok(Port { listener, token })
}

/// Waits for the lock of a server that is on its way out, and `Err(None)` says that it stays. A
/// server that just stopped can also have a command starting, whose process holds it for a moment.
///
/// It stands in line for it rather than looking now and then: a window of an earlier version starts
/// its own server again as soon as that is gone, and nobody could come to a newer one.
async fn its_turn(lock: File) -> Result<File, Option<io::Error>> {
    match lock.try_lock() {
        Ok(()) => return Ok(lock),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(e)) => return Err(Some(e)),
    }
    let (tell, got) = tokio::sync::oneshot::channel();
    // If it stays, this one waits until the program ends.
    std::thread::spawn(move || {
        let r = lock.lock();
        let _ = tell.send(r.map(|()| lock));
    });
    match tokio::time::timeout(STILL_HELD, got).await {
        Ok(Ok(r)) => r.map_err(Some),
        _ => Err(None),
    }
}

/// Files that clients sent stay for this long.
const RECEIVED_STAYS: Duration = Duration::from_secs(30 * 24 * 3600);
/// How long a lock may outlast its server.
const STILL_HELD: Duration = Duration::from_secs(1);

fn sweep_received(home: &Path) {
    let files = fs::read_dir(home.join(RECEIVED))
        .into_iter()
        .flatten()
        .flatten();
    for f in files {
        let old = f
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > RECEIVED_STAYS));
        if old {
            let _ = fs::remove_file(f.path());
        }
    }
}

/// How many files may be open at once. Each command at work takes a few, and a Mac lets a program
/// have 256 unless that asks for more, of which it gives as many as this.
const MOST_FILES: u64 = 10_240;

/// Serves until told to stop. The lock, not the socket file, says whether a server runs, so a file
/// that a crash left behind is no obstacle.
pub async fn serve(s: Serving) -> Result<(), ServeError> {
    serve_in(s, own_env()).await
}

/// The same with another environment than this program's, in which the user's folders are found.
pub async fn serve_in(s: Serving, env: Env) -> Result<(), ServeError> {
    make_home(&s.home);
    let mut files = getrlimit(Resource::Nofile);
    if files.current.is_some_and(|n| n < MOST_FILES) {
        files.current = Some(files.maximum.map_or(MOST_FILES, |n| n.min(MOST_FILES)));
        let _ = setrlimit(Resource::Nofile, files);
    }
    if s.leave {
        // The terminal of the front end that started it isn't its own.
        let _ = setsid();
    }
    let path = s.home.join("server.lock");
    let lock = its_turn(File::create(&path).map_err(at(&path))?)
        .await
        .map_err(|e| e.map_or(ServeError::Running, at(&path)))?;
    end_leftovers(&s.home);
    let path = socket_path(&s.home);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(at(&path)(e)),
        _ => {}
    }
    // Whoever finds the server there finds the token too.
    let port = match s.port {
        Some(n) => Some((n, token_of(&s.home)?)),
        None => None,
    };
    // Whoever can open it can run commands as the user, so nobody else ever may. The mask is the
    // whole program's, so it leaves alone what a folder needs that another thread makes meanwhile.
    let old = umask(Mode::from_raw_mode(0o077));
    let bound = UnixListener::bind(&path);
    umask(old);
    let listener = bound.map_err(|e| match e.kind() {
        io::ErrorKind::InvalidInput => ServeError::TooLong {
            home: s.home.clone(),
        },
        _ => at(&path)(e),
    })?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(at(&path))?;
    let _socket = Socket(path.clone());
    let port = match port {
        Some((n, token)) => Some(open_port(&s.home, n, token).await?),
        None => None,
    };
    let (home, of) = (s.home.clone(), env.clone());
    let own = s.home.clone();
    // A server can stay for months.
    let sweeps = tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            delete_copies(&of, &own);
            settle_all(&of, &own);
        })
        .await;
        loop {
            let home = home.clone();
            let swept = tokio::task::spawn_blocking(move || {
                sweep_output(&home);
                sweep_moves(&home);
                sweep_received(&home);
            });
            let _ = swept.await;
            tokio::time::sleep(SWEEP).await;
        }
    });
    let mut signals = Vec::new();
    for kind in [
        SignalKind::interrupt(),
        SignalKind::terminate(),
        SignalKind::hangup(),
    ] {
        signals.push(signal(kind).map_err(at(&path))?);
    }
    hub::run(s, env, listener, port, signals).await;
    sweeps.abort();
    drop(lock);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An open window of an earlier version starts its own server as soon as the last one is gone.
    #[tokio::test]
    async fn the_server_that_waited_comes_before_one_that_starts_later() {
        let dir = tempfile::tempdir().unwrap();
        let file = || File::create(dir.path().join("server.lock")).unwrap();
        for _ in 0..5 {
            let old = file();
            old.lock().unwrap();
            let next = tokio::spawn(its_turn(file()));
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(old);
            // The machine may have much to do.
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(file().try_lock().is_err());
            next.await.unwrap().unwrap();
        }
        let stays = file();
        stays.lock().unwrap();
        assert!(matches!(its_turn(file()).await, Err(None)));
    }
}
