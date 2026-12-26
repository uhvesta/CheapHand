//! A session on another machine, with the real `ssh` and `sshd`. The other machine is this one, as
//! it looks to whoever signs in: another home, another cheaphand folder, and a wire in between
//! that can be slow or cut.

mod pty;

use std::fs;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use cheaphand_testkit::{Script, World, bash, says};
use pty::{Window, program};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// Bytes a second that the wire carries, 0 for all it can, and whether it is there.
#[derive(Clone)]
struct Weather {
    speed: Arc<AtomicU64>,
    there: watch::Sender<bool>,
    /// All that went over it.
    went: Arc<Mutex<Vec<u8>>>,
}

async fn carry(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, w: Weather) {
    let mut there = w.there.subscribe();
    let mut buf = [0; 2048];
    let all = async {
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            if let Some(ms) = (n as u64 * 1000).checked_div(w.speed.load(Ordering::Relaxed)) {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            w.went.lock().unwrap().extend(&buf[..n]);
            if to.write_all(&buf[..n]).await.is_err() {
                return;
            }
        }
    };
    tokio::select! {
        () = all => {}
        _ = there.wait_for(|t| !t) => {}
    }
}

/// A port that leads to another one, through all weathers.
async fn wire(to: u16) -> (u16, Weather) {
    let w = Weather {
        speed: Arc::default(),
        there: watch::channel(true).0,
        went: Arc::default(),
    };
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let weather = w.clone();
    tokio::spawn(async move {
        while let Ok((near, _)) = l.accept().await {
            if !*weather.there.borrow() {
                continue;
            }
            let Ok(far) = TcpStream::connect((Ipv4Addr::LOCALHOST, to)).await else {
                continue;
            };
            let ((a, b), (c, d)) = (near.into_split(), far.into_split());
            tokio::spawn(carry(a, d, weather.clone()));
            tokio::spawn(carry(c, b, weather.clone()));
        }
    });
    (port, w)
}

