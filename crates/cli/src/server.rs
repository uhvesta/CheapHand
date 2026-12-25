//! `cheaphand serve` and `cheaphand stop`.

use std::path::{Path, PathBuf};

use cheaphand_client::{build_of, connect};
use cheaphand_protocol::socket_path;
use cheaphand_server::{Serving, serve as run};

use crate::{Here, Stop, say};

/// This program's own file.
pub(crate) fn program() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| Path::new("cheaphand").to_owned())
}

pub(crate) async fn serve(h: &Here, leave: bool, port: Option<u16>) -> Result<(), Stop> {
    let home = h.config.home.clone();
    if !leave {
        say(format!(
            "cheaphand serves on {}. Ctrl-C stops it.",
            socket_path(&home).display()
        ));
    }
    Ok(run(Serving {
        home,
        leave,
        port,
        build: build_of(&program()),
    })
    .await?)
}

pub(crate) async fn stop(h: &Here) -> Result<(), Stop> {
    let Ok((client, mut events)) = connect(&h.config.home).await else {
        say("There is no server running.");
        return Ok(());
    };
    client.stop(true).await?;
    // It is gone once the connection ends.
    while events.recv().await.is_some() {}
    Ok(())
}

/// The ids of the sessions that are open.
pub(crate) async fn open_sessions(h: &Here) -> Vec<String> {
    let Ok((client, _events)) = connect(&h.config.home).await else {
        return Vec::new();
    };
    let list = client.sessions("").await.unwrap_or_default();
    let open = list.sessions.into_iter().filter(|s| s.open);
    open.map(|s| s.id).collect()
}
