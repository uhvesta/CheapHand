//! What the server does with plugins and skills. What changes holds for the sessions opened from
//! then on; an open one keeps what it began with.

use std::path::Path;

use cheaphand_core::{
    Config, InstallError, Kit, Plugin, Skill, SkillFrom, Tool, add_plugin, drop_use, is_own_plugin,
    look_at_uses, plugin_source, remove_plugin, switch_plugin, switch_skill, take_use,
    updatable_plugins, update_plugin,
};
use cheaphand_protocol::{
    PluginAdded, PluginEntry, PluginList, PluginOffer, PluginsUpdated, RpcError, SkillEntry,
    SkillList, UseList,
};

pub(crate) fn entry(home: &Path, p: &Plugin, on: bool) -> PluginEntry {
    let own = is_own_plugin(home, &p.root);
    PluginEntry {
        name: p.name.clone(),
        description: p.description.clone(),
        version: p.version.clone(),
        root: p.root.display().to_string(),
        project: p.project,
        brings: p.brings(),
        on,
        own,
        source: if own {
            plugin_source(&p.root)
        } else {
            String::new()
        },
        skills: p.skills.iter().map(|s| s.name.clone()).collect(),
        agents: p.agents.iter().map(|a| a.name.clone()).collect(),
        commands: p.prompts.iter().map(|c| c.name.clone()).collect(),
        profiles: p.ways.drafts.iter().map(|w| w.name.clone()).collect(),
        tools: p.ways.tools.iter().map(|t| t.name.clone()).collect(),
        mcp_servers: p.mcp.keys().cloned().collect(),
        hooks: p.hooks.len(),
        theirs: p.theirs.to_owned(),
        unused: p.unused.iter().map(|u| (*u).to_owned()).collect(),
    }
}

/// `home` is cheaphand's folder.
pub(crate) fn plugins(home: &Path, k: &Kit) -> PluginList {
    let on = k.plugins.iter().map(|p| entry(home, p, true));
    let off = k.plugins_off.iter().map(|p| entry(home, p, false));
    let mut plugins: Vec<_> = on.chain(off).collect();
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    PluginList { plugins }
}

/// The programs whose setup can be used here, with what would come along.
pub(crate) fn uses(c: &Config) -> UseList {
    UseList {
        programs: look_at_uses(c),
    }
}

/// `shown` is what the user saw of it, so that nothing else is turned on.
pub(crate) fn switch_use(
    c: &Config,
    name: &str,
    on: bool,
    shown: Option<&str>,
) -> Result<(), RpcError> {
    let tool = Tool::of(name)
        .ok_or_else(|| RpcError::bad(format!("cheaphand can't use the setup of {name:?}.")))?;
    let done = match (on, shown) {
        (true, None) => {
            return Err(RpcError::bad(
                "use.set: \"seen\" has to be what use.list gave of it.",
            ));
        }
        (true, _) => take_use(c, tool, shown),
        _ => drop_use(c, tool),
    };
    done.map_err(|e| RpcError::failed(format!("{e}.")))
}

pub(crate) fn skills(k: &Kit) -> SkillList {
    let one = |s: &Skill, on: bool| {
        let (from, plugin) = match &s.from {
            SkillFrom::User => ("user", ""),
            SkillFrom::Project => ("project", ""),
            SkillFrom::Own => ("cheaphand", ""),
            SkillFrom::Plugin(name) => ("plugin", name.as_str()),
            SkillFrom::Theirs(whose) => (*whose, ""),
        };
        SkillEntry {
            name: s.name.clone(),
            description: s.description.clone(),
            path: s.path.display().to_string(),
            on,
            told: s.told,
            named: s.named,
            from: from.to_owned(),
            plugin: plugin.to_owned(),
        }
    };
    let on = k.skills.iter().map(|s| one(s, true));
    let mut skills: Vec<_> = on
        .chain(k.skills_off.iter().map(|s| one(s, false)))
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    SkillList { skills }
}

fn failed(e: &InstallError) -> RpcError {
    RpcError::failed(format!("{e}."))
}

fn needed<'a>(what: &str, value: &'a str) -> Result<&'a str, RpcError> {
    match value.trim() {
        "" => Err(RpcError::bad(format!("\"{what}\" is missing."))),
        v => Ok(v),
    }
}

/// `source` with the full path of a folder that it names as someone in `cwd` would.
pub(crate) fn placed(source: &str, user_home: &str, cwd: &str) -> String {
    let (name, at) = match source.split_once('@') {
        Some((n, at)) if !n.contains(['/', ':']) && n != "git" => (format!("{n}@"), at),
        _ => (String::new(), source),
    };
    let full = match at.strip_prefix("~/") {
        Some(rest) => Path::new(user_home).join(rest),
        None => Path::new(cwd).join(at),
    };
    // Without a folder to go by, only a full path names one.
    if full.is_absolute() && full.is_dir() {
        format!("{name}{}", full.display())
    } else {
        source.to_owned()
    }
}

pub(crate) fn add(home: &Path, source: &str) -> Result<PluginAdded, RpcError> {
    match add_plugin(home, needed("source", source)?) {
        Ok(a) => {
            let p = Plugin {
                root: a.at.clone(),
                ..a.plugin.clone()
            };
            Ok(PluginAdded {
                plugin: Some(entry(home, &p, true)),
                notes: a.notes(),
                ..PluginAdded::default()
            })
        }
        Err(InstallError::Market { offers, .. }) => Ok(PluginAdded {
            offers: offers
                .into_iter()
                .map(|o| PluginOffer {
                    name: o.name,
                    description: o.description,
                })
                .collect(),
            ..PluginAdded::default()
        }),
        Err(e) => Err(failed(&e)),
    }
}

pub(crate) fn update(home: &Path, name: &str) -> Result<PluginsUpdated, RpcError> {
    if !name.is_empty() {
        let mut out = PluginsUpdated::default();
        match update_plugin(home, name).map_err(|e| failed(&e))? {
            Some(_) => out.updated.push(name.to_owned()),
            None => out.same.push(name.to_owned()),
        }
        return Ok(out);
    }
    let mut out = PluginsUpdated::default();
    for n in updatable_plugins(home) {
        match update_plugin(home, &n) {
            Ok(Some(_)) => out.updated.push(n),
            Ok(None) => out.same.push(n),
            Err(e) => drop(out.failed.insert(n, format!("{e}."))),
        }
    }
    Ok(out)
}

pub(crate) fn remove(c: &Config, name: &str) -> Result<(), RpcError> {
    remove_plugin(&c.home, needed("name", name)?).map_err(|e| failed(&e))?;
    // Another of that name, some day, begins switched on.
    if c.plugins_off.iter().any(|n| n == name) {
        switch(c, false, name, true)?;
    }
    Ok(())
}

pub(crate) fn switch(c: &Config, skill: bool, name: &str, on: bool) -> Result<(), RpcError> {
    let name = needed("name", name)?;
    if skill {
        switch_skill(c, name, on)
    } else {
        switch_plugin(c, name, on)
    }
    .map_err(|e| RpcError::failed(format!("{e}.")))
}
