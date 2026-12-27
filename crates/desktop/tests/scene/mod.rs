//! The window without a screen: a server that answers from a script, a clock that stands still, and
//! pictures of what it all looks like.

#![allow(dead_code, reason = "each test uses a part of it")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cheaphand_desktop::aside::Purpose;
use cheaphand_desktop::desk::{Action, Desk};
use cheaphand_desktop::drafts::Drafts;
use cheaphand_desktop::look::{Assets, fonts};
use cheaphand_desktop::shell::{Shell, bind_keys};
use cheaphand_desktop::world::{Desktop, Link, Server, World};
use cheaphand_protocol::{
    About, AboutChange, AgentMode, Attachment, AttachmentKind, Earlier, Event, FileChange,
    Happened, Haul, Intent, IntentChange, Intents, KindsView, NoteChange, OpenSession, Permissions,
    Said, SessionEntry, SettingKind, SettingView, SettingsView, Standing, Stands, Take, Thread,
    addressed,
};
use cheaphand_view::Notice;
use gpui::base::{Root, ScrollbarMotion, Theme};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Entity, FileDropEvent, HeadlessAppContext, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, PlatformTextSystem, Point, ScrollDelta, ScrollEvent, Size, TouchPhase,
    point, px, size,
};
use image::RgbaImage;
use serde_json::{Value, json};
use tca::{BoxFuture, Sender};
use tokio::runtime::Runtime;

pub const S: &str = "s1";
/// A folder that cheaphand made for a session.
pub const OWN: &str = "/home/me/.cheaphand/spaces/brave-otter";
pub const HOUR: u64 = 3_600_000;
/// When the list of sessions is asked for, in Unix time.
pub const NOW: u64 = 1_800_000_000_000;

/// Bars that are there at once and stay, so that no picture depends on how long it took.
fn still(cx: &mut App) {
    let motion = ScrollbarMotion::default().with_idle(std::time::Duration::from_secs(3600));
    if Theme::global(cx).scrollbar.motion() != motion {
        let theme = Theme::global_mut(cx);
        theme.scrollbar = theme.scrollbar.clone().with_motion(motion);
    }
}

fn whole<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the window asked for and did outside itself.
#[derive(Default)]
pub struct Outside {
    pub asked: Mutex<Vec<(String, Value)>>,
    /// The machine that each request went to, and what was done with machines.
    pub sent: Mutex<Vec<(String, String)>>,
    pub reached: Mutex<Vec<String>>,
    pub copied: Mutex<Vec<String>>,
    pub told: Mutex<Vec<(u64, Notice)>>,
    pub said: Mutex<Vec<String>>,
    pub drafts: Mutex<Drafts>,
    settings: Mutex<Vec<SettingView>>,
    /// As the server told of them, with a few that were changed or added.
    kinds: Mutex<KindsView>,
    pub sessions: Mutex<Vec<SessionEntry>>,
    /// The chats beside the session.
    pub chats: Mutex<Vec<SessionEntry>>,
    pub diff: Mutex<String>,
    pub checkouts: Mutex<Vec<String>>,
    pub notes: Mutex<Vec<Thread>>,
    /// What is known of names in the code, by what is asked for.
    pub names: Mutex<serde_json::Map<String, Value>>,
    /// Why nothing about comments is done.
    pub refuses: Mutex<String>,
    pub intents: Mutex<Intents>,
    /// What was said in the session `long` before what is sent of it.
    pub earlier: Mutex<Vec<Happened>>,
    /// The session that is to go, which was asked for last, and what was done with it.
    pub haul: Mutex<Haul>,
    pub hauled: Mutex<Vec<String>>,
    tell: Mutex<Option<Sender<Action>>>,
    now: AtomicU64,
    opened: AtomicU64,
}

