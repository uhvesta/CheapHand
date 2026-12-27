//! The Copilot runtime as a child process, and sessions on it by the official SDK.

use std::fs::File;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use async_trait::async_trait;
use base64::prelude::{BASE64_STANDARD, Engine as _};
use cheaphand_protocol::Reaction;
use copilot_sdk::handler::{ElicitationHandler, PermissionHandler, PermissionResult};
use copilot_sdk::session::Session;
use copilot_sdk::subscription::{EventSubscription, RecvErrorKind};
use copilot_sdk::tool::ToolHandler;
use copilot_sdk::types::{
    CreateSessionInstructionOptions, CreateSessionOptions, ElicitationRequest, ElicitationResult,
    InfiniteSessionConfig, NamedProviderConfig, PermissionRequestData, RequestId,
    ResumeSessionOptions, SessionEventOptions, SessionHookOptions, SessionId,
    SessionInferenceOptions, SessionInteractionOptions, SessionMcpOptions,
    SessionPermissionOptions, SessionStateOptions, SessionToolOptions, SystemMessageConfig,
    ToolBinaryResult, ToolInvocation, ToolResultExpanded, ToolSearchConfig,
};
use copilot_sdk::{Client, ClientMode, Error as SdkError, ToolResult};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;
use uuid::Uuid;

use crate::config::{Config, Env};
use crate::core::{PROVIDER_NAME, tier_of};
use crate::json::Json;
use crate::picture::read_picture;
use crate::runtimes::of_terminal;
use crate::served::RUNTIMES_OWN;
use crate::serving::Given;
use crate::text::is_image;
use crate::toolset::Toolset;

/// The version of the SDK's runtime package that `cheaphand setup` installs.
pub const RUNTIME_VERSION: &str = "2.0.16";
/// How long the runtime may take to say hello, and to write its files at the end.
const HELLO: Duration = Duration::from_secs(30);
const GOODBYE: Duration = Duration::from_secs(3);
/// How old a folder has to be to be taken for one that is left over.
const SETTLED: Duration = Duration::from_secs(60);
/// How long after its last word its end may come.
const LAST_BREATH: Duration = Duration::from_secs(1);
/// Whether the runtime leaves out what a model of OpenAI's thought before a session was opened again.
/// The conversation then isn't the one that the provider has cached, and is paid for in full. Where
/// the provider won't take it any more, the runtime leaves it out by itself and asks once more.
const STRIPS: &str = "COPILOT_STRIP_REASONING_ON_RESUME";
#[derive(Debug, Error)]
pub(crate) enum RuntimeError {
    #[error("The Copilot runtime at {} can't be started: {source}. Run `cheaphand setup` again.", program.display())]
    Spawn {
        program: PathBuf,
        source: std::io::Error,
    },
    #[error(
        "The Copilot runtime doesn't answer: {0}. Run `cheaphand setup` to install the matching one."
    )]
    Hello(String),
}

/// `linux-x64` and the like: how the SDK names this machine.
pub fn platform() -> &'static str {
    match (cfg!(target_os = "macos"), cfg!(target_arch = "aarch64")) {
        (true, true) => "darwin-arm64",
        (true, false) => "darwin-x64",
        (false, true) => "linux-arm64",
        (false, false) => "linux-x64",
    }
}

pub fn installed_runtime(home: &Path) -> PathBuf {
    let p = platform();
    home.join(format!(
        "runtime/node_modules/@microsoft/copilot-sdk-{p}/prebuilds/{p}/copilot-runtime"
    ))
}

