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

fn memory(pid: u32) -> u64 {
    ps(pid, "rss=").parse().unwrap()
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
    r.size("the server after them", memory(server), 70);
    let from = Instant::now();
    let mut second = Window::open(&w, &["-c"]);
    second.sees(&format!("Turn {} is", turns - 1));
    r.time("a second window on it", from.elapsed(), ms(500));
    println!("{}", r.text);
    if std::env::var_os("HOLD").is_some() {
        for (k, v) in w.env() {
            println!("export {k}='{v}'");
        }
        println!("cd {}", w.path("work").display());
        std::thread::sleep(Duration::from_secs(1500));
    }
    assert_eq!(r.broken, 0, "\n{}", r.text);
}