impl Outside {
    fn answer(&self, method: &str, params: &Value) -> Value {
        match method {
            "session.open" => {
                let resume = params["resume"].as_str().unwrap_or_default();
                let id = if resume.is_empty() {
                    format!("s{}", self.opened.fetch_add(1, Ordering::Relaxed) + 1)
                } else {
                    resume.to_owned()
                };
                let intent = whole(&self.intents).of(&id).is_some();
                let earlier = whole(&self.earlier).len();
                let before = if id == "long" { earlier } else { 0 };
                json!({"session": id, "intent": intent, "before": before})
            }
            "session.earlier" => {
                let end = params["before"].as_u64().unwrap() as usize;
                let from = end.saturating_sub(40);
                let page = &whole(&self.earlier)[from..end];
                serde_json::from_str(&Earlier::text(page, from as u64)).unwrap()
            }
            "intents.get" => serde_json::to_value(&*whole(&self.intents)).unwrap(),
            "intents.add" => {
                let new = serde_json::from_value(params.clone()).unwrap();
                let mut all = whole(&self.intents);
                let id = format!("new-{}", all.intents.len());
                all.add(&id, new, NOW).unwrap();
                whole(&self.sessions).push(of_intent(all.get(&id).unwrap()));
                json!({"session": id})
            }
            "intents.run" => {
                let mut all = whole(&self.intents);
                all.run = params["on"].as_bool().unwrap_or(all.run);
                all.at_once = params["at_once"].as_u64().unwrap_or(all.at_once);
                json!({})
            }
            "session.reply" | "session.answer" => {
                whole(&self.intents)
                    .inbox
                    .retain(|w| params["id"] != w.why.id.as_str());
                json!({})
            }
            "session.list" if params["beside"].is_string() => {
                json!({"sessions": *whole(&self.chats)})
            }
            "session.list" => {
                let mut all = whole(&self.sessions).clone();
                all.retain(|s| s.kept_by.is_empty() || params["elsewhere"] == true);
                json!({"sessions": all})
            }
            "shell.open" => json!({"id": "shell-1"}),
            "shell.list" => json!({"shells": [{"id": "shell-1", "runs": "cargo"}]}),
            "file.read" => {
                let path = params["path"].as_str().unwrap_or_default();
                json!({"path": path, "text": "let a = 1;\nlet b = 2;\nlet d = 4;\n", "stamp": "1"})
            }
            "folder.info" => json!({"trusted": true, "space": params["cwd"] == OWN}),
            "folder.files" => json!({"files": ["src/cart.rs", "src/card.rs", "README.md"]}),
            "settings.set" => {
                let mut all = whole(&self.settings);
                for s in all.iter_mut().filter(|s| params["key"] == s.key.as_str()) {
                    params["value"]
                        .as_str()
                        .unwrap_or_default()
                        .clone_into(&mut s.value);
                    s.set = true;
                }
                drop(all);
                self.view()
            }
            "settings.get" => self.view(),
            "kinds.get" | "kinds.remove" => json!(*whole(&self.kinds)),
            "kinds.set" => {
                let mut all = whole(&self.kinds);
                let first: KindsView = serde_json::from_str(include_str!("kinds.json")).unwrap();
                let kinds = all.kinds.iter_mut();
                for k in kinds.filter(|k| params["name"] == k.name.as_str()) {
                    let value = params["value"].as_str().unwrap_or_default();
                    let key = params["key"].as_str().unwrap_or_default();
                    match key {
                        "model" => value.clone_into(&mut k.model),
                        "effort" => value.clone_into(&mut k.effort),
                        "prompt" if value.is_empty() => {
                            let first = first.kinds.iter().find(|o| o.name == k.name);
                            first.unwrap().prompt.clone_into(&mut k.prompt);
                        }
                        "prompt" => value.clone_into(&mut k.prompt),
                        "tools" => k.tools = value.split(", ").map(str::to_owned).collect(),
                        _ => {}
                    }
                    k.own.retain(|o| o != key);
                    if !params["value"].is_null() {
                        k.own.push(key.to_owned());
                    }
                }
                json!(*all)
            }
            "kinds.add" => {
                let mut all = whole(&self.kinds);
                let of = all.kinds.iter().find(|k| params["of"] == k.name.as_str());
                let mut new = of.unwrap().clone();
                params["name"].as_str().unwrap().clone_into(&mut new.name);
                new.given = false;
                match params["models"].as_str().unwrap_or_default() {
                    "" => new.kind.clone_from(&new.name),
                    models => new.models = vec![models.to_owned()],
                }
                all.kinds.push(new);
                json!(*all)
            }
            "about.change" => {
                let id = params["session"].as_str().unwrap_or_default();
                let change = serde_json::from_value(params["change"].clone()).unwrap();
                let mut all = whole(&self.sessions);
                let titles: Vec<_> = all
                    .iter()
                    .map(|s| (s.id.clone(), s.title.clone()))
                    .collect();
                let title = |id: &str| {
                    let t = titles.iter().find(|t| t.0 == id);
                    t.map(|t| t.1.clone()).unwrap_or_default()
                };
                let mut other = About::default();
                let about = match all.iter_mut().find(|s| s.id == id) {
                    Some(s) => &mut s.about,
                    None => &mut other,
                };
                about.apply(change, NOW, title).unwrap();
                for a in &mut about.attachments {
                    if a.kind == AttachmentKind::Pull {
                        a.about = "Open · Take the coupon off once".into();
                    }
                }
                serde_json::to_value(about).unwrap()
            }
            "notes.change" => {
                let mut all = whole(&self.notes);
                let change = serde_json::from_value(params["change"].clone()).unwrap();
                let kind = |text: &str| addressed(text).filter(|a| a.to == "ask").map(|a| a.to);
                let said = |text: String| Said {
                    by: kind(&text).unwrap_or_default(),
                    text,
                    ..Said::default()
                };
                // One with a name in front is on its way at once.
                let stands = |with: &str| match with {
                    "" => Stands::Unsent,
                    _ => Stands::Sent,
                };
                match change {
                    NoteChange::Add {
                        root,
                        at,
                        code,
                        text,
                    } => {
                        let id = all.len() as u64 + 1;
                        all.push(Thread {
                            id,
                            root,
                            at,
                            code,
                            with: kind(&text).unwrap_or_default(),
                            stands: stands(&kind(&text).unwrap_or_default()),
                            said: vec![said(text)],
                            ..Thread::default()
                        });
                    }
                    NoteChange::Reply { id, text } => {
                        let t = all.iter_mut().find(|t| t.id == id).unwrap();
                        t.with = kind(&text).unwrap_or_default();
                        t.said.push(said(text));
                        t.stands = stands(&t.with);
                    }
                    NoteChange::Resolve { id, .. } => {
                        let t = all.iter_mut().find(|t| t.id == id).unwrap();
                        t.stands = Stands::Resolved;
                    }
                    NoteChange::Remove { id } => all.retain(|t| t.id != id),
                }
                json!({"threads": *all})
            }
            "notes.send" => {
                let mut all = whole(&self.notes);
                for t in all.iter_mut().filter(|t| t.stands == Stands::Unsent) {
                    t.stands = Stands::Sent;
                }
                json!({"threads": *all})
            }
            "code.names" => whole(&self.names)
                .get(params["get"].as_str().unwrap())
                .cloned()
                .unwrap_or_default(),
            "review.list" => json!({"checkouts": *whole(&self.checkouts)}),
            "review.diff" => json!({"diff": self.diff()}),
            "review.read" => {
                let mut v = commits();
                v["diff"] = self.diff().into();
                (v["branch"], v["base"]) = ("coupon-once".into(), "main".into());
                v
            }
            "pull.list" => json!({
                "mine": [
                    {"name": "acme/shop#142", "title": "Take the coupon off once", "ago": 2 * HOUR},
                    {"name": "acme/shop#139", "title": "Round prices the same everywhere", "ago": 80 * HOUR, "draft": true},
                ],
                "reviews": [{"name": "acme/api#77", "title": "Send the invoice as a PDF", "by": "ada", "ago": 20 * HOUR}],
            }),
            "pull.look" | "pull.update" => json!({"pull": {
                "name": "acme/shop#142", "title": "Take the coupon off once", "state": "Open",
                "base": "main", "head": "a", "latest": "a",
            }}),
            "pull.read" => {
                let mut v = commits();
                v["diff"] = self.diff().into();
                v["about"] = "Open · Take the coupon off once".into();
                v["title"] = "Take the coupon off once".into();
                v["body"] = SAYS.into();
                (v["by"], v["branch"], v["base"]) = ("ada".into(), "coupon".into(), "main".into());
                v
            }
            _ => json!({}),
        }
    }

