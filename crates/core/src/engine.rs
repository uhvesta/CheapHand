//! The running agent: one session, with the Copilot runtime, the commands in flight and the
//! [`Core`] that decides. It is a task of its own: commands go in, events come out.

mod files;
mod handed;
mod jobs;
mod models;
mod named;
mod others;
mod resting;
mod served;
mod subs;
mod warming;
mod writes;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cheaphand_protocol::{
    About, AgentMode, Command, Decision, Event, Happened, Keep, NO_RUNTIME, OwnPrompt, Permissions,
    Tally, Verdict, Way,
};
use copilot_sdk::handler::PermissionResult;
use copilot_sdk::session::Session;
use copilot_sdk::types::ElicitationResult;
use copilot_sdk::types::{NamedProviderConfig, SessionEvent};
use copilot_sdk::{Client, ToolResult};
use serde_json::{Map, Value};
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout};
use uuid::Uuid;

use self::files::Files;
pub use self::handed::rules_above;
use self::handed::{LAST_STEP, record_of};
use self::jobs::Running;
use self::resting::Rests;
use self::served::Serve;
use self::subs::Sub;
use self::warming::Warmed;
use self::writes::Writes;
use crate::between::{Bounds, Want, Word};
use crate::config::{Config, Env, Stamp, expand_home, make_home};
use crate::core::{
    AgentSpec, Ask, Beside, Core, CoreOptions, Fx, JobSpec, LOGIN_TO, Outgoing, Work, intent_skill,
    load_own, rules_of, tier_of,
};
use crate::elsewhere::{FROM_CLI, TOLD, kept_in};
use crate::job::News;
use crate::json::Json;
use crate::judge::judge;
use crate::kept::{keep_rule, project_rules};
use crate::kit::{Kit, shared};
use crate::mcp::switch_server;
use crate::picture::{MOST_SENT, read_picture};
use crate::profile::{FIRST, load_sizes};
use crate::prompt::{Facts, Prompts, of_kind};
use crate::rules::Ground;
use crate::runtime::{
    CantOpen, Runtime, RuntimeError, SessionSetup, Wanted, compaction, find_runtime, form_result,
    permission_result, plain, provider_of, setup_line, tool_result,
};
use crate::runtimes::{Lease, Needs, Runtimes};
use crate::sandbox;
use crate::sending::{NAME, TREE, name_program};
use crate::served::{RUNTIMES_OWN, runtimes_own, served};
use crate::serving::{Given, News as ServerNews, Serving};
use crate::signin::{COPILOT_TOKEN, shared_tokens};
use crate::skills::{INTENT, Skill, SkillFrom, also_named, named_in};
use crate::snapshot::SnapError;
use crate::spending::{For, Ledger};
use crate::store::{
    HANDED, Origin, Owed, SessionInfo, forget_session, in_words, is_full, load_about, load_session,
    no_room, no_way_in, now_ms, open_log, save_about, save_session, session_dir, sessions_beside,
};
use crate::text::images_in;
use crate::turns::{Outcome, Turns};
use crate::unlisted::keep_out;
use crate::warm::Warmth;

/// A session that isn't open after this waits for one of its MCP servers.
const SLOW: Duration = Duration::from_secs(3);

/// What a session is started with.
#[derive(Debug, Clone, Default)]
pub struct Start {
    /// The environment of whoever starts it.
    pub env: Env,
    pub cwd: PathBuf,
    /// The session to resume, or empty for a new one.
    pub resume: String,
    /// How many turns the end of what was said in it has at least, which is told at once.
    pub glance: usize,
    /// What was asked for in place of the settings. A session that is resumed keeps its own model,
    /// effort, mode and permissions otherwise.
    pub model: String,
    pub effort: String,
    /// The model and the effort of the session that starts this one, for when nothing else names any.
    pub like: (String, String),
    pub mode: Option<AgentMode>,
    pub permissions: Option<Permissions>,
    /// What the settings say about permissions counts only as far as it is no looser than this.
    pub at_most: Option<Permissions>,
    /// Rules for this session only.
    pub allow: Vec<String>,
    pub ask: Vec<String>,
    pub deny: Vec<String>,
    /// More folders that belong to the work.
    pub dirs: Vec<PathBuf>,
    /// The named agent whose instructions the session follows.
    pub agent: String,
    /// The profile to go by, whatever the settings or an earlier start say.
    pub profile: String,
    /// How often autopilot or a goal may go on by itself, in place of the settings.
    pub most_turns: Option<u64>,
    /// How many AI credits it may use for that.
    pub most_credits: Option<u64>,
    /// No person is there to answer, so the model can't ask.
    pub unattended: bool,
    /// Copilot, also where the settings name another provider: to sign in to it.
    pub copilot: bool,
    /// Somebody is there to open other sessions for the agent, and to pass on what it says to them.
    /// A chat beside another session has nobody.
    pub sessions: bool,
    /// The session whose agent started this one, or that it is a chat beside.
    pub maker: String,
    /// What a new one is called, if that is known before its first message, and what its agent hears
    /// with that. Such a session is worth keeping though nothing was said in it.
    pub title: String,
    pub hears: String,
    /// The kind of a chat beside the session `maker`, such as `side` or `intent`. One that is resumed
    /// knows.
    pub side: String,
    /// It is asked about one thing, which its first message says, so it hears less of that session.
    pub brief: bool,
    /// The folder with what it is about, where it doesn't work in that itself. One that is resumed
    /// knows.
    pub about: PathBuf,
    /// It has an intent in the tree of them.
    pub intent: bool,
    /// What the session that it is a chat beside lets happen, where that is open. Its record says
    /// what it was otherwise.
    pub bounds: Option<Bounds>,
    /// The instructions of a new one that no other has.
    pub prompt: OwnPrompt,
    /// The runtimes that it shares with other sessions. By itself it has one of its own.
    pub runtimes: Runtimes,
    /// How long it has nothing to do before it leaves its runtime, or `None` to stay.
    pub rests: Option<Duration>,
}

/// The session can't start; the text says what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct CantStart(pub String);

/// A session at work. It ends once nobody is left who could give it a command.
#[derive(Debug)]
pub struct Agent {
    pub id: String,
    pub commands: mpsc::UnboundedSender<Command>,
    pub events: mpsc::UnboundedReceiver<Happened>,
    /// What it wants of other sessions, and what it hears from them.
    pub wants: mpsc::UnboundedReceiver<Want>,
    pub words: mpsc::UnboundedSender<Word>,
    /// What chats beside it are held to, until it says something else.
    pub bounds: Bounds,
    /// For one that is resumed, the end of what was said in it, to be shown until [`Event::Past`] says
    /// all of it. It is empty where nothing can be told yet.
    pub glance: Option<Vec<Event>>,
}

impl Agent {
    pub fn command(&self, c: Command) {
        // It may have just ended, which its last event says.
        let _ = self.commands.send(c);
    }
}

/// What reaches the engine from its helpers.
enum Inbox {
    /// It is on a runtime again, or can't be.
    Placed(Result<Lease, RuntimeError>),
    /// The models that there are, for a sub-agent that the session `who` asked for on one of them.
    Models {
        who: String,
        spec: AgentSpec,
        list: Result<Value, String>,
    },
    /// The models for what the core of session `who` wants them for.
    Listed {
        who: String,
        ask: Ask,
        list: Result<Value, String>,
    },
    Opened {
        who: String,
        result: Result<Box<Session>, CantOpen>,
    },
    Event {
        who: String,
        event: Box<SessionEvent>,
    },
    Reply {
        who: String,
        ask: Ask,
        result: Result<Value, String>,
        /// It is all that was ever said.
        whole: bool,
    },
    /// What a tool of an MCP server gave.
    Served {
        who: String,
        call: String,
        r: Result<Given, String>,
    },
    /// It was a while ago that nobody waited for that any more.
    Serves {
        call: String,
    },
    Server {
        who: String,
        news: ServerNews,
    },
    Judged {
        who: String,
        id: String,
        verdict: Result<Option<String>, String>,
        /// What that took, by the model.
        used: Vec<(String, Tally)>,
    },
    News {
        job: u64,
        news: News,
    },
    Copied {
        work: u64,
        result: Result<Outcome, SnapError>,
    },
    Warmed(Box<Warmed>),
    /// Copying the files takes too long for commands to wait.
    Late {
        turn: usize,
    },
}

