//! MCP servers at work. Each runs in a session of the runtime that is there for it alone and says
//! nothing to a model. So several sessions of the user's can share one, and one that never answers
//! holds up no other, which the runtime would start after it. A server starts there when a tool of it is
//! called, and the runtime makes the call as it does those of a model, so hooks, permissions and
//! questions know the tool as they always did. What it asks about goes to the session whose call it is,
//! which can rest meanwhile and loses nothing.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use copilot_sdk::Client;
use copilot_sdk::session::Session;
use copilot_sdk::subscription::EventSubscription;
use copilot_sdk::types::SessionEvent;
use serde_json::{Value, json};
use tokio::sync::{Mutex as Turns, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::json::Json;
use crate::kit::HANDED;
use crate::leftover::{kept_apart, name_of_copy};
use crate::mcp::Runs;
use crate::runtime::{SessionSetup, Wanted, plain};
use crate::runtimes::{Lease, Needs, Runtimes, of_terminal};
use crate::served::{Served, describe};
use crate::unlisted::keep_out;

/// What the model hears of a server that nobody is signed in to.
const SIGN_IN: &str = "It needs a sign-in, which only the user can make, with /mcp login.";

/// And of one that doesn't take the key that is set for it, which no sign-in would change.
const REFUSED: &str = "it refused the Authorization set in its headers.";

/// How long the servers of a session that is closed may take to end.
const GOODBYE: Duration = Duration::from_secs(3);

/// How long a server may take to start before the user hears that it does.
const SLOW: Duration = Duration::from_secs(1);

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the engine hears of a server.
pub(crate) enum News {
    /// How it is, as the runtime says it.
    Is(Value),
    /// Its tools.
    Has(String, Vec<String>),
    /// What this call waits for.
    Waits(String, String),
    /// What is asked for a call of the session's.
    Event(Box<SessionEvent>),
}

type Tell = Arc<dyn Fn(News) + Send + Sync>;

/// How far a server is.
#[derive(Default, Clone)]
enum On {
    /// The runtime hasn't heard of it.
    #[default]
    Never,
    /// It runs, for the how manyth time, and has these tools.
    Yes(u64, Arc<Vec<Value>>),
    No(u64),
    /// It ended by itself.
    Fell(u64),
    /// It runs, but was connected to anew, and the runtime wants to look at its tools again.
    Changed(u64),
}

/// A session of the user's that waits for a call.
#[derive(Clone)]
struct Caller {
    /// The call as the runtime knows it here. Two sessions can have calls of the same name.
    id: String,
    call: String,
    who: String,
    tell: Tell,
    wanted: mpsc::UnboundedSender<(String, Wanted)>,
    /// Changes when its session calls off what it does.
    stops: watch::Receiver<u64>,
    /// Its session waits no longer.
    left: bool,
}

/// What a call of a tool gave: how it went, in the runtime's words, the text, and the pictures.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Given {
    pub how: String,
    pub text: String,
    pub pictures: Vec<Value>,
}

impl Given {
    fn failed(text: String) -> Self {
        Self {
            how: "failure".to_owned(),
            text,
            pictures: Vec::new(),
        }
    }

    pub fn told(text: String) -> Self {
        Self {
            how: "success".to_owned(),
            ..Self::failed(text)
        }
    }
}

/// Where servers run: a session that is there for them.
struct Place {
    client: Client,
    session: String,
    env: crate::config::Env,
    on: Turns<On>,
    callers: Arc<Mutex<Vec<Caller>>>,
    /// What ends with it.
    open: Option<(Session, Lease)>,
    /// How many places are just being closed.
    closing: Arc<watch::Sender<usize>>,
    /// Where its session is kept, if that isn't where the runtime has the others.
    kept: Option<PathBuf>,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some((session, lease)) = self.open.take()
            && let Ok(now) = tokio::runtime::Handle::try_current()
        {
            let closing = self.closing.clone();
            let kept = self.kept.take();
            closing.send_modify(|n| *n += 1);
            now.spawn(async move {
                // Else it is written once more after it was deleted.
                let _ = session.disconnect().await;
                let _ = lease.client.delete_session(session.id()).await;
                drop(session);
                if let Some(d) = kept {
                    let _ = std::fs::remove_dir_all(d);
                }
                lease.leave().await;
                closing.send_modify(|n| *n -= 1);
            });
        }
    }
}

