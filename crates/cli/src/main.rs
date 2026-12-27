//! The `cheaphand` program: reads the command line and picks a front end.

/// A line on standard output.
macro_rules! put {
    ($($text:tt)*) => {
        $crate::put_out(&format!("{}\n", format_args!($($text)*)))
    };
}

mod args;
mod bridge;
mod doctor;
mod far;
mod intents;
mod plugin;
mod print;
mod secrets;
mod server;
mod setup;
mod show;
mod window;

use std::borrow::Cow;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cheaphand_core::text::plural;
use cheaphand_core::{
    Config, Env, FROM_PAST, LOOKS_FOR, Look, SENDS, ask_away, copy_foreign, delete_sessions,
    is_agents_own, list_foreign, list_sessions, load_about, now_ms, open_worktree, own_env,
    send_review, with_handed, working_for,
};
use clap::{CommandFactory, Parser};

use crate::args::{Cli, McpChange, OfIntents, SessionsChange, Task, Verb, words};

/// Why the program ends without having done its job. The text is for the user.
pub(crate) struct Stop {
    code: u8,
    why: String,
}

impl Stop {
    /// What the user asked for makes no sense.
    pub fn usage(why: impl Into<String>) -> Self {
        Self {
            code: 2,
            why: why.into(),
        }
    }
}

/// Anything that says what is wrong in words for the user.
impl<E: std::error::Error> From<E> for Stop {
    fn from(e: E) -> Self {
        Self {
            code: 1,
            why: e.to_string(),
        }
    }
}

/// What every command starts from.
pub(crate) struct Here {
    pub env: Env,
    pub config: Config,
    pub cwd: PathBuf,
}

/// Goes to standard error, so that what a command prints stays alone on standard output.
pub(crate) fn say(text: impl std::fmt::Display) {
    let _ = writeln!(
        std::io::stderr(),
        "{}",
        fit(&text.to_string(), &std::io::stderr())
    );
}

/// The text as `to` may have it: a terminal would act on what a model or a project puts in it, and
/// a file or a pipe gets it as it is.
pub(crate) fn fit<'a>(text: &'a str, to: &impl IsTerminal) -> Cow<'a, str> {
    if to.is_terminal() {
        cheaphand_tui::clean(text)
    } else {
        Cow::Borrowed(text)
    }
}

/// Whoever reads this may have seen enough and be gone, as `head` is, which is no reason to fail.
pub(crate) fn put_out(text: &str) {
    if let Err(e) = std::io::stdout().write_all(text.as_bytes())
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        say(format!("cheaphand: The output can't be written: {e}."));
        std::process::exit(1);
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    if let Some(at) = std::env::var_os(cheaphand_client::ASKS) {
        // `ssh` started this to ask something, for a window that has no terminal to give.
        let text = std::env::args_os().nth(1).unwrap_or_default();
        return match cheaphand_client::pass_on(at.as_ref(), &text.to_string_lossy()) {
            Some(answer) => {
                put!("{}", answer.0);
                ExitCode::SUCCESS
            }
            None => ExitCode::FAILURE,
        };
    }
    let cli = Cli::parse_from(words(std::env::args_os()));
    match run(cli).await {
        Ok(code) => code,
        Err(Stop { code, why }) => {
            let end = if why.ends_with(['.', '?', '\n']) {
                ""
            } else {
                "."
            };
            say(format!("cheaphand: {why}{end}"));
            ExitCode::from(code)
        }
    }
}

