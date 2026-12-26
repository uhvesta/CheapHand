//! `cheaphand doctor`: looks at everything a session needs and says what to do about what is
//! missing. What it prints can go into a bug report: it holds no keys, and names the home folder `~`.

use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cheaphand_client::{WHO, build_of, connect, copies, version_at};
use cheaphand_core::text::{cut, tilde};
use cheaphand_core::{
    Config, Env, Kit, SignIn, find_runtime, find_sign_in, home_dir, log_path, platform,
};
use cheaphand_protocol::{RpcError, VERSION};
use tokio::time::timeout;

use crate::secrets::without_secrets;
use crate::server::program;

struct Report {
    /// The home folder, which is named `~`.
    me: String,
    lines: String,
    bad: usize,
}

impl Report {
    fn line(&mut self, mark: &str, what: &str) {
        let what = self.homeless(what);
        let _ = writeln!(self.lines, "  {mark:<5} {what}");
    }

    fn homeless(&self, text: &str) -> String {
        if self.me.is_empty() {
            text.to_owned()
        } else {
            // Not where it is only a part of another folder's name.
            let named = |c: char| c.is_alphanumeric() || "-_".contains(c);
            let mut out = String::new();
            let mut done = 0;
            for (at, me) in text.match_indices(&self.me) {
                let end = at + me.len();
                let rest = text[end..].trim_start_matches('.');
                if !text[..at].ends_with(named) && !rest.starts_with(named) {
                    out.push_str(&text[done..at]);
                    out.push('~');
                    done = end;
                }
            }
            out + &text[done..]
        }
    }

    fn ok(&mut self, what: impl AsRef<str>) {
        self.line("ok", what.as_ref());
    }

    /// Something that doesn't keep a session from working.
    fn hint(&mut self, what: impl AsRef<str>, fix: &str) {
        self.line("note", what.as_ref());
        self.line("", fix);
    }

    fn wrong(&mut self, what: impl AsRef<str>, fix: &str) {
        self.bad += 1;
        self.line("FIX", what.as_ref());
        self.line("", fix);
    }
}

