//! One client's connection.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cheaphand_protocol::Lines;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::hub::Note;

/// A client that sends a longer line, or reads so slowly that this much waits, is dropped.
const MOST_HELD: usize = 256 << 20;

/// The way to a client.
#[derive(Clone)]
pub(crate) struct Sender {
    out: mpsc::UnboundedSender<Arc<str>>,
    held: Arc<AtomicUsize>,
}

impl Sender {
    /// Sends a line. `false` says that the client is gone, or too slow to go on with.
    pub fn send(&self, line: &Arc<str>) -> bool {
        let before = self.held.fetch_add(line.len(), Ordering::Relaxed);
        before < MOST_HELD && self.out.send(line.clone()).is_ok()
    }
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The hub's end of a connection. Without it the connection closes, once what waits is sent.
pub(crate) struct Peer {
    to: Sender,
    writer: JoinHandle<()>,
    reader: AbortOnDrop,
    /// The sessions it gets the events of.
    pub watching: Vec<String>,
}

impl Peer {
    pub fn new(id: u64, socket: UnixStream, hub: mpsc::UnboundedSender<Note>) -> Self {
        let (out, mut lines) = mpsc::unbounded_channel::<Arc<str>>();
        let held = Arc::new(AtomicUsize::new(0));
        let (mut from, mut to) = socket.into_split();
        let sent = held.clone();
        let writer = tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if to.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
                sent.fetch_sub(line.len(), Ordering::Relaxed);
            }
            let _ = to.shutdown().await;
        });
        let reader = tokio::spawn(async move {
            let mut lines = Lines::default();
            let mut buf = vec![0; 65_536];
            while let Ok(n @ 1..) = from.read(&mut buf).await {
                lines.feed(&buf[..n]);
                for text in lines.take() {
                    let _ = hub.send(Note::Line { peer: id, text });
                }
                if lines.len() > MOST_HELD {
                    break;
                }
            }
            let _ = hub.send(Note::Left { peer: id });
        });
        Self {
            to: Sender { out, held },
            writer,
            reader: AbortOnDrop(reader),
            watching: Vec::new(),
        }
    }

    pub fn send(&self, line: &Arc<str>) -> bool {
        self.to.send(line)
    }

    /// Closes the connection, and waits until what was sent is on its way.
    pub async fn close(self) {
        let Self {
            to, writer, reader, ..
        } = self;
        drop((to, reader));
        let _ = writer.await;
    }

    pub fn sender(&self) -> Sender {
        self.to.clone()
    }
}
