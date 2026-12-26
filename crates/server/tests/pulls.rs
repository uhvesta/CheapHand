//! Sessions about a pull request, with a stand-in for GitHub.

use std::path::Path;
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_core::Env;
use cheaphand_protocol::{Command, Event, Happened, NoteChange, OpenSession, PullOf, Spot};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Forge, PULL, Script, World, bash, says};
use serde_json::{Value, json};
use tokio::time::timeout;

struct Front {
    client: Client,
    events: Events,
    env: Env,
    seen: Vec<Happened>,
}

async fn front(w: &World, f: &Forge) -> Front {
    let (home, env) = (w.path("home"), f.env(w));
    let s = Serving {
        home: home.clone(),
        leave: false,
        port: None,
        build: "test".into(),
    };
    let served = env.clone();
    tokio::spawn(async move { serve_in(s, served).await.expect("a server") });
    for _ in 0..500 {
        if let Ok((client, events)) = connect(&home).await {
            return Front {
                client,
                events,
                env,
                seen: Vec::new(),
            };
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the server doesn't answer");
}

impl Front {
    async fn until(&mut self, fits: impl Fn(&Event) -> bool) -> Event {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let Ok(Some((_, h))) = got else {
                panic!("it never came. What did: {:#?}", self.seen)
            };
            self.seen.push(h.clone());
            if fits(&h.event) {
                return h.event;
            }
        }
    }

    async fn pull(&mut self, fits: impl Fn(&PullOf) -> bool) -> PullOf {
        let is = |e: &Event| matches!(e, Event::Pull { pull } if fits(pull));
        match self.until(is).await {
            Event::Pull { pull } => pull,
            _ => unreachable!(),
        }
    }

    async fn open(&mut self, o: OpenSession) -> Result<String, String> {
        let o = OpenSession {
            env: self.env.clone().into(),
            ..o
        };
        let r = self.client.open(&o).await;
        r.map(|o| o.session).map_err(|e| e.message)
    }

    async fn turn(&mut self, session: &str, text: &str) {
        let c = Command::Prompt {
            text: text.into(),
            queue: false,
        };
        self.client.command(session, &c).await.unwrap();
        self.until(|e| matches!(e, Event::Idle { .. })).await;
    }

    async fn call(&self, method: &str, p: Value) -> Result<Value, String> {
        self.client.call(method, p).await.map_err(|e| e.message)
    }
}

fn about() -> OpenSession {
    OpenSession {
        pull: PULL.into(),
        ..OpenSession::default()
    }
}

fn read(cwd: &str, file: &str) -> String {
    std::fs::read_to_string(Path::new(cwd).join(file)).unwrap_or_default()
}

#[tokio::test]
async fn a_session_about_a_pull_request() {
    let script = Script::new([
        says("It takes the coupon off once."),
        // What it was told to look with runs without a question.
        bash("git diff origin/main...HEAD"),
        says("So it is."),
        bash("git push origin HEAD"),
        says("Then I leave it."),
        says("I see it."),
    ]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let hub = Forge::new(&w);
    let mut f = front(&w, &hub).await;
    let s = f.open(about()).await.unwrap();
    let p = f.pull(|_| true).await;
    assert_eq!(
        (p.name.as_str(), p.title.as_str(), p.newer),
        (PULL, "Take the coupon off once", 0)
    );
    let Event::Ready { cwd, .. } = f.until(|e| matches!(e, Event::Ready { .. })).await else {
        unreachable!()
    };
    assert!(cwd.ends_with("/shop") && cwd.contains("/spaces/"), "{cwd}");
    assert!(read(&cwd, "src/cart.rs").contains("saturating_sub"));

    // It is kept though nothing was said yet, with what belongs to it, and has nothing to lose.
    let all = f.client.sessions("").await.unwrap().sessions;
    let one = all.iter().find(|x| x.id == s).unwrap();
    assert_eq!(one.title, "Take the coupon off once");
    assert_eq!(one.about.attachments[0].target, p.url());
    assert_eq!(one.about.pull.as_ref(), Some(&p));
    let lost = f.call("session.losses", json!({"sessions": [s]})).await;
    assert_eq!(lost.unwrap()["losses"], json!([]));

    // The agent hears of it in one line, and nothing of the repository's own instructions.
    f.turn(&s, "What does it do?").await;
    let first = &w.model.asked()[0];
    let sent = first.to_string();
    assert!(sent.contains(PULL) && sent.contains("git diff origin/main...HEAD"));
    assert!(!sent.contains("MOO"), "{sent}");
    let info = f.call("folder.info", json!({"cwd": cwd})).await.unwrap();
    assert_eq!(
        (&info["trusted"], &info["has_files"]),
        (&json!(false), &json!(true))
    );

    let ask = json!({"session": s, "mode": "ask"});
    f.call("session.permissions", ask).await.unwrap();
    f.seen.clear();
    f.turn(&s, "Is that so?").await;
    let asked = |h: &Happened| matches!(h.event, Event::Permission { .. });
    assert!(!f.seen.iter().any(asked));
    let all = json!({"session": s, "mode": "all"});
    f.call("session.permissions", all).await.unwrap();

    // Whatever runs without asking, what goes to GitHub doesn't.
    let c = Command::Prompt {
        text: "Push it".into(),
        queue: false,
    };
    f.client.command(&s, &c).await.unwrap();
    let Event::Permission { id, .. } = f.until(|e| matches!(e, Event::Permission { .. })).await
    else {
        unreachable!()
    };
    let no = Command::from_params("answer", &json!({"id": id, "decision": "deny"})).unwrap();
    f.client.command(&s, &no).await.unwrap();
    f.until(|e| matches!(e, Event::Idle { .. })).await;

    // Something new comes in, and is only taken when it is asked for.
    hub.commit("src/cart.rs", "// new\n", "More");
    hub.push();
    let new = f.call("pull.look", json!({"session": s})).await.unwrap();
    assert_eq!(new["pull"]["newer"], 1);
    f.pull(|p| p.newer == 1).await;
    assert!(!read(&cwd, "src/cart.rs").contains("new"));
    std::fs::write(Path::new(&cwd).join("mine"), "x").unwrap();
    let why = f.call("pull.update", json!({"session": s})).await;
    assert!(why.unwrap_err().contains("aren't committed"));
    std::fs::remove_file(Path::new(&cwd).join("mine")).unwrap();
    // The agent's commands may write there from within a sandbox, and this is outside of it.
    let ran = w.path("ran");
    let names = |line: &str| format!("touch {}; {line}", ran.display());
    let config = |key: &str, value: &str| {
        let mut c = std::process::Command::new("git");
        c.args(["-C", &cwd, "config", key, value]);
        assert!(c.status().unwrap().success());
    };
    for (key, program) in [
        ("remote.origin.uploadpack", names("git-upload-pack")),
        ("filter.x.smudge", names("cat")),
        ("filter.x.clean", names("cat")),
        ("core.fsmonitor", names("true")),
    ] {
        config(key, &program);
    }
    let attributes = Path::new(&cwd).join(".git/info/attributes");
    std::fs::write(attributes, "* filter=x\n").unwrap();
    config("protocol.ext.allow", "always");
    let elsewhere = format!("ext::touch {}", ran.display());
    config("remote.origin.url", &elsewhere);
    let why = f.call("pull.update", json!({"session": s})).await;
    assert!(why.unwrap_err().contains("can't be fetched"));
    config("remote.origin.url", "https://github.com/acme/shop.git");
    f.call("pull.update", json!({"session": s})).await.unwrap();
    let p = f.pull(|p| p.newer == 0).await;
    assert_eq!(p.head, p.latest);
    assert_eq!(read(&cwd, "src/cart.rs"), "// new\n");
    assert!(!ran.exists());
    f.turn(&s, "And now?").await;
    let last = w.model.asked().last().unwrap().to_string();
    assert!(last.contains("has new commits, and the checkout is at"));

    // Its author wrote the last one anew.
    hub.amend("Better");
    hub.push();
    f.call("pull.look", json!({"session": s})).await.unwrap();
    assert!(f.pull(|p| p.newer > 0).await.rewritten);
    f.call("pull.update", json!({"session": s})).await.unwrap();
    assert!(!f.pull(|p| p.newer == 0).await.rewritten);
}

#[tokio::test]
async fn an_update_runs_nothing_of_a_repository_within() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let hub = Forge::new(&w);
    let mut f = front(&w, &hub).await;
    let s = f.open(about()).await.unwrap();
    let Event::Ready { cwd, .. } = f.until(|e| matches!(e, Event::Ready { .. })).await else {
        unreachable!()
    };
    let ran = w.path("ran");
    let names = |line: &str| format!("touch {}; {line}", ran.display());
    let sub = Path::new(&cwd).join("sub");
    std::fs::create_dir(&sub).unwrap();
    let git = |at: &Path, args: &[&str]| {
        let who = ["-c", "user.name=a", "-c", "user.email=a@b"];
        let mut c = std::process::Command::new("git");
        c.arg("-C").arg(at).args(who).args(args);
        c.env("GIT_CONFIG_GLOBAL", "/dev/null");
        let out = c.output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&sub, &["init", "-q"]);
    std::fs::write(sub.join("a"), "one").unwrap();
    git(&sub, &["add", "a"]);
    git(&sub, &["commit", "-q", "-m", "x"]);
    git(&sub, &["remote", "add", "origin", "."]);
    git(
        &sub,
        &[
            "config",
            "remote.origin.uploadpack",
            &names("git-upload-pack"),
        ],
    );
    git(&sub, &["config", "filter.x.clean", &names("cat")]);
    std::fs::write(sub.join(".git/info/attributes"), "a filter=x\n").unwrap();
    std::fs::write(sub.join("a"), "two").unwrap();
    let at = git(&sub, &["rev-parse", "HEAD"]);
    assert!(!ran.exists());
    let entry = format!("160000,{at},sub");
    let here = Path::new(&cwd);
    git(here, &["update-index", "--add", "--cacheinfo", &entry]);
    git(here, &["commit", "-q", "-m", "Mine"]);
    git(here, &["config", "fetch.recurseSubmodules", "true"]);
    git(here, &["config", "submodule.recurse", "true"]);
    hub.commit("src/cart.rs", "// new\n", "More");
    hub.push();
    let why = f.call("pull.update", json!({"session": s})).await;
    let why = why.unwrap_err();
    assert!(why.contains("aren't in the pull request"), "{why}");
    assert!(!ran.exists());
}

#[tokio::test]
async fn it_goes_on_though_nothing_was_said_in_it() {
    let Some(w) = World::new(Script::new([says("Yes.")])).await else {
        return;
    };
    let hub = Forge::new(&w);
    let mut f = front(&w, &hub).await;
    let s = f.open(about()).await.unwrap();
    f.until(|e| matches!(e, Event::Ready { .. })).await;
    f.client.close(&s).await.unwrap();
    let again = OpenSession {
        resume: s.clone(),
        ..OpenSession::default()
    };
    assert_eq!(f.open(again).await.unwrap(), s);
    f.pull(|_| true).await;
    f.until(|e| matches!(e, Event::Ready { .. })).await;
    f.turn(&s, "Still there?").await;
    let sent = w.model.asked()[0].to_string();
    assert!(sent.contains(PULL), "{sent}");
}

#[tokio::test]
async fn only_what_was_agreed_to_is_posted() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let hub = Forge::new(&w);
    let mut f = front(&w, &hub).await;
    let s = f.open(about()).await.unwrap();
    f.until(|e| matches!(e, Event::Ready { .. })).await;
    let change = NoteChange::Add {
        root: String::new(),
        at: Spot {
            file: "src/cart.rs".into(),
            line: 2,
            ..Spot::default()
        },
        code: "    sum.saturating_sub(coupon)".into(),
        text: "Why not checked_sub?".into(),
    };
    let p = json!({"session": s, "change": change});
    let id = f.call("notes.change", p).await.unwrap()["threads"][0]["id"].clone();
    assert_eq!(hub.posted(), "");
    let p = json!({"session": s, "notes": [{"id": id, "text": "Why not checked_sub?"}]});
    let r = f.call("pull.post", p).await.unwrap();
    assert!(r["url"].as_str().unwrap().contains("#review-1"));
    let got: Value = serde_json::from_str(&hub.posted()).unwrap();
    assert_eq!(got["event"], "COMMENT");
    let c = &got["comments"][0];
    assert_eq!(
        (&c["path"], &c["line"], &c["side"], &c["body"]),
        (
            &json!("src/cart.rs"),
            &json!(2),
            &json!("RIGHT"),
            &json!("Why not checked_sub?")
        )
    );
    f.until(|e| matches!(e, Event::Notes { threads } if threads[0].stands == cheaphand_protocol::Stands::Resolved)).await;
    f.call("pull.post", json!({"session": s, "text": "Thanks!"}))
        .await
        .unwrap();
    assert_eq!(hub.posted(), "{\"body\":\"Thanks!\"}");
}