/// The runtime's questions, which come by one way, and their answers, which are decided by what
/// its events say. Either may be first.
struct Meeting<T> {
    waiting: HashMap<String, (String, oneshot::Sender<T>)>,
    early: HashMap<String, (String, T)>,
}

impl<T> Meeting<T> {
    fn new() -> Self {
        Self {
            waiting: HashMap::new(),
            early: HashMap::new(),
        }
    }

    fn asked(&mut self, who: String, id: String, back: oneshot::Sender<T>) {
        match self.early.remove(&id) {
            Some((_, answer)) => drop(back.send(answer)),
            None => drop(self.waiting.insert(id, (who, back))),
        }
    }

    fn answer(&mut self, who: &str, id: String, answer: T) {
        match self.waiting.remove(&id) {
            Some((_, back)) => drop(back.send(answer)),
            None => drop(self.early.insert(id, (who.to_owned(), answer))),
        }
    }

    /// The turn of session `who` is over, and nothing of it needs an answer.
    fn clear(&mut self, who: &str) {
        self.waiting.retain(|_, (w, _)| w != who);
        self.early.retain(|_, (w, _)| w != who);
    }
}

struct Engine {
    core: Core,
    c: Config,
    env: Env,
    needs: Needs,
    runtimes: Runtimes,
    /// `None` while the session rests.
    runtime: Option<Lease>,
    rests: Rests,
    warmth: Warmth,
    /// What every session on this runtime has.
    provider: Option<NamedProviderConfig>,
    mcp: Map<String, Value>,
    /// How the settings were when it was last looked up which servers are off.
    settings: Option<Stamp>,
    /// Whoever opened it said how many credits it may use.
    own_limit: bool,
    hook_dirs: Vec<PathBuf>,
    /// The runtime still has what is gone by now, until the session is opened there anew.
    outdated: bool,
    kit: Arc<Kit>,
    origin: Origin,
    /// When it was begun.
    created: u64,
    /// When something was last done in it. To open it and look isn't.
    used: u64,
    in_turn: bool,
    /// What its record says that the agent didn't hear yet.
    owed: Owed,
    agent: String,
    from: Instant,

    inbox: mpsc::UnboundedSender<Inbox>,
    wanted: mpsc::UnboundedSender<(String, Wanted)>,
    out: mpsc::UnboundedSender<Happened>,

    sessions: HashMap<String, Box<Session>>,
    /// The MCP servers of each, and the calls of their tools.
    serving: HashMap<String, Arc<Serving>>,
    serves: HashMap<String, Serve>,
    tools: Meeting<ToolResult>,
    permits: Meeting<PermissionResult>,
    forms: Meeting<ElicitationResult>,
    jobs: HashMap<u64, Running>,
    subs: Vec<Sub>,
    /// Those that wait for a place, each with the session that asked for it.
    waiting_subs: Vec<(String, AgentSpec)>,
    /// The sessions that were let go of, some of which are still being closed.
    parting: HashSet<String>,
    /// The models that there are, once one of them was asked for by name.
    /// What is wanted of other sessions right now.
    errands: Vec<AgentSpec>,
    wants: mpsc::UnboundedSender<Want>,
    count: u64,
    files: Files,
    /// The model's commands, which wait until the files are copied.
    held: Vec<(String, JobSpec)>,
    /// Work on files, which goes one after another in the order it was asked for.
    files_work: mpsc::UnboundedSender<jobs::FileJob>,
    writes: Writes,
    /// The user knows that the disk is full.
    full: bool,
    /// And that the session can't be kept for another reason.
    unkept: bool,
    ended: bool,
}