impl Place {
    /// The setup of a server as the runtime gets it. A server has the runtime's environment as well, and
    /// is told nothing of what hooks run, which may have keys in it.
    fn bare(&self, setup: &Value) -> Value {
        let mut setup = setup.clone();
        if let Some(o) = setup.as_object_mut().filter(|o| o.contains_key("command")) {
            let env = o.entry("env").or_insert_with(|| json!({}));
            for name in self.env.keys().filter(|k| k.starts_with(HANDED)) {
                env[name] = json!("");
            }
        }
        setup
    }

    fn is_over(&self) -> bool {
        self.open.as_ref().is_some_and(|(_, l)| l.is_over())
    }

    async fn ask(&self, what: &str, mut params: Value) -> Result<Value, String> {
        params["sessionId"] = json!(self.session);
        let what = format!("session.{what}");
        let e = match self.client.call(&what, Some(params)).await {
            Ok(r) => return Ok(r),
            Err(e) => e,
        };
        if let Some((_, lease)) = self.open.as_ref().filter(|_| e.is_transport_failure()) {
            let _ = lease.end().comes().await;
        }
        let why = plain(&e);
        let own = why.split_once(" failed with message: ").map(|w| w.1);
        Err(own.unwrap_or(&why).to_owned())
    }

    /// Has it run. Gives which time that is, and its tools.
    async fn start(&self, s: &Served) -> Result<(u64, Arc<Vec<Value>>), String> {
        // Whoever comes meanwhile waits for the same start.
        let mut on = self.on.lock().await;
        let mut name = json!({"serverName": s.name});
        let (started, last) = match &*on {
            On::Yes(n, tools) => return Ok((*n, tools.clone())),
            &On::Fell(n) => (self.ask("mcp.restartServer", name).await, n),
            &On::No(n) => (self.ask("mcp.startServer", name).await, n),
            &On::Changed(n) => (Ok(Value::Null), n - 1),
            // The runtime brings this one itself.
            On::Never if s.setup.is_null() => (Ok(Value::Null), 0),
            On::Never => {
                name["config"] = self.bare(&s.setup);
                (self.ask("mcp.startServer", name).await, 0)
            }
        };
        if let Err(why) = started {
            let signs_in = why.contains("requires authentication");
            return Err(if signs_in {
                signs_in_to(s)
            } else {
                unreached(why)
            });
        }
        // From now on the runtime knows it.
        if !matches!(&*on, On::Changed(_)) {
            *on = On::No(last);
        }
        self.ask("tools.initializeAndValidate", json!({})).await?;
        let all = self.ask("tools.getCurrentMetadata", json!({})).await?;
        let mut tools: Vec<_> = { all.list("tools").iter() }
            .filter(|t| t.text("mcpServerName") == s.name)
            .map(|t| json!({"name": t.text("mcpToolName"), "description": t.text("description"), "inputSchema": t.at("input_schema"), "call": t.text("name")}))
            .collect();
        // In the order that the server has them in, which most often tells what it is for first.
        let theirs = json!({"serverName": s.name});
        let theirs = self.ask("mcp.listTools", theirs).await.unwrap_or_default();
        let theirs = theirs
            .list("tools")
            .iter()
            .map(|t| t.text("name").to_owned());
        let theirs: Vec<_> = theirs.collect();
        tools.sort_by_key(|t| theirs.iter().position(|n| n == t.text("name")));
        if tools.is_empty() {
            let all = self.ask("mcp.list", json!({})).await.unwrap_or_default();
            let is = |t: &Value| t.text("name") == s.name && t.text("status") == "needs-auth";
            if all.list("servers").iter().any(is) {
                return Err(signs_in_to(s));
            }
            if matches!(&*on, On::Changed(_)) {
                *on = On::Never;
                return Err(
                    "it lost its connection, and starts again with the next call.".to_owned(),
                );
            }
        }
        let tools = Arc::new(tools);
        *on = On::Yes(last + 1, tools.clone());
        Ok((last + 1, tools))
    }

