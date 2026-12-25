//! The connection itself: lines out, frames in. One to a server far away is taken up again when
//! its wire is cut, without losing a line or giving one twice.

use std::collections::HashMap;
use std::future::pending;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use cheaphand_protocol::link::{BEGIN, Begin, END, Got, MADE, Made, Outbox, PING, PONG, link_line};
use cheaphand_protocol::{Frame, Happened, Lines, RpcError, read_frame};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::time::{Instant, interval, sleep, timeout};

use crate::asks::Asker;
use crate::far::{Asks, Lost, Place};

/// How often a client far away says how many lines it has.
const PINGS: Duration = Duration::from_secs(5);
/// After this long with nothing coming or going, though pings are answered, the wire is cut.
const SILENCE: Duration = Duration::from_secs(20);
/// What is on its way may lie in some buffer on a slow wire, and the answer to a ping behind it.
/// Even the slowest carries this many bytes a second, and nothing takes longer than the most.
const SLOWEST: u64 = 8 << 10;
const MOST_SILENCE: Duration = Duration::from_secs(300);
/// How much may come before its receipt is told ahead of time.
const UNTOLD: usize = 1 << 20;
/// How much is written at once, so that a long line on a slow wire shows that it moves.
const PIECE: usize = 16 << 10;
/// The longest pause between two tries.
const PAUSE: Duration = Duration::from_secs(15);
/// That after a try that ended at the door.
const DOOR: Duration = Duration::from_mins(5);
/// How long the server may take to answer the first line.
const HELLO: Duration = Duration::from_secs(20);
/// How long it may take to let go of a client that leaves.
const GOODBYE: Duration = Duration::from_secs(3);

pub(crate) type Back = oneshot::Sender<Result<Value, RpcError>>;
pub(crate) type Tell = mpsc::UnboundedSender<(String, Happened)>;

/// What passes between the client's handles and the task that has the wire.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    out: Mutex<Out>,
    more: Notify,
    /// Who waits for the answer to which request, or nothing once the server is gone.
    waiting: Mutex<Option<HashMap<u64, Back>>>,
    /// Whom `ssh` may ask at the next try, and whether the last one ended at the door.
    asker: Mutex<Option<Arc<Asker>>>,
    door: AtomicBool,
}

#[derive(Debug, Default)]
struct Out {
    lines: Outbox,
    /// The client leaves once all is said.
    leaves: bool,
    /// Tell the server at once how much is here.
    tell: bool,
    /// Something went out since the last look.
    moved: bool,
}

fn whole<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn new(far: bool) -> Self {
        let s = Self::default();
        whole(&s.out).lines = Outbox::new(far);
        *whole(&s.waiting) = Some(HashMap::new());
        s
    }

    /// Puts a line on its way, with who waits for the answer. `false` once the server is gone.
    pub fn send(&self, line: String, waits: Option<(u64, Back)>) -> bool {
        {
            let mut w = whole(&self.waiting);
            let Some(w) = w.as_mut() else { return false };
            if let Some((id, back)) = waits {
                w.insert(id, back);
            }
            whole(&self.out).lines.push(line.into());
        }
        self.more.notify_one();
        true
    }

    pub fn leave(&self) {
        whole(&self.out).leaves = true;
        self.more.notify_one();
    }

    /// Has a wire that is cut taken up again now.
    pub fn knock(&self, asker: Option<Arc<Asker>>) {
        *whole(&self.asker) = asker;
        self.more.notify_one();
    }

    pub fn at_the_door(&self) -> bool {
        self.door.load(Ordering::Relaxed)
    }

    fn leaves(&self) -> bool {
        whole(&self.out).leaves
    }

    /// Nobody gets an answer any more.
    fn end(&self) {
        whole(&self.waiting).take();
    }

    fn take_in(&self, frame: Frame, tell: &Tell) {
        let (id, answer) = match frame {
            Frame::Event { session, happened } => {
                let _ = tell.send((session, happened));
                return;
            }
            Frame::Reply { id, result } => (id, Ok(result)),
            Frame::Fault { id, error } => (id, Err(error)),
            Frame::Request { .. } | Frame::Other => return,
        };
        let asked = whole(&self.waiting).as_mut().and_then(|w| w.remove(&id));
        if let Some(back) = asked {
            let _ = back.send(answer);
        }
    }
}