/// Starts a session. What can't be known at once, such as a runtime that doesn't start, comes as
/// an event.
pub fn start(mut s: Start) -> Result<Agent, CantStart> {
    let mut user = Config::load(&s.env).map_err(|e| CantStart(format!("{e}.")))?;
    if s.copilot {
        user.provider = Value::Null;
    }
    make_home(&user.home);
    name_program(&user.home, &mut s.env);
    let known = if s.resume.is_empty() {
        None
    } else {
        load_session(&user.home, &s.resume)
    };
    if let Some(k) = known.as_ref().filter(|_| s.about.as_os_str().is_empty()) {
        s.about.clone_from(&k.about);
    }
    let about = Some(&s.about)
        .filter(|a| !a.as_os_str().is_empty())
        .cloned();
    let mut kit = Kit::gather(&user, &s.env, about.as_ref().unwrap_or(&s.cwd));
    kit.away = about.is_some().then(|| s.cwd.clone());
    let root = match &about {
        Some(_) => s.cwd.clone(),
        None => kit.place.root().to_owned(),
    };
    let mut c = kit.settings.take().unwrap_or(user);
    let lent = c.borrow_settings(&kit.lent, &kit.used);
    let config = c.path();
    let config = config.display();
    let program = find_runtime(&c, &s.env).ok_or_else(|| {
        let setup = setup_line(&s.env, std::env::current_exe().ok().as_deref());
        CantStart(format!("{NO_RUNTIME} Run `{setup}` in a terminal to fetch it, or set \"runtime\" in {config} to its path."))
    })?;
    let key = c
        .provider_key(&s.env)
        .map_err(|e| CantStart(format!("{e}.")))?;
    let provider = provider_of(&c.provider, key);
    if provider.is_none() && !c.provider.is_null() {
        return Err(CantStart(format!(
            "{config}: \"provider\" needs a \"base_url\"."
        )));
    }
    if c.sandbox {
        sandbox::available().map_err(|why| CantStart(format!("Commands can't be kept in a sandbox: {why}. Set \"sandbox\" to false in {config} to go without one.")))?;
    }
    let old = known.clone().unwrap_or_default();
    // One that is only written down so far begins like any other.
    let fresh = known.is_none() || !old.hears.is_empty() && old.profile.is_empty();
    kit.notes.extend(old.damage());
    if old.origin.is_beside() {
        s.side.clone_from(&old.origin.how);
        s.maker.clone_from(&old.origin.from);
    }
    // It has nobody to pass anything on to.
    let beside = !s.side.is_empty();
    s.sessions &= !beside;
    if beside {
        let all = kit.skills.iter();
        let some = all.filter(|s| s.from != SkillFrom::Own || !matches!(&*s.name, NAME | TREE));
        kit.skills = shared(some.cloned().collect());
    }
    if beside && known.is_none() {
        s.mode = s.mode.or(Some(AgentMode::Chat));
    }
    let agent = [&s.agent, &old.agent].into_iter().find(|a| !a.is_empty());
    let agent = agent.cloned().unwrap_or_default();
    let kind = kit.agents.iter().find(|k| k.name == agent).cloned();
    if !s.agent.is_empty() && kind.is_none() {
        let names: Vec<_> = kit.agents.iter().map(|k| k.name.as_str()).collect();
        return Err(CantStart(if names.is_empty() {
            format!("There is no agent {agent} here, nor any other.")
        } else {
            format!(
                "There is no agent {agent} here. There are: {}.",
                names.join(", ")
            )
        }));
    }
    let of_agent = kind.as_ref().map(|k| k.model.clone()).unwrap_or_default();
    // What a new chat of its kind begins with, whoever opens it.
    let led = match (&known, &s.profile, &s.side) {
        (Some(_), ..) => None,
        (_, p, side) if p.is_empty() && side.is_empty() => None,
        (_, p, side) => {
            let name = if p.is_empty() { side } else { p };
            let p = kit.profiles.get(name).map_err(CantStart)?;
            if beside && s.about.as_os_str().is_empty() && !p.offered.in_chats() {
                return Err(CantStart(format!(
                    "@{name} answers comments on a change. Begin one there with it."
                )));
            }
            Some(p.clone())
        }
    };
    let of_kind_of_chat = led.as_ref().map(|p| p.model.clone()).unwrap_or_default();
    let (first, second) = match beside {
        true => (&s.like.0, &c.model),
        false => (&c.model, &s.like.0),
    };
    let model = [
        &s.model,
        &old.model,
        &of_agent,
        &of_kind_of_chat,
        first,
        second,
    ]
    .into_iter()
    .find(|m| !m.is_empty())
    .cloned()
    .unwrap_or_default();
    if provider.is_some() && model.is_empty() {
        return Err(CantStart(format!(
            "With a \"provider\" of your own, name the \"model\" too, in {config} or with --model."
        )));
    }
    // An effort goes with the model it was picked for.
    let effort = if !s.effort.is_empty() {
        s.effort.clone()
    } else if known.is_some() && model == old.model {
        old.effort.clone()
    } else if let Some(p) = led
        .as_ref()
        .filter(|p| !p.model.is_empty() && p.model == model)
    {
        p.effort.clone()
    } else if s.model.is_empty() && of_agent.is_empty() && !s.like.0.is_empty() && s.like.0 == model
    {
        s.like.1.clone()
    } else if s.model.is_empty() || s.model == c.model {
        c.effort.clone()
    } else {
        String::new()
    };
    // After everything else, so that a plugin's program never stands in for another.
    if let Some(path) = s.env.get_mut("PATH") {
        for d in kit.bins() {
            path.push_str(&format!(":{}", d.display()));
        }
    }
    s.env = s.env.shared();
    let mut env_of_runtime = s.env.clone();
    let hook_dirs = kit
        .hooks(&c.home, &mut env_of_runtime)
        .map_err(|e| CantStart(format!("The plugins' hooks can't be prepared: {e}.")))?;
    kit.notes.extend(
        c.notes
            .iter()
            .filter(|n| !kit.notes.contains(n))
            .cloned()
            .collect::<Vec<_>>(),
    );
    if !kit.place.trusted && kit.place.has_project_files(&c.uses) {
        let text = "This folder's instructions, skills, plugins and servers are not loaded, because it isn't trusted. Use /trust, or start with --trust.";
        kit.notes.push(text.to_owned());
    }

    let mut profiles = kit.profiles.clone();
    // What a session began with it keeps, unless told otherwise.
    let kept = match (&known, old.profile.as_str()) {
        (Some(_), "") if !fresh => FIRST,
        (_, name) => name,
    };
    let kept = if s.profile.is_empty() {
        kept
    } else {
        &s.profile
    };
    // One that others only change for some models is a kind of chat, and those hold for it.
    let kind_of_chat = match &led {
        Some(p) if p.leads() && p.name != FIRST => p.name.clone(),
        _ => String::new(),
    };
    if !s.profile.is_empty() {
        Arc::make_mut(&mut profiles).fix(&s.profile);
    }
    let wrong = |why: String| CantStart(why);
    profiles.check().map_err(wrong)?;
    let own_profile = if kept.is_empty() || !kind_of_chat.is_empty() {
        None
    } else {
        let p = profiles.get(kept).map_err(|why| {
            wrong(if s.profile.is_empty() {
                format!(
                    "{why} This session goes by it. Put it right, or start with --profile NAME."
                )
            } else {
                why
            })
        })?;
        Some(p.clone())
    };
    let opts = CoreOptions {
        home: c.home.clone(),
        profiles,
        kind: kind_of_chat,
        free_effort: fresh && s.effort.is_empty(),
        prompts: Prompts::gather(&c, &kit, &Facts::now()).shared(),
        role: of_kind(kind.as_ref()),
        bash_timeout: c.bash_timeout,
        compact: c.compact,
        compact_rules: c.compact_rules.clone(),
        compact_keep: c.compact_keep.clone(),
        autopilot_turns: s.most_turns.unwrap_or(c.autopilot_turns),
        goal_turns: s.most_turns.unwrap_or(c.goal_turns),
        most_credits: s.most_credits.unwrap_or(c.most_credits),
        plan_model: c.plan_model.clone(),
        builtins: c.tools.clone(),
        agents: c.agents,
        sessions: s.sessions,
        questions: c.questions && !s.unattended,
        intent: s.intent,
        unattended: s.unattended,
        child: false,
        guest: false,
        own_provider: provider.is_some(),
        vision: c.provider.at("vision") != &Value::Bool(false),
        models: c.provider.texts("models"),
        shared_tokens: shared_tokens(&s.env),
        copilot_token: s.env.get(COPILOT_TOKEN).is_some_and(|t| !t.is_empty()),
    };
    let id = if s.resume.is_empty() {
        Uuid::new_v4().to_string()
    } else {
        s.resume.clone()
    };
    if !s.prompt.is_none() {
        let about = About {
            prompt: s.prompt.clone(),
            ..load_about(&c.home, &id)
        };
        save_about(&c.home, &id, &about)
            .map_err(|e| CantStart(format!("Its instructions can't be written down: {e}.")))?;
    }
    // One in which nothing was said yet has nothing to be resumed.
    let begun = known.is_none() || old.hears.is_empty();
    let mut core = Core::new(opts, id.clone(), !s.resume.is_empty() && begun);
    core.hears = [s.hears, old.hears.clone()].concat();
    core.came.clone_from(&old.came);
    core.model = model;
    core.effort = effort;
    core.sizes = load_sizes(&c.home);
    if let Some(p) = own_profile {
        core.wear(p);
    }
    core.title = [s.title, old.title.clone()].concat();
    core.named = old.named || !core.hears.is_empty() && !core.title.is_empty();
    core.servers.off = kit.servers_off.clone();
    core.ground = Ground {
        cwd: s.cwd.clone(),
        about,
        user_home: c.user_home.clone(),
        roots: [vec![root.clone()], s.dirs.clone()].concat(),
        trusted: kit.place.trusted,
        home: c.home.clone(),
        kept: session_dir(&c.home, &id),
        skills: kit.skill_dirs(),
        path: s.env.get("PATH").cloned().unwrap_or_default(),
        ripgreprc: s
            .env
            .get("RIPGREP_CONFIG_PATH")
            .cloned()
            .unwrap_or_default(),
    };
    let main = beside.then(|| load_session(&c.home, &s.maker).unwrap_or_default());
    if let Some(main) = &main {
        core.ground.roots.push(session_dir(&c.home, &id));
        core.beside = Some(Beside {
            main: s.maker.clone(),
            title: main.title.clone(),
            intent: s.side == "intent",
            brief: s.brief,
        });
    } else if known.is_some() {
        core.recall_intent();
    }
    core.permissions = s.permissions.or(old.permissions).unwrap_or(c.permissions);
    if let Some(most) = s.at_most
        && core.permissions.looser_than(most)
    {
        core.permissions = most;
    }
    let [allow, ask, deny] = project_rules(&c.home, &kit.place.main);
    core.rules = rules_of(&[
        (Verdict::Allow, Keep::User, &c.allow),
        (Verdict::Ask, Keep::User, &c.ask),
        (Verdict::Deny, Keep::User, &c.deny),
        (Verdict::Allow, Keep::Project, &allow),
        (Verdict::Ask, Keep::Project, &ask),
        (Verdict::Deny, Keep::Project, &deny),
    ]);
    for r in &kit.their_rules {
        // One that can't be read was left out.
        let _ = core.rules.add_from(r.verdict, &r.rule, r.keep, &r.from);
    }
    for (from, missing) in &kit.missing {
        core.rules.lack(from, missing.clone());
    }
    for (verdict, list) in [
        (Verdict::Allow, &s.allow),
        (Verdict::Ask, &s.ask),
        (Verdict::Deny, &s.deny),
    ] {
        for rule in list {
            core.rules
                .add(verdict, rule, Keep::Session)
                .map_err(|e| CantStart(format!("The rule {rule:?} can't be read: {e}.")))?;
        }
    }
    core.rules
        .hold(&rules_above(&c.home, &old.origin, |_| None));
    // What was allowed for this session holds as long as there is this session.
    for r in &old.rules {
        let _ = core.rules.add(r.verdict, &r.rule, Keep::Session);
    }
    // What is forbidden in a session, or asked about, is so in the chats beside it too.
    let saved = |m: SessionInfo| Bounds {
        permissions: m.permissions.unwrap_or(c.permissions),
        plan: m.mode == AgentMode::Plan,
        rules: m.rules,
    };
    if let Some(most) = main.map(|m| s.bounds.unwrap_or_else(|| saved(m))) {
        core.bound(most, &mut Fx::default());
    }
    core.lent = lent;
    core.begin_in(s.mode.unwrap_or(if fresh { c.mode } else { old.mode }));
    core.own = load_own(&c.home, &s.resume);
    core.was_over = old.unfinished == Some(false);
    core.was_at_work = old.unfinished == Some(true);
    if !old.goal.is_empty() {
        core.recall_goal(old.goal.clone());
    }
    let (turns, damaged) = if s.resume.is_empty() {
        Default::default()
    } else {
        Turns::load(&c.home, &s.resume)
    };
    kit.notes.extend(damaged);
    core.known_files = turns
        .turns
        .iter()
        .filter(|t| !t.event.is_empty())
        .map(|t| (t.event.clone(), t.files.clone()))
        .collect();
    let files = Files::new(&c, &root, turns);
    let ledger = Ledger::load(&c.home, &s.resume);
    core.owes(old.owed.clone());
    if ledger.is_none() && old.origin.how == FROM_CLI && old.owed.notices.is_empty() {
        core.learn(TOLD.to_owned());
    }
    core.recall_usage(match ledger {
        Some(l) => l,
        None => Ledger {
            // What it used for the one that handed it off is counted there.
            partly: !fresh && old.origin.how != HANDED,
            ..Ledger::default()
        },
    });

    let (commands, from_user) = mpsc::unbounded_channel();
    let (out, events) = mpsc::unbounded_channel();
    let (wants, from_agent) = mpsc::unbounded_channel();
    let (words, to_agent) = mpsc::unbounded_channel();
    // One from before this was written down keeps its 0.
    let created = if known.is_some() {
        old.created
    } else {
        now_ms()
    };
    let used = if known.is_some() { old.used } else { now_ms() };
    let origin = if s.maker.is_empty() {
        old.origin
    } else {
        Origin {
            from: s.maker,
            how: if beside { s.side } else { "agent".to_owned() },
            ..old.origin
        }
    };
    // The session it is beside said these.
    for text in kit.notes.iter().filter(|_| !beside) {
        let _ = out.send(Event::Note { text: text.clone() }.into());
    }
    for b in &kit.profiles.broken {
        // One that was picked would have stopped the start.
        let text = format!("{b}, so it isn't used.");
        let _ = out.send(Event::Note { text }.into());
    }
    let needs = Needs {
        program,
        home: c.home.clone(),
        env: env_of_runtime.shared(),
        signs_in: provider.is_none(),
        whole: !hook_dirs.is_empty(),
    };
    let bounds = core.bounds();
    let records = || kept_in(&s.env).join(&s.resume).join("events.jsonl");
    let glance = core.resumes().then(|| core.glance(&records(), s.glance));
    let runtimes = s.runtimes;
    let rests = Rests::after(s.rests);
    // It goes to its task as one piece: whatever a task is given it has room for until its end, also
    // where that has gone on to something in it.
    let (inbox, news) = mpsc::unbounded_channel();
    let (wanted, asks) = mpsc::unbounded_channel();
    let mut e = Box::new(Engine {
        core,
        env: s.env,
        needs,
        runtimes,
        runtime: None,
        rests,
        warmth: Warmth::default(),
        provider,
        mcp: kit.mcp.clone(),
        // It may have changed since it was read.
        settings: None,
        own_limit: s.most_credits.is_some(),
        hook_dirs,
        outdated: false,
        kit: Arc::new(kit),
        origin,
        created,
        used,
        in_turn: false,
        owed: old.owed,
        agent,
        from: Instant::now(),
        inbox,
        wanted,
        out,
        sessions: HashMap::new(),
        serving: HashMap::new(),
        serves: HashMap::new(),
        tools: Meeting::new(),
        permits: Meeting::new(),
        forms: Meeting::new(),
        jobs: HashMap::new(),
        subs: Vec::new(),
        waiting_subs: Vec::new(),
        parting: HashSet::new(),
        errands: Vec::new(),
        wants,
        count: 0,
        files,
        held: Vec::new(),
        files_work: jobs::work_on_files(),
        writes: Writes::default(),
        full: false,
        unkept: false,
        ended: false,
        c,
    });
    tokio::spawn(async move {
        match e.runtimes.place(&e.core.session, &e.needs).await {
            Ok(r) => e.runtime = Some(r),
            Err(why) => {
                let _ = e.out.send(Event::error(why.to_string()).into());
                let _ = e.out.send(Event::Stopped.into());
                return;
            }
        }
        e.run(from_user, news, asks, to_agent).await;
    });
    Ok(Agent {
        id,
        commands,
        events,
        wants: from_agent,
        words,
        bounds,
        glance,
    })
}

