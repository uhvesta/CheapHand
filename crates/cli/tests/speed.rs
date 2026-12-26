//! What the user waits for and what the program takes, with the real server and runtime. Each has a
//! limit, which a release build keeps with room to spare on a slow machine; a build for debugging
//! may take several times as long. `cargo test --release -p cheaphand --test speed -- --nocapture`
//! tells the numbers.

mod pty;

use std::fmt::Write;
use std::process::Command;
use std::time::{Duration, Instant};

use cheaphand_client::connect;
use cheaphand_testkit::{Script, World, says};
use pty::Window;
use serde_json::json;

/// How many times the limit a build that isn't optimized may take.
const SLOWER: u32 = if cfg!(debug_assertions) { 6 } else { 1 };
/// How much more memory it may take, in MB: its code is several times as large.
const LARGER: u64 = if cfg!(debug_assertions) { 15 } else { 0 };

#[derive(Default)]
struct Report {
    text: String,
    broken: usize,
}

impl Report {
    fn note(&mut self, name: &str, is: String, most: String, fits: bool) {
        self.broken += usize::from(!fits);
        let mark = if fits { "" } else { "   TOO MUCH" };
        let _ = writeln!(self.text, "{name:<46} {is:>10}   at most {most}{mark}");
    }

    fn time(&mut self, name: &str, is: Duration, most: Duration) {
        let most = most * SLOWER;
        self.note(name, format!("{is:.1?}"), format!("{most:?}"), is <= most);
    }

    fn size(&mut self, name: &str, kb: u64, most: u64) {
        let most = most + LARGER;
        let is = format!("{:.1} MB", kb as f64 / 1024.);
        self.note(name, is, format!("{most} MB"), kb <= most * 1024);
    }
}

fn ps(pid: u32, what: &str) -> String {
    let pid = pid.to_string();
    let o = Command::new("ps").args(["-o", what, "-p", &pid]).output();
    String::from_utf8_lossy(&o.unwrap().stdout)
        .trim()
        .to_owned()
}

/// The memory of a process in kilobytes.
#[cfg(not(target_os = "macos"))]
fn memory(pid: u32) -> u64 {
    ps(pid, "rss=").parse().unwrap()
}

/// What Activity Monitor calls its memory. `ps` also counts what the process has given back and
/// macOS hasn't needed yet, and the system's libraries, which every process shares.
#[cfg(target_os = "macos")]
fn memory(pid: u32) -> u64 {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    // The first form of it, `rusage_info_v0`: an id of 16 bytes and ten numbers, of which the
    // eighth is what the process takes.
    let mut info = [0; 12];
    // SAFETY: the buffer is as large as that form.
    let failed = unsafe { proc_pid_rusage(pid.try_into().unwrap(), 0, info.as_mut_ptr()) };
    assert_eq!(failed, 0, "no word on the memory of {pid}");
    info[9] / 1024
}

/// How long the process has kept a processor busy so far.
fn busy(pid: u32) -> Duration {
    if let Ok(s) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let rest = s.rsplit(')').next().unwrap();
        let of = |i: usize| rest.split_whitespace().nth(i).unwrap().parse::<u64>();
        return Duration::from_millis((of(11).unwrap() + of(12).unwrap()) * 10);
    }
    // On a Mac `ps` counts hundredths: minutes, seconds.
    let t = ps(pid, "time=");
    let parts = t.split(':').map(|p| p.parse::<f64>().unwrap());
    Duration::from_secs_f64(parts.fold(0., |all, p| all * 60. + p))
}

fn middle(mut all: Vec<Duration>) -> Duration {
    all.sort_unstable();
    all[all.len() / 2]
}

