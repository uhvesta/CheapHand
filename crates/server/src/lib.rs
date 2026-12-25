//! The local server: sessions that any number of front ends can watch, behind a socket that only
//! the user can open.

mod folder;
mod hub;
mod live;
mod peer;

use std::fs::{self, File, TryLockError};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use cheaphand_core::{make_home, sweep_output};
use cheaphand_protocol::socket_path;
use rustix::fs::Mode;
use rustix::process::{setsid, umask};
use thiserror::Error;
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};

#[derive(Debug, Clone)]
pub struct Serving {
    pub home: PathBuf,
    /// Leave once nobody is connected and nothing is at work, as a server that a front end started
    /// for itself does.
    pub leave: bool,
    /// What `server.info` says of this program, for a front end to tell another build by.
    pub build: String,
}

#[derive(Debug, Error)]
pub enum ServeError {
    #[error("A server is running already.")]
    Running,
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

/// Serves until told to stop. The lock, not the socket file, says whether a server runs, so a file
/// that a crash left behind is no obstacle.
pub async fn serve(s: Serving) -> Result<(), ServeError> {
    make_home(&s.home);
    if s.leave {
        // The terminal of the front end that started it isn't its own.
        let _ = setsid();
    }
    let path = s.home.join("server.lock");
    let lock = File::create(&path).map_err(at(&path))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(ServeError::Running),
        Err(TryLockError::Error(e)) => return Err(at(&path)(e)),
    }
    let path = socket_path(&s.home);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(at(&path)(e)),
        _ => {}
    }
    // Whoever can open it can run commands as the user, so nobody else ever may. The mask is the
    // whole program's, so it leaves alone what a folder needs that another thread makes meanwhile.
    let old = umask(Mode::from_raw_mode(0o077));
    let bound = UnixListener::bind(&path);
    umask(old);
    let listener = bound.map_err(at(&path))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(at(&path))?;
    let _socket = Socket(path.clone());
    let home = s.home.clone();
    tokio::task::spawn_blocking(move || sweep_output(&home));
    let mut signals = Vec::new();
    for kind in [
        SignalKind::interrupt(),
        SignalKind::terminate(),
        SignalKind::hangup(),
    ] {
        signals.push(signal(kind).map_err(at(&path))?);
    }
    hub::run(s, listener, signals).await;
    drop(lock);
    Ok(())
}
