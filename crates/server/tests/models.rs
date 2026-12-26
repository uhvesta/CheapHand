//! The list of models, which all sessions have in common, with the real runtime and a stand-in for
//! Copilot that is slow.

use std::time::{Duration, Instant};

use cheaphand_client::{Client, Events, connect};
use cheaphand_core::Env;
use cheaphand_protocol::{Command, Event, Listing, OpenSession};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Copilot, Script, World};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

/// How long Copilot takes to list its models here, and what is no time at all beside that.
const SLOW: Duration = Duration::from_millis(1500);
const AT_ONCE: Duration = Duration::from_millis(500);

struct Rig {
    w: World,
    copilot: Copilot,
    env: Env,
}

struct Front {
    client: Client,
    events: Events,
    server: JoinHandle<()>,
}

type Told = (Vec<String>, String, bool);

impl Rig {
    async fn new(models: &[&str]) -> Option<Self> {
        let mut w = World::new(Script::new([])).await?;
        w.set("provider", Value::Null);
        w.set("model", json!(""));
        let copilot = Copilot::start(models).await;
        let env = copilot.sign_in(w.env(), "ann");
        Some(Self { w, copilot, env })
    }

    async fn serve(&self) -> Front {
        let s = Serving {
            home: self.w.path("home"),
            leave: false,
            port: None,
            build: "test".into(),
        };
        let mut env = self.env.clone();
        // Sessions rest soon.
        env.insert("CHEAPHAND_RESTS_AFTER".into(), "0.3".into());
        let server = tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
        for _ in 0..500 {
            if let Ok((client, events)) = connect(&self.w.path("home")).await {
                return Front {
                    client,
                    events,
                    server,
                };
            }
            sleep(Duration::from_millis(10)).await;
        }
        panic!("the server doesn't answer");
    }

    async fn open(&self, f: &mut Front, env: &Env) -> String {
        let o = OpenSession {
            cwd: self.w.path("work").display().to_string(),
            env: env.clone().into(),
            ..OpenSession::default()
        };
        let id = f.client.open(&o).await.unwrap().session;
        f.until(|e| matches!(e, Event::Ready { .. }).then_some(()))
            .await;
        id
    }

    fn asked(&self) -> usize {
        self.copilot.offers().asked
    }
}

impl Front {
    async fn until<T>(&mut self, fits: impl Fn(&Event) -> Option<T>) -> T {
        loop {
            let got = timeout(Duration::from_secs(30), self.events.recv()).await;
            let (_, h) = got.expect("in time").expect("an event");
            if let Some(t) = fits(&h.event) {
                return t;
            }
        }
    }

    async fn models(&mut self) -> Told {
        self.until(|e| match e {
            Event::Models { list, failed, more } => {
                let ids = list.iter().map(|m| m.id.clone()).collect();
                Some((ids, failed.clone(), *more))
            }
            _ => None,
        })
        .await
    }

    async fn ask(&self, session: &str, listing: Listing) {
        let c = Command::Models { listing };
        self.client.command(session, &c).await.unwrap();
    }

    async fn end(self) {
        assert_eq!(self.client.stop(true).await, Ok(true));
        self.server.await.unwrap();
    }
}

fn told(ids: &[&str], more: bool) -> Told {
    let ids = ids.iter().map(|i| (*i).to_owned()).collect();
    (ids, String::new(), more)
}

#[tokio::test]
async fn the_list_is_there_at_once_but_for_the_first_time() {
    let Some(r) = Rig::new(&["one", "two"]).await else {
        return;
    };
    r.copilot.offers().takes = SLOW;
    let mut f = r.serve().await;
    let a = r.open(&mut f, &r.env).await;
    f.ask(&a, Listing::Twice).await;
    // It says that it asks, if it wasn't done with that by itself.
    let first = f.models().await;
    if first.2 {
        assert_eq!(first, told(&[], true));
        assert_eq!(f.models().await, told(&["one", "two"], false));
    }
    let asked = r.asked();
    // Another session, and a client that knows nothing of lists that come twice.
    let b = r.open(&mut f, &r.env).await;
    for how in [Listing::Twice, Listing::Once] {
        // It is on no runtime by now, and needs none for this.
        sleep(Duration::from_secs(1)).await;
        let since = Instant::now();
        f.ask(&b, how).await;
        assert_eq!(f.models().await, told(&["one", "two"], false));
        assert!(since.elapsed() < AT_ONCE, "{:?}", since.elapsed());
    }
    // It is as good as new, so nobody else was asked, other than by the runtimes of the sessions.
    assert!(r.asked() <= asked + 1, "{} after {asked}", r.asked());
    f.end().await;

    // It is there after a new start, and what is new since comes by itself.
    r.copilot.offers().models.push("three".into());
    let mut f = r.serve().await;
    let c = r.open(&mut f, &r.env).await;
    let since = Instant::now();
    f.ask(&c, Listing::Once).await;
    assert_eq!(f.models().await, told(&["one", "two"], false));
    assert!(since.elapsed() < AT_ONCE, "{:?}", since.elapsed());
    for _ in 0..100 {
        sleep(Duration::from_millis(100)).await;
        f.ask(&c, Listing::Once).await;
        if f.models().await == told(&["one", "two", "three"], false) {
            return f.end().await;
        }
    }
    panic!("the new model never came");
}

#[tokio::test]
async fn a_refresh_is_a_new_list_for_all_who_wait_for_it() {
    let Some(r) = Rig::new(&["one"]).await else {
        return;
    };
    let mut f = r.serve().await;
    let a = r.open(&mut f, &r.env).await;
    let b = r.open(&mut f, &r.env).await;
    f.ask(&a, Listing::New).await;
    assert_eq!(f.models().await, told(&["one"], false));
    // The runtime that the sessions are on would go on with what it heard first.
    {
        let mut o = r.copilot.offers();
        o.models = vec!["one".into(), "two".into()];
        o.takes = SLOW;
    }
    let asked = r.asked();
    f.ask(&a, Listing::New).await;
    f.ask(&b, Listing::New).await;
    for _ in 0..2 {
        assert_eq!(f.models().await, told(&["one", "two"], false));
    }
    assert_eq!(r.asked(), asked + 1, "one request does for both");
    // Where it fails, what is known stays.
    r.copilot.offers().fails = true;
    f.ask(&a, Listing::New).await;
    let (list, why, _) = f.models().await;
    assert!(list.is_empty() && !why.is_empty());
    f.ask(&b, Listing::Once).await;
    assert_eq!(f.models().await, told(&["one", "two"], false));
    f.end().await;
}

#[tokio::test]
async fn each_account_has_a_list_of_its_own() {
    let Some(r) = Rig::new(&["one"]).await else {
        return;
    };
    let mut f = r.serve().await;
    let a = r.open(&mut f, &r.env).await;
    f.ask(&a, Listing::New).await;
    assert_eq!(f.models().await, told(&["one"], false));
    r.copilot.offers().models = vec!["other".into()];
    let bob = r.copilot.sign_in(r.w.env(), "bob");
    let b = r.open(&mut f, &bob).await;
    f.ask(&b, Listing::Once).await;
    assert_eq!(f.models().await, told(&["other"], false));
    f.ask(&a, Listing::Once).await;
    assert_eq!(f.models().await, told(&["one"], false));
    // Nothing that one signs in with is written down.
    let kept = r.w.read("home/cache/models.json");
    assert!(kept.contains("ann@") && kept.contains("bob@"), "{kept}");
    f.end().await;
}
