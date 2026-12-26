//! Many sessions at once: what they take while nothing goes on and while all are at work, and that
//! nothing is lost when the programs behind them are killed. There are 100, and `SESSIONS=1000` has
//! more. `cargo test --release -p cheaphand --test many -- --nocapture` tells the
//! numbers.

mod gauge;
mod pty;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{Command as Tell, Event, OpenSession};
use cheaphand_testkit::{Say, Script, World, bash, call, of_server, says};
use gauge::{Report, SLOWER, below, busy, kill, own};
use pty::{Window, program};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

/// They would count each other's work.
static ONE_BY_ONE: Mutex<()> = Mutex::const_new(());
const RUNTIME: &str = "copilot-runtime";
const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn how_many() -> usize {
    let usual = if SLOWER > 1 { 30 } else { 100 };
    std::env::var("SESSIONS").map_or(usual, |n| n.parse().unwrap())
}

/// What a session was told last, and how many results of tools came since.
fn asked(r: &Value) -> (String, usize) {
    let mut results = 0;
    for m in r["messages"].as_array().into_iter().flatten().rev() {
        match m["role"].as_str() {
            Some("tool") => results += 1,
            Some("user") => return (m["content"].to_string(), results),
            _ => {}
        }
    }
    (String::new(), results)
}

/// `work` is three commands with much output and a long answer, and `deep` a sub-agent that starts
/// another, which starts one more.
fn model(r: &Value) -> Say {
    let (said, results) = asked(r);
    let long = |w: &str| says(&format!("{}{w}.", "a word or two ".repeat(170))).paced(ms(2));
    // What a turn is told that goes on after its runtime was killed.
    if said.contains("cut off by an error") {
        return long("It is done");
    }
    if said.contains("work") {
        return match results {
            0..3 => bash("seq 1 2000; sleep 0.1"),
            _ if said.contains("part") => long("The part is done"),
            _ => long("It is done"),
        };
    }
    for (this, next) in [("deep", "level two"), ("level two", "level three")] {
        if said.contains(this) && results == 0 {
            return call("agent", json!({"task": next}));
        }
    }
    for server in ["own", "one"] {
        if said.contains(&format!("use {server}")) && results == 0 {
            return of_server(server, "add", json!({})).named("call");
        }
    }
    if said.contains("level three") && results == 0 {
        return bash("echo here is the floor");
    }
    says("I heard.")
}

#[derive(Default)]
struct Seen {
    ready: usize,
    idle: usize,
    tools: usize,
    answers: Vec<String>,
    wrong: Vec<String>,
}

struct Many {
    server: Child,
    client: Client,
    events: Events,
    ids: Vec<String>,
    seen: HashMap<String, Seen>,
}

