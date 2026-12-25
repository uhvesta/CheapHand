//! A session on another machine, with the real `ssh` and `sshd`. The other machine is this one, as
//! it looks to whoever signs in: another home, another cheaphand folder, and a wire in between
//! that can be slow or cut.

mod pty;

use std::fs;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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
}

async fn carry(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin, w: Weather) {
    let mut there = w.there.subscribe();
    let mut buf = [0; 2048];
    let all = async {
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            if let Some(ms) = (n as u64 * 1000).checked_div(w.speed.load(Ordering::Relaxed)) {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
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
        let port = {
            let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            free.local_addr().unwrap().port()
        };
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
    t.press("/permissions\r");
    t.sees("now all, on box");
    t.press("\u{1b}[B\t\r");
    t.sees("New sessions start like this too, on box");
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
}