/// How long until the letters show, each by itself.
fn keys(t: &mut Window, n: usize) -> Vec<Duration> {
    let mut all = Vec::new();
    let mut typed = String::new();
    for i in 0..n {
        let c = char::from(b'a' + (i % 26) as u8);
        typed.push(c);
        let from = Instant::now();
        t.press(&c.to_string());
        let end = typed.clone();
        t.until("the letter", |s| s.contains(&end));
        all.push(from.elapsed());
        // Longer than a line isn't needed.
        if typed.len() == 40 {
            t.press("\u{3}");
            t.until("the empty box", |s| !s.contains(&end));
            typed.clear();
        }
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_quick_and_takes_little() {
    let long: String = (0..700)
        .map(|i| format!("Paragraph {i} says **something** about `it` in a few words.\n\n"))
        .collect();
    let script = Script::new([
        says(&long).paced(Duration::from_millis(1)),
        says("The end of it."),
    ]);
    let Some(mut w) = World::new(script).await else {
        return;
    };
    w.set("details", json!("folded"));
    let ms = Duration::from_millis;
    let mut r = Report::default();

    // Starting, first without a server and then with one.
    let mut first = Vec::new();
    let mut ready = Vec::new();
    for i in 0..5 {
        let from = Instant::now();
        let mut t = Window::open(&w, &[]);
        t.sees("cheaphand 0.");
        first.push(from.elapsed());
        t.sees("scripted");
        ready.push(from.elapsed());
        if i < 4 {
            t.press("\u{4}");
            let _ = t.child.wait();
        }
    }
    r.time("the first picture, without a server", first[0], ms(100));
    r.time("the first picture", middle(first), ms(60));
    r.time("until messages are taken", middle(ready), ms(1500));

    let (client, _events) = connect(&w.path("home")).await.unwrap();
    let server = client.info().await.unwrap().pid;
    let mut t = Window::open(&w, &[]);
    t.sees("scripted");
    let window = t.child.id();
    let started = t.raw.len();
    r.time("a key, until it shows", middle(keys(&mut t, 60)), ms(16));

    // A long answer is written while the user types.
    t.press("\u{3}");
    t.press("write a lot\r");
    t.sees("Paragraph 3 ");
    let (from, before, wrote) = (Instant::now(), busy(window), t.raw.len());
    let pressed = middle(keys(&mut t, 100));
    r.time("a key while an answer is written", pressed, ms(16));
    t.press("\u{3}");
    t.sees("Paragraph 699 ");
    let took = from.elapsed();
    let share = |d: Duration, of: Duration| d.as_secs_f64() * 100. / of.as_secs_f64();
    let works = share(busy(window).saturating_sub(before), took);
    let most = f64::from(20 * SLOWER);
    r.note(
        "the window's work while an answer is written",
        format!("{works:.0}%"),
        format!("{most}%"),
        works <= most,
    );
    let rate = (t.raw.len() - wrote) as f64 / 1024. / took.as_secs_f64();
    r.note(
        "what goes to the terminal meanwhile",
        format!("{rate:.0} KB/s"),
        "300 KB/s".to_owned(),
        rate <= 300.,
    );

    // Nothing goes on.
    while t.listen(ms(400)) {}
    let at = (busy(window), busy(server), t.raw.len());
    std::thread::sleep(ms(3000));
    t.listen(ms(1));
    for (name, was, now) in [
        ("the idle window's work", at.0, busy(window)),
        ("the idle server's work", at.1, busy(server)),
    ] {
        let idle = share(now.saturating_sub(was), ms(3000));
        r.note(name, format!("{idle:.1}%"), "1%".to_owned(), idle <= 1.);
    }
    r.note(
        "what an idle window writes",
        format!("{} bytes", t.raw.len() - at.2),
        "0 bytes".to_owned(),
        t.raw.len() == at.2,
    );
    r.size("the window's memory", memory(window), 50);
    r.size("the server's memory", memory(server), 50);
    println!("{}", r.text);
    assert_eq!(r.broken, 0, "\n{}", r.text);

    // Each picture reaches the terminal whole, and none begins with an empty window.
    let raw = String::from_utf8_lossy(&t.raw[started..]).into_owned();
    assert!(!raw.contains("\u{1b}[2J"), "the window was emptied");
    let (begin, end) = ("\u{1b}[?2026h", "\u{1b}[?2026l");
    assert!(raw.matches(begin).count() > 60);
    for (i, picture) in raw.split(begin).enumerate().skip(1) {
        let after = picture.split_once(end).map(|p| p.1);
        // What goes to the terminal itself, such as a notification, may come between two.
        let fits = after.is_some_and(|a| a.is_empty() || a.starts_with("\u{1b}]"));
        assert!(fits, "picture {i}: {picture:?}");
    }
}

/// A turn after another. What the window and the server take may not grow with each, and a second
/// window is soon where the first one is.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_run_takes_no_more_and_more() {
    let turns: usize = std::env::var("TURNS").map_or(200, |n| n.parse().unwrap());
    let script = Script::new((0..turns).flat_map(|i| {
        let run = |n| json!({"command": format!("seq {n} {}", n + 40)});
        [
            says("").and("bash", run(i)).and("bash", run(i + 1)),
            says(&format!(
                "Turn {i} is **over**, and `it` went well.\n\n- One\n- Two\n"
            )),
        ]
    }));
    let Some(w) = World::new(script).await else {
        return;
    };
    let ms = Duration::from_millis;
    let mut r = Report::default();
    let mut t = Window::open(&w, &[]);
    t.sees("scripted");
    let (client, _events) = connect(&w.path("home")).await.unwrap();
    let server = client.info().await.unwrap().pid;
    let window = t.child.id();
    let mut half = (0, 0);
    let from = Instant::now();
    for i in 0..turns {
        t.press(&format!("go {i}\r"));
        t.sees(&format!("Turn {i} is"));
        if i == turns / 2 {
            half = (memory(window), memory(server));
        }
    }
    println!("{turns} turns took {:.1?}", from.elapsed());
    let more = |now: u64, then: u64| now.saturating_sub(then) * 100 / turns as u64;
    r.size(
        "the window, for 50 turns more",
        more(memory(window), half.0),
        2,
    );
    r.size(
        "the server, for 50 turns more",
        more(memory(server), half.1),
        3,
    );
    r.size("the window after them", memory(window), 50);
    r.size("the server after them", memory(server), 50);
    let from = Instant::now();
    let mut second = Window::open(&w, &["-c"]);
    second.sees(&format!("Turn {} is", turns - 1));
    r.time("a second window on it", from.elapsed(), ms(500));
    println!("{}", r.text);
    assert_eq!(r.broken, 0, "\n{}", r.text);
}

/// Opening a session of thousands of turns again, and what the server keeps of the megabytes that
/// the runtime tells of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_session_is_soon_open_again() {
    let Some(w) = World::new(Script::new([says("The end of it.")])).await else {
        return;
    };
    let mut t = Window::open(&w, &[]);
    t.sees("scripted");
    t.press("go\r");
    t.sees("The end of it.");
    let (client, _events) = connect(&w.path("home")).await.unwrap();
    let id = client.sessions("").await.unwrap().sessions[0].id.clone();
    client.stop(true).await.unwrap();
    let _ = t.child.kill();
    let ms = Duration::from_millis;
    let from = Instant::now();
    while connect(&w.path("home")).await.is_ok() {
        assert!(from.elapsed() < ms(9000), "the server stays");
        tokio::time::sleep(ms(20)).await;
    }

    // The turn again and again, each time with ids of its own.
    let file = format!("copilot/session-state/{id}/events.jsonl");
    let said = w.read(&file);
    let turn: Vec<&str> = said
        .lines()
        .filter(|l| {
            !["session.start", "session.shutdown", "system.message"]
                .iter()
                .any(|k| l.contains(k))
        })
        .collect();
    let ids: Vec<_> = turn
        .iter()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    let mut all = said.clone();
    for n in 0..3000 {
        for l in &turn {
            let anew = |l: String, (i, id): (usize, &String)| {
                l.replace(id, &format!("{n:08x}-0000-4000-8000-{i:012x}"))
            };
            all += &ids.iter().enumerate().fold((*l).to_owned(), anew);
            all.push('\n');
        }
    }
    println!("{} MB of events", all.len() >> 20);
    w.write(&file, &all);

    let mut r = Report::default();
    let from = Instant::now();
    let mut t = Window::open(&w, &["-c"]);
    t.sees("The end of it.");
    r.time(
        "a session of 3,000 turns, until its end",
        from.elapsed(),
        ms(4000),
    );
    let (client, _events) = connect(&w.path("home")).await.unwrap();
    let server = client.info().await.unwrap().pid;
    let from = Instant::now();
    while memory(server) > 35 * 1024 && from.elapsed() < ms(5000) {
        std::thread::sleep(ms(50));
    }
    r.size("the server's memory then", memory(server), 35);
    println!("{}", r.text);
    assert_eq!(r.broken, 0, "\n{}", r.text);
}

