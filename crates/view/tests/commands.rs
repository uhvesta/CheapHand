//! Every slash command, typed in every situation a session can be in, with the real server and
//! runtime. What it comes to is compared with `commands.txt`. After a change that is meant,
//! `UPDATE_COMMANDS=1 cargo test -p cheaphand-view --test commands` writes that file anew; read
//! its diff before you commit it.

use std::fmt::Write;
use std::sync::mpsc;
use std::time::Duration;

use cheaphand_client::{Client, Events, connect};
use cheaphand_protocol::{Command, Event, OpenSession};
use cheaphand_server::{Serving, serve_in};
use cheaphand_testkit::{Script, World, bash, says};
use cheaphand_view::{Ask, Body, Chat, Effect, Entry, Side, builtins};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);

/// A front end without a window.
struct Front {
    w: World,
    chat: Chat,
    client: Client,
    events: Events,
    told: mpsc::Sender<(Ask, Result<Value, String>)>,
    answers: mpsc::Receiver<(Ask, Result<Value, String>)>,
    /// What the chat did besides asking the server.
    did: Vec<String>,
    waiting: usize,
}

impl Front {
    async fn new(script: Script) -> Option<Self> {
        let mut w = World::new(script).await?;
        w.set("trusted", json!([w.path("work")]));
        w.write("home/plugins/kit/plugin.json", r#"{"name": "kit"}"#);
        w.write(
            "home/plugins/kit/skills/tidy/SKILL.md",
            "---\ndescription: Tidies up\n---\nTidy.\n",
        );
        // A kind of chat of one's own.
        w.write(
            "home/profiles/helper.md",
            "---\nof: side\ndescription: Helps out\n---\nYou help out.\n\n{tools}\n",
        );
        let s = Serving {
            home: w.path("home"),
            leave: false,
            port: None,
            build: "test".into(),
        };
        let env = w.env();
        tokio::spawn(async move { serve_in(s, env).await.expect("a server") });
        let from = Instant::now();
        let (client, events) = loop {
            match connect(&w.path("home")).await {
                Ok(c) => break c,
                Err(e) if from.elapsed() > PATIENCE => panic!("{e}"),
                Err(_) => sleep(Duration::from_millis(10)).await,
            }
        };
        let (told, answers) = mpsc::channel();
        let opening = OpenSession {
            env: w.env().into(),
            ..OpenSession::default()
        };
        let cwd = w.path("work").display().to_string();
        let mut chat = Chat::new(&cwd, &w.env()["HOME"], opening);
        chat.now = 100_000;
        chat.keys_help = Vec::new();
        chat.open("");
        let mut f = Self {
            w,
            chat,
            client,
            events,
            told,
            answers,
            did: Vec::new(),
            waiting: 0,
        };
        f.until(|c| c.ready).await;
        f.settle().await;
        Some(f)
    }

    /// Goes on in a chat of this kind beside the session.
    async fn beside(&mut self, kind: &str) {
        self.chat = self.chat.beside(Side::named(kind), false);
        self.until(|c| c.ready).await;
        self.settle().await;
    }

    /// Takes in what there is, for at most a few milliseconds.
    async fn pump(&mut self) -> bool {
        for e in self.chat.effects() {
            match e {
                Effect::Ask(a @ Ask::InApp { .. }) => {
                    let Ask::InApp { session, .. } = &a else {
                        unreachable!()
                    };
                    let which = if *session == self.chat.session {
                        "this one"
                    } else {
                        "another one"
                    };
                    self.did.push(format!("shows {which} in the desktop app"));
                    self.waiting += 1;
                    let _ = self.told.send((a, Ok(serde_json::Value::Null)));
                }
                Effect::Ask(a) => {
                    let (method, params) = a.request();
                    let answer = self.client.call(&method, params);
                    let told = self.told.clone();
                    self.waiting += 1;
                    tokio::spawn(async move {
                        let r = answer.await.map_err(|e| e.message);
                        let _ = told.send((a, r));
                    });
                }
                Effect::Copy(t) => self.did.push(format!("copied {t:?}")),
                Effect::Carry(w) => {
                    let w = format!("{w:?}").replace(&self.chat.session, "this one");
                    self.did.push(format!("moves: {w}"));
                }
                Effect::Machine(w) => self.did.push(format!("machines: {w:?}")),
                Effect::Leave(how) => self.did.push(format!("left: {how:?}")),
                Effect::Draft(t) if !t.is_empty() => self.did.push(format!("in the box: {t:?}")),
                _ => {}
            }
        }
        let mut any = false;
        while let Ok((a, r)) = self.answers.try_recv() {
            self.waiting -= 1;
            self.chat.answered(a, r);
            any = true;
        }
        if let Ok(Some((s, h))) = timeout(Duration::from_millis(5), self.events.recv()).await {
            self.chat.happened(&s, h);
            any = true;
        }
        any
    }

    async fn until(&mut self, fits: impl Fn(&Chat) -> bool) {
        let from = Instant::now();
        while !fits(&self.chat) {
            self.pump().await;
            assert!(from.elapsed() < PATIENCE, "{:#?}", self.chat.entries);
        }
    }

    /// Waits until nothing more comes.
    async fn settle(&mut self) {
        let mut quiet = Instant::now();
        while quiet.elapsed() < Duration::from_millis(120) || self.waiting > 0 {
            if self.pump().await {
                quiet = Instant::now();
            }
        }
    }

    fn submit(&mut self, text: &str) {
        self.chat.typed(text, text.len());
        self.chat.submit(false);
    }

    async fn turn(&mut self, text: &str) {
        self.submit(text);
        self.until(|c| c.busy).await;
        self.until(|c| !c.busy).await;
        self.settle().await;
    }

    /// Types a command and says what came of it.
    async fn types(&mut self, text: &str) -> String {
        self.did.clear();
        // What the command before said is over.
        self.chat.now += 10_000;
        let session = self.chat.session.clone();
        let asked = !self.chat.questions.is_empty();
        let rested = !self.chat.busy;
        let last = self.chat.entries.last().map_or(0, |e| e.key);
        self.submit(text);
        self.did.clear();
        // Something comes of every command, though for some it takes a program or two.
        let from = Instant::now();
        let before = (self.chat.mode, self.chat.permissions);
        let told = |f: &Self| {
            let c = &f.chat;
            c.entries.last().is_some_and(|e| e.key > last && !e.live)
                || c.menu.is_some()
                || c.flashed().is_some()
                || c.reveal.is_some()
                || (c.mode, c.permissions) != before
                || c.session != session
                || !c.line().is_empty()
                || !f.did.is_empty()
        };
        while !told(self) && from.elapsed() < Duration::from_secs(5) {
            self.pump().await;
        }
        self.settle().await;
        if rested || (asked && self.chat.questions.is_empty()) {
            // A turn that it began comes to its end. The one that waited goes on, and what waited
            // for its end happens now.
            self.until(|c| !c.busy).await;
            self.settle().await;
        }
        let mut out = std::mem::take(&mut self.did);
        // What waits is told and taken back, so that the next one finds nothing before it.
        while let Some(w) = self.chat.line().pop() {
            out.push(format!("waits {}: {}", w.when.name(), w.text));
            let left = self.chat.line().len();
            self.chat.take_away(w.which);
            self.until(|c| c.line().len() < left).await;
            self.settle().await;
            self.did.clear();
            self.chat.typed("", 0);
            self.chat.now += 10_000;
        }
        if self.chat.session != session {
            out.push("another session".to_owned());
        }
        for e in self.chat.entries.iter().filter(|e| e.key > last) {
            out.push(match &e.body {
                Body::Note(t) => format!("· {}", t.lines().next().unwrap_or_default()),
                Body::Error(t) => format!("! {t}"),
                Body::User(t) => format!("› {}", t.chars().take(40).collect::<String>()),
                Body::Context { parts, .. } => format!("context in {} parts", parts.len()),
                Body::Usage(t) => {
                    let rows = t.parts.iter().flat_map(|p| &p.1);
                    let rows: Vec<_> = rows.map(|r| format!("{} {}", r.name, r.input)).collect();
                    format!("used: {}", rows.join(", "))
                }
                Body::Aside { answer, .. } => format!("aside: {answer}"),
                Body::Summary { head, .. } => format!("summary: {head}"),
                Body::Compacted(s) => format!("compacted: {}", s.n),
                Body::Hello => "greeting".to_owned(),
                _ => continue,
            });
        }
        if self.chat.reveal.take().is_some() {
            out.push("shows it".to_owned());
        }
        if let Some(t) = self.chat.flashed() {
            out.push(format!("({t})"));
        }
        if let Some(m) = self.chat.menu.take() {
            let first = m.chosen().map_or("", |i| &i.label).to_owned();
            out.push(format!("[{}: {} lines, {first}]", m.title, m.shown().len()));
        }
        let text = out.join(" | ");
        // Folders and sizes differ from run to run.
        let home = self.w.path("").display().to_string();
        let text = text.replace(home.trim_end_matches('/'), "HOME");
        match text.split_once(" of 128k tokens") {
            Some((_, rest)) => format!("· Context: SOME of 128k tokens{rest}"),
            None => text,
        }
    }
}

/// What is typed: commands that stay in the session and change nothing for the ones after them.
const TYPED: &[&str] = &[
    "/help",
    "/model",
    "/model other high",
    "/model scripted default",
    "/model a b c",
    "/effort",
    "/effort high",
    "/effort none",
    "/session checkpoints",
    "/mode",
    "/mode plan",
    "/mode chat",
    "/mode x",
    "/goal",
    "/goal off",
    "/goal resume",
    "/permissions",
    "/permissions edits",
    "/permissions x",
    "/allow all",
    "/yolo",
    "/yolo off",
    "/allow",
    "/allow npm test",
    "/deny",
    "/ask bash(",
    "/settings",
    "/settings compact_at 60%",
    "/settings compact_at much",
    "/settings nothing 1",
    "/settings theme",
    "/settings sandbox",
    "/rewind",
    "/undo",
    "/retry",
    "/fork",
    "/diff",
    "/pr nonsense",
    "/pr update",
    "/pair",
    "/app",
    "/app copilot",
    "/app copilot Fix it & go",
    "/intents",
    "/intents Take coupon codes",
    "/inbox",
    "/intent",
    "/intent pin",
    "/intent pin What: a shop",
    "/goal intent",
    "/btw what is this?",
    "/context",
    "/usage",
    "/status",
    "/cd",
    "/copy",
    "/copy code",
    "/copy output",
    "/copy command",
    "/copy 2",
    "/copy that",
    "/find zebra",
    "/find numbers",
    "/rename",
    "/rename A name",
    "/export",
    "/tasks",
    "/every 10m look",
    "/every look",
    "/schedules",
    "/queue",
    "/add-dir",
    "/add-dir /nowhere",
    "/skills",
    "/agents",
    "/profile",
    "/profile none",
    "/kinds",
    "/kinds ask",
    "/kinds side tools",
    "/kinds side effort low",
    "/kinds side effort",
    "/kinds side effort default",
    "/kinds nobody",
    "/kinds add ask of side",
    "/skills tidy",
    "/skills off nothing",
    "/plugins",
    "/plugins kit",
    "/plugins on kit",
    "/plugins on",
    "/plugins add",
    "/plugins add /nowhere",
    "/plugins frobnicate it",
    "/use-config",
    "/use-config claude",
    "/use-config claude off",
    "/use-config nobody",
    "/use-config claude frobnicate",
    "/mcp",
    "/mcp off",
    "/mcp frobnicate it",
    "/trust",
    "/resume",
    "/resume zebra",
    "/links",
    "/reviews",
    "/go",
    "/go zebra",
    "/go -",
    "/archived",
    "/machine",
    "/machine me@box",
    "/move box",
    "/move stop",
    "/unread",
    "/vim plain",
    "/nope",
    // It leaves another session, which the lists above would have.
    "/app Fix it & go",
];

const STATES: [&str; 10] = [
    "new",
    "after two turns",
    "while it works",
    "while it asks",
    "while it is summarized",
    "forked",
    "rewound",
    "side",
    "intent",
    "helper",
];

async fn in_state(state: &str) -> Option<Front> {
    let two = [
        bash("seq 3 > n.txt; cat n.txt"),
        says("Three numbers:\n```\n1 2 3\n```"),
        says("They are still there."),
    ];
    let long = bash("sleep 600");
    let script = match state {
        "new" => Script::new([]),
        "while it works" => Script::new(two.into_iter().chain([long])),
        "while it asks" => Script::new(two.into_iter().chain([bash("touch asked")])),
        "while it is summarized" => {
            let late = says("The gist.").after(Duration::from_secs(120));
            Script::new(two).when("summary", [late])
        }
        _ => Script::new(two),
    };
    let mut f = Front::new(script.when("what is this?", [says("A test.")])).await?;
    if state == "new" {
        return Some(f);
    }
    if let "side" | "intent" | "helper" = state {
        f.beside(state).await;
    }
    f.turn("write numbers").await;
    f.turn("and now?").await;
    match state {
        "while it works" => {
            f.submit("wait");
            let runs = |c: &Chat| matches!(&c.entries.last().map(|e| &e.body), Some(Body::Call(c)) if c.args == "sleep 600");
            f.until(runs).await;
        }
        "while it is summarized" => {
            f.submit("/compact");
            f.until(|c| c.compacting).await;
        }
        "while it asks" => {
            f.submit("/permissions ask");
            f.settle().await;
            f.submit("touch it");
            f.until(|c| !c.questions.is_empty()).await;
        }
        "forked" => {
            f.submit("/fork");
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.until(|c| {
                c.ready
                    && c.has_talk()
                    && matches!(c.entries.last().map(|e| &e.body), Some(Body::Note(_)))
            })
            .await;
        }
        "rewound" => {
            f.submit("/rewind");
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.settle().await;
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.until(|c| {
                c.ready && matches!(c.entries.last().map(|e| &e.body), Some(Body::Note(_)))
            })
            .await;
            f.chat.typed("", 0);
        }
        _ => {}
    }
    f.settle().await;
    Some(f)
}

#[tokio::test(flavor = "multi_thread")]
async fn every_command_in_every_state() {
    let mut all = Vec::new();
    for state in STATES {
        all.push(tokio::spawn(async move {
            let mut f = in_state(state).await?;
            let (busy, summed) = (f.chat.busy, f.chat.compacting);
            let mut out = Vec::new();
            for t in TYPED {
                out.push(f.types(t).await);
                // One that lets the command through which waits ends that turn.
                assert!(
                    f.chat.busy == busy || state == "while it asks",
                    "{state}: {t}"
                );
                assert_eq!(f.chat.compacting, summed, "{state}: {t}");
                assert!(!f.chat.ended && !f.chat.session.is_empty(), "{state}: {t}");
            }
            Some(out)
        }));
    }
    let mut columns = Vec::new();
    for a in all {
        let Some(c) = a.await.unwrap() else { return };
        columns.push(c);
    }
    let mut now = String::new();
    for (i, t) in TYPED.iter().enumerate() {
        let _ = writeln!(now, "{t}");
        // What most states have in common is said once.
        let mut said: Vec<(&str, Vec<&str>)> = Vec::new();
        for (state, c) in STATES.iter().zip(&columns) {
            match said.iter_mut().find(|s| s.0 == c[i]) {
                Some(s) => s.1.push(state),
                None => said.push((&c[i], vec![state])),
            }
        }
        for (text, states) in &said {
            let when = if said.len() == 1 {
                "always".to_owned()
            } else {
                states.join(", ")
            };
            let _ = writeln!(now, "    {when}: {text}");
        }
    }
    let was = include_str!("commands.txt");
    if std::env::var_os("UPDATE_COMMANDS").is_some() {
        let at = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/commands.txt");
        return std::fs::write(at, now).unwrap();
    }
    let other = was.lines().zip(now.lines()).position(|(a, b)| a != b);
    let Some(at) = other else {
        return assert_eq!(was.lines().count(), now.lines().count());
    };
    let near = |t: &str| {
        let lines = t.lines().skip(at.saturating_sub(3)).take(8);
        lines.collect::<Vec<_>>().join("\n")
    };
    panic!("--- it was\n{}\n--- it is\n{}", near(was), near(&now));
}

/// What is about the conversation is done in the order in which it was said, so it waits for the
/// turn, and for a summary that is being written.
#[tokio::test(flavor = "multi_thread")]
async fn what_changes_the_conversation_waits_for_what_is_at_work() {
    const LINES: &[&str] = &[
        "/clear",
        "/clear and then",
        "/compact",
        "/compact the numbers",
        "/uncompact",
        "/plan do it",
        "/autopilot do it",
        "/review",
        "/review the cart",
        "/init",
        "/tidy the shelf",
        "/rewind",
        "/undo",
    ];
    let mut all = Vec::new();
    for state in ["while it works", "while it is summarized"] {
        for kind in ["", "side", "intent"] {
            all.push(tokio::spawn(async move {
                let late = says("The gist.").after(Duration::from_secs(120));
                let script = Script::new([says("One."), bash("sleep 600")]);
                let mut f = Front::new(script.when("summary", [late])).await?;
                if !kind.is_empty() {
                    f.beside(kind).await;
                }
                f.turn("say one").await;
                if state == "while it works" {
                    f.submit("wait");
                    f.until(|c| c.busy).await;
                    f.settle().await;
                } else {
                    f.submit("/compact");
                    f.until(|c| c.compacting).await;
                }
                let s = f.chat.session.clone();
                for line in LINES {
                    let came = f.types(line).await;
                    let refused = came.contains("is for a session, and this is a chat");
                    assert!(
                        came == format!("waits after this turn: {line}")
                            || refused && !kind.is_empty(),
                        "{state}, {kind}: {line}: {came}"
                    );
                    assert!(f.chat.busy || f.chat.compacting, "{state}, {kind}: {line}");
                    assert_eq!(f.chat.session, s);
                }
                Some(())
            }));
        }
    }
    for a in all {
        a.await.unwrap();
    }
}

/// Plugins and skills from `/plugins` and `/skills`, picked from the lists and typed, before and
/// after something was said.
#[tokio::test(flavor = "multi_thread")]
async fn plugins_and_skills_are_looked_after() {
    let Some(mut f) = Front::new(Script::new([says("Hello."), says("Hello again.")])).await else {
        return;
    };
    f.w.write(
        "market/marketplace.json",
        r#"{"plugins": [{"name": "extra", "source": "./extra"}, {"name": "more", "source": "./more"}]}"#,
    );
    f.w.write(
        "market/extra/skills/polish/SKILL.md",
        "---\ndescription: Polishes\n---\nPolish.\n",
    );
    let system = |f: &Front| f.w.model.last("system", None);
    let pick = |f: &mut Front, label: &str| {
        let m = f.chat.menu.as_ref().expect("a list");
        let item = m.shown().into_iter().find(|i| i.label == label);
        let labels: Vec<_> = m.shown().iter().map(|i| i.label.clone()).collect();
        let item = item.unwrap_or_else(|| panic!("no {label} in {labels:?}"));
        let pick = item.pick.clone();
        f.chat.pick(pick);
    };
    let last = |f: &Front| match f.chat.entries.last().map(|e| &e.body) {
        Some(Body::Note(t) | Body::Error(t)) => t.clone(),
        b => panic!("{b:?}"),
    };

    // Nothing was said yet, so the session begins anew with what is added.
    let before = f.chat.session.clone();
    f.submit("/plugins marketplace add ../market");
    f.settle().await;
    pick(&mut f, "extra");
    f.until(|c| c.ready && matches!(c.entries.last().map(|e| &e.body), Some(Body::Note(_))))
        .await;
    assert_eq!(last(&f), "Added extra: 1 skill.");
    assert_ne!(f.chat.session, before);
    f.turn("hi").await;
    assert!(system(&f).contains("- polish: ") && system(&f).contains("- tidy: "));

    // Now it goes on as it is until it is told to load what there is.
    let before = f.chat.session.clone();
    f.submit("/skills");
    f.settle().await;
    pick(&mut f, "/tidy");
    pick(&mut f, "Turn it off");
    f.settle().await;
    let m = f.chat.menu.clone().expect("the list again");
    assert_eq!(m.chosen().unwrap().label, "/tidy");
    assert!(m.chosen().unwrap().hint.starts_with("off, of kit"));
    f.submit("/plugins remove extra");
    f.settle().await;
    assert_eq!(
        last(&f),
        "Removed extra. That holds for new sessions, and for this one after /plugins reload."
    );
    assert_eq!(f.chat.session, before);
    f.submit("/plugins");
    f.settle().await;
    pick(&mut f, "Use the changes here too");
    f.until(|c| c.ready).await;
    f.settle().await;
    assert_eq!(f.chat.session, before);
    f.turn("hi again").await;
    let now = system(&f);
    assert!(
        !now.contains("- polish: ") && !now.contains("- tidy: "),
        "{now}"
    );

    for (line, says) in [
        ("/skills on tidy", "tidy is on. That holds"),
        ("/plugins disable kit", "kit is off. That holds"),
        ("/plugins update", "There are no plugins to update."),
        ("/plugins remove extra", "There is no plugin extra in "),
    ] {
        f.submit(line);
        f.settle().await;
        assert!(last(&f).starts_with(says), "{line}: {}", last(&f));
    }
}

/// `/use-config` shows all of another program's setup first, and takes it after a yes.
#[tokio::test(flavor = "multi_thread")]
async fn the_setup_of_another_program_is_shown_and_then_used() {
    let Some(mut f) = Front::new(Script::new([says("Hello."), says("Hello again.")])).await else {
        return;
    };
    let pick = |f: &mut Front, label: &str| {
        let m = f.chat.menu.as_ref().expect("a list");
        let item = m.shown().into_iter().find(|i| i.label == label);
        let labels: Vec<_> = m.shown().iter().map(|i| i.label.clone()).collect();
        let item = item.unwrap_or_else(|| panic!("no {label} in {labels:?}"));
        let pick = item.pick.clone();
        f.chat.pick(pick);
    };
    let system = |f: &Front| f.w.model.last("system", None);
    f.w.write(".claude/CLAUDE.md", "Always say please.");
    let settings = json!({"permissions": {"allow": ["Bash(npm test:*)"], "deny": ["Bash(rm:*)"]}});
    f.w.write(".claude/settings.json", &settings.to_string());
    let servers =
        json!({"mcpServers": {"notes": {"command": "notes", "env": {"NOTES_KEY": "hush"}}}});
    f.w.write(".claude.json", &servers.to_string());
    f.turn("hi").await;
    assert!(!system(&f).contains("say please"));
    let before = f.chat.session.clone();
    f.submit("/use-config");
    f.settle().await;
    pick(&mut f, "Claude Code");
    f.settle().await;
    let m = f.chat.menu.as_ref().unwrap();
    assert!(
        m.title.starts_with("Use the setup of Claude Code"),
        "{}",
        m.title
    );
    let all: Vec<_> = { m.shown().into_iter() }
        .map(|i| (i.group, i.label.as_str(), i.hint.as_str()))
        .collect();
    let want = [
        ("", "Use all of this", ""),
        ("", "Not now", ""),
        ("Starts programs", "notes", "server: notes with NOTES_KEY"),
        ("Runs without asking", "npm test …", ""),
        ("Is asked about or never runs", "deny rm …", ""),
        ("Comes along as well", "~/.claude/CLAUDE.md", "instructions"),
    ];
    assert_eq!(all, want);
    pick(&mut f, "Use all of this");
    f.until(|c| c.ready && matches!(c.entries.last().map(|e| &e.body), Some(Body::Note(t)) if t.contains("is used from now on")))
        .await;
    assert_eq!(f.chat.session, before, "what was said stays");
    f.turn("hi again").await;
    assert!(system(&f).contains("Always say please."));
    // Its rules show as its own, and are taken away there.
    f.submit("/permissions");
    f.settle().await;
    let rules: Vec<_> = f
        .chat
        .rules
        .iter()
        .map(|r| (r.rule.as_str(), r.from.as_str()))
        .collect();
    assert_eq!(
        rules,
        [
            ("bash(rm:*)", "Claude Code"),
            ("bash(npm test:*)", "Claude Code")
        ]
    );
    f.submit("/use-config claude off");
    f.until(|c| c.ready && matches!(c.entries.last().map(|e| &e.body), Some(Body::Note(t)) if t.starts_with("Nothing of Claude Code")))
        .await;
    assert!(!f.w.read("home/config.json").contains("use_config"));
}

/// None is left out here without a reason.
#[test]
fn every_builtin_is_typed() {
    let elsewhere = [
        // They begin a turn, or leave the session.
        "plan",
        "autopilot",
        "review",
        "init",
        "compact",
        "uncompact",
        "new",
        "sub",
        "archive",
        "delete",
        "detach",
        "quit",
        // It opens a chat beside the session.
        "side",
        // It runs the program in a shell.
        "doctor",
        // It asks GitHub for a code.
        "login",
        // The same as /every, but it would come due.
        "after",
    ];
    for b in builtins() {
        let typed = |t: &&str| t[1..].split(' ').next() == Some(b.name);
        assert!(
            TYPED.iter().any(typed) || elsewhere.contains(&b.name),
            "/{}",
            b.name
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_that_begin_a_turn_or_leave() {
    let Some(mut f) = Front::new(Script::new([
        says("1. Look"),
        says("Looked."),
        says("Nothing is wrong."),
        says("It is written."),
        says("The gist."),
        says("ok"),
    ]))
    .await
    else {
        return;
    };
    f.turn("/plan look at it").await;
    assert_eq!(f.chat.menu.as_ref().unwrap().title, "The plan is ready");
    f.chat.choose();
    f.until(|c| c.busy).await;
    f.until(|c| !c.busy).await;
    f.settle().await;
    assert_eq!(f.chat.mode, cheaphand_protocol::AgentMode::Chat);
    f.turn("/review the last commit").await;
    assert!(
        f.w.model
            .last("user", None)
            .contains("Review the last commit.")
    );
    f.turn("/init").await;
    assert!(f.w.model.last("user", None).contains("AGENTS.md"));
    let compacts = f.types("/compact the numbers").await;
    f.until(|c| !c.compacting).await;
    f.settle().await;
    let summed = |e: &cheaphand_view::Entry| matches!(&e.body, Body::Compacted(s) if s.n == 1 && s.text.contains("The gist."));
    assert!(
        f.chat.entries.iter().any(summed),
        "{compacts} {:#?}",
        f.chat.entries
    );
    f.types("/uncompact").await;
    f.until(|c| {
        !c.entries
            .iter()
            .any(|e| matches!(e.body, Body::Compacted(_)))
    })
    .await;
    f.settle().await;
    assert_eq!(f.types("/detach").await, "left: Detach");
    assert_eq!(f.types("/exit").await, "left: Close");
    let s = f.chat.session.clone();
    // A fresh start works as the session did, whatever the settings say.
    f.types("/mode plan").await;
    f.types("/permissions edits").await;
    f.types("/model other high").await;
    let how = |c: &Chat| {
        let (model, effort) = (c.model.clone(), c.effort.clone());
        (model, effort, c.mode, c.permissions, c.cwd.clone())
    };
    let was = how(&f.chat);
    assert_eq!((was.0.as_str(), was.1.as_str()), ("other", "high"));
    assert!(f.types("/clear").await.contains("another session"));
    assert_ne!(f.chat.session, s);
    assert_eq!(how(&f.chat), was);
    assert!(!f.chat.has_talk());
    // The one before is there to go back to.
    f.submit("/resume");
    f.until(|c| c.menu.is_some()).await;
    f.chat.choose();
    f.until(|c| c.ready && c.session == s).await;
    f.settle().await;
    assert!(f.chat.has_talk());
    f.chat.tell(Command::Abort);
    f.settle().await;
    f.chat.happened(&s, Event::Stopped.into());
    assert!(f.chat.ended);
}

/// Under another, away and back, and gone.
#[tokio::test(flavor = "multi_thread")]
async fn sessions_are_put_away_and_deleted() {
    let Some(mut f) = Front::new(Script::new([says("one"), says("two")])).await else {
        return;
    };
    // Something else may stand behind it.
    let told = |c: &Chat, what: &str| {
        let is = |e: &Entry| matches!(&e.body, Body::Answer(t) if t == what);
        c.entries.iter().any(is) && !c.busy
    };
    f.submit("first");
    f.until(|c| told(c, "one")).await;
    f.settle().await;
    let top = f.chat.session.clone();
    f.submit("/sub second");
    f.until(|c| c.session != top && told(c, "two")).await;
    f.settle().await;
    let under = f.chat.session.clone();
    f.submit("/links");
    f.settle().await;
    // What the turn before changed may be looked up only now, and stand behind it.
    let last = |f: &Front| {
        let mut all = f.chat.entries.iter().rev();
        let note = all.find_map(|e| match &e.body {
            Body::Note(t) => Some(t.clone()),
            _ => None,
        });
        note.unwrap_or_default()
    };
    f.until(|c| c.entries.iter().any(|e| matches!(e.body, Body::Note(_))))
        .await;
    assert_eq!(last(&f), "Status: Open\nUnder: first");
    f.submit("/archive");
    f.until(|c| c.session != under && c.ready).await;
    f.settle().await;
    // It isn't offered any more, and is in the archive.
    f.submit("/resume");
    f.until(|c| c.menu.is_some()).await;
    let titles = |f: &Front| {
        let m = f.chat.menu.as_ref().expect("a list");
        m.shown()
            .iter()
            .map(|i| i.label.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&f), ["first"]);
    f.chat.escape();
    f.submit("/archived");
    f.until(|c| c.menu.is_some()).await;
    assert_eq!(titles(&f), ["second"]);
    f.chat.choose();
    f.settle().await;
    f.submit("/archived");
    f.settle().await;
    assert_eq!(last(&f), "There is nothing in the archive.");
    f.submit("/resume second");
    f.until(|c| c.menu.is_some()).await;
    f.chat.choose();
    f.until(|c| c.ready && c.session == under).await;
    f.settle().await;
    f.submit("/delete");
    f.until(|c| c.menu.is_some()).await;
    assert_eq!(titles(&f), ["Keep it", "Delete it for good"]);
    f.chat.menu.as_mut().expect("a list").step(false);
    f.chat.choose();
    f.until(|c| c.session != under && c.ready).await;
    f.settle().await;
    f.submit("/resume");
    f.until(|c| c.menu.is_some()).await;
    assert_eq!(titles(&f), ["first"]);
}

/// What goes back, copies, begins anew, makes shorter or runs a skill does so in every kind of chat
/// beside a session, which stays the kind that it is. The session hears nothing of it.
#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_chat_can_do_it() {
    let mut all = Vec::new();
    for kind in ["side", "intent", "helper"] {
        all.push(tokio::spawn(async move {
            let script = Script::new([
                says("One."),
                says("Two."),
                says("Another two."),
                says("Tidied."),
                says("On."),
                says("Anew."),
            ])
            .when("summary", [says("<summary>Said one.</summary>")]);
            let mut f = Front::new(script).await?;
            let main = f.chat.session.clone();
            let prompt = format!("You are of the kind {kind}.");
            let own = format!("---\nof: {kind}\n---\n{prompt}\n\n{{tools}}\n");
            let own = own.replace("of: helper", "of: side");
            f.w.write(&format!("home/profiles/{kind}.md"), &own);
            f.beside(kind).await;
            let is = |f: &Front| {
                let o = &f.chat;
                assert!(o.is_beside(), "{kind}");
                let told = f.w.model.last("system", None);
                assert!(told.contains(&prompt), "{kind}: {told}");
            };
            let earlier = |f: &Front| f.chat.earlier().map(|s| s.id.clone()).collect::<Vec<_>>();
            f.turn("say one").await;
            f.turn("say two").await;
            is(&f);
            let first = f.chat.session.clone();

            // Back to before the second message, which is in the box again.
            f.submit("/rewind");
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.settle().await;
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.until(|c| c.ready && c.session != first).await;
            f.settle().await;
            assert_eq!(f.chat.draft(), "say two", "{kind}");
            f.chat.typed("", 0);
            f.turn("say another two").await;
            is(&f);
            let rewound = f.chat.session.clone();
            let last = f.w.model.last("user", None);
            assert!(last.contains("another two"), "{kind}: {last}");
            f.submit("/resume");
            f.settle().await;
            assert_eq!(earlier(&f), [""; 0], "{kind}: the one that was left shows");

            // A copy, with the other among the earlier ones.
            f.submit("/fork");
            f.until(|c| c.menu.is_some()).await;
            f.chat.choose();
            f.until(|c| c.ready && c.session != rewound).await;
            f.settle().await;
            assert_eq!(earlier(&f), [rewound.as_str()], "{kind}");
            f.turn("/tidy the shelf").await;
            is(&f);
            let last = f.w.model.last("user", None);
            assert!(
                last.contains("/tidy the shelf\n") && last.contains("the skill tidy"),
                "{last}"
            );
            f.submit("/compact with They counted to two.");
            let short = |c: &Chat| {
                let told = |e: &Entry| matches!(&e.body, Body::Compacted(_));
                c.entries.iter().any(told)
            };
            f.until(short).await;
            f.turn("go on").await;
            is(&f);
            let all = f.w.model.asked().pop().unwrap().to_string();
            assert!(
                all.contains("counted to two") && !all.contains("another two"),
                "{all}"
            );
            f.submit("/uncompact");
            f.until(|c| !short(c)).await;
            f.settle().await;
            let copy = f.chat.session.clone();

            f.submit("/clear say it anew");
            f.until(|c| c.ready && c.session != copy).await;
            f.until(|c| !c.busy && c.has_talk()).await;
            f.settle().await;
            is(&f);
            assert_eq!(earlier(&f).len(), 2, "{kind}");
            assert_ne!(f.chat.session, main);
            Some(())
        }));
    }
    for a in all {
        a.await.unwrap();
    }
}