    async fn stop(&self, server: &str) {
        let mut on = self.on.lock().await;
        if let &(On::Yes(n, _) | On::Fell(n) | On::Changed(n)) = &*on {
            let name = json!({"serverName": server});
            let _ = self.ask("mcp.stopServer", name).await;
            *on = On::No(n);
        }
    }

    async fn call(&self, tool: &str, args: &Value, c: Caller) -> Result<Given, String> {
        let (id, stops) = (c.id.clone(), c.stops.clone());
        held(&self.callers).push(c);
        // It may have been stopped while the server started. Whoever stops it later finds it here.
        if stops.has_changed().unwrap_or(true) {
            held(&self.callers).retain(|c| c.id != id);
            return Err("not run: the user stopped it.".to_owned());
        }
        let params = json!({"name": tool, "arguments": args, "toolCallId": id});
        let r = self.ask("tools.execute", params).await;
        held(&self.callers).retain(|c| c.id != id);
        // The list of Copilot CLI has nothing to do with it.
        let (env, id) = (self.env.clone(), self.session.clone());
        tokio::task::spawn_blocking(move || keep_out(&env, &id));
        let r = r?;
        Ok(Given {
            how: r.text("resultType").to_owned(),
            text: r.text("textResultForLlm").to_owned(),
            pictures: r.list("binaryResultsForLlm").to_vec(),
        })
    }

    async fn fell(&self, n: u64) {
        let mut on = self.on.lock().await;
        if matches!(&*on, On::Yes(now, _) if *now == n) {
            *on = On::Fell(n);
        }
    }

    /// The user signed in to it, which connected it.
    async fn anew(&self) {
        let mut on = self.on.lock().await;
        let n = match &*on {
            &On::Yes(n, _) => n,
            On::Never => 1,
            &On::No(n) => n + 1,
            _ => return,
        };
        *on = On::Changed(n);
    }

    async fn changed(&self, n: u64) {
        let mut on = self.on.lock().await;
        if matches!(&*on, On::Yes(now, _) if *now == n) {
            *on = On::Changed(n);
        }
    }
}

/// Passes on what is asked about a call, to the session whose call it is. What a server asks the user
/// names none, and goes to the one that called last.
async fn pass_on(
    mut events: EventSubscription,
    mut asks: mpsc::UnboundedReceiver<(String, Wanted)>,
    callers: Arc<Mutex<Vec<Caller>>>,
) {
    let mut asked: HashMap<String, Caller> = HashMap::new();
    // Either may come first.
    let mut early: HashMap<String, Wanted> = HashMap::new();
    let send = |c: &Caller, w| drop(c.wanted.send((c.who.clone(), w)));
    loop {
        tokio::select! {
            e = events.recv() => {
                let Ok(mut e) = e else { return };
                let id = e.data.text("requestId").to_owned();
                match e.event_type.as_str() {
                    "permission.requested" | "elicitation.requested" => {
                        let call = e.data.at("permissionRequest").text("toolCallId");
                        let all = held(&callers).clone();
                        let its = all.iter().find(|c| c.id == call).or(all.last());
                        let Some(c) = its else {
                            // It is about none that is still waited for.
                            early.remove(&id);
                            continue;
                        };
                        if let Some(id) = e.data.pointer_mut("/permissionRequest/toolCallId") {
                            *id = json!(c.call);
                        }
                        (c.tell)(News::Event(Box::new(e)));
                        if let Some(w) = early.remove(&id) {
                            send(c, w);
                        }
                        asked.insert(id, c.clone());
                    }
                    "permission.completed" | "elicitation.completed" => {
                        if let Some(c) = asked.remove(&id) {
                            (c.tell)(News::Event(Box::new(e)));
                        }
                    }
                    _ => {}
                }
            }
            Some((_, w)) = asks.recv() => {
                let id = match &w {
                    Wanted::Permit { id, .. } | Wanted::Form { id, .. } => id.clone(),
                    Wanted::Tool { .. } => continue,
                };
                match asked.get(&id) {
                    Some(c) => send(c, w),
                    None => drop(early.insert(id, w)),
                }
            }
        }
    }
}