    fn diff(&self) -> String {
        whole(&self.diff).clone()
    }

    fn view(&self) -> Value {
        let v = SettingsView {
            path: "/home/me/.cheaphand/config.json".into(),
            settings: whole(&self.settings).clone(),
        };
        serde_json::to_value(v).unwrap()
    }
}

/// The description of a change, as its author wrote it.
pub const SAYS: &str = "`total` took the coupon off **twice**, so two customers paid too little last week.\n\n- The coupon comes off once\n- One that is worth more than the cart makes it 0\n\n```rust\nassert_eq!(total(&[3], 5), 0);\n```\n\nTested with `sh test.sh`.";

/// The time that the clock shows, since what is drawn of review-base says how long ago that was.
pub fn clock() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as u64
}

fn commits() -> Value {
    let at = clock();
    json!({"commits": [
        {"sha": "ca78db6e5d0f", "by": "ada", "at": at, "subject": "Take the coupon off once"},
        {"sha": "4145eb4c0a11", "by": "ada", "at": at, "subject": "Test a coupon that is worth more than the cart"},
    ]})
}

/// The same for the app to hold.
struct Seen(Arc<Outside>);

impl std::ops::Deref for Seen {
    type Target = Outside;

    fn deref(&self) -> &Outside {
        &self.0
    }
}

impl Server for Seen {
    fn link(&self, tell: Sender<Action>) -> BoxFuture<()> {
        tell.send(Action::Link(Link::Up));
        *whole(&self.tell) = Some(tell);
        Box::pin(std::future::pending())
    }

    fn machines(&self, all: &[String], new: Option<&str>) {
        let line = format!("machines {} new {}", all.join(" "), new.unwrap_or("-"));
        whole(&self.reached).push(line);
    }

    fn reach(&self, machine: &str, mend: bool) {
        whole(&self.reached).push(format!("reach {machine} {mend}"));
    }

    fn answer(&self, id: u64, says: Option<cheaphand_client::Hush>) {
        whole(&self.reached).push(format!("answer {id} {}", says.map_or("-".into(), |h| h.0)));
    }

    fn call(&self, machine: &str, method: &str, params: Value) -> BoxFuture<Result<Value, String>> {
        whole(&self.sent).push((machine.to_owned(), method.to_owned()));
        let why = whole(&self.refuses).clone();
        let refuses = method.starts_with("notes.") || method == "intents.change";
        let answer = if refuses && !why.is_empty() {
            Err(why)
        } else if method == "intents.change" {
            let change = serde_json::from_value(params["change"].clone()).unwrap();
            let id = params["session"].as_str().unwrap().to_owned();
            let mut all = whole(&self.0.intents);
            if matches!(change, IntentChange::Agree | IntentChange::NotYet { .. }) {
                all.inbox.retain(|w| w.session != id);
            }
            all.change(&id, change, NOW).map(|()| json!({}))
        } else {
            let mut v = self.0.answer(method, &params);
            if method == "session.list"
                && let Some(all) = v["sessions"].as_array_mut()
            {
                all.retain(|s| s["host"].as_str().unwrap_or_default() == machine);
            }
            Ok(v)
        };
        whole(&self.asked).push((method.to_owned(), params));
        Box::pin(async move { answer })
    }

    fn weigh(&self, from: &str, to: &str, take: Take) -> BoxFuture<Result<Haul, String>> {
        whole(&self.hauled).push(format!("weigh {} {from} > {to}", take.session));
        let mut h = whole(&self.haul);
        (h.from, h.to) = (from.into(), to.into());
        h.going.session.clone_from(&take.session);
        for (s, id) in h.going.sessions.iter_mut().zip([&take.session]) {
            s.id.clone_from(id);
        }
        h.take = take;
        let h = h.clone();
        Box::pin(async move { Ok(h) })
    }

    fn carry(&self, talk: u64, h: Haul, _: Sender<Action>) -> BoxFuture<()> {
        let files = h.take.files.join(" ");
        let line = format!("carry {} {talk} {files}", h.take.session);
        whole(&self.hauled).push(line);
        *whole(&self.haul) = h;
        Box::pin(std::future::ready(()))
    }

    fn stop_carry(&self) {
        whole(&self.hauled).push("stop".into());
    }
}

impl Desktop for Seen {
    fn now(&self) -> u64 {
        self.now.load(Ordering::Relaxed)
    }

    fn copy(&self, text: String) {
        whole(&self.copied).push(text);
    }

    fn open_app(&self, link: &str) -> Result<(), String> {
        whole(&self.copied).push(link.to_owned());
        Ok(())
    }

    fn notify(&self, talk: u64, notice: Notice) {
        whole(&self.told).push((talk, notice));
    }

    fn said(&self, _: &str) -> Vec<String> {
        vec!["an earlier message".into()]
    }

    fn say(&self, _: &str, text: &str) {
        whole(&self.said).push(text.to_owned());
    }

    fn picture(&self, data: &[u8], kind: &str) -> std::io::Result<PathBuf> {
        if data.is_empty() {
            return Err(std::io::Error::other("it is empty"));
        }
        if kind == "tiff" {
            return Err(std::io::Error::other("no such picture can be sent"));
        }
        Ok(format!("/tmp/shot.{kind}").into())
    }

    fn drafts(&self) -> Drafts {
        whole(&self.drafts).clone()
    }

    fn keep(&self, drafts: &Drafts) {
        drafts.clone_into(&mut whole(&self.drafts));
    }
}

fn setting(key: &str, value: &str, choices: &[&str], about: &str) -> SettingView {
    SettingView {
        key: key.into(),
        kind: match value {
            "true" | "false" => SettingKind::Flag,
            _ => SettingKind::Text,
        },
        value: value.into(),
        default: value.into(),
        set: false,
        choices: choices.iter().map(|c| (*c).to_owned()).collect(),
        about: about.into(),
    }
}

