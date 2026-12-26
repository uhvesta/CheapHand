//! One client, and the wire that it is on. A client that asked for it with `link.begin` stays when
//! its wire is cut, and goes on with the next one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cheaphand_protocol::Lines;
use cheaphand_protocol::link::{Begin, Got, Outbox, PONG, link_line};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::hub::Note;

/// A client that sends a longer line, or reads so slowly that this much waits, is dropped.
const MOST_HELD: usize = 256 << 20;
/// How much waits for one whose wire is cut.
const MOST_AWAY: usize = 32 << 20;
/// The longest line of one that hasn't shown the token.
const MOST_STRANGE: usize = 16 << 10;
/// How soon that one has to show it, and how long one that lost its wire may take to come back.
const INTRODUCTION: Duration = Duration::from_secs(10);
const AWAY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
struct Out {
    lines: Outbox,
    /// Lines of the connection itself, which go first and aren't counted.
    own: Vec<String>,
    /// Counts the wires. What still runs for an earlier one takes no lines any more.
    wire: u64,
    away: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    out: Mutex<Out>,
    more: Notify,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Out> {
        self.out.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The way to a client.
#[derive(Clone)]
pub(crate) struct Sender(Arc<Shared>);

impl Sender {
    /// Sends a line. `false` says that the client is gone, or too slow to go on with.
    pub fn send(&self, line: &Arc<str>) -> bool {
        let mut o = self.0.lock();
        let most = if o.away { MOST_AWAY } else { MOST_HELD };
        if o.closed || o.lines.held() >= most {
            return false;
        }
        o.lines.push(line.clone());
        drop(o);
        self.0.more.notify_one();
        true
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

type Outgoing = Box<dyn AsyncWrite + Send + Unpin>;

/// The hub's end of a connection. Without it the connection closes, once what waits is sent.
pub(crate) struct Peer {
    to: Arc<Shared>,
    /// The writing end of the wire, until it is known which lines go there first.
    wire: Option<Outgoing>,
    writer: Option<JoinHandle<()>>,
    /// `None` when the wire was cut.
    reader: Option<AbortOnDrop>,
    /// It has yet to show the token.
    strange: Arc<AtomicBool>,
    /// The name of a connection that outlives its wire, and how many lines came by it.
    link: Option<String>,
    /// The number of the client, which stays when it comes back by another wire.
    pub who: u64,
    pub taken: u64,
    /// When it was heard of last.
    heard: Instant,
    /// The sessions it gets the events of, and those whose writing it follows.
    pub watching: Vec<String>,
    /// It asked for the list of sessions, and hears when that changes.
    pub lists: bool,
    /// It shows the intents.
    pub intents: bool,
    /// The session whose end its user has before their eyes.
    pub looks: String,
    pub pairing: Vec<String>,
}

/// Sends what there is to send, as long as the wire holds.
async fn write(from: Arc<Shared>, wire: u64, mut to: Outgoing) {
    loop {
        let (line, closed) = {
            let mut o = from.lock();
            if o.wire != wire {
                return;
            }
            let line = if o.own.is_empty() {
                o.lines.take()
            } else {
                Some(o.own.remove(0).into())
            };
            (line, o.closed)
        };
        match line {
            Some(l) => {
                if to.write_all(l.as_bytes()).await.is_err() {
                    return;
                }
            }
            None if closed => {
                let _ = to.shutdown().await;
                return;
            }
            None => from.more.notified().await,
        }
    }
}

impl Peer {
    pub fn new(
        id: u64,
        mut from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
        strange: bool,
        hub: mpsc::UnboundedSender<Note>,
    ) -> Self {
        let strange = Arc::new(AtomicBool::new(strange));
        let unknown = strange.clone();
        let reader = tokio::spawn(async move {
            let mut lines = Lines::default();
            let mut buf = vec![0; 65_536];
            while let Ok(n @ 1..) = from.read(&mut buf).await {
                lines.feed(&buf[..n]);
                for text in lines.take() {
                    let _ = hub.send(Note::Line { peer: id, text });
                }
                let most = if unknown.load(Ordering::Relaxed) {
                    MOST_STRANGE
                } else {
                    MOST_HELD
                };
                if lines.len() > most {
                    break;
                }
            }
            let _ = hub.send(Note::Left { peer: id });
        });
        Self {
            to: Arc::default(),
            wire: Some(Box::new(to)),
            writer: None,
            reader: Some(AbortOnDrop(reader)),
            strange,
            link: None,
            who: id,
            taken: 0,
            heard: Instant::now(),
            watching: Vec::new(),
            lists: false,
            intents: false,
            looks: String::new(),
            pairing: Vec::new(),
        }
    }

    pub fn is_strange(&self) -> bool {
        self.strange.load(Ordering::Relaxed)
    }

    /// Whether this is the connection of that name.
    pub fn is(&self, link: &str) -> bool {
        self.link.as_deref() == Some(link)
    }

    /// Whether it is time to give it up: it didn't show the token soon, or didn't come back.
    pub fn overdue(&self) -> bool {
        let most = match (self.is_strange(), &self.link) {
            (true, _) => INTRODUCTION,
            (_, Some(_)) => AWAY,
            _ => return false,
        };
        self.heard.elapsed() > most
    }

    /// It said something. The lines of a client that knows no links go out from here on.
    pub fn heard(&mut self) {
        self.heard = Instant::now();
        self.speak();
    }

    fn speak(&mut self) {
        if let Some(to) = self.wire.take() {
            let wire = self.to.lock().wire;
            self.writer = Some(tokio::spawn(write(self.to.clone(), wire, to)));
        }
    }

    /// Makes it a connection that outlives its wire, or goes on with the one `old` that it was.
    /// `false` when some of the lines that the client wants aren't there any more.
    pub fn link(
        &mut self,
        begin: &Begin,
        old: Option<Self>,
        made: impl FnOnce(u64) -> String,
    ) -> bool {
        self.strange.store(false, Ordering::Relaxed);
        self.heard = Instant::now();
        self.link = Some(begin.link.clone());
        if let Some(mut old) = old {
            // Nothing may go out by the old wire any more.
            old.cut();
            self.to = std::mem::take(&mut old.to);
            self.taken = old.taken;
            self.who = old.who;
            self.watching = std::mem::take(&mut old.watching);
            self.lists = old.lists;
            self.intents = old.intents;
            self.looks = std::mem::take(&mut old.looks);
            self.pairing = std::mem::take(&mut old.pairing);
        }
        let mut o = self.to.lock();
        o.lines.keep();
        o.away = false;
        o.own.clear();
        o.own.push(made(self.taken));
        let there = o.lines.resume(begin.got);
        drop(o);
        self.speak();
        there
    }

    /// Says why it can't come in, and closes.
    pub fn refuse(mut self, why: &str) {
        self.to.lock().own.push(why.to_owned());
        self.speak();
    }

    /// The wire is gone. `false` when the client went with it.
    pub fn cut(&mut self) -> bool {
        if self.link.is_none() {
            return false;
        }
        self.wire = None;
        self.reader = None;
        if let Some(w) = self.writer.take() {
            w.abort();
        }
        let mut o = self.to.lock();
        o.away = true;
        o.wire += 1;
        true
    }

    /// The client has this many lines, and wants to know how many are here.
    pub fn ping(&mut self, got: u64) {
        if self.link.is_none() {
            return;
        }
        self.heard = Instant::now();
        let mut o = self.to.lock();
        o.lines.got(got);
        o.own.push(link_line(PONG, Got { got: self.taken }));
        drop(o);
        self.to.more.notify_one();
    }

    pub fn send(&self, line: &Arc<str>) -> bool {
        self.sender().send(line)
    }

    pub fn sender(&self) -> Sender {
        Sender(self.to.clone())
    }

    /// Closes the connection, and waits until what was sent is on its way.
    pub async fn close(mut self) {
        let writer = self.writer.take();
        drop(self);
        if let Some(w) = writer {
            let _ = w.await;
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.to.lock().closed = true;
        self.to.more.notify_one();
    }
}