/// What has to be the same for two sessions to share a server. What it can see and reach is that of
/// the one that started it.
#[derive(PartialEq)]
struct Same {
    name: String,
    setup: String,
    cwd: PathBuf,
    hooks: Vec<PathBuf>,
    env: Vec<(String, String)>,
}

/// Where each shared server runs, for as long as a session has it.
type Places = Vec<(Same, Weak<Place>)>;

/// The servers that sessions share. Copies are the same ones.
#[derive(Clone, Default)]
pub(crate) struct Shared {
    places: Arc<Turns<Places>>,
    /// Those that were started once to see what they have, with how one is that didn't start.
    looked: Arc<Mutex<HashMap<PathBuf, Value>>>,
    closing: Arc<watch::Sender<usize>>,
}

/// What a session that is there for servers is made of.
#[derive(Clone)]
pub(crate) struct Home {
    pub runtimes: Runtimes,
    pub needs: Needs,
    pub setup: SessionSetup,
}

impl Home {
    fn same(&self, s: &Served) -> Same {
        let env = self.needs.env.iter().filter(|(k, _)| !of_terminal(k));
        let mut env: Vec<_> = env.map(|(k, v)| (k.clone(), v.clone())).collect();
        env.sort();
        Same {
            name: s.name.clone(),
            setup: s.setup.to_string(),
            cwd: self.setup.cwd.join(s.setup.text("cwd")),
            hooks: self.setup.hook_dirs.clone(),
            env,
        }
    }

    async fn shared(&self, s: &Served) -> Result<Arc<Place>, String> {
        let same = self.same(s);
        let mut all = self.runtimes.shared.places.lock().await;
        all.retain(|(_, p)| p.strong_count() > 0);
        let there = all.iter().filter(|(k, _)| *k == same);
        let there = there.filter_map(|(_, p)| p.upgrade());
        if let Some(p) = { there }.find(|p| !p.is_over()) {
            return Ok(p);
        }
        let place = Arc::new(self.open().await?);
        all.push((same, Arc::downgrade(&place)));
        Ok(place)
    }

    /// A new session for servers.
    async fn open(&self) -> Result<Place, String> {
        let id = Uuid::new_v4().to_string();
        let needs = Needs {
            whole: false,
            ..self.needs.clone()
        };
        let lease = self.runtimes.place(&id, &needs).await;
        let lease = lease.map_err(|e| e.to_string())?;
        let (to, asks) = mpsc::unbounded_channel();
        let setup = SessionSetup {
            id: id.clone(),
            ..self.setup.clone()
        };
        let client = lease.client.clone();
        let kept = setup.apart.as_ref().map(|d| kept_apart(d).join(&id));
        let opened = setup.open(&client, false, to).await;
        let (session, events) = opened.map_err(|e| e.to_string())?;
        // A server that is killed can't delete it, and the next one goes by that.
        let name = json!({"sessionId": id, "name": name_of_copy()});
        let _ = client.call("session.name.set", Some(name)).await;
        let callers = Arc::default();
        tokio::spawn(pass_on(events, asks, Arc::clone(&callers)));
        Ok(Place {
            client,
            session: id,
            env: needs.env,
            on: Turns::default(),
            callers,
            open: Some((session, lease)),
            closing: self.runtimes.shared.closing.clone(),
            kept,
        })
    }
}

/// One server of a session.
struct One {
    /// With its tools as they are known by now.
    server: Mutex<Arc<Served>>,
    /// Where it runs, once it does. The sub-agents of a session use what runs for that.
    place: Arc<Turns<Option<Arc<Place>>>>,
    /// The tools that the model has seen all of.
    seen: Mutex<HashSet<String>>,
}

impl One {
    fn server(&self) -> Arc<Served> {
        held(&self.server).clone()
    }
}

