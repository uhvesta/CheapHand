//! `cheaphand` without a command: the terminal window.

use std::io::{IsTerminal, stdin, stdout};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

use cheaphand_client::Place;
use cheaphand_core::{find_runtime, make_home, open_log};
use cheaphand_protocol::OpenSession;

use crate::args::Task;
use crate::server::program;
use crate::{Here, Stop, pick_session, say, setup};

/// The window needs a terminal at both ends.
pub(crate) fn need_terminal() -> Result<(), Stop> {
    if stdin().is_terminal() && stdout().is_terminal() {
        return Ok(());
    }
    Err(Stop::usage(
        "The window needs a terminal; use cheaphand -p MESSAGE without one",
    ))
}

pub(crate) fn first_message(t: &Task) -> String {
    match &t.goal {
        Some(g) => format!("/goal {g}"),
        None => t.message.join(" "),
    }
}

/// What the command line asks of the session, but for what is of this machine.
pub(crate) fn opening_of(t: &Task) -> OpenSession {
    OpenSession {
        model: t.model.clone(),
        effort: t.effort.clone(),
        mode: t.agent_mode(),
        permissions: t.permission_mode(),
        allow: t.allow.clone(),
        ask: t.ask.clone(),
        deny: t.deny.clone(),
        agent: t.agent.clone(),
        profile: t.profile.clone(),
        most_turns: t.max_turns,
        most_credits: t.max_credits,
        ..OpenSession::default()
    }
}

pub(crate) async fn run(h: &Here, t: &Task) -> Result<ExitCode, Stop> {
    need_terminal()?;
    let (resume, cwd) = pick_session(h, t)?;
    if find_runtime(&h.config, &h.env).is_none() {
        say("Welcome to cheaphand. It needs the Copilot runtime, which isn't here yet.");
        let at = h.short(&h.config.home);
        let question = format!("Install it from npm into {at} (about 250 MB)? [Y/n]");
        if setup::ask(&question).starts_with('n') {
            say(
                "Then install it with cheaphand setup, or set \"runtime\" in the settings to where it is.",
            );
            return Ok(ExitCode::SUCCESS);
        }
        setup::install(h).await?;
    }
    make_home(&h.config.home);
    let dirs = t.dirs.iter().map(|d| cwd.join(d).display().to_string());
    let opening = OpenSession {
        dirs: dirs.collect(),
        env: h.env.clone().into(),
        ..opening_of(t)
    };
    let theme = h.config.raw["theme"].as_str().unwrap_or_default();
    let session = cheaphand_tui::run(cheaphand_tui::Start {
        home: h.config.home.clone(),
        user_home: h.env.get("HOME").cloned().unwrap_or_default(),
        place: Place::Here {
            home: h.config.home.clone(),
            program: program(),
        },
        link: None,
        own: None,
        log: open_log(&h.config.home, "server").ok(),
        cwd: cwd.display().to_string(),
        opening,
        resume,
        lists: t.lists(),
        message: first_message(t),
        theme: theme.to_owned(),
        clock: cheaphand_core::clock,
        own_ground: h.config.raw["background"] != "terminal",
        colorblind: h.config.raw["colorblind"] == true,
    })
    .await?;
    if let Some(l) = session {
        let short: String = l.session.chars().take(8).collect();
        if let Some(cwd) = l.for_cli {
            say(format!("To come back to cheaphand: cheaphand -r {short}"));
            let why = Command::new("copilot")
                .arg(format!("--resume={}", l.session))
                .current_dir(cwd)
                .exec();
            return Err(why.into());
        }
        let to = match l.machine.as_str() {
            "" => String::new(),
            m => format!("--host {m} "),
        };
        say(format!(
            "To go on with this session: cheaphand {to}-r {short}"
        ));
    }
    Ok(ExitCode::SUCCESS)
}