impl Engine {
    fn now(&self) -> u64 {
        self.from.elapsed().as_millis() as u64
    }

    fn tell(&self, e: Event) {
        let _ = self.out.send(e.into());
    }

    /// Nobody hears any more what the model would say to the last results, and it would cost all the
    /// same.
    async fn end_turns(&self) {
        let ends = async {
            for (who, open) in &self.sessions {
                if self.core_of(who).is_some_and(|c| c.busy) {
                    let _ = open.abort().await;
                }
            }
        };
        let _ = timeout(LAST_STEP, ends).await;
    }

    async fn run(
        mut self: Box<Self>,
        mut commands: mpsc::UnboundedReceiver<Command>,
        mut inbox: mpsc::UnboundedReceiver<Inbox>,
        mut asks: mpsc::UnboundedReceiver<(String, Wanted)>,
        mut words: mpsc::UnboundedReceiver<Word>,
    ) {
        let owed = [self.owed.said.clone(), self.owed.waits.clone()].concat();
        for text in owed {
            self.know_images(&text);
        }
        self.with_core(|c, _, fx| c.start(fx)).await;
        if !self.core.hears.is_empty() {
            self.save();
        }
        self.begin_files();
        while !self.ended {
            let due = self
                .core
                .next_due()
                .map(|ms| self.from + Duration::from_millis(ms));
            let pieces = self.writes.due();
            let rests = self.rests_at();
            let warms = self.warms_at();
            let mut rested = false;
            tokio::select! {
                biased;
                Some((who, w)) = asks.recv() => match w {
                    Wanted::Tool { call, back } => self.tools.asked(who, call, back),
                    Wanted::Permit { id, back } => self.permits.asked(who, id, back),
                    Wanted::Form { id, back } => self.forms.asked(who, id, back),
                },
                Some(m) = inbox.recv() => self.take(m).await,
                // What it is to know before a message comes before that.
                Some(w) = words.recv() => self.word(w).await,
                c = commands.recv() => match c {
                    Some(c) => {
                        // For these, all that was put aside is read again.
                        let whole = matches!(
                            c,
                            Command::Points | Command::ReadPill { .. } | Command::Checkpoints
                        );
                        self.command(c).await;
                        if whole {
                            tokio::task::spawn_blocking(give_back);
                        }
                    }
                    None => break,
                },
                () = tokio::time::sleep_until(pieces.unwrap_or(self.from)), if pieces.is_some() => self.tell_pieces(),
                () = tokio::time::sleep_until(due.unwrap_or(self.from)), if due.is_some() => self.with_core(|c, now, fx| c.timer(now, fx)).await,
                () = runtime_ended(self.runtime.as_ref()) => {
                    if !self.goes_on_without().await {
                        let text = "The Copilot runtime stopped by itself. What was said is kept.\nGo on with /retry.";
                        self.tell(Event::Error { text: text.to_owned(), way: Way::Retry });
                        self.with_core(|c, _, _| c.may_lack_words()).await;
                        break;
                    }
                }
                () = tokio::time::sleep_until(warms.unwrap_or(self.from)), if warms.is_some() => self.keep_warm().await,
                () = tokio::time::sleep_until(rests.unwrap_or(self.from)), if rests.is_some() => {
                    self.rest_if_idle().await;
                    rested = true;
                }
            }
            self.rests.moved(rested);
        }
        self.end_turns().await;
        self.stop_jobs("ended with the session", |_| true).await;
        self.finish_files(&mut inbox).await;
        for s in &self.subs {
            // Each stays a session, with what it said.
            self.keep_sub(s);
        }
        self.end_servers().await;
        self.leave_runtime().await;
        commands.close();
        let late: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        if !late.is_empty() {
            let _ = self.out.send(Event::Unheard { commands: late }.into());
        }
        let _ = self.out.send(Event::Stopped.into());
    }