/// Calls off the calls of these sessions. That takes all there are, so it waits until nobody waits for
/// any other.
async fn call_off_in(p: &Place, theirs: impl Fn(&str) -> bool) {
    let nobody_waits = {
        let mut all = held(&p.callers);
        for c in all.iter_mut().filter(|c| theirs(&c.who)) {
            c.left = true;
        }
        !all.is_empty() && all.iter().all(|c| c.left)
    };
    if nobody_waits {
        let _ = p.ask("abort", json!({})).await;
    }
}

/// The servers of a session.
pub(crate) struct Serving {
    who: String,
    /// The sessions that use the same: the user's, and those of its sub-agents.
    family: Arc<Mutex<HashSet<String>>>,
    all: Vec<Arc<One>>,
    home: Home,
    tell: Tell,
    wanted: mpsc::UnboundedSender<(String, Wanted)>,
    looks: Turns<JoinSet<()>>,
    over: watch::Sender<bool>,
    /// How many times the calls were called off.
    stops: watch::Sender<u64>,
}

impl Serving {
    pub fn new(
        who: &str,
        servers: &[Arc<Served>],
        home: Home,
        tell: Tell,
        wanted: mpsc::UnboundedSender<(String, Wanted)>,
    ) -> Self {
        let one = |s: &Arc<Served>| {
            Arc::new(One {
                server: Mutex::new(s.clone()),
                place: Arc::default(),
                seen: Mutex::default(),
            })
        };
        Self {
            who: who.to_owned(),
            family: Arc::new(Mutex::new(HashSet::from([who.to_owned()]))),
            all: servers.iter().map(one).collect(),
            home,
            tell,
            wanted,
            looks: Turns::default(),
            over: watch::Sender::default(),
            stops: watch::Sender::default(),
        }
    }

    /// Those of `servers` for a sub-agent, which run where this session has them.
    pub fn below(&self, who: &str, servers: &[Arc<Served>], tell: Tell) -> Self {
        held(&self.family).insert(who.to_owned());
        let place = |s: &Served| self.one(&s.name).map(|o| o.place.clone());
        let one = |s: &Arc<Served>| {
            Arc::new(One {
                server: Mutex::new(s.clone()),
                place: place(s).unwrap_or_default(),
                seen: Mutex::default(),
            })
        };
        Self {
            who: who.to_owned(),
            family: self.family.clone(),
            all: servers.iter().map(one).collect(),
            home: self.home.clone(),
            tell,
            wanted: self.wanted.clone(),
            looks: Turns::default(),
            over: watch::Sender::default(),
            stops: watch::Sender::default(),
        }
    }

    fn one(&self, name: &str) -> Option<&Arc<One>> {
        self.all.iter().find(|o| o.server().name == name)
    }

    pub fn servers(&self) -> Vec<Arc<Served>> {
        self.all.iter().map(|o| o.server()).collect()
    }

    /// Has the server run for a call, and tells of it where that takes a while.
    async fn start_for(&self, one: &One, call: &str) -> Result<(Arc<Place>, u64), String> {
        let mut start = std::pin::pin!(self.start(one));
        tokio::select! {
            r = &mut start => return r,
            () = sleep(SLOW) => {}
        }
        let waits = |text| (self.tell)(News::Waits(call.to_owned(), text));
        waits(format!("{} is starting", one.server().name));
        let r = start.await;
        waits("running".to_owned());
        r
    }

    /// Has the server run, and gives where. What it offers is known from then on.
    async fn start(&self, one: &One) -> Result<(Arc<Place>, u64), String> {
        let place = self.place(one).await?;
        if !matches!(place.on.try_lock().as_deref(), Ok(On::Yes(..))) {
            let is = json!({"serverName": one.server().name, "status": "pending"});
            (self.tell)(News::Is(is));
        }
        match self.knows(one, &place, true).await {
            Ok(n) => return Ok((place, n)),
            // Its runtime ended just now.
            Err(_) if place.is_over() => {}
            Err(why) => return Err(why),
        }
        let place = self.place(one).await?;
        let n = self.knows(one, &place, true).await?;
        Ok((place, n))
    }