async fn run(cli: Cli) -> Result<ExitCode, Stop> {
    let env = own_env();
    if matches!(cli.verb, Some(Verb::Bridge)) {
        return Ok(bridge::run(&env).await);
    }
    if matches!(cli.verb, Some(Verb::Names)) {
        // It has nothing else to do than to read code.
        tokio::task::block_in_place(cheaphand_names::serve)?;
        return Ok(ExitCode::SUCCESS);
    }
    if cli.task.host.is_some() || cli.task.connect.is_some() {
        return far::run(env, &cli.task).await;
    }
    let dir = cli.task.dir.clone().unwrap_or_else(|| PathBuf::from("."));
    let cwd = std::fs::canonicalize(&dir).ok().filter(|d| d.is_dir());
    let cwd = cwd.ok_or_else(|| Stop::usage(format!("There is no folder {}", dir.display())))?;
    // These have to work with settings that don't.
    match cli.verb {
        Some(Verb::Doctor) => return Ok(doctor::run(&env, &cwd).await),
        Some(Verb::Intents {
            change: Some(OfIntents::Lay { .. }),
            ..
        }) => {
            let to = env.get(SENDS).ok_or_else(|| {
                Stop::usage(
                    "This is for the agent of a session. Start /lay-out in one to lay out a goal as sessions with intents",
                )
            })?;
            let text = std::io::read_to_string(std::io::stdin())?;
            put!("{}", intents::lay(to.as_ref(), &text).await?);
            return Ok(ExitCode::SUCCESS);
        }
        Some(Verb::Review { title, body, base }) => {
            put!("{}", review(&env, &cwd, &title, body, &base)?);
            return Ok(ExitCode::SUCCESS);
        }
        // These run for an agent without a question, so they can't be more than a look.
        Some(Verb::Sessions {
            change: Some(SessionsChange::Find { .. } | SessionsChange::Read { .. }),
            ..
        }) if cli.task.trust => {
            return Err(Stop::usage("--trust doesn't go with this"));
        }
        Some(Verb::Completions { shell }) => {
            let mut out = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "cheaphand", &mut out);
            put!("{}", String::from_utf8_lossy(&out).trim_end());
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let mut config = Config::load(&env)?;
    if cli.task.trust {
        config.trust_project(&cwd)?;
    }
    let mut h = Here { env, config, cwd };
    if cli.verb.is_none()
        && let Some(branch) = &cli.task.worktree
    {
        let w = open_worktree(&h.cwd, branch)?;
        let how = if w.known { "Back in" } else { "Made" };
        let at = h.short(&w.at);
        say(format!("{how} the worktree {at} on the branch {branch}."));
        say(format!(
            "Once it is no longer needed: git worktree remove {at}"
        ));
        h.cwd = w.at;
    }
    match cli.verb {
        None if cli.task.print.is_some() => return print::run(&h, &cli.task).await,
        None => return window::run(&h, &cli.task).await,
        Some(Verb::Serve { leave, port }) => server::serve(&h, leave, port).await?,
        Some(Verb::Stop) => server::stop(&h).await?,
        Some(Verb::Login) => return setup::login(&h).await,
        Some(Verb::Setup) => setup::install(&h).await?,
        Some(Verb::Sessions { change: None, all }) => show::sessions(&h, all),
        Some(Verb::Sessions {
            change: Some(SessionsChange::Remove { id, older }),
            ..
        }) => remove_sessions(&h, &id, older).await?,
        Some(Verb::Sessions {
            change: Some(SessionsChange::Archive { session }),
            ..
        }) => archive_sessions(&h, &session)?,
        Some(Verb::Sessions {
            change: Some(SessionsChange::Find { what, most }),
            ..
        }) => look(&h, most, |l| l.find(&what.join(" ")))?,
        Some(Verb::Sessions {
            change:
                Some(SessionsChange::Read {
                    session,
                    words,
                    all,
                    most,
                }),
            ..
        }) => look(&h, most, |l| l.read(&session, &words.join(" "), all))?,
        Some(Verb::Mcp {
            change: Some(McpChange::Import),
        }) => plugin::import_servers(&h)?,
        Some(Verb::Mcp {
            change: None | Some(McpChange::List),
        }) => show::mcp(&h),
        Some(Verb::Mcp {
            change:
                Some(McpChange::Add {
                    name,
                    env,
                    header,
                    command,
                }),
        }) => {
            plugin::add_server(&h, &name, &env, &header, &command)?;
        }
        Some(Verb::Mcp {
            change: Some(McpChange::Remove { name }),
        }) => {
            plugin::remove_server(&h, &name)?;
        }
        Some(Verb::Mcp {
            change: Some(McpChange::On { name }),
        }) => {
            plugin::turn_server(&h, &name, true)?;
        }
        Some(Verb::Mcp {
            change: Some(McpChange::Off { name }),
        }) => {
            plugin::turn_server(&h, &name, false)?;
        }
        Some(Verb::Skills { change }) => plugin::change(&h, change, true)?,
        Some(Verb::Plugin { change }) => plugin::change(&h, change, false)?,
        Some(Verb::UseConfig { name, how, yes }) => {
            plugin::use_config(&h, name.as_deref(), how.as_deref().unwrap_or_default(), yes)?;
        }
        Some(Verb::Config { key, value }) => show::config(&h, key.as_deref(), &value.join(" "))?,
        Some(Verb::Intents { json, .. }) => intents::print(&h, json).await?,
        Some(Verb::Models) => return show::models(&h).await,
        Some(Verb::Prompt { profile }) => show::prompt(&h, &profile)?,
        Some(Verb::Profiles { name }) => show::profiles(&h, name.as_deref())?,
        Some(
            Verb::Doctor
            | Verb::Bridge
            | Verb::Names
            | Verb::Completions { .. }
            | Verb::Review { .. },
        ) => {}
    }
    Ok(ExitCode::SUCCESS)
}

/// Leaves the change here for the user of the session whose agent runs this.
fn review(
    env: &Env,
    cwd: &Path,
    title: &str,
    body: Option<String>,
    base: &str,
) -> Result<String, Stop> {
    let to = env.get(SENDS).ok_or_else(|| {
        Stop::usage("This is for the agent of a session. Start /send-review in one to have its change sent to you")
    })?;
    let body = match body {
        Some(b) if b == "-" => Some(std::io::read_to_string(std::io::stdin())?),
        b => b,
    };
    send_review(to.as_ref(), cwd, title, body, base).map_err(Stop::usage)
}

/// The session that `-c` or `-r` means, or empty for a new one. `-r` finds those of other folders
/// too, and goes on there.
pub(crate) fn pick_session(h: &Here, t: &Task) -> Result<(String, PathBuf), Stop> {
    let all = list_sessions(&h.config.home);
    if let Some(start) = t.named() {
        let known = all.iter().map(|s| s.id.as_str());
        if known.clone().all(|id| !id.starts_with(start)) {
            // Copilot CLI may have it, and then this goes on in a copy.
            let theirs = list_foreign(&h.env, &h.config.home, &all);
            let of = theirs.iter().filter(|f| f.id.starts_with(start));
            if of.clone().count() > 0 {
                let id = one_of(of.map(|f| f.id.as_str()), start)?;
                let copy = copy_foreign(&h.env, &h.config.home, &id)?;
                let cwd = theirs.into_iter().find(|f| f.id == id).map(|f| f.cwd);
                return Ok((copy, cwd.unwrap_or_else(|| h.cwd.clone())));
            }
        }
        let id = one_of(known, start)?;
        let cwd = all.iter().find(|s| s.id == id).map(|s| s.cwd.clone());
        // Nobody knows where one with a damaged record was.
        let cwd = cwd.filter(|c| !c.as_os_str().is_empty());
        return Ok((id, cwd.unwrap_or_else(|| h.cwd.clone())));
    }
    let damaged = all.iter().find(|s| s.damaged.is_some());
    let damaged = damaged.map(|s| s.id.clone());
    // One that was moved to another machine goes on there.
    let is_here = |id: &str| load_about(&h.config.home, id).went.is_none();
    let latest = all.into_iter().find(|s| {
        s.cwd == h.cwd && !is_agents_own(&h.config.home, s) && (!t.go_on || is_here(&s.id))
    });
    match latest {
        Some(s) if t.go_on => Ok((s.id, h.cwd.clone())),
        None if t.go_on => Err(Stop::usage(format!(
            "There is no session to continue in {}{}",
            h.cwd.display(),
            damaged.map_or(String::new(), |id| format!(
                ". The record of one session can't be read, and it may be this folder's: cheaphand -r {id} opens it"
            ))
        ))),
        _ => Ok((String::new(), h.cwd.clone())),
    }
}

/// The one id that begins with `start`.
fn one_of<'a>(ids: impl Iterator<Item = &'a str>, start: &str) -> Result<String, Stop> {
    let mut found = ids.filter(|id| id.starts_with(start));
    match (found.next(), found.next()) {
        (Some(id), None) => Ok(id.to_owned()),
        (None, _) => Err(Stop::usage(format!(
            "No session starts with {start}; see cheaphand sessions --all"
        ))),
        (Some(_), Some(_)) => Err(Stop::usage(format!("Several sessions start with {start}"))),
    }
}