    /// Lets the main core decide something, and does it.
    async fn with_core(&mut self, act: impl FnOnce(&mut Core, u64, &mut Fx)) {
        let mut fx = Fx::default();
        let now = self.now();
        act(&mut self.core, now, &mut fx);
        let main = self.core.session.clone();
        self.apply(&main, fx).await;
    }

    /// The same for the core of session `who`, if it is still there.
    async fn with(&mut self, who: &str, act: impl FnOnce(&mut Core, u64, &mut Fx)) {
        let mut fx = Fx::default();
        let now = self.now();
        if who == self.core.session {
            act(&mut self.core, now, &mut fx);
            return self.apply(who, fx).await;
        }
        let Some(s) = self.subs.iter_mut().find(|s| s.core.session == who) else {
            return;
        };
        act(&mut s.core, now, &mut fx);
        let charges = std::mem::take(&mut fx.charges);
        self.apply(who, fx).await;
        // What any of them uses is the session's, at once, so that its limit holds for all.
        if charges.is_empty() {
            return;
        }
        let Some(what) = self.cost_of(who) else {
            return;
        };
        self.with_core(|c, _, fx| {
            for ch in charges {
                c.charge(what.clone(), &ch.model, ch.used, fx);
            }
        })
        .await;
        self.tell_of_sub(who);
        let spent = self.core.is_spent();
        let sub = self.subs.iter_mut().find(|s| s.core.session == who);
        if let Some(s) = sub.filter(|_| spent) {
            let mut fx = Fx::default();
            s.core.wrap_up(&mut fx);
            self.apply(who, fx).await;
        }
    }

    async fn take(&mut self, m: Inbox) {
        match m {
            Inbox::Models { who, spec, list } => self.models_came(&who, spec, list).await,
            Inbox::Listed { who, ask, list } => {
                self.with(&who, |c, now, fx| c.reply(ask, list, now, fx))
                    .await;
            }
            Inbox::Placed(place) => self.is_placed(place),
            Inbox::Opened { who, result } if self.rests.wakes(&who) => {
                self.is_awake(who, result).await;
            }
            Inbox::Opened { who, result } => {
                let r = result.map(|s| drop(self.sessions.insert(who.clone(), s)));
                self.with(&who, |c, _, fx| c.opened(r, fx)).await;
                self.begin_servers(&who);
            }
            Inbox::Served { who, call, r } => self.was_served(&who, call, r),
            Inbox::Serves { call } => self.still_serves(&call),
            Inbox::Server { who, news } => self.server_news(&who, news).await,
            Inbox::Event { who, event } => {
                if event.event_type == "session.mcp_server_tools_loaded"
                    && event.data.text("serverName") == RUNTIMES_OWN
                {
                    self.has_runtimes_own(&who);
                }
                if !self.rests.minds(&who) {
                    return;
                }
                // Before each request to the model, and each call of a tool.
                if matches!(
                    event.event_type.as_str(),
                    "assistant.turn_start" | "permission.requested"
                ) {
                    self.look_at_servers().await;
                }
                if matches!(
                    event.event_type.as_str(),
                    "assistant.turn_start" | "session.idle"
                ) {
                    let (env, id) = (self.env.clone(), who.clone());
                    tokio::task::spawn_blocking(move || keep_out(&env, &id));
                }
                if self.writing(&who, &event) {
                    return;
                }
                if who == self.core.session {
                    let (kind, own) = (event.event_type.as_str(), self.provider.is_some());
                    let now = self.now();
                    self.warmth
                        .heard(kind, &event.id, &event.data, own, now, now_ms());
                }
                self.with(&who, |c, now, fx| {
                    c.event(&event.event_type, &event.id, &event.data, now, fx)
                })
                .await;
                if who == self.core.session {
                    self.name_turn();
                }
            }
            Inbox::Reply {
                who,
                ask,
                result,
                whole,
            } => {
                self.rests.asked -= 1;
                // What it was asked is lost with the runtime, whose end is about to be dealt with.
                if result.is_err() && self.runtime.as_ref().is_some_and(Lease::is_over) {
                    return;
                }
                self.with(&who, |c, now, fx| c.reply(ask, result, now, fx))
                    .await;
                if whole {
                    tokio::task::spawn_blocking(give_back);
                }
            }
            Inbox::Judged {
                who,
                id,
                verdict,
                used,
            } => {
                self.with_core(|c, _, fx| {
                    for (model, used) in used {
                        c.charge(For::Checks, &model, used, fx);
                    }
                })
                .await;
                self.with(&who, |c, _, fx| c.judged(&id, verdict, fx)).await
            }
            Inbox::Warmed(w) => self.warmed(*w).await,
            Inbox::News { job, news } => self.job_news(job, news).await,
            Inbox::Copied { work, result } => self.copied(work, result).await,
            Inbox::Late { turn } => {
                if self.files.waits_for(turn) {
                    self.no_copies("copying the files takes too long", true);
                    self.let_go().await;
                }
            }
        }
        self.end_subs().await;
    }

    /// The skill of cheaphand's own that goes by this name, for the model to go by. A command that
    /// the user has under the name comes first.
    fn own_skill(&self, name: &str, words: &str) -> Option<String> {
        let kept = self.kit.prompts.iter().any(|p| p.name == name);
        let skill = self.kit.skills.iter().find(|s| s.name == name);
        skill.filter(|_| !kept)?.handed(words)
    }

    /// What goes with a message that names skills, but for one that it starts already.
    fn also_named(&self, text: &str, but: &str) -> String {
        let mut named = named_in(text, &self.kit.skills);
        named.retain(|s| s.name != but);
        also_named(&named).map_or_else(String::new, |t| format!("\n\n{t}"))
    }

    async fn command(&mut self, c: Command) {
        match c {
            Command::Run { name, args } => {
                self.look_at_servers().await;
                let text = if name == INTENT
                    && (self.core.beside.is_some() || self.core.opts.intent)
                {
                    // One that is switched off is started by nobody but its user, as here.
                    let mut all = self.kit.skills.iter().chain(&self.kit.skills_off);
                    let body = all.find(|s| s.name == INTENT).map(Skill::body);
                    let body = body.unwrap_or_default();
                    intent_skill(&body, &args, self.core.opts.intent)
                } else if let Some(text) = self.own_skill(&name, &args) {
                    text + &self.also_named(&args, &name)
                } else {
                    let Some(p) = self.kit.prompts.iter().find(|p| p.name == name) else {
                        return self.tell(Event::error(format!("There is no command /{name}.")));
                    };
                    p.fill(&args) + &self.also_named(&args, "")
                };
                self.know_images(&text);
                let shown = format!("/{name} {args}").trim_end().to_owned();
                self.with_core(|c, now, fx| c.run(text, shown, now, fx))
                    .await;
            }
            Command::Answer {
                id,
                decision,
                feedback,
                rule,
                keep,
            } => {
                // The question may be a sub-agent's; what is always allowed holds for all.
                let sub = self
                    .subs
                    .iter()
                    .find_map(|s| Some((s.core.session.clone(), s.core.asked(&id)?.to_owned())));
                let Some((who, tool)) = sub else {
                    return self
                        .settle(Command::Answer {
                            id,
                            decision,
                            feedback,
                            rule,
                            keep,
                        })
                        .await;
                };
                if decision == Decision::Always {
                    let rules = if rule.is_empty() { tool } else { rule };
                    for rule in rules.lines().map(str::to_owned) {
                        self.settle(Command::Rule {
                            verdict: Verdict::Allow,
                            rule,
                            keep,
                            remove: false,
                        })
                        .await;
                    }
                }
                let once = if decision == Decision::Deny {
                    Decision::Deny
                } else {
                    Decision::Once
                };
                self.with(&who, |c, now, fx| {
                    c.command(
                        Command::Answer {
                            id,
                            decision: once,
                            feedback,
                            rule: String::new(),
                            keep,
                        },
                        now,
                        fx,
                    )
                })
                .await;
            }
            Command::Reply { ref id, .. } => {
                // A tool of a sub-agent may have asked.
                let sub = self.subs.iter().find(|s| s.core.asks_user(id));
                let who = sub.map_or(&self.core.session, |s| &s.core.session);
                let who = who.clone();
                self.with(&who, |core, now, fx| core.command(c, now, fx))
                    .await;
            }
            Command::Usage => {
                let c = &self.core;
                let spending = c.ledger.told(&c.opts.home, &c.session, c.opts.own_provider);
                self.tell(Event::Spending {
                    spending: Box::new(spending),
                });
            }
            Command::Pair { on } => self.writes.set(on),
            Command::Stir => self.wake(&self.core.session.clone()),
            Command::Say { agent, text } => self.say_to_sub(&agent, text).await,
            Command::Report { agent } => self.report_sub(&agent).await,
            Command::Halt { agent } => self.halt_sub(&agent).await,
            Command::Within { agent, command } => self.within_sub(&agent, *command).await,
            Command::Points
            | Command::Fork { .. }
            | Command::Plan { .. }
            | Command::Rewind { .. }
            | Command::Diff { .. } => self.travel(c).await,
            Command::Prompt { text, queue } => {
                self.know_images(&text);
                self.look_at_servers().await;
                let with = self.also_named(&text, "");
                self.with_core(|core, now, fx| core.prompt(text, &with, queue, now, fx))
                    .await;
            }
            Command::Mcp | Command::McpSwitch { .. } => self.servers(c).await,
            Command::Permissions { .. }
            | Command::Intent { .. }
            | Command::Yolo { .. }
            | Command::Mode { .. }
            | Command::Rule { .. }
            | Command::AddDir { .. } => self.settle(c).await,
            _ => {
                self.with_core(|core, now, fx| core.command(c, now, fx))
                    .await
            }
        }
        self.end_subs().await;
    }