/// Where the runtime is: the setting, `$CHEAPHAND_RUNTIME`, what `cheaphand setup` installed, or the
/// `PATH`.
pub fn find_runtime(c: &Config, env: &Env) -> Option<PathBuf> {
    if !c.runtime.as_os_str().is_empty() {
        return Some(c.runtime.clone());
    }
    let named = env
        .get("CHEAPHAND_RUNTIME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let ours = || Some(installed_runtime(&c.home)).filter(|p| p.exists());
    let on_path = || {
        std::env::split_paths(env.get("PATH")?)
            .map(|d| d.join("copilot-runtime"))
            .find(|p| p.is_file())
    };
    named.or_else(ours).or_else(on_path)
}

/// The line that installs the runtime. The program that came with the desktop app isn't on the
/// `PATH`, so there it is written out.
pub(crate) fn setup_line(env: &Env, program: Option<&Path>) -> String {
    let path = env.get("PATH").map(String::as_str).unwrap_or_default();
    let there = std::env::split_paths(path).any(|d| d.join("cheaphand").is_file());
    let own = program.filter(|p| !there && p.file_name().is_some_and(|n| n == "cheaphand"));
    match own.map(|p| p.display().to_string()) {
        Some(p) if p.contains([' ', '\'']) => format!("'{}' setup", p.replace('\'', r"'\''")),
        Some(p) => format!("{p} setup"),
        None => "cheaphand setup".to_owned(),
    }
}

/// What the runtime says, and word of it when that ends: whoever reads it doesn't tell.
struct Voice {
    out: ChildStdout,
    /// Goes away with the pipe.
    open: Option<watch::Sender<()>>,
}

impl AsyncRead for Voice {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let had = buf.filled().len();
        let r = Pin::new(&mut self.out).poll_read(cx, buf);
        let over = match &r {
            Poll::Ready(Ok(())) => buf.filled().len() == had && buf.remaining() > 0,
            Poll::Ready(Err(_)) => true,
            Poll::Pending => false,
        };
        if over {
            self.open = None;
        }
        r
    }
}

pub(crate) struct Runtime {
    pub client: Client,
    child: Child,
    /// Closes with the pipe that the runtime speaks through.
    voice: watch::Receiver<()>,
    _temp: Option<Temp>,
}