/// The session of an intent, as the list has it.
fn of_intent(i: &Intent) -> SessionEntry {
    let mut s = session(&i.id, "work", &i.title, HOUR);
    s.about.parent.clone_from(&i.parent);
    s
}

pub fn session(id: &str, folder: &str, title: &str, ago: u64) -> SessionEntry {
    SessionEntry {
        id: id.into(),
        cwd: match folder {
            // One that cheaphand made by itself.
            "work" => OWN.to_owned(),
            _ => format!("/home/me/{folder}"),
        },
        title: title.into(),
        ago,
        used: NOW - ago,
        ..SessionEntry::default()
    }
}

pub struct Scene {
    pub cx: HeadlessAppContext,
    pub window: AnyWindowHandle,
    pub shell: Entity<Shell>,
    pub outside: Arc<Outside>,
    runtime: Runtime,
}

fn text_system() -> Arc<dyn PlatformTextSystem> {
    #[cfg(target_os = "linux")]
    {
        // The fonts of this machine would make the pictures differ from others'.
        Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(
            "Inter",
        ))
    }
    #[cfg(not(target_os = "linux"))]
    gpui::platform::current_platform(true).text_system()
}

impl Scene {
    pub fn new() -> Self {
        Self::sized(1180., 760., "dark")
    }

    pub fn sized(width: f32, height: f32, theme: &str) -> Self {
        Self::after(width, height, theme, &Drafts::default())
    }

    /// One that is opened when these were left in the last one.
    pub fn after(width: f32, height: f32, theme: &str, drafts: &Drafts) -> Self {
        let outside = Arc::new(Outside::default());
        outside.now.store(100_000, Ordering::Relaxed);
        drafts.clone_into(&mut whole(&outside.drafts));
        *whole(&outside.kinds) = serde_json::from_str(include_str!("kinds.json")).unwrap();
        *whole(&outside.settings) = vec![
            setting(
                "model",
                "",
                &[],
                "The model new sessions use. Empty leaves it to Copilot.",
            ),
            setting(
                "permissions",
                "ask",
                &["ask", "edits", "auto", "all"],
                "What runs without asking in new sessions.",
            ),
            setting("most_credits", "0", &[], "How many AI credits may be used."),
            setting(
                "compact_at",
                "60%",
                &["50%", "65%", "80%"],
                "How full the context may get before it is summarized: a share such as 60%, or tokens such as 400k. Empty keeps the runtime's own limit.",
            ),
            setting(
                "notify",
                "away",
                &["away", "always", "off"],
                "When to tell you: while the window isn't in front, always, or never.",
            ),
            setting(
                "notify_on",
                "done, question, error",
                &[],
                "What to tell you of.",
            ),
            setting("theme", theme, &["auto", "dark", "light"], "The colors."),
            setting(
                "colorblind",
                "false",
                &[],
                "Blue and orange in place of green and red.",
            ),
            setting("text_size", "100", &["100", "150"], "How large it is."),
        ];
        *whole(&outside.sessions) = vec![
            session("a", "shop", "Fix the rounding of prices", HOUR / 6),
            session("b", "shop", "Move the tests to Bazel", 5 * HOUR),
            session(
                "c",
                "shop",
                "Why does the build take four minutes on the runner?",
                30 * HOUR,
            ),
            session("d", "notes", "Search in titles", 50 * HOUR),
            session("e", "notes", "Export to Markdown", 400 * HOUR),
        ];
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut cx = HeadlessAppContext::with_platform(text_system(), Arc::new(Assets), || {
            gpui::platform::current_headless_renderer()
        });
        cx.update(|cx| {
            cx.text_system().add_fonts(fonts()).unwrap();
            // What its components look for when they start, of which nothing is drawn here.
            kb_app::fonts::register(cx);
            gpui::base::init(cx);
            bind_keys(cx);
        });
        let world = World {
            server: Arc::new(Seen(outside.clone())),
            desktop: Arc::new(Seen(outside.clone())),
        };
        let desk = Desk::new(
            if width > 1200. { OWN } else { "/home/me/shop" },
            "/home/me",
            OpenSession::default(),
        );
        let handle = runtime.handle().clone();
        let mut shell = None;
        let window = cx
            .open_window(size(px(width), px(height)), |window, cx| {
                let s = cx.new(|cx| Shell::new(desk, world, &handle, window, cx));
                shell = Some(s.clone());
                cx.new(|cx| Root::new(s, window, cx))
            })
            .unwrap();
        // The pictures that are shown to people are finer than those that are compared.
        let fine = if std::env::var_os("FINE").is_some() {
            2.
        } else {
            1.
        };
        cx.simulate_window_scale_factor_change(window.into(), fine);
        let mut s = Self {
            cx,
            window: window.into(),
            shell: shell.unwrap(),
            outside,
            runtime,
        };
        s.settle();
        s
    }

    /// One whose session is ready.
    pub fn ready() -> Self {
        Self::new().readied()
    }

    pub fn readied(mut self) -> Self {
        self.on(ready());
        self.on(usage(12_300));
        self
    }

    /// Brings the window to the front. Boxes show what is marked in them only there.
    pub fn front(&mut self) {
        self.cx
            .update_window(self.window, |_, window, _| window.activate_window())
            .unwrap();
        self.settle();
    }

    /// Lets everything that was started come to an end.
    pub fn settle(&mut self) {
        self.cx.update(still);
        for _ in 0..4 {
            self.runtime.block_on(async {
                for _ in 0..8 {
                    tokio::task::yield_now().await;
                }
            });
            self.cx.run_until_parked();
        }
    }

    pub fn wait(&mut self, ms: u64) {
        self.pass(ms);
        self.send(Action::Tick);
    }

    /// Time goes by, and the window has no reason to look at the clock.
    pub fn pass(&mut self, ms: u64) {
        self.outside.now.fetch_add(ms, Ordering::Relaxed);
    }