    /// Where a server runs, or is to run.
    async fn place(&self, one: &One) -> Result<Arc<Place>, String> {
        let s = one.server();
        let mut at = one.place.lock().await;
        // Its runtime may have ended.
        let place = match at.as_ref().filter(|p| !p.is_over()) {
            Some(p) => p.clone(),
            None if s.is_shared() => self.home.shared(&s).await?,
            None => Arc::new(self.home.open().await?),
        };
        *at = Some(place.clone());
        Ok(place)
    }

    /// Has it run in `place`, and knows what it has from then on. Gives which time it runs.
    async fn knows(&self, one: &One, place: &Place, stays: bool) -> Result<u64, String> {
        let s = one.server();
        let started = place.start(&s).await;
        if let (Err(why), true) = (&started, place.is_over()) {
            return Err(why.clone());
        }
        let is = match &started {
            Ok(_) => connected(&s),
            Err(why) => is_not(&s, why),
        };
        let bad = started.is_err().then(|| is.clone());
        held(&self.home.runtimes.shared.looked)
            .insert(s.file().to_owned(), bad.unwrap_or_default());
        if stays || started.is_err() {
            (self.tell)(News::Is(is));
        }
        let (n, tools) = started?;
        // Another session may have started it.
        if !s.has(&tools) {
            let now = Arc::new(s.with(&tools));
            (self.tell)(News::Has(now.name.clone(), now.names()));
            *held(&one.server) = now;
        }
        Ok(n)
    }

    /// Starts one before it is called.
    pub async fn begin(&self, name: &str) {
        if let Some(one) = self.one(name) {
            // How it went is told.
            let _ = self.start(one).await;
        }
    }

    /// Where the user signs in to a server.
    ///
    /// # Errors
    /// If it can't be started.
    pub async fn login(&self, name: &str) -> Result<Value, String> {
        let one = self.one(name).ok_or_else(|| self.no_such(name))?;
        let at = one.place.lock().await.clone();
        // What is known of one that runs was true before its token ran out.
        let runs = match &at {
            Some(p) if !p.is_over() => matches!(&*p.on.lock().await, On::Yes(..) | On::Changed(_)),
            _ => false,
        };
        if !runs
            && let Err(why) = self.start(one).await
            && why != SIGN_IN
        {
            return Err(why);
        }
        let place = one.place.lock().await.clone().ok_or("It doesn't run.")?;
        let params = json!({"serverName": name, "clientName": "cheaphand"});
        let news = place.open.as_ref().map(|(s, _)| s.subscribe());
        let r = place.ask("mcp.oauth.login", params).await?;
        if let Some(mut news) = news.filter(|_| !r.text("authorizationUrl").is_empty()) {
            // It is done in the browser, and only the runtime hears of it.
            let (one, tell, mut over) = (one.clone(), self.tell.clone(), self.over.subscribe());
            let place = Arc::downgrade(&place);
            tokio::spawn(async move {
                let s = one.server();
                let is_in = |e: &SessionEvent| {
                    e.event_type == "session.mcp_server_status_changed"
                        && e.data.text("serverName") == s.name
                        && e.data.text("status") == "connected"
                };
                let signed_in = async {
                    while let Ok(e) = news.recv().await {
                        if is_in(&e) {
                            return true;
                        }
                    }
                    false
                };
                let signed_in = tokio::select! {
                    done = signed_in => done,
                    _ = over.wait_for(|o| *o) => false,
                };
                if signed_in && let Some(place) = place.upgrade() {
                    place.anew().await;
                    let mut is = connected(&s);
                    is["signedIn"] = json!(true);
                    tell(News::Is(is));
                }
            });
        }
        Ok(r)
    }

