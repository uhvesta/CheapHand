//! Commands that only print something.

use std::process::ExitCode;

use cheaphand_core::text::{ago, count, first_line, tilde};
use cheaphand_core::{
    Kit, Start, describe_settings, is_agents_own, list_sessions, load_about, now_ms, set_setting,
    start, system_prompt,
};
use cheaphand_protocol::{Command, Event, LONG, Listing};

use crate::plugin::by_the_user;
use crate::{Here, Stop, say};

impl Here {
    pub(crate) fn kit(&self) -> Kit {
        Kit::gather(&self.config, &self.env, &self.cwd)
    }

    pub(crate) fn short(&self, path: &std::path::Path) -> String {
        tilde(
            &path.display().to_string(),
            &self.config.user_home.display().to_string(),
        )
    }
}

pub(crate) fn sessions(h: &Here, all: bool) {
    let now = now_ms();
    let mut any = false;
    for s in list_sessions(&h.config.home)
        .into_iter()
        .filter(|s| all || s.cwd == h.cwd || s.damaged.is_some())
        .filter(|s| all || !is_agents_own(&h.config.home, s))
    {
        any = true;
        let place = if all {
            format!("  {}", h.short(&s.cwd))
        } else {
            String::new()
        };
        let id: String = s.id.chars().take(8).collect();
        put!(
            "{id}  {}  {}{place}",
            ago(now.saturating_sub(s.used)),
            s.called()
        );
        if let Some(path) = &s.damaged {
            put!("          {} can't be read", h.short(path));
        }
        if let Some(w) = load_about(&h.config.home, &s.id).went {
            put!("          moved to {}", w.to);
        }
    }
    if !any {
        say(format!("There are no sessions in {} yet.", h.cwd.display()));
    }
}

fn untrusted(h: &Here, k: &Kit, what: &str) {
    if !k.place.trusted {
        say(format!(
            "{} isn't trusted, so its own {what} are left out (--trust).",
            h.short(&h.cwd)
        ));
    }
}

pub(crate) fn skills(h: &Here) {
    let k = h.kit();
    let on = k.skills.iter().map(|s| (s, ""));
    for (s, off) in on.chain(k.skills_off.iter().map(|s| (s, " (off)"))) {
        let from = match s.path.as_os_str().is_empty() {
            true => "comes with cheaphand, for you to run".to_owned(),
            false => h.short(&s.path),
        };
        put!("{}{off}: {}\n    {from}", s.name, s.description);
    }
    if k.skills.is_empty() && k.skills_off.is_empty() {
        say("There are no skills here.");
    }
    untrusted(h, &k, "skills");
}

