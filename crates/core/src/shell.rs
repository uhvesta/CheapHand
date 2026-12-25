//! What a bash command would do, as far as it can be told from its text.
//!
//! This decides what runs without a question, so it never guesses: what [`parse`] doesn't
//! understand makes the whole script [`Script::opaque`], and an opaque script is asked about.

mod danger;
mod edits;
mod parse;
mod reads;

pub(crate) use danger::danger;
pub(crate) use edits::{changes_inside, only_edits, resolve};
pub(crate) use parse::{Script, Simple, Word, parse};
pub(crate) use reads::{Here, Reader, names_secrets, only_looks, only_reads, sensitive};

/// Programs whose first word says little, because the second names what they do.
const WITH_SUBCOMMANDS: [&str; 34] = [
    "apt", "apt-get", "aws", "az", "bazel", "blood", "brew", "bun", "bundle", "cargo", "composer",
    "deno", "docker", "dotnet", "gcloud", "gh", "git", "go", "gradle", "helm", "jj", "kubectl",
    "make", "mvn", "npm", "npx", "pip", "pip3", "pnpm", "podman", "poetry", "rustup", "uv", "yarn",
];
/// Programs that run whatever they are given, so that a rule on their name would allow anything.
const RUNS_ANYTHING: [&str; 32] = [
    ".",
    "ash",
    "awk",
    "bash",
    "bunx",
    "dash",
    "doas",
    "env",
    "eval",
    "exec",
    "find",
    "fish",
    "gawk",
    "ksh",
    "node",
    "osascript",
    "parallel",
    "perl",
    "php",
    "pwsh",
    "python",
    "python3",
    "rm",
    "ruby",
    "sh",
    "source",
    "ssh",
    "su",
    "sudo",
    "tclsh",
    "xargs",
    "zsh",
];

/// The words of a command without what only wraps it, such as `timeout 5` or `nohup`.
pub(crate) fn unwrapped(words: &[Word]) -> &[Word] {
    let mut w = words;
    loop {
        let Some(first) = w.first().filter(|f| !f.dynamic) else {
            return w;
        };
        let mut rest = &w[1..];
        let mut skip = |valued: &[&str]| {
            while let Some(o) = rest
                .first()
                .filter(|o| o.text.starts_with('-') && o.text.len() > 1)
            {
                rest = &rest[1..];
                if valued.contains(&o.text.as_str()) {
                    rest = rest.get(1..).unwrap_or_default();
                }
            }
        };
        match first.text.as_str() {
            "timeout" => {
                skip(&["-s", "--signal", "-k", "--kill-after"]);
                rest = rest.get(1..).unwrap_or_default();
            }
            "nice" => skip(&["-n", "--adjustment"]),
            "stdbuf" => skip(&["-i", "-o", "-e"]),
            "nohup" | "time" | "builtin" => {}
            // `command -v NAME` asks where a program is.
            "command" if !rest.first().is_some_and(|o| o.text.starts_with('-')) => {}
            _ => return w,
        }
        if rest.is_empty() {
            return w;
        }
        w = rest;
    }
}

/// The start of a command that a rule can name, such as `git commit`: enough to say what it does.
/// `None` where only the whole command would say so.
pub(crate) fn stem(c: &Simple) -> Option<String> {
    let w = unwrapped(&c.words);
    let name = w.first().filter(|f| f.plain())?.text.as_str();
    let short = name.rsplit('/').next().unwrap_or(name);
    if RUNS_ANYTHING.contains(&short) || !c.assigns.is_empty() {
        return None;
    }
    if !WITH_SUBCOMMANDS.contains(&short) {
        return Some(name.to_owned());
    }
    let sub = w
        .get(1)
        .filter(|s| s.plain() && !s.text.starts_with('-'))?
        .text
        .as_str();
    // `npm run build` and `cargo run` are only as narrow as what they run.
    if matches!(sub, "run" | "exec" | "x" | "dlx") {
        let what = w
            .get(2)
            .filter(|s| s.plain() && !s.text.starts_with('-'))?
            .text
            .as_str();
        return Some(format!("{name} {sub} {what}"));
    }
    Some(format!("{name} {sub}"))
}