    /// A command that may change what tools are allowed to do, for the sub-agents too.
    async fn settle(&mut self, c: Command) {
        self.with_core(|core, now, fx| core.command(c, now, fx))
            .await;
        self.hold_subs().await;
    }

    /// Has the sub-agents go by what holds here now.
    pub(super) async fn hold_subs(&mut self) {
        for i in 0..self.subs.len() {
            let mut fx = Fx::default();
            let Some(s) = self.subs.get_mut(i) else {
                return;
            };
            let was = (s.core.mode, s.core.permissions);
            s.core.follow(&self.core, &mut fx);
            s.core.heed(&self.core, &mut fx);
            if was != (s.core.mode, s.core.permissions) {
                s.core.push_mode(&mut fx);
            }
            let who = s.core.session.clone();
            Box::pin(self.apply(&who, fx)).await;
        }
    }

    /// The user looks at the MCP servers, or turns some on or off. That is for every session, so it
    /// is kept in the settings, and whoever has other sessions open hears that these changed.
    async fn servers(&mut self, c: Command) {
        let mut off = None;
        if let Command::McpSwitch { name, on } = &c {
            if let Err(e) = switch_server(&self.c, name, *on) {
                self.tell(Event::error(format!(
                    "{e}, so this holds for this session only."
                )));
                let mut here = self.core.servers.off.clone();
                here.switch(name, *on);
                off = Some(here);
                // Until the file says something new.
                self.settings = self.c.stamp();
            }
            self.tell(Event::Settings);
        }
        match off {
            Some(off) => self.servers_are_off(off),
            None => self.look_at_servers().await,
        }
        self.with_core(|core, now, fx| core.command(c, now, fx))
            .await;
    }

    /// Goes by what the settings say by now of MCP servers, of credits and of the cache. Another
    /// session may have changed them, or `cheaphand mcp`, or the user in the file.
    async fn look_at_servers(&mut self) {
        if let Some(why) = self.warmth.look(&self.c.home) {
            self.tell(Event::Note { text: why });
        }
        let now = self.c.stamp();
        if now == self.settings {
            return;
        }
        // What is half written holds once it is whole.
        let Ok(c) = self.c.read_again() else {
            return;
        };
        self.settings = now;
        self.warmth.on = c.keep_warm;
        if !self.own_limit {
            self.core.opts.most_credits = c.most_credits;
        }
        self.stop_using(&c).await;
        let off = self.with_gone(c.servers_off);
        if off != self.core.servers.off {
            self.servers_are_off(off);
        }
    }

    /// Finds the pictures that a message names.
    fn know_images(&mut self, text: &str) {
        // One may have been good when an earlier message named it.
        for name in images_in(text) {
            self.core.images.remove(&name);
        }
        let known = self.images_of(text);
        self.core.images.extend(known);
    }

    fn images_of(&self, text: &str) -> Vec<(String, PathBuf)> {
        let mut known = Vec::new();
        for name in images_in(text) {
            let path = self
                .core
                .ground
                .cwd
                .join(expand_home(&name, &self.c.user_home));
            let why = if !path.exists() {
                format!("There is no picture {}", path.display())
            } else if let Err(why) = read_picture(&path, MOST_SENT) {
                format!("{} {why}", path.display())
            } else {
                known.push((name, path));
                continue;
            };
            let text = format!("{why}, so only its name was sent.");
            self.tell(Event::Note { text });
        }
        known
    }