    pub fn send(&mut self, a: Action) {
        let shell = self.shell.clone();
        self.cx
            .update_window(self.window, |_, window, cx| {
                shell.update(cx, |s, cx| s.send(a, window, cx));
            })
            .unwrap();
        self.settle();
    }

    pub fn happened(&mut self, session: &str, h: Happened) {
        self.send(Action::Link(Link::Happened(session.to_owned(), h)));
    }

    /// So many turns of a session are over that nobody saw.
    pub fn unread(&mut self, id: &str, turns: u64) {
        for s in whole(&self.outside.sessions)
            .iter_mut()
            .filter(|s| s.id == id)
        {
            (s.about.unread, s.about.turns) = (NOW, turns);
        }
        self.happened("", Event::Sessions.into());
    }

    pub fn news(&mut self) -> Option<u64> {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).news())
    }

    pub fn on(&mut self, e: Event) {
        self.happened(S, e.into());
    }

    pub fn by(&mut self, agent: &str, event: Event) {
        let agent = Some(agent.to_owned());
        self.happened(S, Happened { agent, event });
    }

    pub fn all(&mut self, es: impl IntoIterator<Item = Event>) {
        for e in es {
            self.on(e);
        }
    }

    /// Lets what another store started come to an end too, and draws it.
    pub fn calm(&mut self) {
        for _ in 0..6 {
            self.settle();
        }
        self.image();
        self.settle();
    }

    /// Lets a few frames go by, for what waits for the next one.
    pub fn frames(&mut self) {
        for _ in 0..3 {
            self.calm();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.simulate_next_frame(cx);
                })
                .unwrap();
        }
        self.calm();
    }

    /// The middle of an element that is known by this name.
    pub fn middle_of(&mut self, id: &str) -> (f32, f32) {
        use gpui::test::TestWindowExt as _;
        let id = gpui::SharedString::from(id.to_owned());
        let of = |_, window: &mut gpui::Window, _: &mut gpui::App| window.find(id).bounds();
        let b = self.cx.update_window(self.window, of).unwrap();
        (f32::from(b.center().x), f32::from(b.center().y))
    }

    /// The color of the ground under the conversation.
    pub fn ground(&mut self) -> [u8; 4] {
        let i = self.image();
        i.get_pixel(i.width() - 4, i.height() - 4).0
    }

    /// Somebody else changed a setting.
    pub fn set(&mut self, key: &str, value: &str) {
        let mut all = whole(&self.outside.settings);
        if !all.iter().any(|s| s.key == key) {
            all.push(setting(key, value, &[], ""));
        }
        for s in all.iter_mut().filter(|s| s.key == key) {
            value.clone_into(&mut s.value);
        }
    }

    /// How far down the block of an entry begins, if that is laid out.
    pub fn top_of(&mut self, key: u64) -> Option<f32> {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).top_of(key))
    }

    /// Where the conversation ends in the window.
    pub fn view_bottom(&mut self) -> f32 {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).view_bottom())
    }

    /// Whether the end of the conversation is kept in view.
    pub fn follows(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).follows())
    }

    /// Whether something stands beside the conversation, and what lies over it.
    pub fn stands(&mut self) -> (bool, String) {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).stands())
    }

    /// Whether it says what a second Escape would do.
    pub fn hints(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).hints())
    }

    /// What has the keys.
    pub fn keys_at(&mut self) -> String {
        let shell = self.shell.clone();
        let at = |_, window: &mut gpui::Window, cx: &mut App| {
            shell.update(cx, |s, cx| s.keys_at(window, cx))
        };
        self.cx.update_window(self.window, at).unwrap()
    }

    pub fn notes(&mut self) -> Vec<(u64, Stands)> {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).notes())
    }

    pub fn has_page(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).has_page())
    }

    pub fn on_all(&mut self, session: &str, es: impl IntoIterator<Item = Event>) {
        for e in es {
            self.happened(session, e.into());
        }
    }

    // ------------------------------------------------------------ hands

    /// Presses keys such as `cmd-n` or `enter`, one after another.
    pub fn press(&mut self, keys: &'static str) {
        for k in keys.split(' ') {
            let k = Keystroke::parse(k).unwrap();
            let up = KeyUpEvent {
                keystroke: k.clone(),
            };
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(k, cx);
                })
                .unwrap();
            self.settle();
            // Where the keys went, is known once it is drawn.
            self.draw();
            self.input(PlatformInput::KeyUp(up));
            self.draw();
        }
    }

    /// Holds a key down until it came `times` more.
    pub fn hold(&mut self, key: &'static str, times: usize) {
        let keystroke = Keystroke::parse(key).unwrap();
        let key_char = (key.len() == 1).then(|| key.to_owned());
        let keystroke = Keystroke {
            key_char,
            ..keystroke
        };
        for n in 0..=times {
            self.input(PlatformInput::KeyDown(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: n > 0,
                prefer_character_input: false,
            }));
            self.draw();
        }
        self.input(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.draw();
    }

    pub fn write(&mut self, text: &str) {
        for c in text.chars() {
            let key = Keystroke {
                modifiers: Modifiers::default(),
                key: c.to_string(),
                key_char: Some(c.to_string()),
            };
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(key, cx);
                })
                .unwrap();
        }
        self.settle();
    }

    fn input(&mut self, e: PlatformInput) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(e, cx);
            })
            .unwrap();
        self.settle();
    }

    pub fn point(&mut self, x: f32, y: f32) {
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
    }

    /// The same with Ctrl down, or Cmd on a Mac, which goes to a definition.
    pub fn point_at_name(&mut self, x: f32, y: f32) {
        let modifiers = self.cx.update(|cx| Modifiers::secondary_key(cx));
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers,
        }));
    }

    pub fn click_name(&mut self, x: f32, y: f32) {
        self.point_at_name(x, y);
        let modifiers = self.cx.update(|cx| Modifiers::secondary_key(cx));
        let position = point(px(x), px(y));
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
            ..MouseDownEvent::default()
        }));
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers,
            button: MouseButton::Left,
            click_count: 1,
        }));
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.click_with(MouseButton::Left, x, y);
    }

    pub fn right_click(&mut self, x: f32, y: f32) {
        self.click_with(MouseButton::Right, x, y);
    }

    fn click_with(&mut self, button: MouseButton, x: f32, y: f32) {
        self.point(x, y);
        let position = point(px(x), px(y));
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..MouseDownEvent::default()
        }));
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..MouseUpEvent::default()
        }));
    }

    /// Clicks so many times in one place, and faster than two single clicks.
    pub fn clicks(&mut self, x: f32, y: f32, times: usize) {
        self.point(x, y);
        for n in 1..=times {
            self.press_at(x, y, n, Modifiers::default());
        }
    }

    /// The second press of a double click, where something came between the two.
    pub fn click_again(&mut self, x: f32, y: f32) {
        self.press_at(x, y, 2, Modifiers::default());
    }

    pub fn shift_click(&mut self, x: f32, y: f32) {
        self.press_at(x, y, 1, Modifiers::shift());
    }

    fn press_at(&mut self, x: f32, y: f32, click_count: usize, modifiers: Modifiers) {
        let (position, button) = (point(px(x), px(y)), MouseButton::Left);
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            position,
            button,
            modifiers,
            click_count,
            ..MouseDownEvent::default()
        }));
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            position,
            button,
            modifiers,
            click_count,
        }));
    }

    /// Selects from one place to the other with the mouse.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.drag_on(from, to, |_| {});
    }

    /// The same, with something else done before the button is let go of.
    pub fn drag_on(&mut self, from: (f32, f32), to: (f32, f32), more: impl FnOnce(&mut Self)) {
        let at = |(x, y): (f32, f32)| point(px(x), px(y));
        self.input(PlatformInput::MouseDown(MouseDownEvent {
            position: at(from),
            button: MouseButton::Left,
            click_count: 1,
            ..MouseDownEvent::default()
        }));
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: at(to),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
        more(self);
        self.input(PlatformInput::MouseUp(MouseUpEvent {
            position: at(to),
            button: MouseButton::Left,
            click_count: 1,
            ..MouseUpEvent::default()
        }));
    }

    /// Moves the mouse with its button down.
    pub fn pull(&mut self, x: f32, y: f32) {
        self.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
    }

    pub fn scroll(&mut self, lines: f32) {
        let at = self.middle();
        self.scroll_at(at.x.into(), at.y.into(), lines);
    }

    pub fn scroll_at(&mut self, x: f32, y: f32, lines: f32) {
        let position = point(px(x), px(y));
        self.input(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(Point { x: 0., y: lines }),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        }));
    }

    fn middle(&mut self) -> Point<Pixels> {
        let s: Size<Pixels> = self
            .cx
            .update_window(self.window, |_, window, _| window.viewport_size())
            .unwrap();
        point(s.width * 0.6, s.height * 0.4)
    }

    // ------------------------------------------------------------ eyes

    /// What was copied last, by the window itself.
    pub fn copied(&mut self) -> String {
        let item = self.cx.update(|cx| cx.read_from_clipboard());
        item.and_then(|i| i.text()).unwrap_or_default()
    }

    /// Puts something on the clipboard, as another program would.
    pub fn copy(&mut self, text: &str) {
        let item = gpui::ClipboardItem::new_string(text.to_owned());
        self.cx.update(|cx| cx.write_to_clipboard(item));
    }

    pub fn copy_picture(&mut self, kind: gpui::ImageFormat, data: &[u8]) {
        let i = gpui::Image::from_bytes(kind, data.to_vec());
        let item = gpui::ClipboardItem::new_image(&i);
        self.cx.update(|cx| cx.write_to_clipboard(item));
    }

    /// Files, as a file manager copies them.
    pub fn copy_files(&mut self, files: &[PathBuf]) {
        let all = gpui::ExternalPaths(files.iter().cloned().collect());
        let item = gpui::ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(all)],
        };
        self.cx.update(|cx| cx.write_to_clipboard(item));
    }

    /// Files, as they are dragged out of a file manager and let go here.
    pub fn drop_files(&mut self, files: &[PathBuf], x: f32, y: f32) {
        let position = point(px(x), px(y));
        let paths = gpui::ExternalPaths(files.iter().cloned().collect());
        for e in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Pending { position },
            FileDropEvent::Submit { position },
        ] {
            self.input(PlatformInput::FileDrop(e));
        }
    }

    /// Changes whenever the window is to be drawn again.
    pub fn drawings(&mut self) -> u64 {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).drawings())
    }

    /// Whether the session in view works, or says something for a moment.
    pub fn moves(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).moves())
    }

    /// Ends the program, after which nothing can be done with it.
    pub fn quit(&mut self) {
        self.cx.update(App::shutdown);
    }

    pub fn asked(&self, method: &str) -> Vec<Value> {
        let all = whole(&self.outside.asked);
        let of = all.iter().filter(|(m, _)| m == method);
        of.map(|(_, p)| p.clone()).collect()
    }

    /// Lays the window out and paints it, up to what the graphics card does.
    pub fn draw(&mut self) {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    /// Lets all of these happen at once.
    pub fn quick_all(&mut self, session: &str, es: impl IntoIterator<Item = Event>) {
        let shell = self.shell.clone();
        self.cx
            .update_window(self.window, |_, window, cx| {
                for e in es {
                    let h = Action::Link(Link::Happened(session.to_owned(), e.into()));
                    shell.update(cx, |s, cx| s.send(h, window, cx));
                }
            })
            .unwrap();
    }

    /// What a server says all at once, as when a session is opened that has gone on for long.
    pub fn pour(&mut self, session: &str, es: Vec<Event>) {
        let tell = whole(&self.outside.tell).clone().unwrap();
        let session = session.to_owned();
        let all = self.runtime.spawn(async move {
            for e in es {
                tell.ready().await;
                tell.send(Action::Link(Link::Happened(session.clone(), e.into())));
            }
        });
        while !all.is_finished() {
            self.settle();
        }
        self.settle();
    }

    /// Makes the window as large as this.
    pub fn resize(&mut self, width: f32, height: f32) {
        let to = size(px(width), px(height));
        self.cx
            .update_window(self.window, |_, window, _| window.resize(to))
            .unwrap();
        // This tells the window that something about it is new.
        self.cx.simulate_window_scale_factor_change(self.window, 1.);
        self.settle();
        self.draw();
        self.settle();
    }

    pub fn image(&mut self) -> RgbaImage {
        self.settle();
        self.draw();
        self.cx.capture_screenshot(self.window).unwrap()
    }

    /// Where the text of a line of the tree stands, by its title.
    pub fn row(&mut self, title: &str) -> (f32, f32) {
        let shell = self.shell.clone();
        let at = self.cx.update(|cx| shell.read(cx).row_of(title));
        let at = at.unwrap_or_else(|| panic!("{title} isn't in the tree"));
        // The inbox and the line for the agents stand over them.
        let over = {
            let all = whole(&self.outside.intents);
            let used = all.intents.iter().any(|i| !i.plain);
            let lines = usize::from(!all.inbox.is_empty()) + usize::from(used);
            lines as f32 * 28. + if lines > 0 { 8. } else { 0. }
        };
        (130., 94. + over + at as f32 * 28. + 14.)
    }

    pub fn has_row(&mut self, title: &str) -> bool {
        let shell = self.shell.clone();
        let at = self.cx.update(|cx| shell.read(cx).row_of(title));
        at.is_some()
    }

    /// Whether the box over the window is there.
    pub fn has_palette(&mut self) -> bool {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).has_palette())
    }

    /// What was looked for in the box over the window, and the line that is chosen.
    pub fn palette(&mut self) -> Option<(String, String)> {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).palette_at())
    }

    /// The key of the last entry that lists changed files.
    pub fn last_changed(&mut self) -> u64 {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).last_changed()).unwrap()
    }

    /// What isn't sent yet in the message box, and in the one beside.
    pub fn drafts(&mut self) -> (String, String) {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).drafts())
    }

    /// Once everything is written down that is written after a moment.
    pub fn left(&mut self) -> Drafts {
        std::thread::sleep(std::time::Duration::from_millis(450));
        self.calm();
        whole(&self.outside.drafts).clone()
    }

    /// The intent in the box of the pane beside the session.
    pub fn intent(&mut self) -> String {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).intent())
    }

    pub fn terminals(&mut self) -> Vec<u64> {
        let shell = self.shell.clone();
        self.cx.update(|cx| shell.read(cx).terminals())
    }

    fn change(&mut self, change: AboutChange) {
        let shell = self.shell.clone();
        let session = self.cx.update(|cx| shell.read(cx).in_view());
        self.send(Action::Change { session, change });
    }

    pub fn send_attach(&mut self, target: &str) {
        let target = target.to_owned();
        self.change(AboutChange::Attach { target });
    }

    pub fn stand(&mut self, standing: Standing) {
        self.change(AboutChange::Stand { standing });
    }

    pub fn open_attach(&mut self) {
        self.send(Action::Palette(Some(Purpose::Attach)));
    }

    /// Opens the first pull request that is attached.
    pub fn open_pull(&mut self) {
        let mut attachment = Attachment::read("acme/shop#142").unwrap();
        attachment.id = 1;
        self.send(Action::Pull {
            attachment,
            again: false,
        });
    }

    /// There are these chats beside the session.
    pub fn set_chats(&mut self, chats: Vec<SessionEntry>) {
        *whole(&self.outside.chats) = chats;
    }

    /// The server has these intents, each with its session, and these other sessions.
    pub fn set_intents(&mut self, all: Intents, others: Vec<SessionEntry>) {
        let new = |i: &&Intent| !others.iter().any(|s| s.id == i.id);
        let own = all.intents.iter().filter(new).map(of_intent);
        let own: Vec<_> = own.collect();
        let sessions = others.into_iter().chain(own).collect();
        *whole(&self.outside.intents) = all;
        self.set_sessions(sessions);
        self.happened("", Event::Intents.into());
    }

    pub fn set_sessions(&mut self, sessions: Vec<SessionEntry>) {
        *whole(&self.outside.sessions) = sessions;
        self.send(Action::Active(true));
    }

    /// Compares the window with `pictures/NAME.png`.
    pub fn check(&mut self, name: &str) {
        let now = self.image();
        compare(name, &now);
    }
}