impl Drop for Many {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

impl Many {
    async fn start(w: &World, rests: &str) -> Self {
        // A Mac lets a program open no more files than this, unless that asks for more.
        let server = Command::new("sh")
            .args(["-c", "ulimit -Sn 256; exec \"$0\" serve"])
            .arg(program())
            .env_clear()
            .envs(w.env())
            .env("CHEAPHAND_RESTS_AFTER", rests)
            .current_dir(w.path("work"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let from = Instant::now();
        let (client, events) = loop {
            match connect(&w.path("home")).await {
                // The one that was killed may have left its socket.
                Ok((c, e)) if c.info().await.is_ok() => break (c, e),
                _ => assert!(from.elapsed() < ms(10_000), "no server"),
            }
            tokio::time::sleep(ms(5)).await;
        };
        Self {
            server,
            client,
            events,
            ids: Vec::new(),
            seen: HashMap::new(),
        }
    }

    /// Opens these at once, and gives how long it took until the last one was ready.
    async fn open(&mut self, w: &World, resume: Vec<String>) -> Duration {
        let (from, n) = (Instant::now(), resume.len());
        let mut opening = JoinSet::new();
        for resume in resume {
            let c = self.client.clone();
            let o = OpenSession {
                cwd: w.path("work").display().to_string(),
                resume,
                ..OpenSession::default()
            };
            opening.spawn(async move { c.open(&o).await.unwrap().session });
        }
        self.ids = opening.join_all().await;
        self.until("ready", |s| s.ready > 0).await;
        assert_eq!(self.ids.len(), n);
        from.elapsed()
    }

    /// Waits until each session looks like this.
    async fn until(&mut self, what: &str, fits: impl Fn(&Seen) -> bool) {
        let most = ms(60_000 + 400 * self.ids.len() as u64) * SLOWER;
        let until = tokio::time::Instant::now() + most;
        let none = Seen::default();
        // It is only looked again at the one that something happened in.
        let mut missing: HashSet<_> = self.ids.iter().cloned().collect();
        missing.retain(|id| !fits(self.seen.get(id).unwrap_or(&none)));
        while !missing.is_empty() {
            let next = tokio::time::timeout_at(until, self.events.recv()).await;
            let Ok(Some((id, h))) = next else {
                let id = missing.iter().next().unwrap();
                let s = self.seen.get(id);
                panic!(
                    "{} never were {what}: {:?} {:?}",
                    missing.len(),
                    s.map(|s| (s.ready, s.idle, s.tools, s.answers.len())),
                    s.map(|s| &s.wrong)
                );
            };
            let s = self.seen.entry(id.clone()).or_default();
            if h.agent.is_none() {
                match h.event {
                    Event::Ready { .. } => s.ready += 1,
                    Event::Idle { .. } => s.idle += 1,
                    Event::ToolEnd { .. } => s.tools += 1,
                    Event::Answer { text } => s.answers.push(text),
                    Event::Error { text, .. } => s.wrong.push(text),
                    Event::Stopped => s.wrong.push("stopped".to_owned()),
                    _ => {}
                }
            }
            if missing.contains(&id) && fits(&self.seen[&id]) {
                missing.remove(&id);
            }
        }
    }

    fn say(&mut self, id: &str, text: &str) {
        let s = self.seen.entry(id.to_owned()).or_default();
        (s.idle, s.tools) = (0, 0);
        s.answers.clear();
        let p = Tell::Prompt {
            text: text.to_owned(),
            queue: false,
        };
        drop(self.client.command(id, &p));
    }

    fn say_to_all(&mut self, text: impl Fn(usize) -> String) {
        for (i, id) in self.ids.clone().iter().enumerate() {
            self.say(id, &text(i));
        }
    }

    /// Says this to all of them at once, and waits until each has answered and is still again.
    async fn turn(&mut self, text: impl Fn(usize) -> String) -> Duration {
        let from = Instant::now();
        self.say_to_all(text);
        self.until("done", |s| s.idle > 0).await;
        for (id, s) in &self.seen {
            assert!(s.wrong.is_empty(), "{id}: {:?}", s.wrong);
            assert!(!s.answers.is_empty(), "{id} said nothing");
        }
        from.elapsed()
    }

    fn runtimes(&self) -> Vec<u32> {
        below(self.server.id(), RUNTIME)
    }

    async fn rested(&self) {
        let from = Instant::now();
        while !self.runtimes().is_empty() {
            assert!(from.elapsed() < ms(20_000), "they don't rest");
            tokio::time::sleep(ms(50)).await;
        }
    }
}

#[derive(Default)]
struct Took {
    /// The most memory at once, in kilobytes, and the most runtimes.
    most: u64,
    runtimes: usize,
    /// How long processors were at it.
    busy: Duration,
}

/// What the server and its runtimes take while `work` is done.
async fn while_at<T>(server: u32, work: impl Future<Output = T>) -> (T, Took) {
    let took = RefCell::new(Took::default());
    let watch = async {
        let mut at: HashMap<u32, (Duration, Duration)> = HashMap::new();
        loop {
            let runtimes = below(server, RUNTIME);
            let all: Vec<_> = runtimes.iter().copied().chain([server]).collect();
            let memory = all.iter().map(|p| own(*p));
            let memory: Vec<_> = memory.collect();
            for (p, _) in all.iter().zip(&memory).filter(|(_, m)| **m > 0) {
                let now = busy(*p);
                let (_, to) = at.entry(*p).or_insert((now, now));
                *to = now.max(*to);
            }
            took.replace_with(|t| Took {
                most: t.most.max(memory.iter().sum()),
                runtimes: t.runtimes.max(runtimes.len()),
                busy: at.values().map(|(from, to)| to.saturating_sub(*from)).sum(),
            });
            tokio::time::sleep(ms(200)).await;
        }
    };
    let r = tokio::select! {
        r = work => r,
        () = watch => unreachable!(),
    };
    (r, took.into_inner())
}

#[tokio::test(flavor = "multi_thread")]
async fn many_sessions_take_next_to_nothing() {
    let _one = ONE_BY_ONE.lock().await;
    let n = how_many();
    let Some(w) = World::new(Script::by(model)).await else {
        return;
    };
    let (many, each) = (n as u64, n as u32);
    let mut r = Report::default();
    let mut m = Many::start(&w, "1").await;
    let server = m.server.id();

    let took = m.open(&w, vec![String::new(); n]).await;
    r.time("opening all of them at once", took / each, ms(60));
    let took = m.turn(|i| format!("keep word{i} in mind")).await;
    r.time("a turn in each", took / each, ms(60));
    m.rested().await;
    let had = busy(server);
    tokio::time::sleep(ms(3000)).await;
    let idle = busy(server).saturating_sub(had).as_secs_f64() / 0.03;
    r.note(
        "the server's work while all rest",
        format!("{idle:.1}%"),
        "1%".to_owned(),
        idle <= 1.,
    );
    r.size("its memory then", own(server), 15 + many * 3 / 10);

    let mut waits = Vec::new();
    for id in m.ids.iter().take(5).cloned().collect::<Vec<_>>() {
        let from = Instant::now();
        m.say(&id, "are you there?");
        let had = std::mem::replace(&mut m.ids, vec![id]);
        m.until("awake", |s| !s.answers.is_empty()).await;
        waits.push(from.elapsed());
        m.ids = had;
    }
    waits.sort_unstable();
    r.time("an answer from one that rested", waits[2], ms(500));

    let (took, all) = while_at(server, m.turn(|_| "work".to_owned())).await;
    r.time(
        "all at work, until the last is done",
        took,
        ms(4000 + many * 400),
    );
    r.size("memory at most, with all runtimes", all.most, 40 + many * 8);
    r.time("processors' time for each", all.busy / each, ms(800));
    let most = n.div_ceil(16) + 1;
    r.note(
        "runtimes at work",
        all.runtimes.to_string(),
        most.to_string(),
        all.runtimes <= most,
    );

    let few = (n / 5).max(1);
    let rest = m.ids.split_off(few);
    let (took, all) = while_at(server, m.turn(|_| "go deep".to_owned())).await;
    r.time(
        "a fifth with sub-agents three deep",
        took,
        ms(4000 + many * 200),
    );
    r.size("memory at most then", all.most, 40 + many * 8);
    m.ids.extend(rest);
    // All runtimes are killed in the middle, and all go on by themselves.
    m.say_to_all(|_| "work".to_owned());
    m.until("at work", |s| s.tools > 0).await;
    kill(&m.runtimes());
    let done = |s: &Seen| s.idle > 0 && s.answers.iter().any(|a| a.ends_with("It is done."));
    let (_, all) = while_at(server, m.until("done", done)).await;
    r.size(
        "memory at most after all runtimes were killed",
        all.most,
        40 + many * 8,
    );
    r.note(
        "runtimes then",
        all.runtimes.to_string(),
        most.to_string(),
        all.runtimes <= most,
    );
    for (id, s) in &m.seen {
        assert!(s.wrong.is_empty(), "{id}: {:?}", s.wrong);
    }
    println!("{n} sessions\n{}", r.text);

    // The server is killed in the middle, with all that it runs.
    m.say_to_all(|i| format!("work on part{i}"));
    m.until("at work", |s| s.tools > 0).await;
    kill(&[server]);
    let _ = m.server.wait();
    let ids = std::mem::take(&mut m.ids);
    let mut m = Many::start(&w, "1").await;
    let took = m.open(&w, ids).await;
    println!("opening all again after the server was killed: {took:.1?}");
    // Each has the end of its turn, or says that it wasn't finished, and nothing else.
    let over = |s: &Seen| s.answers.iter().any(|a| a.ends_with("The part is done."));
    m.until("told of the end", |s| over(s) || !s.wrong.is_empty())
        .await;
    let cut = m.seen.values().filter(|s| !over(s)).count();
    println!("{cut} of them in the middle of a turn");
    assert!(cut > 0);
    m.say_to_all(|i| format!("still there? {i}"));
    m.until("back", |s| s.idle > 0).await;
    for (id, Seen { wrong, .. }) in &m.seen {
        // One can have its answer and not yet the end.
        let fits = wrong.iter().all(|w| w.contains("wasn't finished"));
        assert!(wrong.len() < 2 && fits, "{id}: {wrong:?}");
    }
    let mut heard = vec![0; n];
    for a in w.model.asked() {
        let (said, _) = asked(&a);
        if !said.contains("still there?") {
            continue;
        }
        let all = a["messages"].to_string();
        let of = |k: &str| {
            let mut found = all.match_indices(k).map(|(at, _)| &all[at + k.len()..]);
            let first = found.next().map(digits);
            (first, found.count())
        };
        let (word, more) = of("keep word");
        let part = of("work on part");
        assert_eq!((word, more), (part.0, part.1), "{all}");
        assert_eq!(more, 0, "it was said twice: {all}");
        heard[word.unwrap()] += 1;
    }
    assert_eq!(heard, vec![1; n]);
    m.client.stop(true).await.unwrap();
    assert_eq!(r.broken, 0, "\n{}", r.text);
}

/// An MCP server with one tool, which writes down that it was started.
const SERVER: &str = r#"echo $$ >> "$1"
while read -r l; do
    case $l in
        *'"initialize"'*) r='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"x","version":"1"}}' ;;
        *'"tools/list"'*) r='{"tools":[{"name":"add","description":"Adds what it has.","inputSchema":{"type":"object","properties":{}}}]}' ;;
        *'"tools/call"'*) r='{"content":[{"type":"text","text":"five"}]}' ;;
        *'"id"'*) r='{}' ;;
        *) continue ;;
    esac
    id=${l#*\"id\":}
    echo "{\"jsonrpc\":\"2.0\",\"id\":${id%%[,\}]*},\"result\":$r}"
done"#;

/// How often a server was started, and how many of it run.
fn ran(w: &World, name: &str) -> (usize, usize) {
    let started = w.read(name);
    let runs = |pid: &&str| {
        let ps = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
        // Nobody may have asked how one ended whose parent was killed.
        !matches!(ps.unwrap().stdout.first(), None | Some(b'Z'))
    };
    let n = started.lines().filter(runs).count();
    (started.lines().count(), n)
}

/// None runs before it is used, however many sessions have it, and one that they share is there
/// once. Nothing is left of them when what they run in is killed.
#[tokio::test(flavor = "multi_thread")]
async fn servers_cost_nothing_until_they_are_used() {
    let _one = ONE_BY_ONE.lock().await;
    let n = how_many();
    let Some(mut w) = World::new(Script::by(model)).await else {
        return;
    };
    w.write("server", SERVER);
    let server = |name: &str| json!({"command": "sh", "args": [w.path("server"), w.path(name)]});
    let mut one = server("one");
    one["runs"] = json!("shared");
    let both = json!({"own": server("own"), "one": one});
    w.set("mcp_servers", both);
    let mut r = Report::default();
    let mut m = Many::start(&w, "1").await;
    let took = m.open(&w, vec![String::new(); n]).await;
    r.time("opening all of them at once", took / n as u32, ms(60));
    m.turn(|_| "hello".to_owned()).await;
    m.rested().await;
    // Each ran once to show what it has.
    assert_eq!((ran(&w, "own"), ran(&w, "one")), ((1, 0), (1, 0)));
    r.size(
        "the server's memory then",
        own(m.server.id()),
        15 + n as u64 * 3 / 10,
    );

    let took = m.turn(|_| "use one".to_owned()).await;
    r.time("a call to one that they share", took / n as u32, ms(100));
    let gave = |w: &World| w.model.last("tool", None);
    assert!(gave(&w).contains("five"), "{}", gave(&w));
    assert_eq!(ran(&w, "one"), (2, 1));
    let rest = m.ids.split_off(5);
    m.turn(|_| "use own".to_owned()).await;
    assert!(gave(&w).contains("five"), "{}", gave(&w));
    m.turn(|_| "use own".to_owned()).await;
    assert_eq!(ran(&w, "own"), (6, 5));
    m.ids.extend(rest);

    kill(&m.runtimes());
    m.turn(|_| "use one".to_owned()).await;
    assert_eq!(ran(&w, "one"), (3, 1));

    kill(&[m.server.id()]);
    let _ = m.server.wait();
    let from = Instant::now();
    while ran(&w, "one").1 + ran(&w, "own").1 > 0 {
        assert!(from.elapsed() < ms(10_000), "some are left");
        tokio::time::sleep(ms(50)).await;
    }
    // The next one deletes the sessions that they ran in.
    let kept = || {
        let all = std::fs::read_dir(w.path("copilot/session-state"));
        // The runtime keeps its locks there too.
        let hidden = |f: &std::fs::DirEntry| f.file_name().as_encoded_bytes()[0] == b'.';
        all.unwrap().flatten().filter(|f| !hidden(f)).count()
    };
    assert!(kept() > n, "{}", kept());
    let m = Many::start(&w, "1").await;
    while kept() > n {
        assert!(from.elapsed() < ms(20_000), "{} are left", kept() - n);
        tokio::time::sleep(ms(50)).await;
    }
    println!("{n} sessions with two MCP servers\n{}", r.text);
    m.client.stop(true).await.unwrap();
    assert_eq!(r.broken, 0, "\n{}", r.text);
}

fn digits(s: &str) -> usize {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().unwrap()
}

/// Sessions that do something, rest and are woken, again and again as over days: what they take may
/// not grow with it.
#[tokio::test(flavor = "multi_thread")]
async fn rounds_take_no_more_and_more() {
    let _one = ONE_BY_ONE.lock().await;
    let rounds: u64 =
        std::env::var("ROUNDS").map_or(if SLOWER > 1 { 4 } else { 8 }, |n| n.parse().unwrap());
    let Some(w) = World::new(Script::by(model)).await else {
        return;
    };
    let mut r = Report::default();
    let mut m = Many::start(&w, "0.2").await;
    let server = m.server.id();
    m.open(&w, vec![String::new(); 20]).await;
    let mut half = 0;
    for i in 0..rounds {
        m.turn(|_| "work".to_owned()).await;
        m.rested().await;
        if i + 1 == rounds / 2 {
            half = own(server);
        }
    }
    let more = own(server).saturating_sub(half) * 2 / rounds;
    r.size("the server, for 20 turns more", more, 2);
    r.size("the server after them", own(server), 60);
    println!("{}", r.text);
    m.client.stop(true).await.unwrap();
    assert_eq!(r.broken, 0, "\n{}", r.text);
}

/// What the windows take for themselves, each on a session of its own.
#[tokio::test(flavor = "multi_thread")]
async fn many_windows_take_next_to_nothing() {
    let _one = ONE_BY_ONE.lock().await;
    let Some(w) = World::new(Script::by(model)).await else {
        return;
    };
    let n = 12;
    let mut r = Report::default();
    let mut all: Vec<_> = (0..n).map(|_| Window::open(&w, &[])).collect();
    for t in &mut all {
        t.sees("scripted");
        t.press("hello\r");
        t.sees("I heard.");
    }
    while all.iter_mut().any(|t| t.listen(ms(100))) {}
    let took = || all.iter().map(|t| busy(t.child.id())).sum::<Duration>();
    let had = took();
    tokio::time::sleep(ms(3000)).await;
    let idle = (took() - had).as_secs_f64() / 0.03 / f64::from(n);
    r.note(
        "an idle window's work",
        format!("{idle:.1}%"),
        "0.5%".to_owned(),
        idle <= 0.5,
    );
    let own = all.iter().map(|t| own(t.child.id())).max().unwrap();
    r.size("a window's own memory", own, 8);
    println!("{}", r.text);
    assert_eq!(r.broken, 0, "\n{}", r.text);
}