/// Prints what a look into other sessions finds. An agent isn't shown its own, and is told whose
/// words these are.
fn look(
    h: &Here,
    most: Option<usize>,
    how: impl FnOnce(Look<'_>) -> Result<String, String>,
) -> Result<(), Stop> {
    let home = &h.config.home;
    let by = h.env.get(LOOKS_FOR);
    let found = how(Look {
        env: &h.env,
        home,
        own: &by.map(|id| working_for(home, id)).unwrap_or_default(),
        most,
    });
    let found = found.map_err(Stop::usage)?;
    match by {
        Some(_) => put!("{FROM_PAST} {found}"),
        None => put!("{found}"),
    }
    Ok(())
}

/// Has sessions put away for the agent whose command this is.
fn archive_sessions(h: &Here, which: &[String]) -> Result<(), Stop> {
    let to = h.env.get(SENDS).ok_or_else(|| {
        Stop::usage("This is for the agent of a session. You put one away with /archive")
    })?;
    for s in which {
        say(ask_away(&h.config.home, to.as_ref(), s).map_err(Stop::usage)?);
    }
    Ok(())
}

async fn remove_sessions(h: &Here, starts: &[String], older: Option<u64>) -> Result<(), Stop> {
    let all = list_sessions(&h.config.home);
    let ids: Vec<String> = match older {
        Some(days) => {
            let since = now_ms().saturating_sub(days.saturating_mul(86_400_000));
            let old = all.iter().filter(|s| s.used < since);
            old.map(|s| s.id.clone()).collect()
        }
        None => starts
            .iter()
            .map(|start| one_of(all.iter().map(|s| s.id.as_str()), start))
            .collect::<Result<_, _>>()?,
    };
    if ids.is_empty() {
        say("There are no such sessions.");
        return Ok(());
    }
    let ids = with_handed(&h.config.home, ids);
    let open = server::open_sessions(h).await;
    let (busy, ids): (Vec<_>, Vec<_>) = ids.into_iter().partition(|id| open.contains(id));
    for id in &busy {
        say(format!("{id} is open, so it stays."));
    }
    let left = delete_sessions(&h.config, &h.env, &ids).await?;
    for (id, why) in &left {
        say(format!("{id} can't be deleted: {why}."));
    }
    let gone = ids.len() - left.len();
    say(format!("Deleted {}.", plural(gone, "session")));
    Ok(())
}