fn pictures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/pictures")
}

/// How much the three colors of a pixel may differ, and how many pixels of a thousand may differ by
/// more: another processor rounds a little differently.
const NEAR: u8 = 12;
const FEW: usize = 1;

fn compare(name: &str, now: &RgbaImage) {
    let colors: std::collections::HashSet<_> = now.pixels().map(|p| p.0).collect();
    assert!(colors.len() > 20, "{name}: the picture is empty");
    if !cfg!(target_os = "linux") {
        // Other systems draw letters their own way. What there is to see is the same.
        return;
    }
    let at = pictures().join(format!("{name}.png"));
    if std::env::var_os("UPDATE_PICTURES").is_some() {
        now.save(&at).unwrap();
        return;
    }
    let out = std::env::var_os("TEST_UNDECLARED_OUTPUTS_DIR")
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let is = out.join(format!("{name}.png"));
    let Ok(was) = image::open(&at).map(|i| i.to_rgba8()) else {
        now.save(&is).unwrap();
        panic!(
            "{name}: there is no picture to compare with. What it is now: {}",
            is.display()
        );
    };
    let differs = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| {
        a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > NEAR)
    };
    let count = if was.dimensions() == now.dimensions() {
        was.pixels()
            .zip(now.pixels())
            .filter(|(a, b)| differs(a, b))
            .count()
    } else {
        usize::MAX
    };
    if count.saturating_mul(1000) > now.pixels().len() * FEW {
        now.save(&is).unwrap();
        let mut marked = now.clone();
        if was.dimensions() == now.dimensions() {
            for (p, was) in marked.pixels_mut().zip(was.pixels()) {
                if differs(p, was) {
                    p.0 = [255, 0, 120, 255];
                }
            }
        }
        let shown = out.join(format!("{name}-differs.png"));
        marked.save(&shown).unwrap();
        panic!(
            "{name}: {count} pixels differ. What it is now: {}; where: {}. After a change that is meant, UPDATE_PICTURES=1 writes the pictures anew; look at them before you commit them.",
            is.display(),
            shown.display()
        );
    }
}