    /// Does what the core of session `who` wants done.
    async fn apply(&mut self, who: &str, mut fx: Fx) {
        if let Some(core) = self.core_of_mut(who) {
            core.let_go(&mut fx);
        }
        let mine = who == self.core.session;
        let has = |f: fn(&Event) -> bool| fx.events.iter().any(f);
        let save = has(|e| {
            matches!(
                e,
                Event::Busy
                    | Event::Title { .. }
                    | Event::Idle { .. }
                    | Event::ModelChanged { .. }
                    | Event::Mode { .. }
                    | Event::Goal { .. }
                    | Event::Rules { .. }
            )
        });
        let past = has(|e| matches!(e, Event::Sent { .. } | Event::Ready { .. }));
        let (idle, stopped) = (
            has(|e| matches!(e, Event::Idle { .. })),
            has(|e| matches!(e, Event::Stopped)),
        );
        let begins = mine && !self.in_turn && has(|e| matches!(e, Event::Busy));
        if mine {
            self.in_turn |= has(|e| matches!(e, Event::Busy));
            if self.in_turn {
                self.used = now_ms();
                self.origin.undone = false;
            }
            self.in_turn &= !idle;
        }
        for (id, allow, feedback) in fx.permits {
            self.permits
                .answer(who, id, permission_result(allow, &feedback));
        }
        for (id, how, content) in fx.filled {
            self.forms.answer(who, id, form_result(how, content));
        }
        for (call, text, ok) in fx.results {
            let result = tool_result(&text, ok, &self.core.ground.cwd);
            self.tools.answer(who, call, result);
        }
        if mine && has(|e| matches!(e, Event::Busy)) {
            self.begin_turn();
        }
        if let Some((path, why)) = &fx.unwritten {
            if is_full(&self.c.home) {
                self.no_room();
            } else if !self.full && !self.unkept {
                self.tell(Event::Note {
                    text: format!(
                        "{} can't be written, so the model can't edit its context: {why}",
                        path.display()
                    ),
                });
            }
        }
        if begins {
            self.offer_again().await;
        }
        for c in fx.calls {
            self.call(who, c).await;
        }
        if !mine {
            self.mind_record(who, &fx.events);
        } else if has(|e| matches!(e, Event::Mode { .. } | Event::Rules { .. })) {
            let _ = self.wants.send(Want::Bounds(self.core.bounds()));
        }
        // Whoever hears of the copy opens it at once.
        if let Some(b) = fx.branched.filter(|_| mine) {
            self.branched(b);
        }
        if let Some(n) = fx.past.filter(|_| mine) {
            let events = fx.events.drain(..n).collect();
            self.tell(Event::Past { events });
        }
        for e in fx.events {
            if self.writes.on()
                && let Event::ToolEnd { .. } = &e
            {
                self.look_for_changes(who);
            }
            // A message that was only now sent says no time of its own.
            let new = matches!(e, Event::User { .. }) && !past;
            self.show(who, e);
            if new && mine {
                self.tell(Event::Sent { at: now_ms() });
            }
        }
        if mine && !fx.charges.is_empty() {
            self.core.ledger.save(&self.c.home, who);
        }
        if fx.kill && mine {
            if fx.leave {
                Box::pin(self.leave_subs(who)).await;
            }
            self.stop_all(fx.leave).await;
        } else if fx.kill && fx.leave {
            // A sub-agent that goes on with what was said to it.
            Box::pin(self.leave_subs(who)).await;
            Box::pin(self.stop_jobs_of(who)).await;
        }
        if let Some(listing) = fx.models {
            self.list_models(who, listing);
        }
        if let Some(account) = fx.account {
            self.is_account(&account);
        }
        if fx.open {
            self.open(who, fx.anew);
        }
        for mut j in fx.judge {
            let Some(client) = self.client() else { break };
            j.said = self.core.words().to_vec();
            let (provider, inbox) = (self.provider.clone(), self.inbox.clone());
            let model = if self.c.judge_model.is_empty() {
                self.core.model.clone()
            } else {
                self.c.judge_model.clone()
            };
            let model = tier_of(&model).0.to_owned();
            let (who, cwd) = (who.to_owned(), self.core.ground.cwd.clone());
            let off = self.c.theirs.servers_of_copilot(&self.c.home);
            tokio::spawn(async move {
                let id = j.id.clone();
                let (verdict, used) = judge(client, model, provider, j, &cwd, off).await;
                let _ = inbox.send(Inbox::Judged {
                    who,
                    id,
                    verdict,
                    used,
                });
            });
        }
        for id in fx.kill_tasks {
            self.kill_task(&id).await;
            if let Some(call) = self.sub_named(&id) {
                Box::pin(self.halt_sub(&call)).await;
            }
        }
        for call in fx.detach {
            self.detach(&call);
            Box::pin(self.sub_goes_on(&call)).await;
        }
        for (rule, remove) in fx.keep {
            if let Err(e) = keep_rule(&self.c, &self.kit.place.main, &rule, remove) {
                self.tell(Event::error(format!(
                    "The rule holds for this session only: {e}."
                )));
            }
        }
        if mine {
            if !fx.renamed.is_empty() {
                self.files.rename(&fx.renamed);
                self.save_turns();
            }
            if fx.repointed {
                self.files.recount(self.core.points.len());
            }
            if idle {
                self.end_turn();
            }
        }
        for spec in fx.jobs {
            // The model's own commands wait until the files are copied, but for those that change
            // none.
            if self.files.holds()
                && spec.runner == crate::core::Runner::Model
                && !self.only_looks(who, &spec)
            {
                self.held.push((who.to_owned(), spec));
            } else {
                Box::pin(self.start_job(who, spec)).await;
            }
        }
        for (call, wish) in fx.served {
            self.serve(who, call, wish);
        }
        for (call, said) in fx.progress {
            self.say_progress(call, said);
        }
        for spec in fx.agents {
            Box::pin(self.start_sub(who, spec)).await;
        }
        if idle {
            self.tools.clear(who);
            self.permits.clear(who);
            self.forms.clear(who);
            self.leave_served(who);
        }
        if mine && !fx.start_without.is_empty() {
            Box::pin(self.start_again(&fx.start_without)).await;
        }
        // A session with nothing in it isn't worth listing.
        let owed = mine.then(|| self.core.owed());
        let owes = owed.filter(|o| *o != self.owed);
        // Whoever opens it next has to know of a stop, also if it is closed before the turn ends.
        let save = save || fx.kill || owes.is_some();
        if let Some(o) = owes {
            self.owed = o;
        }
        if mine && save && !self.core.title.is_empty() {
            self.save();
        }
        self.ended |= mine && stopped;
        if mine {
            for c in fx.commands {
                Box::pin(self.command(c)).await;
            }
        }
    }

    fn save(&mut self) {
        let core = &self.core;
        let info = SessionInfo {
            goal: core.open_goal().to_owned(),
            used: self.used,
            created: self.created,
            came: core.came.clone(),
            agent: self.agent.clone(),
            origin: self.origin.clone(),
            owed: self.owed.clone(),
            unfinished: Some(core.is_unfinished()),
            ..record_of(core)
        };
        match save_session(&core.opts.home, &info) {
            Ok(()) => self.unkept = false,
            Err(e) if no_room(&e) => self.no_room(),
            // It works all the same, for now.
            Err(e) => {
                if !std::mem::replace(&mut self.unkept, true) {
                    let dir = session_dir(&self.c.home, &info.id);
                    self.tell(Event::error(format!(
                        "This session can't be kept, so it may be missing later: nothing can be written in {} ({}).",
                        dir.display(),
                        in_words(&e)
                    )));
                }
            }
        }
    }

    /// Says once that the disk is full, whatever turned it up.
    fn no_room(&mut self) {
        if !std::mem::replace(&mut self.full, true) {
            self.tell(Event::error(format!(
                "The disk with {} is full. Free some space there. Until then the conversation may not be kept, and what changes in files can't be shown or taken back.",
                self.c.home.display()
            )));
        }
    }

    /// Calls the runtime. The request is on its way before this returns, so calls keep their order.
    /// A session that rests is opened again for it.
    async fn call(&mut self, who: &str, c: Outgoing) {
        match c.method {
            // It needs no session, so that one can rest on.
            "models.list" => return self.ask_sizes(who),
            "session.send" => self.mind_models(),
            _ => {}
        }
        self.rests.asked += 1;
        if c.method == LOGIN_TO {
            return self.login_to(who, c);
        }
        if c.method == "session.account.setActive" {
            self.rests.holds();
        }
        let client = match self.client() {
            Some(client) if !self.rests.is_away(who) => client,
            _ => return self.call_later(who, c),
        };
        self.call_now(client, who, c).await;
    }

    async fn call_now(&mut self, client: Client, who: &str, c: Outgoing) {
        let lost = self.would_lose(who, &c);
        let (inbox, who) = (self.inbox.clone(), who.to_owned());
        if let Some(why) = lost {
            let _ = inbox.send(Inbox::Reply {
                who,
                ask: c.ask,
                result: Err(why),
                whole: false,
            });
            return;
        }
        let end = self.runtime.as_ref().map(Lease::end);
        let mut work = Box::pin(async move {
            let whole = c.method == "session.getMessages";
            let asked = async {
                let r = client.call(c.method, Some(c.params)).await;
                if let (Some(end), Err(e)) = (end, &r)
                    && e.is_transport_failure()
                    && end.comes().await
                {
                    return None;
                }
                Some(r.map_err(|e| plain(&e)))
            };
            let result = asked.await;
            // It is lost with the runtime, and what it was for goes on elsewhere.
            let Some(result) = result else { return };
            // What the runtime told before it answered comes by another way, and has to be known
            // first, or a message that just went in would go in again.
            if matches!(c.ask, Ask::Pending(_) | Ask::GiveUp) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            let _ = inbox.send(Inbox::Reply {
                who,
                ask: c.ask,
                result,
                whole,
            });
        });
        let done =
            std::future::poll_fn(|cx| std::task::Poll::Ready(work.as_mut().poll(cx).is_ready()))
                .await;
        if !done {
            tokio::spawn(work);
        }
    }