struct Sshd(Child);

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sshd_program() -> Option<PathBuf> {
    ["/usr/sbin/sshd", "/usr/bin/sshd"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

struct Box {
    /// The machine that sessions run on.
    w: World,
    weather: Weather,
    /// What the user's own machine has.
    near: tempfile::TempDir,
    _sshd: Sshd,
}

impl Drop for Box {
    fn drop(&mut self) {
        // It would wait half an hour for a window that was killed.
        let _ = run(Command::new(program())
            .arg("stop")
            .env_clear()
            .envs(self.w.env()));
    }
}

/// A port for a program that is yet to start. The system gives none of these to anybody who asks for
/// any, as the other tests do meanwhile.
async fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + (std::process::id() % 10_000) as u16;
    loop {
        let port = first + NEXT.fetch_add(1, Ordering::Relaxed);
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await.is_ok() {
            return port;
        }
    }
}

fn run(c: &mut Command) -> std::process::Output {
    c.stdin(Stdio::null()).output().unwrap()
}

impl Box {
    /// `None` where there is nothing to test with, which is said.
    async fn new(script: Script) -> Option<Self> {
        let w = World::new(script).await?;
        let Some(sshd) = sshd_program().filter(|_| cfg!(target_os = "linux")) else {
            eprintln!("Not tested: there is no sshd here, or none that these tests know.");
            return None;
        };
        let near = tempfile::tempdir().unwrap();
        for n in ["host", "user"] {
            let key = near.path().join(n);
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&key)
                .status();
            assert!(made.unwrap().success());
        }
        let at = |n: &str| near.path().join(n).display().to_string();
        fs::create_dir_all(near.path().join("home")).unwrap();
        fs::copy(at("user.pub"), at("keys")).unwrap();
        let there = w.path(".local/bin");
        fs::create_dir_all(&there).unwrap();
        std::os::unix::fs::symlink(program(), there.join("cheaphand")).unwrap();
        // As root it wants this one, though it is empty.
        let _ = fs::create_dir("/run/sshd");
        let port = free_port().await;
        // The variables of the other machine. PATH is what its profile makes of it.
        let env: Vec<_> = w.env().into_iter().filter(|(k, _)| k != "PATH").collect();
        let env: Vec<_> = env.iter().map(|(k, v)| format!("\"{k}={v}\"")).collect();
        let config = format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nPidFile none\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nPermitRootLogin yes\nSetEnv {}\n",
            at("host"),
            at("keys"),
            env.join(" "),
        );
        fs::write(at("sshd_config"), config).unwrap();
        let sshd = Command::new(sshd)
            .args(["-D", "-e", "-f", &at("sshd_config")])
            .stdin(Stdio::null())
            .stderr(fs::File::create(at("sshd.log")).unwrap())
            .spawn()
            .unwrap();
        let (port, weather) = wire(port).await;
        let config = format!(
            "Host box\nHostName 127.0.0.1\nPort {port}\nIdentityFile {}\nIdentitiesOnly yes\nUserKnownHostsFile {}\nStrictHostKeyChecking accept-new\n",
            at("user"),
            at("known"),
        );
        fs::write(at("ssh_config"), config).unwrap();
        let b = Self {
            w,
            weather,
            near,
            _sshd: Sshd(sshd),
        };
        let from = Instant::now();
        loop {
            let ssh = format!("ssh -F {} -o BatchMode=yes box true", b.at("ssh_config"));
            let ran =
                tokio::task::spawn_blocking(move || run(Command::new("sh").args(["-c", &ssh])))
                    .await
                    .unwrap();
            if ran.status.success() {
                return Some(b);
            }
            assert!(
                from.elapsed() < Duration::from_secs(10),
                "sshd doesn't let anyone in: {}\n{}",
                String::from_utf8_lossy(&ran.stderr),
                fs::read_to_string(b.at("sshd.log")).unwrap_or_default()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn at(&self, n: &str) -> String {
        self.near.path().join(n).display().to_string()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(program());
        c.args(args)
            .current_dir(self.near.path())
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.near.path())
            .env("CHEAPHAND_HOME", self.at("home"))
            .env("CHEAPHAND_SSH", format!("ssh -F {}", self.at("ssh_config")));
        c
    }

    fn open(&self, args: &[&str]) -> Window {
        Window::of(self.command(args))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_on_another_machine() {
    let script = Script::new([
        bash("pwd && for i in 1 2 3 4 5 6 7 8; do echo \"line $i\"; sleep 0.5; done"),
        says("It counted to **eight**."),
        says("A red square."),
    ]);
    let Some(b) = Box::new(script).await else {
        return;
    };
    // The settings of the window are of this machine.
    fs::write(
        b.at("home/config.json"),
        json!({"details": "all", "model": "of-this-machine"}).to_string(),
    )
    .unwrap();
    let mut t = b.open(&["--host", "box:work", "count", "for", "me"]);
    t.sees("box:");
    t.sees("on box");
    t.sees("line 2");
    assert!(
        t.text().contains(&b.w.path("work").display().to_string()),
        "{}",
        t.text()
    );

    // The wire is cut in the middle of the turn, and nothing that was missed stays away.
    b.weather.there.send_replace(false);
    t.sees("Connecting to box again");
    t.press("and more\r");
    sleep(Duration::from_secs(3));
    assert!(!t.text().contains("eight."));
    b.weather.there.send_replace(true);
    t.sees("It counted to eight.");
    for n in 1..=8 {
        let line = format!("line {n}");
        assert_eq!(
            t.text().matches(&line).count(),
            1,
            "{line} in\n{}",
            t.text()
        );
    }
    t.until("the end of that", |s| !s.contains("Connecting"));
    t.sees("A red square.");

    // The conversation is written here, and not there.
    t.press("/export talk.md\r");
    t.sees("on this machine");
    let talk = fs::read_to_string(b.at("talk.md")).unwrap();
    assert!(talk.contains("count for me"), "{talk}");
    assert!(!b.w.path("work/talk.md").exists());

    t.press("\u{4}");
    t.until("the way back", |_| true);
    assert!(t.child.wait().unwrap().success());
    let list = run(b.command(&["--host", "box", "-c"]).env("TERM", "dumb"));
    assert!(String::from_utf8_lossy(&list.stderr).contains("needs a terminal"));
    // Without a folder it is that of the latest session.
    let mut t = b.open(&["--host", "box", "-c"]);
    t.sees("It counted to eight.");
    t.sees("A red square.");
    // What new sessions begin with there is a setting of that machine, and says so.
    t.press("/settings permissions never\r");
    t.sees("on box");
    let there = || {
        let text = fs::read_to_string(b.w.path("home/config.json")).unwrap();
        let all: serde_json::Value = serde_json::from_str(&text).unwrap();
        all["permissions"].clone()
    };
    // The wire takes its time.
    let from = Instant::now();
    while there() != "never" && from.elapsed() < Duration::from_secs(10) {
        sleep(Duration::from_millis(50));
    }
    assert_eq!(there(), "never");
    let here = fs::read_to_string(b.at("home/config.json")).unwrap();
    assert!(!here.contains("permissions"), "{here}");
    drop(t);
    assert_eq!(b.w.model.asked().len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_gets_another_cheaphand_is_there_again_after_it() {
    let Some(b) = Box::new(Script::new([says("First."), says("Second.")])).await else {
        return;
    };
    let mut t = b.open(&["--host", "box:work", "one"]);
    t.sees("First.");
    let (at, aside) = (b.w.path(".local/bin/cheaphand"), b.w.path("aside"));
    fs::rename(&at, &aside).unwrap();
    let stop = run(Command::new(program())
        .arg("stop")
        .env_clear()
        .envs(b.w.env()));
    assert!(stop.status.success());
    t.sees("cheaphand isn't on box");
    t.press("two\r");
    fs::rename(&aside, &at).unwrap();
    t.sees("Second.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_wire_and_a_picture() {
    let Some(b) = Box::new(Script::new([says("A red square."), says("Done.")])).await else {
        return;
    };
    let mut t = b.open(&["--host", "box:work"]);
    t.sees("on box");
    t.sees("scripted");
    b.weather.speed.store(30_000, Ordering::Relaxed);
    // Noise, so that it doesn't get smaller on the way.
    let mut n = 1_u64;
    let noise = std::iter::repeat_with(|| {
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (n >> 33) as u8
    });
    let picture = [b"\x89PNG\r\n\x1a\n".to_vec(), noise.take(200_000).collect()].concat();
    fs::write(b.at("shot.png"), &picture).unwrap();
    t.press(&format!("what is this? @{}\r", b.at("shot.png")));
    // It is longer on its way than a wire may be silent, but it moves.
    t.sees("A red square.");
    let kept = fs::read_dir(b.w.path("home/received")).unwrap();
    let kept: Vec<_> = kept.map(|f| f.unwrap().path()).collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(fs::read(&kept[0]).unwrap(), picture);
}

#[tokio::test(flavor = "multi_thread")]
async fn why_there_is_no_connection() {
    let Some(b) = Box::new(Script::new([])).await else {
        return;
    };
    let says = |b: &Box, args: &[&str], part: &str| {
        let mut t = b.open(args);
        t.sees(part);
        assert!(!t.child.wait().unwrap().success());
    };
    says(&b, &["--host=-x"], "names no machine");
    says(&b, &["--host", "box", "-p", "hi"], "ssh box 'cd FOLDER");
    b.w.write("home/config.json", "{\"model\": 3}");
    says(&b, &["--host", "box"], "On box:");
    b.w.write("home/config.json", "{}");
    let answer = |b: &Box, part: &str, key: &str| {
        let mut t = b.open(&["--host", "box"]);
        t.sees(part);
        t.press(key);
        t
    };
    let mut t = answer(&b, "The Copilot runtime isn't on box yet", "n\r");
    t.sees("cheaphand setup");
    assert!(!t.child.wait().unwrap().success());
    match fs::remove_file(b.w.path(".local/bin/cheaphand")) {
        Err(e) if e.kind() != ErrorKind::NotFound => panic!("{e}"),
        _ => {}
    }
    let mut t = answer(&b, "cheaphand isn't on box", "n\r");
    assert!(!t.child.wait().unwrap().success());
    // This machine's own is copied there.
    let mut t = answer(&b, "Copy this one", "\r");
    t.sees("The Copilot runtime isn't on box yet");
    let copy = fs::read(b.w.path(".local/bin/cheaphand")).unwrap();
    assert!(copy == fs::read(program()).unwrap());
    drop(t);
    b.weather.there.send_replace(false);
    says(&b, &["--host", "box"], "box can't be reached");
}

/// A server that `ssh` started has no terminal, and must not get one from the user's own shells.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_there_leaves_the_server_alone() {
    let Some(b) = Box::new(Script::new([])).await else {
        return;
    };
    let ssh = format!("ssh -F {} box", b.at("ssh_config"));
    let start = "'cd / && (exec setsid cheaphand serve > /dev/null 2>&1 < /dev/null &)'";
    let line = format!("{ssh} \"PATH=\\$PATH:\\$HOME/.local/bin; sh -c {start}\"");
    assert!(run(Command::new("sh").args(["-c", &line])).status.success());
    let home = b.w.path("home");
    let from = Instant::now();
    let (client, mut events) = loop {
        if let Ok(c) = cheaphand_client::connect(&home).await {
            break c;
        }
        assert!(from.elapsed() < Duration::from_secs(10), "no server");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let cwd = b.w.path("work").display().to_string();
    let open = json!({"session": "s", "cwd": cwd, "cols": 80, "rows": 20});
    let shell = client.call("shell.open", open).await.unwrap();
    let shell = json!({"shell": shell["id"]});
    client.call("shell.close", shell).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(client.info().await.is_ok());
    drop(client);
    while events.recv().await.is_some() {}
}

/// A port that the user forwards by hand, as with `ssh -L`.
#[tokio::test(flavor = "multi_thread")]
async fn through_a_port_of_ones_own() {
    let Some(w) = World::new(Script::new([says("Hi there.")])).await else {
        return;
    };
    let port = {
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        free.local_addr().unwrap().port().to_string()
    };
    let mut server = Command::new(program());
    server
        .args(["serve", "--port", &port])
        .env_clear()
        .envs(w.env())
        .stderr(Stdio::null());
    let _server = Sshd(server.spawn().unwrap());
    let near = tempfile::tempdir().unwrap();
    let (port, weather) = wire(port.parse().unwrap()).await;
    let port = port.to_string();
    let open = |token: &str| {
        let mut c = Command::new(program());
        c.args([
            "--connect",
            &port,
            "-C",
            &w.path("work").display().to_string(),
        ])
        .args(["hello", "there"])
        .current_dir(near.path())
        .env_clear()
        .env("HOME", near.path())
        .env("CHEAPHAND_TOKEN", token);
        Window::of(c)
    };
    let from = Instant::now();
    while w.read("home/token").is_empty() {
        assert!(from.elapsed() < Duration::from_secs(10), "no token");
        sleep(Duration::from_millis(20));
    }
    open("").sees("CHEAPHAND_TOKEN");
    open("wrong").sees("The token is wrong.");
    let mut t = open(&w.read("home/token"));
    t.sees("Hi there.");
    t.sees(&format!("on localhost:{port}"));
    // The list of sessions, which can be a megabyte, isn't waited for where a folder is named.
    let went = String::from_utf8_lossy(&weather.went.lock().unwrap()).into_owned();
    let asked = |what: &str| went.find(&format!("\"method\":\"{what}\""));
    assert!(
        asked("session.open").is_some() && asked("session.list").is_none(),
        "{went}"
    );
}

/// The desktop app has the program beside it, where no PATH leads, and says to run it.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_finds_the_program_that_serves_it() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let mut env = w.env();
    env.insert("PATH".into(), "/usr/bin:/bin".into());
    env.insert("SHELL".into(), "/bin/sh".into());
    let mut server = Command::new(program());
    server.arg("serve").env_clear().envs(&env);
    let _server = Sshd(server.stderr(Stdio::null()).spawn().unwrap());
    let from = Instant::now();
    let (client, mut events) = loop {
        if let Ok(c) = cheaphand_client::connect(&w.path("home")).await {
            break c;
        }
        assert!(from.elapsed() < Duration::from_secs(10), "no server");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let open = json!({"session": "s", "cwd": w.path("work"), "cols": 200, "rows": 20});
    let shell = client.call("shell.open", open).await.unwrap();
    // cheaphand --version > said; echo over >> said
    let line = "Y2hlYXBoYW5kIC0tdmVyc2lvbiA+IHNhaWQ7IGVjaG8gb3ZlciA+PiBzYWlkCg==";
    let line = json!({"shell": shell["id"], "data": line});
    client.call("shell.write", line).await.unwrap();
    while !w.read("work/said").contains("over") {
        assert!(from.elapsed() < Duration::from_secs(20), "it says nothing");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let said = w.read("work/said");
    assert!(said.starts_with("cheaphand "), "{said}");
    drop(client);
    while events.recv().await.is_some() {}
}

/// One window on this machine and two others: one that lets the user in at once, and one that is
/// slow, that `ssh` doesn't know yet, and whose key has a passphrase.
#[tokio::test(flavor = "multi_thread")]
async fn several_machines_in_one_window() {
    let counts = "for i in 1 2 3 4 5 6 7 8; do echo \"line $i\"; sleep 0.5; done";
    let script = Script::new([bash(counts), says("It counted to **eight**.")]);
    let (Some(a), Some(b), Some(mut here)) = (
        Box::new(script).await,
        Box::new(Script::new([says("Slowly, but I am here.")])).await,
        World::new(Script::new([says("Here I am.")])).await,
    ) else {
        return;
    };
    here.set("details", json!("all"));
    b.weather.speed.store(40_000, Ordering::Relaxed);
    let locked = Command::new("ssh-keygen")
        .args([
            "-q",
            "-p",
            "-P",
            "",
            "-N",
            "open sesame",
            "-f",
            &b.at("user"),
        ])
        .stdout(Stdio::null())
        .status();
    assert!(locked.unwrap().success());
    fs::remove_file(b.at("known")).unwrap();
    let read = |x: &Box| fs::read_to_string(x.at("ssh_config")).unwrap();
    let slow = read(&b)
        .replace("Host box", "Host slow")
        .replace("accept-new", "ask");
    fs::write(a.at("both"), read(&a) + &slow).unwrap();
    let open = |args: &[&str]| {
        let mut c = Command::new(program());
        c.args(args)
            .current_dir(here.path("work"))
            .env_clear()
            .envs(here.env())
            .env("CHEAPHAND_SSH", format!("ssh -F {}", a.at("both")));
        Window::of(c)
    };
    let mut t = open(&["hello"]);
    t.sees("Here I am.");
    t.press("/machine box\r");
    up(&mut t, "box");
    t.press("/machine slow\r");
    t.sees("ssh asks, for slow");
    t.sees("fingerprint is");
    // Enter alone is no yes.
    t.press("\r");
    t.press("yes");
    t.sees("> yes");
    t.press("\r");
    t.sees("Enter passphrase for key");
    t.press("open sesame");
    t.sees("> •••••••••••");
    t.press("\r");
    t.until("the way", |s| !s.contains("ssh asks"));
    up(&mut t, "slow");
    assert!(!String::from_utf8_lossy(&t.raw).contains("sesame"));
    let list = here.read("home/config.json");
    assert!(
        list.contains("\"box\"") && list.contains("\"slow\""),
        "{list}"
    );

    // A session there, whose wire is cut in the middle of a turn.
    t.press("/machine box\r");
    t.sees("New session there");
    t.press("\r");
    t.sees("on box");
    t.sees("scripted");
    t.press("count for me\r");
    t.sees("line 2");
    a.weather.there.send_replace(false);
    t.sees("Connecting to box again");
    sleep(Duration::from_secs(3));
    a.weather.there.send_replace(true);
    t.sees("It counted to eight.");
    for n in 1..=8 {
        let line = format!("line {n}");
        assert!(t.text().matches(&line).count() <= 1, "{}", t.text());
    }
    // And one on the slow machine, straight from there.
    t.press("/machine slow\r");
    t.sees("New session there");
    t.press("\r");
    t.sees("on slow");
    t.press("are you there?\r");
    t.sees("Slowly, but I am here.");

    // All are in one list, wherever the window is.
    t.press("/resume hello\r");
    t.sees("on this computer");
    t.press("\r");
    t.sees("Here I am.");
    t.until("this machine", |s| !s.contains("on slow"));
    t.press("\u{4}");
    assert!(t.child.wait().unwrap().success());

    // A machine that is away has its sessions in the list all the same.
    a.weather.there.send_replace(false);
    let mut t = open(&[]);
    t.sees("scripted");
    t.press("/resume count\r");
    t.sees("on box");
    t.press("\r");
    t.sees("Connecting to box again");
    a.weather.there.send_replace(true);
    t.sees("It counted to eight.");
    drop(t);
    assert_eq!(b.w.model.asked().len(), 1);
}

/// Waits until a machine that was added is connected.
fn up(t: &mut Window, name: &str) {
    let from = Instant::now();
    loop {
        t.press("/machine\r");
        t.sees("Machines");
        let line = |l: &str| l.contains(name) && l.contains("connected");
        let there = t.text().lines().any(line);
        t.press("\u{1b}");
        t.until("the list gone", |s| {
            !s.contains("among") && !s.contains("Machines")
        });
        if there {
            return;
        }
        assert!(from.elapsed() < Duration::from_secs(20), "{}", t.text());
        sleep(Duration::from_millis(200));
    }
}

/// From this machine to another and back, with code that is nowhere else, over a wire that is cut
/// in the middle of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_moves_to_another_machine_and_back() {
    let script = Script::new([bash("echo three >>a.txt"), says("Three is there.")]);
    let own = Script::new([
        bash("echo two >>a.txt"),
        says("Two is there."),
        says("Home again."),
    ]);
    let (Some(b), Some(here)) = (Box::new(script).await, World::new(own).await) else {
        return;
    };
    let work = here.path("work");
    fs::remove_dir_all(b.w.path("work")).unwrap();
    fs::remove_dir_all(work.join(".git")).unwrap();
    here.write("work/a.txt", "one\n");
    here.write("work/.gitignore", ".env\n");
    let git = |at: &std::path::Path, line: &str| {
        let who = "-c user.name=Ann -c user.email=ann@example.org -c init.defaultBranch=main";
        let line = line.replace("git ", &format!("git {who} "));
        let mut c = Command::new("sh");
        let out = run(c.args(["-ec", &line]).current_dir(at));
        assert!(out.status.success(), "{line}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(
        &work,
        "git init -q; git add .; git commit -qm first; git checkout -qb try",
    );
    git(
        &work,
        "head -c 3000000 /dev/urandom >new.bin; echo KEY=1 >.env",
    );
    let mut c = Command::new(program());
    c.args(["-m", "scripted", "write two"])
        .current_dir(&work)
        .env_clear()
        .envs(here.env())
        .env("CHEAPHAND_SSH", format!("ssh -F {}", b.at("ssh_config")));
    let mut t = Window::of(c);
    t.sees("Two is there.");
    t.press("/move box\r");
    t.sees("Moving sessions is off.");
    t.press("/settings move_sessions on\r");
    t.sees("move_sessions is true");
    t.press("/move box\r");
    t.sees("There is no other machine");
    t.press("/machine box\r");
    up(&mut t, "box");
    // Whoever has the other machine is asked too.
    t.press("/move box\r");
    t.sees("Moving sessions is off on box");
    let mut c = Command::new(program());
    c.args(["config", "move_sessions", "on"]).env_clear();
    assert!(run(c.envs(b.w.env())).status.success());

    b.weather.speed.store(400_000, Ordering::Relaxed);
    t.press("/move\r");
    t.sees("Move this session to");
    t.press("\r");
    t.sees("to box?");
    t.sees("the branch try");
    t.sees(".env");
    t.press("\r");
    t.sees("% of 3 MB");
    t.until("some of it", |s| {
        !s.contains(" 0% of") && s.contains("% of")
    });
    b.weather.there.send_replace(false);
    sleep(Duration::from_secs(4));
    // Nothing of it shows there, and nothing went here.
    let shown = fs::read_dir(b.w.path("home/sessions"));
    assert_eq!(shown.map_or(0, Iterator::count), 0);
    assert!(work.join("new.bin").exists());
    b.weather.speed.store(0, Ordering::Relaxed);
    b.weather.there.send_replace(true);
    t.sees("Moved here from");
    t.sees("on box");
    let there = b.w.path("work");
    assert_eq!(
        fs::read_to_string(there.join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(
        fs::read(there.join("new.bin")).unwrap(),
        fs::read(work.join("new.bin")).unwrap()
    );
    assert!(!there.join(".env").exists());
    let state = "git status --porcelain --branch; git log --format=%H";
    assert_eq!(git(&there, state), git(&work, state));

    // The one that stayed is no longer the one to go on with.
    let mut c = Command::new(program());
    c.args(["-c", "-p", "more"]).current_dir(&work).env_clear();
    let on = run(c.envs(here.env()));
    let said = String::from_utf8_lossy(&on.stderr);
    assert!(said.contains("no session to continue"), "{said}");
    let mut c = Command::new(program());
    c.arg("sessions").current_dir(&work).env_clear();
    let list = run(c.envs(here.env()));
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(list.contains("moved to box"), "{list}");

    t.press("write three\r");
    t.sees("Three is there.");
    let asked = b.w.model.asked()[0].to_string();
    assert!(asked.contains("write two") && asked.contains("Two is there."));
    t.press("/move here\r");
    t.sees("to this computer?");
    t.press("\r");
    t.until("back", |s| {
        s.contains("Moved here from") && !s.contains("to this computer")
    });
    let text = fs::read_to_string(work.join("a.txt")).unwrap();
    assert_eq!(text, "one\ntwo\nthree\n", "{}", t.text());
    t.press("are you back?\r");
    t.sees("Home again.");
    let last = here.model.asked().pop().unwrap().to_string();
    assert!(last.contains("Three is there."));
    assert_eq!(fs::read_to_string(work.join(".env")).unwrap(), "KEY=1\n");

    t.press("/quit\r");
    assert!(t.child.wait().unwrap().success());
}
