//! Changes that an agent sends its user for review: they come into what is kept about the session,
//! and are read from the checkout, or as they were once that is gone.

use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_core::Env;
use cheaphand_protocol::{
    Attachment, Command, Event, Intents, OpenSession, Permissions, Reviewed, SessionList,
};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Script, World, bash, says};
use serde_json::{Value, json};
use tokio::time::timeout;

const GIT: &str = "git -c user.name=a -c user.email=a@b.c";

struct Rig {
    w: World,
    client: Client,
    events: Events,
    session: String,
    /// What the server said to the user.
    heard: Vec<String>,
}

/// What `cheaphand review` leaves for the server, which isn't there to run in these tests.
fn send(title: &str, body: &str, n: u32) -> String {
    let body = if body.is_empty() {
        String::new()
    } else {
        format!(r#", "body": "{body}""#)
    };
    format!(
        "mkdir -p $CHEAPHAND_SENDS && echo '{{\"root\": \"'$PWD'\", \"branch\": \"b\", \"base\": \"main\", \"title\": \"{title}\"{body}, \"files\": 1, \"add\": {n}, \"del\": 0}}' > $CHEAPHAND_SENDS/{n}.json"
    )
}

impl Rig {
    /// A session in a checkout with one commit on `main`.
    async fn new(script: Script) -> Option<Self> {
        Self::with(script, |_, env| env).await
    }

    /// The same, in an environment that is made of the usual one.
    async fn with(script: Script, theirs: impl FnOnce(&World, Env) -> Env) -> Option<Self> {
        let w = World::new(script).await?;
        w.write("work/a.txt", "one\n");
        let s = Serving {
            home: w.path("home"),
            leave: false,
            port: None,
            build: "test".into(),
        };
        let env = w.env();
        tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
        let mut tries = 0;
        let (client, events) = loop {
            match connect(&w.path("home")).await {
                Ok(f) => break f,
                Err(e) if tries > 500 => panic!("{e}"),
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
            tries += 1;
        };
        let open = OpenSession {
            cwd: w.path("work").display().to_string(),
            env: theirs(&w, w.env()).into(),
            permissions: Some(Permissions::All),
            ..OpenSession::default()
        };
        let session = client.open(&open).await.unwrap().session;
        let mut r = Self {
            w,
            client,
            events,
            session,
            heard: Vec::new(),
        };
        r.until(|e| matches!(e, Event::Ready { .. })).await;
        Some(r)
    }

    async fn until(&mut self, fits: impl Fn(&Event) -> bool) {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let (_, h) = got.expect("it never came").expect("a server");
            if let Event::Note { text } = &h.event {
                self.heard.push(text.clone());
            }
            if fits(&h.event) {
                return;
            }
        }
    }

    /// Waits for something that the server says to the user.
    async fn told(&mut self, what: &str) {
        while !self.heard.iter().any(|t| t.contains(what)) {
            self.until(|e| matches!(e, Event::Note { .. })).await;
        }
    }

    async fn say(&mut self, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(&self.session, &c).await.unwrap();
        self.until(|e| matches!(e, Event::Idle { .. })).await;
    }

    /// What is attached to the session, once `fits`.
    async fn attached(&self, fits: impl Fn(&[Attachment]) -> bool) -> Vec<Attachment> {
        for _ in 0..300 {
            let list = self.client.call("session.list", json!({"cwd": ""})).await;
            let list: SessionList = serde_json::from_value(list.unwrap()).unwrap();
            let s = list.sessions.into_iter().find(|s| s.id == self.session);
            let all = s.map(|s| s.about.attachments).unwrap_or_default();
            if fits(&all) {
                return all;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("it never was attached");
    }

    /// Leaves `from` with a rewind, or takes one back.
    async fn go(&mut self, from: &str, how: Command) {
        self.client.command(from, &how).await.unwrap();
        self.session = loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let (_, h) = got.expect("it never came").expect("a server");
            if let Event::Moved { to, .. } = h.event {
                break to;
            }
        };
    }

    /// What a session stands under in the list, and whether a rewind left it.
    async fn place_of(&self, id: &str) -> (String, bool) {
        let list = self.client.sessions("").await.unwrap().sessions;
        let s = list.into_iter().find(|s| s.id == id).unwrap();
        (s.about.parent, s.left)
    }

    /// The sessions of all that is in the inbox.
    async fn waits(&self) -> Vec<String> {
        let all = self.client.call("intents.get", json!({})).await;
        let all: Intents = serde_json::from_value(all.unwrap()).unwrap();
        all.inbox.into_iter().map(|w| w.session).collect()
    }

    async fn read(&self, id: u64) -> Result<Reviewed, String> {
        let p = json!({"session": self.session, "id": id});
        let v: Result<Value, _> = self.client.call("review.read", p).await;
        Ok(serde_json::from_value(v.map_err(|e| e.to_string())?).unwrap())
    }
}

#[tokio::test]
async fn a_change_is_attached_brought_up_to_date_and_kept() {
    let begin = format!(
        "git init -qb main && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt && {GIT} commit -qam 'Add two' && echo three >> a.txt"
    );
    let script = Script::new([
        bash(&begin),
        bash(&send("Count on", "Why: **more**", 2)),
        says("There."),
        bash(&format!(
            "echo four >> a.txt; {GIT} commit -qam more; {}",
            send("", "", 3)
        )),
        says("Again."),
        // A second one, on another branch.
        bash(&send("Other", "", 5).replace("\"b\"", "\"main\"")),
        says("Two."),
        bash("git switch -q main && git branch -qD b"),
        says("Gone."),
        bash("rm -rf .git"),
        says("All gone."),
    ]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("go").await;
    let a = r.attached(|a| !a.is_empty()).await.remove(0);
    let review = a.review.as_deref().unwrap();
    assert_eq!((&*a.name, &*review.body), ("Count on", "Why: **more**"));
    assert_eq!((review.number, review.times, review.new), (1, 1, true));
    let now = r.read(a.id).await.unwrap();
    // Its commits, and what isn't committed yet.
    assert!(now.diff.contains("+two\n+three\n"), "{}", now.diff);
    let subjects: Vec<_> = now.commits.iter().map(|c| &*c.subject).collect();
    assert_eq!((&*now.base, subjects), ("main", vec!["Add two"]));

    // It is the same one, with the title and the words that it had.
    let looked = json!({"session": r.session, "change": {"do": "looked", "id": a.id}});
    let told: Result<Value, _> = r.client.call("about.change", looked).await;
    told.unwrap();
    r.say("more").await;
    let all = r
        .attached(|a| a[0].review.as_ref().is_some_and(|r| r.times == 2))
        .await;
    let review = all[0].review.as_deref().unwrap();
    assert_eq!((all.len(), all[0].id, &*all[0].name), (1, a.id, "Count on"));
    assert_eq!((review.add, review.new), (3, true));
    assert_eq!(review.body, "Why: **more**");
    r.say("other").await;
    r.attached(|a| a.len() == 2).await;

    // Without its branch, and without the repository, it shows as it was sent.
    for _ in 0..2 {
        r.say("away").await;
        let now = r.read(a.id).await.unwrap();
        assert!(now.kept, "{now:?}");
        assert!(now.diff.contains("+four"), "{}", now.diff);
    }
    assert!(r.read(99).await.unwrap_err().contains("isn't there"));
    // The agent was told nothing of it, and the panel holds nothing else from it.
    let asked = r.w.model.last("user", None);
    assert!(!asked.contains("Count on"), "{asked}");
}

/// `CHEAPHAND_TEST_RB` names the real program, where there is one to try this with.
#[tokio::test]
async fn what_goes_to_review_base_is_attached_too() {
    let rb = r#"rb() { mkdir -p $HOME/.rb && echo '{"reviews": [{"name": "work", "path": "'$PWD'", "branch": "b", "base": "refs/heads/main", "title": "From rb", "context": [{"kind": "description", "body": "Said there."}]}, {"path": "/elsewhere", "title": "Not ours"}]}' > $HOME/.rb/state.json; }; rb submit --title "From rb""#;
    let begin = format!(
        "git init -qb main && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt"
    );
    let real = std::env::var("CHEAPHAND_TEST_RB")
        .map(|rb| format!("{rb} submit --title 'From rb' --body '**What:** Said there.\n**Why:** a\n**Approach:** b\n**Tested:** c'"));
    let rb = real.as_deref().unwrap_or(rb);
    let script = Script::new([bash(&begin), bash(rb), says("There.")]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("go").await;
    let all = r.attached(|a| !a.is_empty()).await;
    let review = all[0].review.as_deref().unwrap();
    assert_eq!((all.len(), &*all[0].name), (1, "From rb"));
    assert!(review.body.contains("Said there."), "{}", review.body);
    assert_eq!(review.base, "main");
    assert_eq!((review.files, review.add), (1, 1));
}

/// A program that does what `rb` does as far as this needs it, and notes how it was called. What is
/// there is what the test writes there.
const STAND_IN: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo "rb 0.0.0"; exit; }
{ echo "$@"; cat; echo; echo "remote=$RB_REMOTE session=$RB_AGENT_SESSION"; } >> "$HOME/rb.log"
[ -e "$HOME/refuses" ] && { echo "rb: No room." >&2; exit 1; }
echo '{"number": 7, "link": "http://localhost:7420/local/work/pull/7", "id": 1}'
"#;

fn with_stand_in(w: &World, mut env: Env) -> Env {
    use std::os::unix::fs::PermissionsExt;
    w.write("bin/rb", STAND_IN);
    let at = w.path("bin/rb");
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", w.path("bin").display(), env["PATH"]);
    env.insert("PATH".into(), path);
    env.insert("GIT_AUTHOR_NAME".into(), "Jeff".into());
    env
}

/// What review-base's file holds with this comment of the user's.
fn state(work: &std::path::Path, text: &str, replies: &Value) -> String {
    let c = json!({"id": 1, "path": "a.txt", "line": 2, "text": "two", "author": "Jeff", "body": text, "at": 5, "replies": replies});
    json!({"reviews": [{"name": "work", "number": 7, "path": work, "comments": [c]}]}).to_string()
}

#[tokio::test]
async fn a_review_is_opened_in_review_base_and_its_comments_are_answered_there() {
    let begin = format!(
        "git init -qb main && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt; {}",
        send("Count on", "**What:** more", 1)
    );
    let script = Script::new([
        bash(&begin),
        says("There."),
        bash("echo three >> a.txt"),
        says("[#1] Because it follows one."),
    ]);
    let Some(mut r) = Rig::with(script, with_stand_in).await else {
        return;
    };
    r.say("go").await;
    let all = r.attached(|a| !a.is_empty()).await;
    let rb = all[0].review.as_ref().unwrap().rb.clone().unwrap();
    assert_eq!(rb.number, 7);
    assert!(all[0].about.ends_with("review-base #7"), "{}", all[0].about);
    let log = r.w.read("rb.log");
    let root = r.w.path("work").display().to_string();
    let want = format!(
        "submit {root} --as CheapHand --json --base main --title Count on --body -\n**What:** more\nremote=off session={}\n",
        r.session
    );
    assert_eq!(log, want);

    // What the user says there leads to a turn, and the answer goes there.
    let work = r.w.path("work");
    r.w.write(".rb/state.json", &state(&work, "why two?", &json!([])));
    r.until(|e| matches!(e, Event::Idle { .. })).await;
    let asked = r.w.model.last("user", Some(2));
    assert!(asked.contains("#1 "), "{asked}");
    assert!(asked.contains("a.txt:2\n> two\nwhy two?"), "{asked}");
    // The agent changed something for it, so the review is brought up to date, as it was described.
    let all = r
        .attached(|a| a[0].review.as_ref().is_some_and(|r| r.times == 2))
        .await;
    assert_eq!(all[0].review.as_ref().unwrap().body, "**What:** more");
    for _ in 0..500 {
        if r.w.read("rb.log").contains("\nreply") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let log = r.w.read("rb.log");
    let want = format!(
        "reply 1 - --in 7 --json --as CheapHand\nBecause it follows one.\nremote=off session={}\n",
        r.session
    );
    assert!(log.contains(&want), "{log}");
    assert_eq!(log.matches("\nsubmit").count(), 1, "{log}");
    assert_eq!(log.matches("\nreply").count(), 1, "{log}");

    // Closing it there is as good as being through with it here.
    let now = r.w.read(".rb/state.json");
    let mut now: Value = serde_json::from_str(&now).unwrap();
    now["reviews"][0]["closed"] = json!({"at": 9_999_999_999_u64, "by": "you"});
    r.w.write(".rb/state.json", &now.to_string());
    r.attached(|a| a[0].review.as_ref().is_some_and(|r| r.done))
        .await;
}

#[tokio::test]
async fn a_review_without_review_base_and_a_damaged_one_are_spoken_of() {
    let cut = "mkdir -p $CHEAPHAND_SENDS && echo '{\"root\": \"/w' > $CHEAPHAND_SENDS/9.json";
    let begin = format!(
        "git init -qb main && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt; {}",
        send("Count on", "x", 1)
    );
    let script = Script::new([
        bash(&begin),
        says("There."),
        bash(cut),
        says("Again."),
        bash(&format!("echo > $HOME/refuses; {}", send("", "", 2))),
        says("More."),
    ]);
    // None that this machine has takes part.
    let alone = |w: &World, mut env: Env| {
        std::fs::create_dir_all(w.path("bin")).unwrap();
        for p in ["git", "sh", "bash", "mkdir", "echo", "env", "cat"] {
            let all = std::env::var("PATH").unwrap();
            let mut all = std::env::split_paths(&all).map(|d| d.join(p));
            if let Some(at) = all.find(|p| p.is_file()) {
                std::os::unix::fs::symlink(at, w.path("bin").join(p)).unwrap();
            }
        }
        env.insert("PATH".into(), w.path("bin").display().to_string());
        env
    };
    let Some(mut r) = Rig::with(script, alone).await else {
        return;
    };
    r.say("go").await;
    r.told("brew install uhvesta/tap/rb").await;
    let all = r.attached(|a| !a.is_empty()).await;
    assert!(all[0].review.as_ref().unwrap().rb.is_none());

    // The user hears of what got lost, and it is still there.
    r.say("again").await;
    r.told("can't be read").await;
    let sends = cheaphand_core::sends_of(&r.w.path("home"), &r.session);
    assert!(sends.join("9.damaged").exists());

    // One that is refused shows here all the same.
    with_stand_in(&r.w, r.w.env());
    r.say("more").await;
    r.told("didn't take the review: No room.").await;
    r.attached(|a| a[0].review.as_ref().is_some_and(|r| r.times == 2))
        .await;
}

/// Opens a review with the real program.
fn begun() -> String {
    format!(
        "git init -qb main && git config user.name Jeff && git config user.email a@b.c && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt; {}",
        send(
            "Count on",
            "**What:** more\\n**Why:** a\\n**Approach:** b\\n**Tested:** c",
            1
        )
    )
}

/// Has the user comment there. It isn't new any more: it is made beside the file and then put in its
/// place at once.
fn says_there(text: &str, how: &str) -> String {
    format!(
        "cd $HOME; for i in 1 2 3 4 5 6 7 8 9; do [ -e .rb/state.json ] && break; sleep 0.3; done; \
         rm -rf aside && cp -r .rb aside && cd work && env -u RB_AGENT_SESSION RB_HOME=$HOME/aside rb {how} '{text}' --in 1 && \
         sed -E 's/\"at\": 1[0-9]+/\"at\": 5/' $HOME/aside/state.json > $HOME/.rb/new && mv $HOME/.rb/new $HOME/.rb/state.json"
    )
}

/// All that is said to the only comment there.
fn thread(r: &Rig) -> Vec<String> {
    let state: Value = serde_json::from_str(&r.w.read(".rb/state.json")).unwrap_or_default();
    let c = &state["reviews"][0]["comments"][0];
    let all = std::iter::once(c).chain(c["replies"].as_array().into_iter().flatten());
    all.filter_map(|s| {
        Some(format!(
            "{}: {}",
            s["author"].as_str()?,
            s["body"].as_str()?
        ))
    })
    .collect()
}

/// The same with the real program, where `CHEAPHAND_TEST_RB` names one.
#[tokio::test]
async fn the_real_review_base_has_the_whole_thread() {
    let Ok(rb) = std::env::var("CHEAPHAND_TEST_RB") else {
        eprintln!("Not tested: $CHEAPHAND_TEST_RB isn't set.");
        return;
    };
    let script = Script::new([
        bash(&begun()),
        bash(&says_there("why two?", "comment a.txt:2")),
        cheaphand_testkit::says("There."),
        cheaphand_testkit::says("[#1] Because it follows one."),
        cheaphand_testkit::says("Fine."),
        bash(&says_there("and three?", "reply 1")),
        cheaphand_testkit::says("Hm."),
        cheaphand_testkit::says("[#1] Later."),
    ]);
    let bin = std::path::PathBuf::from(rb);
    let theirs = move |_: &World, mut env: Env| {
        let path = format!("{}:{}", bin.parent().unwrap().display(), env["PATH"]);
        env.insert("PATH".into(), path);
        env
    };
    let Some(mut r) = Rig::with(script, theirs).await else {
        return;
    };
    r.say("go").await;
    r.until(|e| matches!(e, Event::Idle { .. })).await;
    let want = ["Jeff: why two?", "CheapHand: Because it follows one."];
    for _ in 0..200 {
        if thread(&r).len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(thread(&r), want);
    r.say("fine").await;
    r.say("hm").await;
    r.until(|e| matches!(e, Event::Idle { .. })).await;
    for _ in 0..200 {
        if thread(&r).len() > 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let more = ["Jeff: and three?", "CheapHand: Later."];
    assert_eq!(thread(&r), [want, more].concat());
}

/// A question that is written there is answered there, and only what is for the agent comes to it.
#[tokio::test]
async fn the_real_review_base_can_be_asked() {
    let Ok(rb) = std::env::var("CHEAPHAND_TEST_RB") else {
        eprintln!("Not tested: $CHEAPHAND_TEST_RB isn't set.");
        return;
    };
    let script = Script::new([
        bash(&begun()),
        bash(&says_there("@ask why two?", "comment a.txt:2")),
        cheaphand_testkit::says("There."),
        bash(&says_there("then say three", "reply 1")),
        cheaphand_testkit::says("Hm."),
        cheaphand_testkit::says("[#1] Done."),
    ])
    .when(
        "am reviewing",
        [cheaphand_testkit::says("Because it follows one.")],
    );
    let bin = std::path::PathBuf::from(rb);
    let theirs = move |_: &World, mut env: Env| {
        let path = format!("{}:{}", bin.parent().unwrap().display(), env["PATH"]);
        env.insert("PATH".into(), path);
        env
    };
    let Some(mut r) = Rig::with(script, theirs).await else {
        return;
    };
    let long = async |r: &Rig, n: usize| {
        for _ in 0..3000 {
            if thread(r).len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    r.say("go").await;
    long(&r, 2).await;
    let asked = [
        "Jeff: @ask why two?",
        "CheapHand @ask: Because it follows one.",
    ];
    assert_eq!(thread(&r), asked);
    let question = r.w.model.asked();
    let question = question.iter().map(Value::to_string);
    let question = question.filter(|q| q.contains("why two?") && q.contains("am reviewing"));
    let question = question.collect::<Vec<_>>().join("\n");
    for part in [
        "Its title: Count on",
        "In review-base: review 1",
        "/.rb/state.json",
    ] {
        assert!(question.contains(part), "{part}: {question}");
    }
    r.say("on").await;
    long(&r, 4).await;
    let then = ["Jeff: then say three", "CheapHand: Done."];
    assert_eq!(thread(&r), [asked, then].concat());
    let got = r.w.model.last("user", None);
    assert!(
        got.contains("(@ask answered: Because it follows one.)\nthen say three"),
        "{got}"
    );
}

/// What the page of `rb web` sends to its server.
async fn page_sends(port: u16, what: &str, body: &Value) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut tries = 0;
    let mut s = loop {
        match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            Ok(s) => break s,
            Err(e) if tries > 500 => panic!("{e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
        tries += 1;
    };
    let body = body.to_string();
    let len = body.len();
    let head = format!(
        "POST /api/{what} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}"
    );
    s.write_all(head.as_bytes()).await.unwrap();
    // It keeps the connection, so its end is no sign of anything.
    let mut out = vec![0; 4096];
    let n = s.read(&mut out).await.unwrap();
    String::from_utf8_lossy(&out[..n]).into_owned()
}

/// The page of `rb web` writes comments itself, without the program, and `@ask` works there too.
#[tokio::test]
async fn the_page_of_review_base_can_be_asked_in() {
    let Ok(rb) = std::env::var("CHEAPHAND_TEST_RB") else {
        eprintln!("Not tested: $CHEAPHAND_TEST_RB isn't set.");
        return;
    };
    let script = Script::new([bash(&begun()), cheaphand_testkit::says("Sent.")]).when(
        "am reviewing",
        [cheaphand_testkit::says("Because it follows one.")],
    );
    let bin = std::path::PathBuf::from(&rb);
    let theirs = move |_: &World, mut env: Env| {
        let path = format!("{}:{}", bin.parent().unwrap().display(), env["PATH"]);
        env.insert("PATH".into(), path);
        env
    };
    let Some(mut r) = Rig::with(script, theirs).await else {
        return;
    };
    r.say("go").await;
    for _ in 0..500 {
        if r.w.path(".rb/state.json").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // One that is free, as its listener is gone at once.
    let port = { std::net::TcpListener::bind("127.0.0.1:0") }
        .and_then(|l| l.local_addr())
        .unwrap()
        .port();
    let mut web = tokio::process::Command::new(&rb)
        .args(["web", "--no-open", "--port", &port.to_string()])
        .current_dir(r.w.path("work"))
        .env_clear()
        .envs(r.w.env())
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let c = json!({"review": "work", "path": "a.txt", "line": 2, "body": "@ask why two?"});
    let said = page_sends(port, "comment", &c).await;
    assert!(said.starts_with("HTTP/1.1 200"), "{said}");
    for _ in 0..3000 {
        if thread(&r).len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let want = [
        "Jeff: @ask why two?",
        "CheapHand @ask: Because it follows one.",
    ];
    assert_eq!(thread(&r), want);
    web.kill().await.unwrap();
}

/// A rewind goes on as another session, which has the reviews, the comments on them, and the
/// sessions that stood under the one it left.
#[tokio::test]
async fn reviews_and_what_stands_under_a_session_go_along_with_a_rewind() {
    let begin = format!(
        "git init -qb main && git add . && {GIT} commit -qm begin && git switch -qc b && echo two >> a.txt"
    );
    let script = Script::new([
        bash(&begin),
        bash(&send("Count on", "", 1)),
        says("There."),
        says("Under it."),
        says("More."),
    ]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("go").await;
    let id = r.attached(|a| !a.is_empty()).await[0].id;
    let was = r.read(id).await.unwrap();
    let main = r.session.clone();
    let note = json!({"do": "add", "root": r.w.path("work"), "at": {"file": "a.txt", "side": "new", "line": 2}, "code": "two", "text": "why?"});
    let note = json!({"session": main, "change": note});
    let told: Result<Value, _> = r.client.call("notes.change", note).await;
    told.unwrap();
    let open = OpenSession {
        cwd: r.w.path("work").display().to_string(),
        parent: main.clone(),
        env: r.w.env().into(),
        ..OpenSession::default()
    };
    let kid = r.client.open(&open).await.unwrap().session;
    r.session.clone_from(&kid);
    r.until(|e| matches!(e, Event::Ready { .. })).await;
    r.say("hello").await;
    r.session.clone_from(&main);
    r.say("again").await;

    r.client.command(&main, &Command::Points).await.unwrap();
    let list = loop {
        let (_, h) = r.events.recv().await.expect("a server");
        if let Event::Points { list, .. } = h.event {
            break list;
        }
    };
    let back = Command::Rewind {
        at: { list.iter() }
            .find(|p| p.text == "again")
            .unwrap()
            .id
            .clone(),
        talk: true,
        files: false,
        mine: false,
    };
    r.go(&main, back).await;
    assert_ne!(r.session, main);
    let all = r.attached(|a| !a.is_empty()).await;
    assert_eq!((all[0].id, &*all[0].name), (id, "Count on"));
    assert_eq!(r.read(id).await.unwrap().diff, was.diff);
    let again = OpenSession {
        resume: r.session.clone(),
        env: r.w.env().into(),
        ..OpenSession::default()
    };
    r.client.open(&again).await.unwrap();
    loop {
        let (s, h) = r.events.recv().await.expect("a server");
        if let Event::Notes { threads } = h.event
            && s == r.session
        {
            assert_eq!(threads[0].said[0].text, "why?");
            break;
        }
    }
    let on = r.session.clone();
    assert_eq!(r.place_of(&kid).await, (on.clone(), false));
    assert!(r.place_of(&main).await.1);
    assert_eq!(r.waits().await, [&*on]);
    r.until(|e| matches!(e, Event::Ready { .. })).await;

    // Once it is taken back they are where they were, and one can be put elsewhere.
    let back = Command::Rewind {
        at: "back".to_owned(),
        talk: true,
        files: false,
        mine: false,
    };
    r.go(&on, back).await;
    assert_eq!(r.session, main);
    assert_eq!(r.place_of(&kid).await.0, main);
    assert!(r.place_of(&on).await.1 && !r.place_of(&main).await.1);
    assert_eq!(r.waits().await, [main]);
}