/// The two ends of a wire, and the program that carries it, if one does.
pub(crate) struct Wire {
    pub from: Box<dyn AsyncRead + Send + Unpin>,
    pub to: Box<dyn AsyncWrite + Send + Unpin>,
    pub lines: Lines,
    pub carrier: Option<Child>,
}

impl Wire {
    pub fn new(
        from: impl AsyncRead + Send + Unpin + 'static,
        to: impl AsyncWrite + Send + Unpin + 'static,
    ) -> Self {
        Self {
            from: Box::new(from),
            to: Box::new(to),
            lines: Lines::default(),
            carrier: None,
        }
    }

    /// The next lines that come, or nothing once the wire is cut.
    pub async fn next(&mut self) -> Option<Vec<String>> {
        let mut buf = vec![0; 65_536];
        loop {
            let got = self.lines.take();
            if !got.is_empty() {
                return Some(got);
            }
            match self.from.read(&mut buf).await {
                Ok(n @ 1..) => self.lines.feed(&buf[..n]),
                _ => return None,
            }
        }
    }
}

/// The state of a connection to a server far away.
pub(crate) struct Link {
    /// Its name, the same on every wire.
    pub name: String,
    /// How many lines came.
    got: Mutex<u64>,
}

impl Link {
    pub fn new(name: String) -> Self {
        Self {
            name,
            got: Mutex::new(0),
        }
    }

    /// Introduces the client. What came behind the answer stays in the wire.
    pub async fn begin(&self, wire: &mut Wire, token: &str) -> Result<Made, Lost> {
        let begin = Begin {
            link: self.name.clone(),
            got: *whole(&self.got),
            token: token.to_owned(),
        };
        let line = link_line(BEGIN, begin);
        let cut = || Lost::Cut("The connection was closed.".to_owned());
        let sent = async {
            wire.to.write_all(line.as_bytes()).await?;
            wire.to.flush().await
        };
        sent.await.map_err(|_| cut())?;
        let answer = async {
            loop {
                let mut lines = wire.next().await.ok_or_else(cut)?.into_iter();
                let Some(first) = lines.next() else { continue };
                // The rest belongs to what follows.
                let mut rest = lines.fold(String::new(), |s, l| s + &l + "\n").into_bytes();
                rest.extend(std::mem::take(&mut wire.lines).into_rest());
                wire.lines.feed(&rest);
                return Ok(first);
            }
        };
        let first = timeout(HELLO, answer)
            .await
            .map_err(|_| Lost::Cut("The server doesn't answer.".to_owned()))??;
        match read_frame(&first) {
            Ok(Frame::Request { method, params, .. }) if method == MADE => {
                serde_json::from_value(params).map_err(|_| cut())
            }
            Ok(Frame::Fault { error, .. }) => Err(Lost::Refused(error.message)),
            _ => Err(Lost::Refused(
                "What answers there isn't cheaphand's server.".to_owned(),
            )),
        }
    }
}

/// How the time on a wire ended.
enum End {
    Cut,
    Left,
}

/// Sends what there is to send, and at the end that the client leaves.
async fn write(s: &Shared, link: Option<&Link>, to: &mut (dyn AsyncWrite + Send + Unpin)) -> End {
    loop {
        let mut left = false;
        let mut counts = false;
        let line: Option<Arc<str>> = {
            let mut o = whole(&s.out);
            let tell = std::mem::take(&mut o.tell);
            match link.filter(|_| tell) {
                Some(l) => {
                    let got = *whole(&l.got);
                    Some(link_line(PING, Got { got }).into())
                }
                None => o.lines.take().inspect(|_| counts = true).or_else(|| {
                    left = o.leaves;
                    left.then(|| link.map(|_| link_line(END, Got::default()).into()))?
                }),
            }
        };
        if let Some(line) = &line {
            for piece in line.as_bytes().chunks(PIECE) {
                if to.write_all(piece).await.is_err() || to.flush().await.is_err() {
                    return End::Cut;
                }
                // A ping always finds room somewhere on the way, so that it went says nothing.
                if counts {
                    whole(&s.out).moved = true;
                }
            }
        }
        if left {
            let _ = to.shutdown().await;
            return End::Left;
        }
        if line.is_none() {
            s.more.notified().await;
        }
    }
}