// ------------------------------------------------------------ events

pub fn ready() -> Event {
    Event::Ready {
        model: "gpt-x".into(),
        effort: "high".into(),
        cwd: String::new(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
    }
}

pub fn usage(context: u64) -> Event {
    Event::Usage {
        millicredits: 0,
        requests: 0,
        untold: 0,
        context,
        limit: 200_000,
        compact_at: 160_000,
        input: 0,
        output: 0,
        cached: 0,
    }
}

pub fn user(text: &str) -> Event {
    Event::User { text: text.into() }
}

pub fn answer(text: &str) -> Event {
    Event::Answer { text: text.into() }
}

pub fn delta(text: &str) -> Event {
    Event::Delta { text: text.into() }
}

pub fn start(id: &str, tool: &str, args: &str) -> Event {
    Event::ToolStart {
        id: id.into(),
        tool: tool.into(),
        args: args.into(),
    }
}

pub fn end(id: &str, ok: bool, output: &str, ms: u64) -> Event {
    Event::ToolEnd {
        id: id.into(),
        ok,
        output: output.into(),
        ms,
    }
}

pub fn permission(call: &str, detail: &str, suggest: &[&str]) -> Event {
    Event::Permission {
        id: format!("q-{call}"),
        call: call.into(),
        tool: "bash".into(),
        detail: detail.into(),
        why: String::new(),
        suggest: suggest.iter().map(|s| (*s).to_owned()).collect(),
        edits: false,
    }
}

pub fn file(path: &str, kind: &str, add: u64, del: u64) -> FileChange {
    FileChange {
        path: path.into(),
        kind: kind.into(),
        add,
        del,
        mine: false,
    }
}

// ------------------------------------------------------------ scenes

pub const REPLY: &str = "The coupon was taken off **twice**: once when `sum` was made again, and once more in the last line. It is fixed in [src/cart.rs](https://example.com):

```rust
/// What the customer pays.
pub fn total(items: &[u32], coupon: u32) -> u32 {
    let sum: u32 = items.iter().sum();
    sum.saturating_sub(coupon) // never below 0
}
```

- A coupon worth more than the cart now makes it **0**
- The check passes with and without a coupon

| Cart | Coupon | Before | Now |
|------|-------:|-------:|----:|
| 20   | 5      | 10     | 15  |
| 3    | 5      | wraps  | 0   |
";

pub fn a_turn(s: &mut Scene) {
    s.all([
        Event::Title {
            text: "Fix the coupon".into(),
        },
        user("the coupon is taken off twice, can you fix that?"),
        Event::Busy,
        Event::Thinking {
            text: "I have to find where the total is made.".into(),
        },
        answer("I'll look at the code first."),
        start("1", "bash", "cat src/cart.rs"),
        end("1", true, "pub fn total() {}\nexit 0", 12),
        start("2", "bash", "cargo test -q cart 2>&1 | tail -20"),
        end(
            "2",
            false,
            "test cart::twice ... FAILED\n\ntest result: FAILED. 11 passed; 1 failed\nexit 101",
            4200,
        ),
        start(
            "3",
            "bash",
            "sed -i '4d; s/sum - coupon/sum.saturating_sub(coupon)/' src/cart.rs",
        ),
        end("3", true, "exit 0", 8),
    ]);
}

pub fn done(s: &mut Scene) {
    a_turn(s);
    s.all([
        answer(REPLY),
        Event::Changed {
            turn: "t".into(),
            files: vec![
                file("src/cart.rs", "modified", 1, 2),
                file("tests/cart.rs", "added", 3, 0),
            ],
        },
        Event::Idle { aborted: false },
    ]);
}

/// Every session in one tree: three levels, made by hand and by agents, here and elsewhere.
pub fn forest() -> Vec<cheaphand_protocol::SessionEntry> {
    use cheaphand_protocol::Standing;
    // id, parent, how, title, host
    let all = [
        ("ship", "", "", "Ship the new checkout", ""),
        ("api", "ship", "", "Rework the payment API", ""),
        ("move", "api", "agent", "Move the callers over", ""),
        ("docs", "api", "agent", "Update the API docs", ""),
        ("page", "ship", "", "Checkout page", ""),
        ("mail", "ship", "", "Order e-mails in German", ""),
        ("flaky", "", "", "Why is the build flaky?", ""),
        ("train", "", "", "Nightly benchmarks", "buildbox"),
        ("prof", "train", "agent", "Profile the slow run", "buildbox"),
        ("blog", "", "", "Release notes", ""),
    ];
    let mut out = Vec::new();
    for (i, (id, parent, how, title, host)) in all.into_iter().enumerate() {
        let mut s = session(id, "work", title, HOUR / 6 * (i as u64 + 1));
        s.about.parent = parent.into();
        s.how = how.into();
        s.host = host.into();
        match id {
            "train" => s.working = true,
            "move" => s.asks = true,
            "docs" => s.working = true,
            "page" => s.asks = true,
            "flaky" => s.failed = true,
            "mail" => s.about.standing = Standing::Done,
            "blog" => s.about.standing = Standing::Shelved,
            _ => {}
        }
        out.push(s);
    }
    out
}

pub fn machines() -> Vec<cheaphand_desktop::tree::Machine> {
    use cheaphand_desktop::tree::{Machine, Reach};
    let m = |name: &str, state| Machine {
        name: name.into(),
        state,
        linked: state == Reach::Up,
        ..Machine::default()
    };
    vec![m("buildbox", Reach::Up), m("studio", Reach::Away)]
}

pub fn wide() -> Scene {
    use cheaphand_desktop::desk::Action;
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.set_sessions(forest());
    s.send(Action::Machines(machines()));
    s
}
