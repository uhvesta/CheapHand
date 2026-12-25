//! `cheaphand` without a command: the terminal window.

use std::io::{IsTerminal, stdin, stdout};
use std::process::ExitCode;

use cheaphand_core::{find_runtime, make_home, open_log};
use cheaphand_protocol::OpenSession;

use crate::args::Task;
use crate::server::program;
use crate::{Here, Stop, pick_session, say, setup};

pub(crate) async fn run(h: &Here, t: &Task) -> Result<ExitCode, Stop> {
    if !stdin().is_terminal() || !stdout().is_terminal() {
        return Err(Stop::usage(
            "The window needs a terminal; use cheaphand -p MESSAGE without one",
        ));
    }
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
    let message = match &t.goal {
        Some(g) => format!("/goal {g}"),
        None => t.message.join(" "),
    };
    let dirs = t.dirs.iter().map(|d| cwd.join(d).display().to_string());
    let opening = OpenSession {
        model: t.model.clone(),
        effort: t.effort.clone(),
        mode: t.agent_mode(),
        permissions: t.permission_mode(),
        allow: t.allow.clone(),
        ask: t.ask.clone(),
        deny: t.deny.clone(),
        dirs: dirs.collect(),
        agent: t.agent.clone(),
        profile: t.profile.clone(),
        most_turns: t.max_turns,
        most_credits: t.max_credits,
        env: h.env.clone(),
        ..OpenSession::default()
    };
    let session = cheaphand_tui::run(cheaphand_tui::Start {
        home: h.config.home.clone(),
        user_home: h.env.get("HOME").cloned().unwrap_or_default(),
        program: program(),
        log: open_log(&h.config.home, "server").ok(),
        cwd: cwd.display().to_string(),
        opening,
        resume,
        message,
        theme: h.config.raw["theme"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        colorblind: h.config.raw["colorblind"] == true,
    })
    .await?;
    if let Some(id) = session {
        let short: String = id.chars().take(8).collect();
        say(format!("To go on with this session: cheaphand -r {short}"));
    }
    Ok(ExitCode::SUCCESS)
}