/// A folder for what the runtime puts into the temporary one: it leaves an empty folder there each
/// time it starts, and never takes it away. This one goes with it. Programs that the runtime starts
/// get the user's own, see [`with_own`]. It is locked for as long as its owner lives.
struct Temp(PathBuf, #[expect(dead_code)] File);

/// What the names of those begin with.
const TEMP: &str = "cheaphand-rt-";

impl Temp {
    fn new(env: &Env) -> Option<Self> {
        let name = Uuid::new_v4().simple().to_string();
        let at = temp_of(env).join(format!("{TEMP}{}", &name[..12]));
        let mut only_mine = std::fs::DirBuilder::new();
        // It has to be a new one, and nobody else's.
        only_mine.mode(0o700).create(&at).ok()?;
        let lock = File::open(&at).ok()?;
        let _ = lock.try_lock();
        Some(Self(at, lock))
    }
}

/// Takes away those in `dir` that a server or a `cheaphand -p` left when it was killed.
pub(crate) fn sweep_temp(dir: &Path) {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for e in all.filter(|e| e.file_name().to_string_lossy().starts_with(TEMP)) {
        let old = |m: std::fs::Metadata| Some(m.modified().ok()?.elapsed().ok()? > SETTLED);
        // Between its making and its lock it is nobody's.
        if e.metadata().ok().and_then(old) == Some(true)
            && File::open(e.path()).is_ok_and(|f| f.try_lock().is_ok())
        {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The temporary folder of whoever has this environment.
fn temp_of(env: &Env) -> PathBuf {
    let named = env.get("TMPDIR").filter(|t| !t.is_empty());
    named.map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

/// An MCP server is started by the runtime, and is to find what it would without it: the temporary
/// folder, and, with `terminal`, what the runtime doesn't have of the session's.
pub(crate) fn with_own(server: &mut Value, env: &Env, terminal: bool) {
    if server.text("command").is_empty() {
        return;
    }
    let Some(s) = server.as_object_mut() else {
        return;
    };
    let own = s.entry("env").or_insert_with(|| json!({}));
    if let Some(o) = own.as_object_mut() {
        o.entry("TMPDIR")
            .or_insert_with(|| json!(temp_of(env).display().to_string()));
        // Not where it is or what ran last, which changes with it.
        let passes = |k: &&String| {
            terminal && of_terminal(k) && !["PWD", "OLDPWD", "_"].contains(&k.as_str())
        };
        for k in env.keys().filter(passes) {
            o.entry(k).or_insert_with(|| json!(env[k]));
        }
    }
}

impl Runtime {
    /// Without `signs_in` it doesn't look for a GitHub sign-in, for which it would run `gh` three
    /// times before it answers.
    pub async fn start(
        program: &Path,
        env: &Env,
        log: Option<File>,
        signs_in: bool,
    ) -> Result<Self, RuntimeError> {
        // It looks for its other half beside itself, and on macOS a program that is started by a link
        // finds itself where the link is.
        let real = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_owned());
        let temp = Temp::new(env);
        let mut child = Command::new(real)
            .args(["--headless", "--no-auto-update", "--stdio"])
            .args((!signs_in).then_some("--no-auto-login"))
            .env_clear()
            .envs(env)
            .envs(temp.as_ref().map(|t| ("TMPDIR", &t.0)))
            .envs((!env.contains_key(STRIPS)).then_some((STRIPS, "false")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log.map_or_else(Stdio::null, Stdio::from))
            // A Ctrl-C in the terminal is for the front end.
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| RuntimeError::Spawn {
                program: program.to_owned(),
                source,
            })?;
        let (Some(out), Some(input)) = (child.stdout.take(), child.stdin.take()) else {
            return Err(RuntimeError::Hello("it has no pipes".to_owned()));
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let (open, voice) = watch::channel(());
        let out = Voice {
            out,
            open: Some(open),
        };
        let client = Client::from_streams(ClientMode::Empty, out, input, cwd)
            .map_err(|e| RuntimeError::Hello(plain(&e)))?;
        let mut it = Self {
            client,
            child,
            voice,
            _temp: temp,
        };
        let client = it.client.clone();
        let hello = tokio::select! {
            biased;
            r = timeout(HELLO, client.verify_protocol_version()) => r,
            () = it.ended() => return Err(RuntimeError::Hello(it.how_it_ended())),
        };
        match hello {
            Ok(Ok(())) => Ok(it),
            // Where a pipe broke, its end says more, and comes in a moment.
            Ok(Err(e)) => Err(RuntimeError::Hello(
                match timeout(2 * LAST_BREATH, it.ended()).await {
                    Ok(()) => it.how_it_ended(),
                    Err(_) => plain(&e),
                },
            )),
            Err(_) => Err(RuntimeError::Hello(
                "nothing came for 30 seconds".to_owned(),
            )),
        }
    }

    fn how_it_ended(&mut self) -> String {
        match self.child.try_wait() {
            Ok(Some(s)) => format!("it ended at once ({s}), and logs/runtime.log says why"),
            _ => "it closed its output at once".to_owned(),
        }
    }

    /// Waits for the runtime to end by itself. A program that it left behind may hold its pipe, and
    /// one that it was started through may outlive it, so either end counts.
    pub async fn ended(&mut self) {
        tokio::select! {
            _ = self.child.wait() => return,
            // Nothing is ever sent.
            _ = self.voice.changed() => {}
        }
        // It is about to end itself, which says more.
        let _ = timeout(LAST_BREATH, self.child.wait()).await;
    }

    /// Lets it write its session files, then ends it.
    pub async fn stop(mut self) {
        let _ = timeout(GOODBYE, self.client.stop()).await;
        self.client.force_stop();
        drop(self.client);
        if timeout(GOODBYE, self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}

/// An error of the SDK as the user reads it.
pub(crate) fn plain(e: &SdkError) -> String {
    let text = e.message().map_or_else(|| e.to_string(), str::to_owned);
    text.strip_prefix("Error: ")
        .unwrap_or(&text)
        .trim_end_matches('.')
        .to_owned()
}

/// What the runtime asks of the engine. Its events say the same, in their order; these carry the
/// way back.
pub(crate) enum Wanted {
    Tool {
        call: String,
        back: oneshot::Sender<ToolResult>,
    },
    Permit {
        id: String,
        back: oneshot::Sender<PermissionResult>,
    },
    /// What an MCP server wants filled in.
    Form {
        id: String,
        back: oneshot::Sender<ElicitationResult>,
    },
}

struct Asks {
    session: String,
    to: mpsc::UnboundedSender<(String, Wanted)>,
}

#[async_trait]
impl ToolHandler for Asks {
    async fn call(&self, i: ToolInvocation) -> Result<ToolResult, SdkError> {
        let (back, answer) = oneshot::channel();
        let _ = self.to.send((
            self.session.clone(),
            Wanted::Tool {
                call: i.tool_call_id,
                back,
            },
        ));
        // The engine lets go of it when the turn is stopped.
        Ok(answer
            .await
            .unwrap_or_else(|_| tool_result("stopped", false, Path::new(""))))
    }
}

#[async_trait]
impl PermissionHandler for Asks {
    async fn handle(
        &self,
        _: SessionId,
        id: RequestId,
        _: PermissionRequestData,
    ) -> PermissionResult {
        let (back, answer) = oneshot::channel();
        let _ = self.to.send((
            self.session.clone(),
            Wanted::Permit {
                id: id.to_string(),
                back,
            },
        ));
        answer
            .await
            .unwrap_or_else(|_| PermissionResult::user_not_available())
    }
}

#[async_trait]
impl ElicitationHandler for Asks {
    async fn handle(
        &self,
        _: SessionId,
        id: RequestId,
        _: ElicitationRequest,
    ) -> ElicitationResult {
        let (back, answer) = oneshot::channel();
        let _ = self.to.send((
            self.session.clone(),
            Wanted::Form {
                id: id.to_string(),
                back,
            },
        ));
        answer
            .await
            .unwrap_or_else(|_| form_result(Reaction::Cancel, None))
    }
}

/// What an MCP server hears of what the user did with its question.
pub(crate) fn form_result(how: Reaction, content: Option<Value>) -> ElicitationResult {
    let action = match how {
        Reaction::Answer => "accept",
        Reaction::Decline => "decline",
        Reaction::Cancel => "cancel",
    };
    ElicitationResult {
        action: action.to_owned(),
        content,
    }
}

/// Most pictures of one result, and most bytes of one, that go to the model.
const MOST_PICTURES: usize = 4;
pub(crate) const MOST_PICTURE: u64 = 5 * 1_048_576;

/// What a tool answers, with the pictures that its text names in lines such as `image:shot.png`, or
/// why one of them can't be shown.
pub(crate) fn tool_result(text: &str, ok: bool, cwd: &Path) -> ToolResult {
    let (mut found, mut why) = (Vec::new(), String::new());
    let names = text.lines().filter_map(|l| {
        let name = l.trim().strip_prefix("image:")?.trim();
        // It may only look like one.
        (is_image(name) && cwd.join(name).exists()).then_some(name)
    });
    for name in names.take(MOST_PICTURES) {
        match read_picture(&cwd.join(name), MOST_PICTURE) {
            Ok((bytes, kind)) => found.push(ToolBinaryResult {
                data: BASE64_STANDARD.encode(bytes),
                mime_type: kind.to_owned(),
                r#type: "image".to_owned(),
                description: Some(name.to_owned()),
            }),
            Err(e) => why.push_str(&format!("\n[{name} isn't shown: it {e}]")),
        }
    }
    let result = ToolResultExpanded::new(
        format!("{text}{why}"),
        if ok { "success" } else { "failure" },
    )
    .with_skip_large_output_processing(true);
    ToolResult::Expanded(if found.is_empty() {
        result
    } else {
        result.with_binary_results(found)
    })
}

/// What a call of an MCP server's tool gave, as the runtime told it.
pub(crate) fn served_result(g: Given) -> ToolResult {
    let pictures = g.pictures.into_iter().take(MOST_PICTURES);
    let pictures: Vec<_> = pictures
        .filter_map(|p| serde_json::from_value(p).ok())
        .collect();
    // It has put aside what was too long.
    let result = ToolResultExpanded::new(g.text, g.how).with_skip_large_output_processing(true);
    ToolResult::Expanded(if pictures.is_empty() {
        result
    } else {
        result.with_binary_results(pictures)
    })
}

pub(crate) fn permission_result(allow: bool, feedback: &str) -> PermissionResult {
    if allow {
        PermissionResult::approve_once()
    } else {
        PermissionResult::reject(Some(feedback.to_owned()).filter(|f| !f.is_empty()))
    }
}

/// What a session is made of. The same options create a session and resume one.
#[derive(Debug, Clone, Default)]
pub(crate) struct SessionSetup {
    pub id: String,
    pub cwd: PathBuf,
    /// Its name, for what goes wrong.
    pub profile: String,
    /// The whole system prompt: it replaces the runtime's own.
    pub system: String,
    /// Empty leaves the choice to the runtime.
    pub model: String,
    pub effort: String,
    /// It is a model of Copilot's, which may have a size by itself and a longer one.
    pub tiers: bool,
    pub tools: Toolset,
    /// It is there for MCP servers, whose tools it has and no others.
    pub serves: bool,
    /// Seconds a command may take when the model doesn't say.
    pub timeout: u64,
    /// The names of servers that aren't started, one of the runtime's own among them.
    pub mcp_off: Vec<String>,
    /// The folder that stands for Copilot's own, for a session that must not know the servers there:
    /// one of the same name couldn't be told what it is.
    pub apart: Option<PathBuf>,
    pub hook_dirs: Vec<PathBuf>,
    pub provider: Option<NamedProviderConfig>,
    /// The provider's models take pictures.
    pub vision: bool,
    pub compact: Option<InfiniteSessionConfig>,
}

/// What the runtime is told of a model it doesn't know.
pub(crate) fn sees(vision: bool) -> Value {
    json!({"supports": {"vision": vision}})
}

/// A provider of the user's own, with its key.
pub(crate) fn provider_of(v: &Value, key: Option<String>) -> Option<NamedProviderConfig> {
    let base = Some(v.text("base_url")).filter(|b| !b.is_empty())?;
    let kind = Some(v.text("type"))
        .filter(|k| !k.is_empty())
        .unwrap_or("openai");
    let mut p = NamedProviderConfig::new(PROVIDER_NAME, base).with_provider_type(kind);
    if !v.text("wire_api").is_empty() {
        p = p.with_wire_api(v.text("wire_api"));
    }
    if let Some(k) = key {
        p = p.with_api_key(k);
    }
    Some(p)
}

/// When the runtime summarizes by itself: cheaphand does it before, so only when a single step
/// runs past the limit.
pub(crate) fn compaction(c: &Config) -> InfiniteSessionConfig {
    InfiniteSessionConfig::new()
        .with_enabled(c.compact)
        .with_background_compaction_threshold(0.95)
        .with_buffer_exhaustion_threshold(0.98)
}

/// A session can't be opened.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum CantOpen {
    /// The runtime says no, and may say yes to another model or effort.
    #[error("{0}")]
    Runtime(String),
    /// The runtime ended meanwhile.
    #[error("{0}")]
    Lost(String),
    /// The setup itself is wrong, and only the user can right it.
    #[error("{0}")]
    Setup(String),
}

impl CantOpen {
    #[expect(clippy::needless_pass_by_value, reason = "it is what an error becomes")]
    fn of(e: SdkError) -> Self {
        let why = plain(&e);
        if e.is_transport_failure() {
            return Self::Lost(why);
        }
        Self::Runtime(why)
    }
}

impl SessionSetup {
    /// Whether the runtime has the tools that the profile wants of it. It would leave out others
    /// without a word.
    async fn look_for_tools(&self, client: &Client) -> Result<(), CantOpen> {
        if self.tools.named().is_empty() {
            return Ok(());
        }
        let r = client.call("tools.list", Some(json!({}))).await;
        let r = r.map_err(CantOpen::of)?;
        let has = |n: &&String| r.list("tools").iter().any(|t| t.text("name") == n.as_str());
        match self.tools.named().iter().find(|n| !has(n)) {
            Some(n) => Err(CantOpen::Setup(format!(
                "The profile {} names the tool {n}, which there isn't. A tool of your own goes into tools/{n}.json beside the profiles.",
                self.profile
            ))),
            None => Ok(()),
        }
    }

    /// Opens the session. Its events come from the very first on.
    pub async fn open(
        self,
        client: &Client,
        resume: bool,
        to: mpsc::UnboundedSender<(String, Wanted)>,
    ) -> Result<(Session, EventSubscription), CantOpen> {
        self.look_for_tools(client).await?;
        let asks = Arc::new(Asks {
            session: self.id.clone(),
            to,
        });
        let tools: Vec<_> = self
            .tools
            .declared(self.timeout)
            .into_iter()
            .map(|t| t.with_handler(asks.clone()))
            .collect();
        let first = if self.serves { "mcp:*" } else { "custom:*" };
        let mut allowed = vec![first.to_owned()];
        allowed.extend(self.tools.builtins().map(|b| format!("builtin:{b}")));
        let mut inference = SessionInferenceOptions::new();
        let (model, long) = tier_of(&self.model);
        if long {
            inference = inference.with_context_tier("long_context");
        } else if self.tiers {
            // Without a word on it the runtime goes to the end of the longest, at its price.
            inference = inference.with_context_tier("default");
        }
        let model = model.to_owned();
        if !self.effort.is_empty() {
            inference = inference.with_reasoning_effort(self.effort);
        }
        let mut github = copilot_sdk::types::SessionGitHubOptions::new();
        if let Some(p) = self.provider {
            inference = inference
                .with_default_provider(PROVIDER_NAME)
                .with_providers(vec![p]);
            // The runtime can't know what such a model takes, and would leave pictures out.
            inference.capabilities = serde_json::from_value(sees(self.vision)).ok();
            github =
                github.with_capi(copilot_sdk::types::CapiSessionOptions::new().with_enabled(false));
        }
        let mut state = SessionStateOptions::new();
        if let Some(c) = self.compact {
            state = state.with_infinite_sessions(c);
        }
        let system = SystemMessageConfig::new()
            .with_mode("replace")
            .with_content(self.system);
        let tools = SessionToolOptions::new()
            .with_definitions(tools)
            .with_available_tools(allowed)
            .with_search(ToolSearchConfig::new().with_enabled(false));
        // Those of the user's are started when they are used, see `serving`.
        let mcp = SessionMcpOptions::new().with_disabled_servers(self.mcp_off);
        let interaction =
            SessionInteractionOptions::new().with_on_elicitation_request(asks.clone());
        let permissions = SessionPermissionOptions::new().with_on_request(asks);
        let hooks = SessionHookOptions::new()
            .with_directories(self.hook_dirs)
            .with_enable_host_hooks(false);
        let events = SessionEventOptions::new()
            .with_streaming(true)
            .with_include_sub_agent_streaming_events(false);
        // The two kinds of options have the same fields and no type in common.
        macro_rules! fill {
            ($o:expr) => {{
                let mut o = $o;
                o.client_name = Some("cheaphand".to_owned());
                o.system_message = Some(system);
                o.working_directory = Some(self.cwd);
                o.model = Some(model).filter(|m| !m.is_empty());
                o.inference = inference;
                o.github = github;
                o.tools = tools;
                o.mcp = mcp;
                o.config_directory = self.apart;
                o.permissions = permissions;
                o.interaction = interaction;
                o.hooks = hooks;
                o.events = events;
                o.state = state;
                o
            }};
        }
        let id = SessionId::from(self.id);
        let serves = self.serves;
        let its = json!({"sessionId": id.as_str()});
        let prepared = if resume {
            let o = fill!(ResumeSessionOptions::new(id)).with_continue_pending_work(false);
            client.prepare_resume_session(o)
        } else {
            let mut o = fill!(CreateSessionOptions::default());
            o.session_id = Some(id);
            o.instructions = CreateSessionInstructionOptions::new();
            client.prepare_session(o)
        };
        let prepared = prepared.map_err(CantOpen::of)?;
        let events = prepared.subscribe();
        let news = (!serves).then(|| prepared.subscribe());
        let session = prepared.start().await.map_err(CantOpen::of)?;
        if let Some(news) = news {
            tokio::spawn(end_strangers(client.clone(), its, news));
        }
        Ok((session, events))
    }
}

/// The runtime looks at the setup of Copilot CLI while a session is open, and starts what is added there
/// meanwhile. None of that is the user's word here, so it ends at once. `its` names the session.
async fn end_strangers(client: Client, its: Value, mut news: EventSubscription) {
    loop {
        let e = match news.recv().await {
            Ok(e) => e,
            Err(e) if matches!(e.kind(), RecvErrorKind::Lagged(_)) => continue,
            Err(_) => return,
        };
        let name = e.data.text("serverName");
        if e.event_type == "session.mcp_server_status_changed"
            && ["pending", "connected"].contains(&e.data.text("status"))
            && name != RUNTIMES_OWN
        {
            let mut off = its.clone();
            off["serverName"] = json!(name);
            let _ = client.call("session.mcp.disable", Some(off)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_of_the_desktop_app_is_written_out() {
        let dir = std::env::temp_dir().join(format!("setup-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let env = Env::from([("PATH".to_owned(), dir.display().to_string())]);
        let app = Path::new("/Applications/cheaphand.app/Contents/MacOS/cheaphand");
        let line = |app: &str| setup_line(&env, Some(Path::new(app)));
        assert_eq!(
            setup_line(&env, Some(app)),
            format!("{} setup", app.display())
        );
        assert_eq!(line("/my apps/cheaphand"), "'/my apps/cheaphand' setup");
        assert_eq!(line("/target/some-test"), "cheaphand setup");
        // Who has it on the PATH types what it is called.
        std::fs::write(dir.join("cheaphand"), "").unwrap();
        assert_eq!(setup_line(&env, Some(app)), "cheaphand setup");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