/// Where names are defined in a checkout of 60,000 lines: the first time, again, and once a file
/// has changed. `CODE=FOLDER` tells of another one, and `CODE_FILE` names a file in it.
#[tokio::test(flavor = "multi_thread")]
async fn names_in_a_large_checkout() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    w.write("work/Cargo.toml", "[package]\nname = \"shop\"\n");
    let mut lib = String::new();
    for f in 0..100 {
        let _ = writeln!(lib, "mod part{f};");
        let mut text = String::from("use crate::part0::add0;\n");
        for i in 0..100 {
            let _ = write!(
                text,
                "/// Adds.\npub fn add{i}(a: u32) -> u32 {{\n    let b = a + {i};\n    add0(b)\n}}\n\n"
            );
        }
        w.write(&format!("work/src/part{f}.rs"), &text);
    }
    w.write("work/src/lib.rs", &lib);
    let of = std::env::var("CODE").unwrap_or_else(|_| w.path("work").display().to_string());
    let file = std::env::var("CODE_FILE").unwrap_or_else(|_| "src/part7.rs".to_owned());
    let program = std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap();
    let mut server = tokio::process::Command::new(program)
        .arg("serve")
        .env_clear()
        .envs(w.env())
        .current_dir(w.path("work"))
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut tries = 0;
    let (client, _events) = loop {
        match connect(&w.path("home")).await {
            Ok(c) => break c,
            Err(e) if tries > 500 => panic!("{e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
        tries += 1;
    };
    let ms = Duration::from_millis;
    let mut r = Report::default();
    let names = json!({"root": of, "get": "names", "paths": [file]});
    for (what, most) in [("names, first", 1500), ("names, again", 200)] {
        let from = Instant::now();
        let v = client.call("code.names", names.clone()).await.unwrap();
        r.time(what, from.elapsed(), ms(most));
        assert!(v["files"][&file][0].is_array(), "{v}");
        if of == w.path("work").display().to_string() {
            // `add0` on the first line, which is in the first part.
            let to = &v["files"][&file].as_array().unwrap().last().unwrap()[4][0];
            assert!(to.is_u64(), "{to}");
            let mut first = v["files"][&file].as_array().unwrap().iter();
            let add = first.rfind(|n| n[0] == 1).unwrap();
            let at = &v["places"][add[4][0].as_u64().unwrap() as usize];
            assert_eq!((&at[0], &at[1]), (&json!("src/part0.rs"), &json!(3)));
        }
    }
    if std::env::var("CODE").is_err() {
        let uses = json!({"root": of, "get": "uses", "path": "src/part0.rs", "line": 3, "col": 7});
        let from = Instant::now();
        let v = client.call("code.names", uses.clone()).await.unwrap();
        r.time("10,100 uses", from.elapsed(), ms(1500));
        assert_eq!(v["count"], 10_100);
        w.write(
            "work/src/part0.rs",
            "\npub fn add0(a: u32) -> u32 {\n    a\n}\n",
        );
        let from = Instant::now();
        let v = client.call("code.names", names.clone()).await.unwrap();
        r.time("names, once a file is another", from.elapsed(), ms(1500));
        let there = v["places"].as_array().unwrap().iter();
        let there = there.filter(|p| p[0] == "src/part0.rs" && p[4] == "add0");
        assert_eq!(there.map(|p| &p[1]).collect::<Vec<_>>(), [&json!(2)]);
    }
    let from = Instant::now();
    let all = json!({"root": of, "get": "symbols"});
    client.call("code.names", all).await.unwrap();
    println!("all by name took {:.1?}", from.elapsed());
    // One that dies doesn't take the server along, and is started again.
    let pid = server.id().unwrap().to_string();
    let _ = Command::new("pkill").args(["-9", "-P", &pid]).status();
    tokio::time::sleep(ms(100)).await;
    let from = Instant::now();
    let again = client.call("code.names", names.clone()).await;
    let again = match again {
        Err(_) => client.call("code.names", names).await,
        ok => ok,
    };
    r.time("names, after it was killed", from.elapsed(), ms(3000));
    assert!(again.unwrap()["files"][&file][0].is_array());
    let gone = json!({"root": "/nowhere", "get": "names"});
    assert!(client.call("code.names", gone).await.is_err());
    println!("{}", r.text);
    if std::env::var("CODE").is_err() {
        assert_eq!(r.broken, 0, "\n{}", r.text);
    }
    let _ = client.stop(true).await;
    let _ = server.wait().await;
}
