//! The `cheaphand` program: reads the command line and picks a front end.

mod args;
mod doctor;
mod plugin;
mod print;
mod secrets;
mod server;
mod setup;
mod show;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cheaphand_core::{Config, Env, Place, list_sessions, own_env};
use clap::{CommandFactory, Parser};

use crate::args::{Cli, McpChange, PluginChange, Task, Verb, words};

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
    eprintln!("{text}");
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse_from(words(std::env::args()));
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
    let dir = cli.task.dir.clone().unwrap_or_else(|| PathBuf::from("."));
    let cwd = std::fs::canonicalize(&dir).ok().filter(|d| d.is_dir());
    let cwd = cwd.ok_or_else(|| Stop::usage(format!("There is no folder {}", dir.display())))?;
    // These have to work with settings that don't.
    match cli.verb {
        Some(Verb::Doctor) => return Ok(doctor::run(&env, &cwd).await),
        Some(Verb::Completions { shell }) => {
            let mut out = std::io::stdout();
            clap_complete::generate(shell, &mut Cli::command(), "cheaphand", &mut out);
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let mut config = Config::load(&env)?;
    if cli.task.trust {
        let root = Place::find(&config, &cwd).root().to_owned();
        config.trust(&root)?;
    }
    let h = Here { env, config, cwd };
    match cli.verb {
        None if cli.task.print.is_some() => return print::run(&h, &cli.task).await,
        None => {
            return Err(Stop::usage(
                "The terminal UI isn't part of this build yet; use -p",
            ));
        }
        Some(Verb::Serve { leave }) => server::serve(&h, leave).await?,
        Some(Verb::Stop) => server::stop(&h).await?,
        Some(Verb::Login) => return setup::login(&h).await,
        Some(Verb::Setup) => setup::install(&h).await?,
        Some(Verb::Sessions { all }) => show::sessions(&h, all),
        Some(Verb::Skills) => show::skills(&h),
        Some(Verb::Mcp { change: None }) => show::mcp(&h),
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
        Some(Verb::Plugin { change: None }) => show::plugins(&h),
        Some(Verb::Plugin {
            change: Some(PluginChange::Add { source }),
        }) => {
            plugin::add(&h, &source)?;
        }
        Some(Verb::Plugin {
            change: Some(PluginChange::Remove { name }),
        }) => {
            cheaphand_core::remove_plugin(&h.config.home, &name)?;
            say(format!("Removed {name}."));
        }
        Some(Verb::Config { key, value }) => show::config(&h, key.as_deref(), &value.join(" "))?,
        Some(Verb::Models) => return show::models(&h).await,
        Some(Verb::Prompt) => show::prompt(&h),
        Some(Verb::Doctor | Verb::Completions { .. }) => {}
    }
    Ok(ExitCode::SUCCESS)
}

/// The session that `-c` or `-r` means, or empty for a new one.
pub(crate) fn pick_session(home: &Path, cwd: &Path, t: &Task) -> Result<String, Stop> {
    let mut here = list_sessions(home)
        .into_iter()
        .filter(|s| s.cwd == cwd)
        .map(|s| s.id);
    let Some(start) = &t.resume else {
        let none = || {
            Stop::usage(format!(
                "There is no session to continue in {}",
                cwd.display()
            ))
        };
        return if t.go_on {
            here.next().ok_or_else(none)
        } else {
            Ok(String::new())
        };
    };
    let mut found = here.filter(|id| id.starts_with(start.as_str()));
    match (found.next(), found.next()) {
        (Some(id), None) => Ok(id),
        (None, _) => Err(Stop::usage(format!(
            "No session here starts with {start}; see cheaphand sessions"
        ))),
        (Some(_), Some(_)) => Err(Stop::usage(format!(
            "Several sessions here start with {start}"
        ))),
    }
}