    /// Opens the session of `who`, or resumes it, and passes its events on from then. `anew` puts
    /// it in place of one with nothing in it.
    fn open(&mut self, who: &str, anew: bool) {
        let Some(client) = self.client() else {
            return;
        };
        let wakes = self.rests.wakes(who);
        let old = if anew {
            self.sessions.remove(who)
        } else {
            None
        };
        let Some(core) = self.core_of(who) else {
            return;
        };
        let child = core.opts.child;
        let off = core.servers.off.clone();
        let servers = if child {
            self.servers_below(who)
        } else {
            let mut servers = match core.tools.servers(&self.mcp, &off) {
                Ok(m) => served(&self.c.home, m, &self.env),
                Err(why) => {
                    let why = format!("The profile {} {why}.", core.profile_name());
                    let _ = self.inbox.send(Inbox::Opened {
                        who: who.to_owned(),
                        result: Err(CantOpen::Setup(why)),
                    });
                    return;
                }
            };
            let own = runtimes_own(&self.c.home);
            if own.is_known() && core.tools.has_all_servers() {
                servers.push(Arc::new(own));
            }
            servers
        };
        let mut mcp_off: Vec<_> = off.names.clone();
        if off.all {
            mcp_off.push(RUNTIMES_OWN.to_owned());
        }
        mcp_off.extend(self.c.theirs.servers_of_copilot(&self.c.home));
        for name in core.tools.named_servers() {
            if off.has(name) && !child && !wakes {
                self.tell(Event::Note {
                    text: format!(
                        "The profile {} names the MCP server {name}, which is off. /mcp turns it on.",
                        core.profile_name()
                    ),
                });
            }
        }
        let listed = core.profile.as_ref().and_then(|p| p.mcp_listed);
        let listed = listed.unwrap_or(self.c.mcp_listed);
        if let Some(core) = self.core_of_mut(who) {
            core.servers.begin(&servers);
            let mut on = servers.clone();
            on.retain(|s| !off.has(&s.name));
            core.tools.offer(on, listed);
        }
        let Some(core) = self.core_of(who) else {
            return;
        };
        let o = &core.opts;
        // The runtime opens nothing in a folder it can't enter. What was said is there to read all
        // the same, and nothing is sent or run before the folder can be entered.
        let mut cwd = core.ground.cwd.clone();
        if no_way_in(&cwd).is_some() {
            cwd = session_dir(&self.c.home, who);
            let _ = std::fs::create_dir_all(&cwd);
        }
        let setup = SessionSetup {
            id: who.to_owned(),
            cwd,
            profile: core.profile_name().to_owned(),
            system: core.system(),
            model: core.model.clone(),
            effort: core.effort.clone(),
            tiers: core.tiers,
            tools: core.tools.clone(),
            timeout: o.bash_timeout,
            serves: false,
            mcp_off,
            apart: None,
            hook_dirs: self.hook_dirs.clone(),
            provider: self.provider.clone(),
            vision: o.vision,
            compact: Some(compaction(&self.c)),
        };
        let opened = setup.clone();
        // The runtime writes a session down with its first message, and knows of none before. Where
        // more was said it can't go on without that.
        let resume = core.resuming() || wakes && (core.is_begun() || self.is_written(who));
        self.rests.opens(who, resume);
        if who == self.core.session {
            self.warmth.setup = Some(opened);
        }
        self.has_servers(who, &servers, &setup);
        let (inbox, wanted, who) = (self.inbox.clone(), self.wanted.clone(), who.to_owned());
        let end = self.runtime.as_ref().map(Lease::end);
        tokio::spawn(async move {
            if old.is_some() {
                let _ = client.delete_session(&who.as_str().into()).await;
            }
            drop(old);
            let opened = setup.open(&client, resume, wanted).await;
            if let (Some(end), Err(CantOpen::Lost(_))) = (end.filter(|_| wakes), &opened)
                && end.comes().await
            {
                return;
            }
            match opened {
                Ok((session, mut events)) => {
                    let _ = inbox.send(Inbox::Opened {
                        who: who.clone(),
                        result: Ok(Box::new(session)),
                    });
                    while let Ok(event) = events.recv().await {
                        if inbox
                            .send(Inbox::Event {
                                who: who.clone(),
                                event: Box::new(event),
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
                Err(why) => drop(inbox.send(Inbox::Opened {
                    who,
                    result: Err(why),
                })),
            }
        });
    }

    /// Whether this changes no file, and comes after nothing that does and still waits.
    fn only_looks(&self, who: &str, spec: &JobSpec) -> bool {
        let looks = match &spec.work {
            Work::Shell => {
                let ground = self.core_of(who).map(|c| &c.ground);
                !spec.background && ground.is_some_and(|g| g.only_looks(&spec.command))
            }
            Work::File(f) => !f.writes(),
            Work::Custom { .. } => false,
        };
        looks && !self.held.iter().any(|h| h.0 == who)
    }

    fn core_of_mut(&mut self, who: &str) -> Option<&mut Core> {
        if who == self.core.session {
            return Some(&mut self.core);
        }
        let mut subs = self.subs.iter_mut().map(|s| &mut s.core);
        subs.find(|c| c.session == who)
    }

    fn core_of(&self, who: &str) -> Option<&Core> {
        if who == self.core.session {
            Some(&self.core)
        } else {
            self.subs
                .iter()
                .find(|s| s.core.session == who)
                .map(|s| &s.core)
        }
    }

    /// Puts a new runtime in place of one that has no session open, without these variables.
    async fn start_again(&mut self, without: &[String]) {
        let gone: HashSet<_> = without.iter().collect();
        self.env.retain(|k, _| !gone.contains(k));
        self.needs.env.retain(|k, _| !gone.contains(k));
        match self.runtimes.place(&self.core.session, &self.needs).await {
            Ok(next) => {
                self.runtime = Some(next);
                self.with_core(|c, _, fx| c.start(fx)).await;
            }
            Err(e) => {
                self.tell(Event::error(e.to_string()));
                self.ended = true;
            }
        }
    }
}

/// Waits for the runtime to end by itself, if there is one.
async fn runtime_ended(r: Option<&Lease>) {
    match r {
        Some(r) => r.ended().await,
        None => std::future::pending().await,
    }
}

/// A conversation as the runtime tells it takes many times its size for a moment, in small pieces,
/// and the C library, that of Linux above all, keeps that for good unless it is asked.
fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: it only gives pages back that hold nothing, and any thread may call it.
        unsafe { malloc_trim(0) };
    }
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: as above. No zone means all of them, and no goal as much as there is.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
}

/// The same once, a moment after the first of much that ends or rests at the same time.
pub(crate) fn give_back_soon() {
    static COMES: AtomicBool = AtomicBool::new(false);
    if !COMES.swap(true, Ordering::Relaxed) {
        tokio::spawn(async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            COMES.store(false, Ordering::Relaxed);
            let _ = tokio::task::spawn_blocking(give_back).await;
        });
    }
}

/// Deletes sessions with all that was said in them, and gives those that couldn't be with the
/// reason.
pub async fn delete_sessions(
    c: &Config,
    env: &Env,
    ids: &[String],
) -> Result<Vec<(String, String)>, CantStart> {
    let program = find_runtime(c, env).ok_or_else(|| {
        CantStart("The Copilot runtime isn't installed, and it keeps the conversations.".to_owned())
    })?;
    let log = open_log(&c.home, "runtime").ok();
    let runtime = Runtime::start(&program, env, log, c.provider.is_null())
        .await
        .map_err(|e| CantStart(e.to_string()))?;
    let mut left = Vec::new();
    let mut ids = ids.to_vec();
    // What stands beside them goes with them.
    for b in sessions_beside(&c.home) {
        if ids.contains(&b.origin.from) && !ids.contains(&b.id) {
            ids.push(b.id);
        }
    }
    for id in &ids {
        let known = load_session(&c.home, id).is_some();
        let gone = if known {
            runtime.client.delete_session(&id.as_str().into()).await
        } else {
            Ok(())
        };
        // One the runtime doesn't know any more is as good as deleted.
        let missing = |e: &copilot_sdk::Error| plain(e).to_lowercase().contains("not found");
        let done = match gone {
            Err(e) if !missing(&e) => Err(plain(&e)),
            _ => forget_session(&c.home, id).map_err(|e| e.to_string()),
        };
        if let Err(why) = done {
            left.push((id.clone(), why));
        }
    }
    runtime.stop().await;
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_answer_and_its_question_meet_in_either_order() {
        let mut m = Meeting::new();
        let (back, got) = oneshot::channel();
        m.answer("s", "1".into(), "early");
        m.asked("s".into(), "1".into(), back);
        assert_eq!(got.await, Ok("early"));
        let (back, got) = oneshot::channel();
        m.asked("s".into(), "2".into(), back);
        m.answer("s", "2".into(), "late");
        assert_eq!(got.await, Ok("late"));
        let (back, got) = oneshot::channel();
        m.asked("s".into(), "3".into(), back);
        m.clear("other");
        m.clear("s");
        assert!(got.await.is_err());
    }
}