async fn read(
    s: &Shared,
    link: Option<&Link>,
    from: &mut (dyn AsyncRead + Send + Unpin),
    lines: &mut Lines,
    tell: &Tell,
) {
    let mut buf = vec![0; 65_536];
    let mut untold = 0;
    loop {
        for text in lines.take() {
            let Ok(frame) = read_frame(&text) else {
                continue;
            };
            if let Frame::Request { method, params, .. } = &frame
                && link.is_some()
                && method.starts_with("link.")
            {
                if method == PONG {
                    let g: Got = serde_json::from_value(params.clone()).unwrap_or_default();
                    whole(&s.out).lines.got(g.got);
                }
                continue;
            }
            if let Some(l) = link {
                *whole(&l.got) += 1;
            }
            s.take_in(frame, tell);
        }
        let Ok(n @ 1..) = from.read(&mut buf).await else {
            return;
        };
        lines.feed(&buf[..n]);
        untold += n;
        let mut o = whole(&s.out);
        o.moved = true;
        if untold > UNTOLD {
            untold = 0;
            o.tell = true;
            drop(o);
            s.more.notify_one();
        }
    }
}

/// Asks now and then whether the other end is still there. Ends when it isn't, and when the
/// machine has slept, as no wire outlives that for long.
async fn watch(s: &Shared) {
    let mut ticks = interval(PINGS);
    let (mut moved, mut clock, mut wall) = (Instant::now(), Instant::now(), SystemTime::now());
    loop {
        ticks.tick().await;
        let slept = wall
            .elapsed()
            .unwrap_or_default()
            .saturating_sub(clock.elapsed());
        (clock, wall) = (Instant::now(), SystemTime::now());
        let mut o = whole(&s.out);
        if std::mem::take(&mut o.moved) {
            moved = Instant::now();
        }
        let most = SILENCE + Duration::from_secs(o.lines.held() as u64 / SLOWEST);
        if slept > SILENCE || moved.elapsed() > most.min(MOST_SILENCE) {
            return;
        }
        o.tell = true;
        drop(o);
        s.more.notify_one();
    }
}

async fn on(s: &Shared, link: Option<&Link>, wire: &mut Wire, tell: &Tell) -> End {
    let Wire {
        from, to, lines, ..
    } = wire;
    let mut reads = std::pin::pin!(read(s, link, from.as_mut(), lines, tell));
    let quiet = async {
        match link {
            Some(_) => watch(s).await,
            None => pending().await,
        }
    };
    let end = tokio::select! {
        () = &mut reads => End::Cut,
        () = quiet => End::Cut,
        e = write(s, link, to.as_mut()) => e,
    };
    if matches!(end, End::Left) {
        // Once the server has let go of the client, it has read all that was said.
        let _ = timeout(GOODBYE, reads).await;
    }
    end
}

/// Runs a connection to its end on the one wire it has.
pub(crate) async fn run_here(s: Arc<Shared>, mut wire: Wire, tell: Tell) {
    on(&s, None, &mut wire, &tell).await;
    s.end();
}

/// Runs a connection on one wire after another, until the client leaves or the server has
/// forgotten it. `cut` says why there is none at the moment.
pub(crate) async fn run_far(
    s: Arc<Shared>,
    link: Link,
    mut wire: Wire,
    place: Place,
    cut: watch::Sender<Option<String>>,
    tell: Tell,
) {
    'wires: loop {
        if matches!(on(&s, Some(&link), &mut wire, &tell).await, End::Left) {
            break;
        }
        drop(wire);
        cut.send_replace(Some(String::new()));
        let mut pause = Duration::ZERO;
        wire = loop {
            if s.leaves() {
                break 'wires;
            }
            tokio::select! {
                () = sleep(pause) => {}
                // Someone who does something wants it to be there again.
                () = s.more.notified() => {}
            }
            pause = (pause * 2).clamp(Duration::from_secs(1), PAUSE);
            let asks = whole(&s.asker).take().map_or(Asks::Nobody, Asks::Window);
            let taken = place.wire(&link, &asks).await;
            let door = matches!(taken, Err(Lost::Door(_) | Lost::Changed(_)));
            s.door.store(door, Ordering::Relaxed);
            match taken {
                Ok((w, made)) => {
                    if made.known && whole(&s.out).lines.resume(made.got) {
                        break w;
                    }
                    break 'wires;
                }
                Err(Lost::Cut(why) | Lost::NoName(why)) => {
                    cut.send_replace(Some(why));
                }
                Err(Lost::Door(why) | Lost::Changed(why)) => {
                    cut.send_replace(Some(why));
                    // Nobody likes who knocks again and again with the wrong key.
                    pause = DOOR;
                }
                Err(_) => break 'wires,
            }
        };
        cut.send_replace(None);
    }
    s.end();
}