    /// Sees what those have that never ran, by starting each once. One session does that for all, and
    /// the others hear from it how one is that didn't start.
    pub async fn look(self: Arc<Self>, off: impl Fn(&str) -> bool) {
        let looked = &self.home.runtimes.shared.looked;
        let new = |one: &&Arc<One>| {
            let s = one.server();
            let known = s.is_known() || s.setup.is_null() || s.runs == Runs::Session;
            if known || off(&s.name) {
                return false;
            }
            let before = held(looked).insert(s.file().to_owned(), Value::Null);
            let Some(mut is) = before else { return true };
            held(looked).insert(s.file().to_owned(), is.clone());
            if !is.is_null() {
                is["serverName"] = json!(s.name);
                is["before"] = json!(true);
                (self.tell)(News::Is(is));
            }
            false
        };
        let mut looks = self.looks.lock().await;
        for one in self.all.iter().filter(new) {
            let (all, one) = (self.clone(), one.clone());
            looks.spawn(async move {
                // It ends with its place.
                let Ok(place) = all.home.open().await else {
                    return;
                };
                let mut over = all.over.subscribe();
                tokio::select! {
                    _ = all.knows(&one, &place, false) => {}
                    _ = over.wait_for(|o| *o) => {}
                }
            });
        }
    }

    /// The session is closed, and with it the servers that no other has. Whoever has the last one may
    /// be about to exit, and would leave behind what is still open then.
    pub async fn end(&self) {
        self.over.send_replace(true);
        let all = async {
            while self.looks.lock().await.join_next().await.is_some() {}
            for one in &self.all {
                *one.place.lock().await = None;
            }
            let mut closing = self.home.runtimes.shared.closing.subscribe();
            let _ = closing.wait_for(|n| *n == 0).await;
        };
        let _ = timeout(GOODBYE, all).await;
    }

    /// Ends those that the user turned off, but for what others have a share in.
    pub async fn turn_off(&self, off: impl Fn(&str) -> bool) {
        for one in &self.all {
            let s = one.server();
            if !off(&s.name) {
                continue;
            }
            if let Some(p) = one.place.lock().await.take() {
                if s.is_shared() {
                    // It ends with the last that has it, which a call would keep it from.
                    let family = held(&self.family).clone();
                    call_off_in(&p, |who| family.contains(who)).await;
                } else {
                    p.stop(&s.name).await;
                }
            }
            let is = json!({"serverName": s.name, "status": "stopped"});
            (self.tell)(News::Is(is));
        }
    }

    /// Calls off all calls of the session. One to a shared server goes on while others are at it.
    pub async fn call_off(&self) {
        self.stops.send_modify(|n| *n += 1);
        for one in &self.all {
            let place = one.place.lock().await.clone();
            if let Some(p) = place {
                call_off_in(&p, |who| who == self.who).await;
            }
        }
    }

    /// Whether a server is still at this call.
    pub async fn is_at(&self, name: &str, call: &str) -> bool {
        let Some(one) = self.one(name) else {
            return false;
        };
        let its = |c: &Caller| c.who == self.who && c.call == call;
        let place = one.place.lock().await.clone();
        place.is_some_and(|p| held(&p.callers).iter().any(its))
    }

    /// What one server, or one of its tools, takes.
    pub async fn told(&self, name: &str, tool: &str, call: &str) -> Given {
        let Some(one) = self.one(name) else {
            return Given::failed(self.no_such(name));
        };
        if !one.server().is_known()
            && let Err(why) = self.start_for(one, call).await
        {
            return Given::failed(why);
        }
        let s = one.server();
        if tool.is_empty() {
            return Given::told(s.told());
        }
        let Some(t) = s.tool(tool) else {
            return Given::failed(no_tool(&s, tool));
        };
        held(&one.seen).insert(tool.to_owned());
        Given::told(describe(t))
    }

    fn no_such(&self, name: &str) -> String {
        let all: Vec<_> = self.servers().iter().map(|s| s.name.clone()).collect();
        format!(
            "There is no server {name:?}. There are: {}.",
            all.join(", ")
        )
    }