pub(crate) fn mcp(h: &Here) {
    let k = h.kit();
    for (name, v) in &k.mcp {
        let args = v["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str());
        let command = v["command"]
            .as_str()
            .into_iter()
            .chain(args)
            .collect::<Vec<_>>()
            .join(" ");
        let off = if k.servers_off.has(name) {
            " (off)"
        } else {
            ""
        };
        put!("{name}{off}: {}", v["url"].as_str().unwrap_or(&command));
    }
    for n in &k.notes {
        say(format!("note: {n}"));
    }
    let off = &k.servers_off;
    let elsewhere: Vec<_> = { off.names.iter() }
        .filter(|n| !k.mcp.contains_key(*n))
        .cloned()
        .collect();
    if !elsewhere.is_empty() {
        let names = elsewhere.join(", ");
        say(format!("Off as well, where there is one: {names}."));
    }
    if off.all {
        say("All of them are off. cheaphand mcp on all turns them on.");
    }
    if k.mcp.is_empty() {
        say("There are no MCP servers here. Add one with cheaphand mcp add NAME COMMAND.");
    }
    untrusted(h, &k, "servers");
}

pub(crate) fn plugins(h: &Here) {
    let k = h.kit();
    let on = k.plugins.iter().map(|p| (p, ""));
    for (p, off) in on.chain(k.plugins_off.iter().map(|p| (p, " (off)"))) {
        let version = if p.version.is_empty() {
            String::new()
        } else {
            format!(" {}", p.version)
        };
        put!(
            "{}{version}{off}: {}\n    {}",
            p.name,
            p.brings(),
            h.short(&p.root)
        );
    }
    if k.plugins.is_empty() && k.plugins_off.is_empty() {
        say("There are no plugins here. Add one with cheaphand plugin add SOURCE.");
    }
    untrusted(h, &k, "plugins");
}

pub(crate) fn prompt(h: &Here, profile: &str) -> Result<(), Stop> {
    let text = system_prompt(&h.config, &h.kit(), profile).map_err(Stop::usage)?;
    put!("{text}");
    Ok(())
}

/// Lists the profiles and the user's own tools, or prints the file of one profile.
pub(crate) fn profiles(h: &Here, name: Option<&str>) -> Result<(), Stop> {
    let k = h.kit();
    if let Some(name) = name {
        let p = k.profiles.get(name).map_err(Stop::usage)?;
        put!("{}", p.source.trim_end_matches('\n'));
        return Ok(());
    }
    for p in &k.profiles.list {
        let from = p.path.as_deref().map(|f| h.short(f));
        put!("{}: {}", p.name, p.description);
        put!("    for {}", p.models.join(", "));
        put!("    {}", from.as_deref().unwrap_or("built in"));
    }
    for t in &k.profiles.tools {
        put!("tool {}: {}", t.name, first_line(&t.description, 160));
        put!("    {}", h.short(&t.path));
    }
    for b in &k.profiles.broken {
        say(format!("{b}."));
    }
    untrusted(h, &k, "profiles and tools");
    Ok(())
}

/// Shows the settings, one of them, or changes one.
pub(crate) fn config(h: &Here, key: Option<&str>, value: &str) -> Result<(), Stop> {
    let v = describe_settings(&h.config);
    let Some(key) = key else {
        for s in &v.settings {
            let value = if s.value.is_empty() {
                "(empty)"
            } else {
                &s.value
            };
            let note = if s.set { "" } else { "  (default)" };
            put!("{} = {value}{note}\n    {}", s.key, s.about);
        }
        let how = "Change a setting with cheaphand config KEY VALUE, or KEY default.";
        say(format!("The file is {}. {how}", h.short(&h.config.path())));
        return Ok(());
    };
    if !value.is_empty() {
        if matches!(key, "mcp" | "mcp_off" | "use_config") {
            by_the_user(h)?;
        }
        return set_setting(&h.config, key, value).map_err(|e| Stop::usage(e.to_string()));
    }
    let Some(s) = v.settings.iter().find(|s| s.key == key) else {
        return Err(Stop::usage(format!(
            "There is no setting {key:?}. See cheaphand config"
        )));
    };
    put!("{}", s.value);
    Ok(())
}

pub(crate) async fn models(h: &Here) -> Result<ExitCode, Stop> {
    let s = Start {
        env: h.env.clone(),
        cwd: h.cwd.clone(),
        ..Start::default()
    };
    let mut a = start(s)?;
    a.command(Command::Models {
        listing: Listing::New,
    });
    while let Some(e) = a.events.recv().await {
        match e.event {
            Event::Models { failed, .. } if !failed.is_empty() => {
                return Err(Stop {
                    code: 1,
                    why: failed,
                });
            }
            Event::Models { list, .. } => {
                for m in list {
                    let efforts = m.efforts.join(", ");
                    let efforts = if efforts.is_empty() {
                        String::new()
                    } else {
                        format!("  effort: {efforts}")
                    };
                    let long = match m.long {
                        0 => String::new(),
                        n => format!(", or {} with {}{LONG}", count(n), m.id),
                    };
                    put!("{}  {} tokens{long}{efforts}", m.id, count(m.context));
                }
                return Ok(ExitCode::SUCCESS);
            }
            Event::Error { text, .. } => return Err(Stop { code: 1, why: text }),
            Event::Note { text } => say(text),
            _ => {}
        }
    }
    Ok(ExitCode::FAILURE)
}
