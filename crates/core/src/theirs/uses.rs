//! `/use-config`: what of another program's setup is used in a session, and what the user is shown
//! before they turn it on.

use std::collections::HashSet;
use std::path::Path;

use cheaphand_protocol::{UseEntry, UseKind, UsePart, Verdict};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::cover::covered;
use super::rules::{Left, Missing, Named, Source, Taken, named};
use super::setup::{
    Around, For, Hook, Setup, is_for, plugin_sum, rule_sum, short, shown, unguarded,
};
use super::{Tool, json_of, seen};
use crate::config::{Config, ConfigError};
use crate::json::Json;
use crate::mcp::PROJECT_FILES;
use crate::place::Place;
use crate::plugins::Plugin;
use crate::text::{cut, plain_rule, plural};

#[derive(Debug, Error)]
pub enum UseError {
    #[error("There is no {0} on this machine that was set up")]
    Missing(&'static str),
    #[error("{0} was changed meanwhile, so nothing was turned on. Look at it once more")]
    Changed(&'static str),
    #[error(transparent)]
    File(#[from] ConfigError),
}

/// What a session has of one program: the user's own, as far as they have said yes to it, and what
/// the project brings for it.
#[derive(Debug, Clone)]
pub(crate) struct Used {
    pub tool: Tool,
    pub user: Setup,
    pub project: Setup,
    /// What waits for a yes, in a few words.
    waits: Vec<String>,
}

impl Used {
    /// Its rules, those that hold back first. Those that let run what something holds back there that
    /// is missing here aren't among them. `is_its` says whether a server is one of this program's.
    pub fn rules(&self, is_its: impl Fn(&Source) -> bool) -> Vec<&Taken> {
        let missing = self.missing();
        let fits = |r: &&Taken| {
            let own = r.of.as_ref().is_none_or(&is_its);
            own && (r.verdict != Verdict::Allow || missing.holds(r).is_none())
        };
        let mut out: Vec<_> = { self.user.rules.iter() }
            .chain(&self.project.rules)
            .filter(fits)
            .collect();
        out.sort_by_key(|r| r.verdict == Verdict::Allow);
        out
    }

    /// What holds something back there and is missing here.
    pub fn missing(&self) -> Missing {
        let mut all = self.user.missing.clone();
        all.add(self.project.missing.clone());
        all
    }

    /// This plugin of the user's there has no part in the session.
    pub fn lacks(&mut self, p: &Plugin) {
        let why = format!(
            "the plugin {}, which looks at calls there, isn't used here",
            p.name
        );
        self.user.lacks(self.tool, p, &why);
    }

    pub fn hooks(&self) -> impl Iterator<Item = &Hook> {
        self.user.hooks.iter().chain(&self.project.hooks)
    }

    /// What the user should know: what is new there, and isn't used yet.
    pub fn told(&self) -> Option<String> {
        let (last, rest) = self.waits.split_last()?;
        let all = if rest.is_empty() {
            last.clone()
        } else {
            format!("{} and {last}", rest.join(", "))
        };
        Some(format!(
            "{} has something that you haven't said yes to here: {all}. It isn't used before you do: /use-config {}",
            self.tool.title(),
            self.tool.name()
        ))
    }
}

/// What a session in `place` has of the programs that are in use. `powers` says that the project is
/// trusted as it is.
///
/// `own` are the plugins that cheaphand has itself.
pub(crate) fn borrow(c: &Config, place: &Place, powers: bool, own: &[Plugin]) -> Vec<Used> {
    let mut at: Vec<&Path> = { place.cwd.ancestors() }
        .take_while(|d| d.starts_with(place.root()))
        .collect();
    at.push(&place.main);
    let mut others = others(c, Some((place, powers)));
    for p in own {
        others.extend(p.mcp.keys().map(|s| named(Tool::Claude, &p.name, s)));
    }
    // What the user turned off in the settings themselves is off, and the yes to it with it.
    for tool in Tool::ALL.into_iter().filter(|t| !c.uses.contains(t)) {
        seen::forget(c, tool);
    }
    let one = |tool: &Tool| {
        let tool = *tool;
        let others = others.as_slice();
        let session = For {
            at: &at,
            powers,
            others,
            sandbox: c.sandbox,
        };
        let mut user = Setup::read(tool, &c.theirs, &c.home, session);
        user.servers.retain(|s| is_for(s.only.as_ref(), &at));
        user.rules.retain(|r| is_for(r.only.as_ref(), &at));
        let around = Around {
            place,
            powers,
            others,
        };
        let project = Setup::of_project(tool, around, &user);
        let waits = user.keep(tool, &seen::seen(&c.home, tool));
        Used {
            tool,
            user,
            project,
            waits,
        }
    };
    c.uses.iter().map(one).collect()
}

/// The servers that sessions in `place` have besides, as Claude Code would tell them.
fn others(c: &Config, place: Option<(&Place, bool)>) -> Vec<Named> {
    let mut names: Vec<String> = { c.mcp.as_object().into_iter().flatten() }
        .map(|(n, _)| n.clone())
        .collect();
    if let Some((place, powers)) = place {
        for (file, key) in PROJECT_FILES {
            let v = json_of(place.root(), file, powers).unwrap_or_default();
            names.extend(v.members(key).map(|(n, _)| n.clone()));
        }
    }
    { names.iter() }
        .map(|n| named(Tool::Claude, "", n))
        .collect()
}

impl Setup {
    /// Leaves out what isn't in `seen`, and tells what that is.
    fn keep(&mut self, tool: Tool, seen: &HashSet<String>) -> Vec<String> {
        let mut waits = Vec::new();
        let env = self.env.clone();
        self.servers.retain(|s| {
            let known = seen.contains(&s.sum(tool, &env));
            if !known {
                waits.push(format!(
                    "the server {} ({})",
                    s.name,
                    cut(&runs(&shown(&s.def, &env)), 80)
                ));
            }
            known
        });
        let why = "a hook that looks at calls there waits for your yes here";
        let mut missing = Missing::default();
        self.hooks.retain(|h| {
            let known = seen.contains(&h.sum(tool));
            if !known {
                waits.push(format!("a hook ({})", cut(&runs(&h.run), 80)));
                missing.add(unguarded(&h.event, &h.matcher, why));
            }
            known
        });
        for p in &mut self.plugins {
            if plugin_sum(tool, p, &env).is_none_or(|s| seen.contains(&s)) {
                continue;
            }
            waits.push(format!("the plugin {}", p.name));
            if p.hooks.iter().any(guards) {
                missing.add(Missing::all(why));
            }
            // Its words are used in any case.
            p.hooks.clear();
            p.mcp.clear();
            p.ways = Default::default();
            p.bin = false;
        }
        // One that something else holds back isn't used in any case, and isn't agreed to either.
        let held = std::mem::take(&mut self.missing);
        let mut new = 0;
        self.rules.retain(|r| {
            let known = r.verdict != Verdict::Allow || seen.contains(&rule_sum(tool, r));
            new += usize::from(!known && held.holds(r).is_none());
            known
        });
        self.missing = held;
        match new {
            0 => {}
            n => waits.push(format!("{} on what runs without asking", plural(n, "rule"))),
        }
        self.missing.add(missing);
        waits
    }

    /// The sums of all that needs a yes.
    fn sums(&self, tool: Tool) -> Vec<String> {
        // What the user is shown as left out isn't agreed to.
        let used = |r: &&Taken| r.verdict == Verdict::Allow && self.missing.holds(r).is_none();
        let allows = self.rules.iter().filter(used);
        { self.servers.iter().map(|s| s.sum(tool, &self.env)) }
            .chain(self.hooks.iter().map(|h| h.sum(tool)))
            .chain(
                self.plugins
                    .iter()
                    .filter_map(|p| plugin_sum(tool, p, &self.env)),
            )
            .chain(allows.map(|r| rule_sum(tool, r)))
            .collect()
    }
}

/// Whether a file of hooks has one that can keep a call from running.
fn guards(file: &Value) -> bool {
    file.members("hooks")
        .any(|(e, _)| unguarded(e, "", "") != Missing::default())
}

fn all_of(sums: &[String]) -> String {
    let mut sums = sums.to_vec();
    sums.sort_unstable();
    let sum = Sha256::digest(sums.join("\n"));
    sum[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// The three, each with what is set up in it for all projects and for single ones.
pub fn look_at_uses(c: &Config) -> Vec<UseEntry> {
    // The first of a name wins, and those that are on come in the order in which they are asked.
    let mut taken: HashSet<String> = { c.mcp.as_object().into_iter().flatten() }
        .map(|(n, _)| n.clone())
        .collect();
    let mut all: Vec<_> = { c.uses.iter() }
        .map(|t| entry(c, *t, &mut taken))
        .collect();
    let rest = Tool::ALL.into_iter().filter(|t| !c.uses.contains(t));
    all.extend(rest.map(|t| entry(c, t, &mut taken.clone())));
    all.sort_by_key(|e| Tool::ALL.iter().position(|t| t.name() == e.name));
    all
}

fn entry(c: &Config, tool: Tool, taken: &mut HashSet<String>) -> UseEntry {
    let on = c.uses.contains(&tool);
    let Some(at) = c.theirs.found(tool) else {
        return UseEntry {
            name: tool.name().to_owned(),
            title: tool.title().to_owned(),
            on,
            ..UseEntry::default()
        };
    };
    let others = others(c, None);
    let any = For {
        others: &others,
        sandbox: c.sandbox,
        ..For::default()
    };
    let mut s = Setup::read(tool, &c.theirs, &c.home, any);
    s.leave_off(c, tool);
    let sums = s.sums(tool);
    let seen = if on {
        seen::seen(&c.home, tool)
    } else {
        HashSet::new()
    };
    let parts = s.parts(c, tool, &seen, taken);
    UseEntry {
        name: tool.name().to_owned(),
        title: tool.title().to_owned(),
        at: short(&at, &c.user_home),
        on,
        waits: parts.iter().filter(|p| p.new).count(),
        parts,
        seen: all_of(&sums),
    }
}

impl Setup {
    /// Plugins that the user turned off here aren't used, and what they look at is looked at by nobody.
    fn leave_off(&mut self, c: &Config, tool: Tool) {
        let all = std::mem::take(&mut self.plugins);
        let (off, on): (Vec<_>, _) =
            { all.into_iter() }.partition(|p| c.plugins_off.contains(&p.name));
        self.plugins = on;
        for p in off {
            let why = format!(
                "the plugin {}, which looks at calls there, is off here",
                p.name
            );
            self.left.push(Left::new(
                format!("plugin {}", p.name),
                "it is off in /plugins",
            ));
            self.lacks(tool, &p, &why);
        }
    }

    fn parts(
        &self,
        c: &Config,
        tool: Tool,
        seen: &HashSet<String>,
        taken: &mut HashSet<String>,
    ) -> Vec<UsePart> {
        let mut out = Vec::new();
        let mut add = |kind, name: String, about: String, new| {
            out.push(UsePart {
                kind,
                name,
                about,
                new,
            });
        };
        let only = |p: &Option<std::path::PathBuf>| match p {
            Some(p) => format!(", only in {}", short(p, &c.user_home)),
            None => String::new(),
        };
        let mut clash = |name: &str| {
            if taken.insert(name.to_owned()) {
                ""
            } else {
                "; there is one of this name already, which is used in its place"
            }
        };
        for s in &self.servers {
            let about = format!(
                "server{}: {}{}",
                only(&s.only),
                runs(&shown(&s.def, &self.env)),
                clash(&s.name)
            );
            let new = !seen.contains(&s.sum(tool, &self.env));
            add(UseKind::Runs, s.name.clone(), about, new);
        }
        for h in &self.hooks {
            let when = if h.matcher.is_empty() {
                h.event.clone()
            } else {
                format!("{} {}", h.event, h.matcher)
            };
            let about = format!("hook: {}", runs(&h.run));
            add(UseKind::Runs, when, about, !seen.contains(&h.sum(tool)));
        }
        for p in &self.plugins {
            let (kind, new) = match plugin_sum(tool, p, &self.env) {
                Some(s) => (UseKind::Runs, !seen.contains(&s)),
                None => (UseKind::Words, false),
            };
            let mut about = format!("plugin: {}", p.brings());
            for (name, def) in &p.mcp {
                about.push_str(&format!(
                    "; server {name}: {}{}",
                    runs(&shown(def, &self.env)),
                    clash(name)
                ));
            }
            for h in &p.hooks {
                about.push_str(&format!("; hook: {}", all_runs(h).join("; ")));
            }
            add(kind, p.name.clone(), about, new);
        }
        for r in &self.rules {
            let held = self
                .missing
                .holds(r)
                .filter(|_| r.verdict == Verdict::Allow);
            let kind = match (r.verdict, held) {
                (Verdict::Allow, None) => UseKind::Allows,
                (Verdict::Allow, _) => UseKind::Left,
                _ => UseKind::Holds,
            };
            let word = match r.verdict {
                Verdict::Allow if kind == UseKind::Left => "allow ",
                Verdict::Allow => "",
                Verdict::Ask => "ask ",
                Verdict::Deny => "deny ",
            };
            let about = match held {
                Some(why) => why.to_owned(),
                None => only(&r.only).trim_start_matches([',', ' ']).to_owned(),
            };
            let new = kind == UseKind::Allows && !seen.contains(&rule_sum(tool, r));
            let rule = match r.rule.as_str() {
                "bash" => "every command".to_owned(),
                other => covered(&plain_rule(other)),
            };
            add(kind, format!("{word}{rule}"), about, new);
        }
        let l = &self.lent;
        let effort = |e: &str| {
            if e.is_empty() {
                String::new()
            } else {
                format!(" {e}")
            }
        };
        for (name, value, by) in [
            (
                "model",
                format!("{}{}", l.model, effort(&l.effort)),
                &l.model,
            ),
            (
                "model for plans",
                format!("{}{}", l.plan_model, effort(&l.plan_effort)),
                &l.plan_model,
            ),
        ] {
            if !by.is_empty() {
                let about =
                    "for new sessions, where your own settings name none, and Copilot has it";
                add(
                    UseKind::Words,
                    format!("{name} {value}"),
                    about.to_owned(),
                    false,
                );
            }
        }
        if let Some(m) = l.mode {
            let about = "how new sessions begin, where your own settings don't say";
            add(
                UseKind::Words,
                format!("mode {}", m.name()),
                about.to_owned(),
                false,
            );
        }
        let words = c.theirs.words(tool);
        let folders = words
            .folders
            .iter()
            .filter(|f| f.at.is_dir())
            .map(|f| &f.at);
        for f in words.files.iter().filter(|f| f.is_file()).chain(folders) {
            let name = short(f, &c.user_home);
            add(UseKind::Words, name, "instructions".to_owned(), false);
        }
        for d in l.skill_dirs.iter().filter(|d| d.is_dir()) {
            add(
                UseKind::Words,
                short(d, &c.user_home),
                "skills".to_owned(),
                false,
            );
        }
        // What has the same reason stands in one line.
        let mut left: Vec<Left> = Vec::new();
        for l in &self.left {
            match left.iter_mut().find(|x| x.why == l.why) {
                Some(x) if !x.what.split(", ").any(|w| w == l.what) => {
                    x.what.push_str(&format!(", {}", l.what));
                }
                Some(_) => {}
                None => left.push(l.clone()),
            }
        }
        for l in left {
            add(UseKind::Left, covered(&l.what), l.why, false);
        }
        out
    }
}

/// What starts with a server or a hook, or the address that it is at, with its keys covered.
fn runs(def: &Value) -> String {
    let mut words = Vec::new();
    for k in ["url", "exec", "bash", "command"] {
        if !def.text(k).is_empty() {
            words.push(def.text(k).to_owned());
            break;
        }
    }
    words.extend(def.texts("args"));
    let mut out = covered(&words.join(" "));
    if !def.text("cwd").is_empty() {
        out.push_str(&format!(" in {}", def.text("cwd")));
    }
    let names = |key: &str| -> Vec<String> { def.members(key).map(|(k, _)| k.clone()).collect() };
    let vars = [names("env"), names("headers")].concat();
    if !vars.is_empty() {
        out.push_str(&format!(" with {}", vars.join(", ")));
    }
    out
}

/// The same for all in a file of hooks.
fn all_runs(file: &Value) -> Vec<String> {
    fn within(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Array(l) => l.iter().for_each(|v| within(v, out)),
            Value::Object(o) => {
                let named = ["url", "exec", "bash", "command"]
                    .iter()
                    .any(|k| o.contains_key(*k));
                if named {
                    out.push(runs(v));
                } else {
                    o.values().for_each(|v| within(v, out));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    within(file, &mut out);
    out
}

/// Uses the setup of `tool` from now on, with all in it that was shown to the user: `shown` is what
/// [`look_at_uses`] told of that. Without it whatever is there now is taken.
///
/// # Errors
/// If there is none, if it was changed since, or if it can't be written down.
pub fn take_use(c: &Config, tool: Tool, shown: Option<&str>) -> Result<(), UseError> {
    if c.theirs.found(tool).is_none() {
        return Err(UseError::Missing(tool.title()));
    }
    let others = others(c, None);
    let any = For {
        others: &others,
        sandbox: c.sandbox,
        ..For::default()
    };
    let mut s = Setup::read(tool, &c.theirs, &c.home, any);
    s.leave_off(c, tool);
    let sums = s.sums(tool);
    if shown.is_some_and(|s| s != all_of(&sums)) {
        return Err(UseError::Changed(tool.title()));
    }
    // The other way round a session that begins just now would take it for turned off.
    change(c, tool, true)?;
    Ok(seen::note(&c.home, tool, Some(&sums))?)
}

/// Uses nothing of it any more, and forgets what the user said yes to.
///
/// # Errors
/// If that can't be written down.
pub fn drop_use(c: &Config, tool: Tool) -> Result<(), UseError> {
    change(c, tool, false)?;
    Ok(seen::note(&c.home, tool, None)?)
}

fn change(c: &Config, tool: Tool, on: bool) -> Result<(), UseError> {
    c.change_key("use_config", |now| {
        let mut list: Vec<_> = { now.as_array().into_iter().flatten() }
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let is = |n: &String| Tool::of(n) == Some(tool);
        if !on {
            list.retain(|n| !is(n));
        } else if !list.iter().any(is) {
            list.push(tool.name().to_owned());
        }
        if list.is_empty() {
            Value::Null
        } else {
            json!(list)
        }
    })?;
    Ok(())
}