fn which(name: &str, env: &Env) -> Option<PathBuf> {
    std::env::split_paths(env.get("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

pub(crate) async fn run(env: &Env, cwd: &Path) -> ExitCode {
    let me = env.get("HOME").cloned().unwrap_or_default();
    let mut r = Report {
        me,
        lines: String::new(),
        bad: 0,
    };
    let home = home_dir(env);
    let config = match Config::load(env) {
        Ok(c) => {
            let there = if c.path().exists() {
                ""
            } else {
                ", which isn't there yet"
            };
            r.ok(format!("settings: {}{there}", c.path().display()));
            for n in &c.notes {
                r.hint(n, "See cheaphand config for the settings there are.");
            }
            Some(c)
        }
        Err(e) => {
            r.wrong(
                e.to_string(),
                "Edit the file, or move it away to start with the defaults.",
            );
            None
        }
    };
    if std::fs::metadata(&home).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
        let at = tilde(&home.display().to_string(), &r.me);
        r.hint(
            format!("{at} can be read by other users"),
            &format!("chmod 700 {at}"),
        );
    }
    programs(&mut r, env, &program());
    tools(&mut r, env);
    if let Some(c) = &config {
        runtime(&mut r, c, env).await;
    }
    server(&mut r, &home).await;
    if let Some(c) = &config {
        folder(&mut r, c, env, cwd);
    }
    let var = |n: &str| {
        env.get(n)
            .filter(|v| !v.is_empty())
            .map_or("none", String::as_str)
    };
    let tmux = if var("TMUX") == "none" {
        ""
    } else {
        ", in tmux"
    };
    let (term, program, color) = (var("TERM"), var("TERM_PROGRAM"), var("COLORTERM"));
    r.ok(format!(
        "terminal: {term}, program {program}, color {color}{tmux}"
    ));

    put!(
        "cheaphand {VERSION} on {}\n{}",
        platform(),
        r.lines.trim_end()
    );
    for name in ["server", "runtime"] {
        let path = log_path(&home, name);
        let text = std::fs::read(&path).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<_> = text.trim_end().lines().map(|l| cut(l, 300)).collect();
        let tail = without_secrets(&lines[lines.len().saturating_sub(8)..].join("\n"));
        if !tail.trim().is_empty() {
            let at = tilde(&path.display().to_string(), &r.me);
            put!("\nThe end of {at}:\n{}", r.homeless(&tail));
        }
    }
    if r.bad == 0 {
        put!("\nEverything a session needs is here.");
        ExitCode::SUCCESS
    } else {
        put!("\n{} to fix, marked FIX.", r.bad);
        ExitCode::FAILURE
    }
}

/// The other `cheaphand` programs, one of which may run where another is meant.
fn programs(r: &mut Report, env: &Env, this: &Path) {
    r.ok(format!("program: {}, {VERSION}", this.display()));
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let path = env.get("PATH").map_or("", String::as_str);
    let mut others = copies(path, &r.me);
    others.retain(|p| real(p) != real(this));
    for p in &others {
        let v = match version_at(p) {
            v if v.is_empty() => "which doesn't say its version".to_owned(),
            v => v,
        };
        r.line("note", &format!("another cheaphand: {}, {v}", p.display()));
    }
    if others.is_empty() {
        return;
    }
    let runs = match which("cheaphand", env) {
        Some(p) => format!("A terminal runs {}, the first on the PATH. ", p.display()),
        None => String::new(),
    };
    r.line(
        "",
        &format!(
            "{runs}Only what installed a copy keeps it up to date, so delete those you don't need."
        ),
    );
}

fn tools(r: &mut Report, env: &Env) {
    match which("bash", env) {
        Some(p) => r.ok(format!("bash: {}", p.display())),
        None => r.wrong(
            "bash isn't on the PATH",
            "It runs the model's commands. Install bash.",
        ),
    }
    match which("git", env) {
        Some(p) => r.ok(format!("git: {}", p.display())),
        None => r.hint(
            "git isn't on the PATH",
            "Without it there is no /undo and no diff of a turn. Install git.",
        ),
    }
}

/// Whether the runtime works, and who is signed in.
async fn runtime(r: &mut Report, c: &Config, env: &Env) {
    let Some(program) = find_runtime(c, env).filter(|p| p.exists()) else {
        return r.wrong(
            "the Copilot runtime isn't installed",
            "Run cheaphand setup.",
        );
    };
    r.ok(format!("Copilot runtime: {}", program.display()));
    let found = find_sign_in(&program, env).await;
    if let SignIn::Broken { why } = &found {
        return r.wrong(why, "Run cheaphand setup again.");
    }
    if !c.provider.is_null() {
        let key = c.provider["api_key_env"].as_str().unwrap_or_default();
        if !key.is_empty() && env.get(key).is_none_or(String::is_empty) {
            r.wrong(
                "the provider's key isn't in this shell's environment",
                &format!("Set {key}."),
            );
        } else {
            r.ok("your own model provider");
        }
        if c.model.is_empty() {
            r.wrong(
                "your own provider needs a model",
                "cheaphand config model NAME",
            );
        }
        return;
    }
    match found {
        SignIn::In { who, passed_over } => {
            r.ok(format!("signed in to GitHub Copilot as {who}"));
            if !passed_over.is_empty() {
                r.hint(
                    format!(
                        "Copilot doesn't take the token in {}",
                        passed_over.join(" or ")
                    ),
                    "cheaphand passes it over and uses the sign-in above.",
                );
            }
        }
        SignIn::Nobody { refused } => {
            let what = if refused.is_empty() {
                "no GitHub sign-in was found".to_owned()
            } else {
                let names = refused.join(" or ");
                format!("Copilot doesn't take the token in {names}, and no other sign-in was found")
            };
            r.wrong(what, "Run cheaphand login, or gh auth login.");
        }
        SignIn::Unknown { why } => {
            r.wrong(
                format!("your GitHub sign-in can't be checked: {why}"),
                "Check the network.",
            );
        }
        SignIn::Broken { .. } => {}
    }
}

async fn server(r: &mut Report, home: &Path) {
    let Ok((client, _events)) = connect(home).await else {
        return r.ok("server: not running; a session starts it");
    };
    let info = timeout(WHO, client.info()).await;
    match info.unwrap_or_else(|_| Err(RpcError::failed("it takes too long"))) {
        Ok(i) => {
            r.ok(format!("server: {}, {} open", i.version, i.sessions));
            if i.build != build_of(&program()) {
                r.hint(
                    "the server is of another build",
                    "It makes way once its sessions are done, or with cheaphand stop.",
                );
            }
        }
        Err(e) => r.wrong(
            format!("the server doesn't answer: {e}"),
            "Run cheaphand stop, then start again.",
        ),
    }
}

fn folder(r: &mut Report, c: &Config, env: &Env, cwd: &Path) {
    let k = Kit::gather(c, env, cwd);
    let trust = if !k.changed.is_empty() {
        "trusted, but some of its files changed since, so /trust is needed again"
    } else if k.place.trusted {
        "trusted"
    } else {
        "not trusted, so what it brings isn't loaded"
    };
    r.ok(format!("this folder: {}, {trust}", cwd.display()));
    let counts = [
        (k.skills.len(), "skills"),
        (k.agents.len(), "agents"),
        (k.prompts.len(), "commands"),
        (k.plugins.len(), "plugins"),
        (
            k.mcp.keys().filter(|n| !k.servers_off.has(n)).count(),
            "MCP servers",
        ),
    ];
    r.line(
        "",
        &counts.map(|(n, what)| format!("{n} {what}")).join(", "),
    );
    for n in k.notes.iter().filter(|n| !c.notes.contains(n)) {
        r.line("note", n);
    }
}
