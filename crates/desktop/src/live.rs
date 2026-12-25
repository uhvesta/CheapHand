//! The server of this computer, and the files beside it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cheaphand_client::{Client, Place, Said, join};
use cheaphand_view::Notice;
use serde_json::Value;
use tca::{BoxFuture, Sender};
use tokio::sync::mpsc::UnboundedSender;

use crate::desk::Action;
use crate::world::{Desktop, Link, Server};

/// How often the server may end within a minute before that is said.
const TRIES: usize = 3;
/// The pause before the next try.
const PAUSE: Duration = Duration::from_secs(3);

/// Reaches the server of a place, starts it where none runs, and joins it again when it is lost.
pub struct LiveServer {
    place: Place,
    log: Option<File>,
    client: Arc<Mutex<Option<Client>>>,
}

fn whole(c: &Mutex<Option<Client>>) -> MutexGuard<'_, Option<Client>> {
    c.lock().unwrap_or_else(PoisonError::into_inner)
}

impl LiveServer {
    pub fn new(place: Place, log: Option<File>) -> Self {
        Self {
            place,
            log,
            client: Arc::default(),
        }
    }

    /// Leaves the server once everything that was asked for is said.
    pub fn end(&self) -> impl Future<Output = ()> + Send + use<> {
        let client = whole(&self.client).take();
        async move {
            if let Some(c) = client {
                c.end().await;
            }
        }
    }
}

impl Server for LiveServer {
    fn link(&self, tell: Sender<Action>) -> BoxFuture<()> {
        let place = self.place.clone();
        let log = self.log.as_ref().and_then(|l| l.try_clone().ok());
        let slot = self.client.clone();
        Box::pin(async move {
            let say = |l| tell.send(Action::Link(l));
            let mut ends: Vec<Instant> = Vec::new();
            loop {
                let log = log.as_ref().and_then(|l| l.try_clone().ok());
                match join(&place, None, false, log).await {
                    Ok((client, mut events)) => {
                        let mut cut = client.cut();
                        let far = client.far().is_some();
                        *whole(&slot) = Some(client);
                        say(Link::Cut(None));
                        say(Link::Up);
                        loop {
                            tokio::select! {
                                biased;
                                Ok(()) = cut.changed(), if far => {
                                    let why = cut.borrow_and_update().clone();
                                    say(Link::Cut(why));
                                }
                                e = events.recv() => {
                                    let Some((session, h)) = e else { break };
                                    tell.ready().await;
                                    say(Link::Happened(session, h));
                                }
                            }
                        }
                        *whole(&slot) = None;
                        say(Link::Lost);
                    }
                    Err(e) => {
                        say(Link::Unreachable(e.to_string()));
                        tokio::time::sleep(PAUSE).await;
                    }
                }
                ends.retain(|t| t.elapsed() < Duration::from_mins(1));
                ends.push(Instant::now());
                if ends.len() > TRIES {
                    let why = "The server keeps ending. Run `cheaphand serve` to see why.";
                    say(Link::Unreachable(why.to_owned()));
                    tokio::time::sleep(PAUSE).await;
                }
            }
        })
    }

    fn call(&self, method: &str, params: Value) -> BoxFuture<Result<Value, String>> {
        let answer = whole(&self.client).as_ref().map(|c| c.call(method, params));
        Box::pin(async move {
            match answer {
                Some(a) => a.await.map_err(|e| e.message),
                None => Err("The server is gone.".to_owned()),
            }
        })
    }
}

/// What the window's own thread has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Chore {
    Copy(String),
    Notify(u64, Notice),
}

pub struct LiveDesktop {
    home: PathBuf,
    from: Instant,
    chores: UnboundedSender<Chore>,
}

impl LiveDesktop {
    pub fn new(home: &Path, chores: UnboundedSender<Chore>) -> Self {
        Self {
            home: home.to_owned(),
            from: Instant::now(),
            chores,
        }
    }
}

impl Desktop for LiveDesktop {
    fn now(&self) -> u64 {
        // The first moment isn't 0, which stands for "never" here and there.
        self.from.elapsed().as_millis() as u64 + 10_000
    }

    fn copy(&self, text: String) {
        let _ = self.chores.send(Chore::Copy(text));
    }

    fn notify(&self, talk: u64, notice: Notice) {
        let _ = self.chores.send(Chore::Notify(talk, notice));
    }

    fn said(&self, cwd: &str) -> Vec<String> {
        Said::open(&self.home, cwd).1
    }

    fn say(&self, cwd: &str, text: &str) {
        // A history that can't be written is no reason to stop.
        let _ = Said::open(&self.home, cwd).0.add(text);
    }
}
