//! `cheaphand --host` and `--connect`: the window here, and the session on another machine.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use cheaphand_client::{Client, Events, Far, Host, NoServer, Own, Place, join};
use cheaphand_core::{Config, Env, describe_settings, make_home, set_setting};
use cheaphand_protocol::{OpenSession, SessionEntry, SettingsView};
use serde_json::json;

use crate::args::Task;
use crate::server::program;
use crate::window::{first_message, need_terminal, opening_of};
use crate::{Stop, one_of, say, setup};

/// The settings of this machine, read anew each time.
struct Here(Env);

impl Own for Here {
    fn get(&self) -> Result<SettingsView, String> {
        let c = Config::load(&self.0).map_err(|e| format!("{e}."))?;
        Ok(describe_settings(&c))
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let c = Config::load(&self.0).map_err(|e| format!("{e}."))?;
        set_setting(&c, key, value).map_err(|e| format!("{e}."))
    }
}

/// The machine that the command line names, and the folder there.
fn place_of(env: &Env, t: &Task) -> Result<(Place, String), Stop> {
    let dir = t.dir.as_ref().map(|d| d.display().to_string());
    if let Some(at) = &t.connect {
        let token = env.get("CHEAPHAND_TOKEN").cloned().unwrap_or_default();
        let place = Place::by_hand(at, token.trim()).map_err(Stop::usage)?;
        return Ok((place, dir.unwrap_or_default()));
    }
    let named = t.host.as_deref().unwrap_or_default();
    let host: Host = named.parse().map_err(|e| Stop::usage(format!("{e}")))?;
    let folder = dir.unwrap_or_else(|| host.folder.clone());
    Ok((Place::Host(host), folder))
}

/// The folder to work in there, and the session to go on with, if any.
async fn session_of(
    c: &Client,
    far: &Far,
    named: &str,
    t: &Task,
) -> Result<(String, String), Stop> {
    // A list of thousands is a megabyte, and a way there and back.
    if t.resume.is_none() && !t.go_on && !named.is_empty() {
        return Ok((String::new(), far.folder(named)));
    }
    let all = c.sessions("").await?.sessions;
    if let Some(start) = t.named() {
        let id = one_of(all.iter().map(|s| s.id.as_str()), start)?;
        let cwd = all.iter().find(|s| s.id == id).map(|s| s.cwd.clone());
        return Ok((id, cwd.unwrap_or_default()));
    }
    let latest = all.first();
    let cwd = match latest {
        // Whoever comes back mostly wants to go on where they were.
        Some(s) if named.is_empty() => s.cwd.clone(),
        _ => far.folder(named),
    };
    let goes_on = |s: &&SessionEntry| s.cwd == cwd && !s.left && s.about.went.is_none();
    let last = all.iter().find(goes_on);
    match last {
        Some(s) if t.go_on => Ok((s.id.clone(), cwd)),
        None if t.go_on => Err(Stop::usage(format!(
            "There is no session to continue in {cwd} on {}",
            far.name
        ))),
        _ => Ok((String::new(), cwd)),
    }
}

/// Connects, and puts what is missing onto the other machine if the user wants that.
async fn connect(place: &Place, own: &Arc<dyn Own>) -> Result<(Client, Events), Stop> {
    let mut tries = 0;
    loop {
        let why = match join(place, Some(own.clone()), true, None).await {
            Ok(link) => return Ok(link),
            Err(why) => why,
        };
        // Each of the two may be missing, one after the other.
        tries += 1;
        let Place::Host(h) = place else {
            return Err(why.into());
        };
        if tries > 2 {
            return Err(why.into());
        }
        let name = h.name();
        match why {
            NoServer::NoProgram(_) => {
                let question = format!(
                    "cheaphand isn't on {name}, or not on the PATH there. Copy this one to ~/.local/bin of {name}? [Y/n]"
                );
                if setup::ask(&question).starts_with('n') {
                    return Err(why.into());
                }
                h.copy_program(&program()).await.map_err(Stop::usage)?;
            }
            NoServer::NoRuntime(_) => {
                let question = format!(
                    "The Copilot runtime isn't on {name} yet. Install it there from npm (about 250 MB)? [Y/n]"
                );
                if setup::ask(&question).starts_with('n') {
                    return Err(why.into());
                }
                let ran = h.there("exec cheaphand setup", true).status().await?;
                if !ran.success() {
                    return Err(Stop::usage(format!(
                        "The runtime isn't installed on {name}: ssh ended with {ran}"
                    )));
                }
            }
            _ => return Err(why.into()),
        }
    }
}

pub(crate) async fn run(env: Env, t: &Task) -> Result<ExitCode, Stop> {
    let (place, named) = place_of(&env, t)?;
    if t.print.is_some() {
        let how = match &place {
            Place::Host(h) => format!(
                ": {}",
                h.by_hand(&format!(
                    "'cd {} && cheaphand -p MESSAGE'",
                    if named.is_empty() { "FOLDER" } else { &named }
                ))
            ),
            _ => String::new(),
        };
        return Err(Stop::usage(format!(
            "One task without the window is best done there{how}"
        )));
    }
    need_terminal()?;
    let config = Config::load(&env)?;
    make_home(&config.home);
    let own: Arc<dyn Own> = Arc::new(Here(env.clone()));
    if let Place::Host(h) = &place {
        say(format!("Connecting to {h}…"));
    }
    // The first time ssh may ask for a password, so this is before the window takes the terminal.
    let link = connect(&place, &own).await?;
    let c = &link.0;
    let far = c.far().cloned();
    let far = far.ok_or_else(|| Stop::usage("That server is on this machine"))?;
    let (resume, mut cwd) = session_of(c, &far, &named, t).await?;
    if t.trust {
        c.trust(&cwd).await?;
    }
    if let Some(branch) = &t.worktree {
        let w = json!({"cwd": cwd, "name": branch});
        let w = c.call("folder.worktree", w).await?;
        cwd = w["cwd"].as_str().unwrap_or_default().to_owned();
        let how = if w["known"] == true {
            "Back in"
        } else {
            "Made"
        };
        say(format!(
            "{how} the worktree {cwd} on the branch {branch} of {}.",
            far.name
        ));
    }
    let dirs = t.dirs.iter().map(|d| Path::new(&cwd).join(d));
    let opening = OpenSession {
        dirs: dirs.map(|d| d.display().to_string()).collect(),
        ..opening_of(t)
    };
    let theme = config.raw["theme"].as_str().unwrap_or_default();
    let session = cheaphand_tui::run(cheaphand_tui::Start {
        home: config.home.clone(),
        user_home: far.made.home.clone(),
        place,
        link: Some(link),
        own: Some(own),
        log: None,
        cwd,
        opening,
        resume,
        lists: t.lists(),
        message: first_message(t),
        theme: theme.to_owned(),
        clock: cheaphand_core::clock,
        own_ground: config.raw["background"] != "terminal",
        colorblind: config.raw["colorblind"] == true,
    })
    .await?;
    if let Some(l) = session {
        let short: String = l.session.chars().take(8).collect();
        let to = match (&t.host, &t.connect) {
            (Some(_), _) => {
                let (p, _) = place_of(&env, t)?;
                match p {
                    Place::Host(h) => format!("--host {h}"),
                    _ => String::new(),
                }
            }
            (_, Some(at)) => format!("--connect {at}"),
            _ => String::new(),
        };
        say(format!(
            "To go on with this session: cheaphand {to} -r {short}"
        ));
    }
    Ok(ExitCode::SUCCESS)
}