    /// Makes a call of a tool. Where that goes wrong the model hears what the tool takes, if it hasn't
    /// yet.
    pub async fn call(&self, name: &str, tool: &str, args: &Value, call: &str) -> Given {
        let Some(one) = self.one(name) else {
            return Given::failed(self.no_such(name));
        };
        let mut given = match self.call_one(one, tool, args, call).await {
            Ok(g) => g,
            Err(why) => Given::failed(why),
        };
        let s = one.server();
        if given.how == "failure"
            && let Some(t) = s.tool(tool)
            && held(&one.seen).insert(tool.to_owned())
        {
            given
                .text
                .push_str(&format!("\n\nWhat it takes: {}", describe(t)));
        }
        given
    }

    async fn call_one(
        &self,
        one: &One,
        tool: &str,
        args: &Value,
        call: &str,
    ) -> Result<Given, String> {
        let mut again = true;
        let stops = self.stops.subscribe();
        loop {
            let (place, n) = self.start_for(one, call).await?;
            let s = one.server();
            let Some(t) = s.tool(tool) else {
                // It may have got new ones since it started.
                if std::mem::replace(&mut again, false) {
                    place.changed(n).await;
                    continue;
                }
                return Err(no_tool(&s, tool));
            };
            let caller = Caller {
                id: Uuid::new_v4().to_string(),
                call: call.to_owned(),
                who: self.who.clone(),
                tell: self.tell.clone(),
                wanted: self.wanted.clone(),
                stops: stops.clone(),
                left: false,
            };
            let given = match place.call(t.text("call"), args, caller).await {
                Err(why) if place.is_over() => return Err(broke_off(&why)),
                r => r?,
            };
            if given.how != "failure" {
                return Ok(given);
            }
            let text = given.text.to_lowercase();
            // Its token ran out, for example, and it has a new one. Nothing was called.
            if text.contains("tool catalog changed before") {
                place.changed(n).await;
                if std::mem::replace(&mut again, false) {
                    continue;
                }
            }
            if text.contains("re-authentication required for mcp server")
                || text.contains("oauth challenge required")
            {
                let why = signs_in_to(&s);
                (self.tell)(News::Is(is_not(&s, &why)));
                return Err(why);
            }
            if !text.contains("transport closed") {
                return Ok(given);
            }
            place.fell(n).await;
            // It had ended before, and heard nothing of the call.
            let unheard = !text.contains("before the tool");
            if !std::mem::replace(&mut again, false) || !unheard {
                return Err(broke_off(&given.text));
            }
        }
    }
}

fn connected(s: &Served) -> Value {
    json!({"serverName": s.name, "status": "connected", "error": ""})
}

/// How one is that doesn't work, and why.
fn is_not(s: &Served, why: &str) -> Value {
    let (status, error) = match why {
        SIGN_IN => ("needs-auth", ""),
        why => ("failed", why),
    };
    json!({"serverName": s.name, "status": status, "error": error})
}

/// What one says that lets nobody in: the user can sign in, but not where a key is set.
fn signs_in_to(s: &Served) -> String {
    let headers = s.setup.at("headers").as_object();
    let has_key =
        headers.is_some_and(|h| h.keys().any(|k| k.eq_ignore_ascii_case("authorization")));
    if has_key { REFUSED } else { SIGN_IN }.to_owned()
}

/// The runtime says it with every layer that it went through.
fn unreached(why: String) -> String {
    match why.split_once("error sending request for url (") {
        Some((_, at)) => format!("nothing answers at {}.", at.trim_end_matches(')')),
        None => why,
    }
}

/// Whether to make the call again is up to the model.
fn broke_off(why: &str) -> String {
    format!(
        "The server ended in the middle of the call, and nobody knows how far that came. It starts again with the next one. ({why})"
    )
}

fn no_tool(s: &Served, tool: &str) -> String {
    format!("{} has no tool {tool:?}. It has:\n{}", s.name, s.told())
}

/// Writes down what a server has that the runtime brought to session `who` by itself.
pub(crate) async fn keep_tools(client: Client, who: String, s: &Served) {
    let place = Place {
        client,
        session: who,
        env: crate::config::Env::default(),
        on: Turns::default(),
        callers: Arc::default(),
        open: None,
        closing: Arc::default(),
        kept: None,
    };
    if let Ok((_, tools)) = place.start(s).await {
        s.with(&tools);
    }
}