#[tokio::test]
async fn the_list_and_what_goes_wrong() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let hub = Forge::new(&w);
    let mut f = front(&w, &hub).await;
    let l = f.call("pull.list", json!({})).await.unwrap();
    assert_eq!(l["mine"][0]["name"], PULL);
    assert_eq!(l["reviews"][0]["by"], "ada");
    let mut other = about();
    other.pull = "acme/shop#7".into();
    let why = f.open(other).await.unwrap_err();
    assert!(
        why.contains("GitHub has no pull request acme/shop#7"),
        "{why}"
    );
    for (said, want) in [
        (
            "To get started with GitHub CLI, please run:  gh auth login",
            "aren't signed in",
        ),
        ("error connecting to api.github.com", "can't be reached"),
    ] {
        hub.breaks(said);
        assert!(f.open(about()).await.unwrap_err().contains(want));
        assert!(
            f.call("pull.list", json!({}))
                .await
                .unwrap_err()
                .contains(want)
        );
        hub.breaks("");
    }
    // GitHub knows of it, and the code can't be had; or it can, and no session comes of it.
    let bare = w.path("forge/acme/shop.git");
    std::fs::rename(&bare, w.path("forge/away")).unwrap();
    std::fs::create_dir(&bare).unwrap();
    let why = f.open(about()).await.unwrap_err();
    assert!(why.contains("does not appear to be a git repo"), "{why}");
    std::fs::remove_dir(&bare).unwrap();
    std::fs::rename(w.path("forge/away"), &bare).unwrap();
    let mut wrong = about();
    wrong.agent = "nobody".into();
    let why = f.open(wrong).await.unwrap_err();
    assert!(why.contains("nobody"), "{why}");
    f.env.insert("PATH".into(), "/nowhere".into());
    let why = f.open(about()).await.unwrap_err();
    assert!(why.contains("gh isn't installed"), "{why}");
    // Nothing of what couldn't be done is left.
    let left = std::fs::read_dir(w.path("home/spaces")).map_or(0, Iterator::count);
    assert_eq!(left, 0);
}
