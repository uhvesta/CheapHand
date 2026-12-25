//! Changes that an agent sends its user for review: they come into what is kept about the session,
//! and are read from the checkout, or as they were once that is gone.

use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{
    Attachment, Command, Event, OpenSession, Permissions, Reviewed, SessionList,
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
            env: w.env(),
            permissions: Some(Permissions::All),
            ..OpenSession::default()
        };
        let session = client.open(&open).await.unwrap().session;
        let mut r = Self {
            w,
            client,
            events,
            session,
        };
        r.until(|e| matches!(e, Event::Ready { .. })).await;
        Some(r)
    }

    async fn until(&mut self, fits: impl Fn(&Event) -> bool) {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let (_, h) = got.expect("it never came").expect("a server");
            if fits(&h.event) {
                return;
            }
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
        .map(|rb| format!("{rb} submit --title 'From rb' --body 'Said there.'"));
    let rb = real.as_deref().unwrap_or(rb);
    let script = Script::new([bash(&begin), bash(rb), says("There.")]);
    let Some(mut r) = Rig::new(script).await else {
        return;
    };
    r.say("go").await;
    let all = r.attached(|a| !a.is_empty()).await;
    let review = all[0].review.as_deref().unwrap();
    assert_eq!((all.len(), &*all[0].name), (1, "From rb"));
    assert_eq!((&*review.body, &*review.base), ("Said there.", "main"));
    assert_eq!((review.files, review.add), (1, 1));
}
