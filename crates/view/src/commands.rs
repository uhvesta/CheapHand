//! The slash commands that are built in.

/// A slash command: its name, what it takes and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Builtin {
    pub name: &'static str,
    pub takes: &'static str,
    pub about: &'static str,
}

const fn c(name: &'static str, takes: &'static str, about: &'static str) -> Builtin {
    Builtin { name, takes, about }
}

#[rustfmt::skip]
const BUILTINS: &[Builtin] = &[
    c("help", "", "keys and commands"),
    c("model", "[NAME [EFFORT] [long]|refresh]", "pick or name a model for this session; refresh asks which there are now"),
    c("effort", "[LEVEL]", "how hard the model thinks"),
    c("mode", "[chat|plan|autopilot]", "how it works; Shift-Tab goes through them"),
    c("plan", "[TASK]", "look around and write a plan first"),
    c("autopilot", "[TASK]", "go on until the task is done"),
    c("intent", "[pin [TEXT]|unpin|clear|undo]", "find out what to build in a chat beside this one, make a spec of it there and pin it to the session"),
    c("intents", "[TITLE|run|pause|N|undo]", "the tree of sessions with their intents, which agents work through; with a title, a new one"),
    c("inbox", "", "what waits for you, from every session"),
    c("goal", "[GOAL|intent|resume|off]", "work until a check finds this met"),
    c("permissions", "[ask|edits|auto|all|never]", "what runs without asking, and the exceptions"),
    c("allow", "[all|auto|edits|ask|COMMAND]", "let all of it run, some of it, or one command"),
    c("ask", "COMMAND", "always ask about this command"),
    c("deny", "COMMAND", "never run this command"),
    c("yolo", "[off]", "run everything without asking"),
    c("settings", "[KEY VALUE]", "see and change the settings"),
    c("new", "[MESSAGE]", "start afresh in this folder, as /clear does; /resume has this session"),
    c("sub", "[MESSAGE]", "start a new session under this one, which goes on with what it does"),
    c("cd", "[FOLDER]", "start a new session in another folder"),
    c("resume", "[WORDS]", "go on with an earlier session"),
    c("go", "[WORDS|-]", "go to a review or a session, or with - back to the one before"),
    c("machine", "[USER@BOX]", "sessions on other computers, over ssh"),
    c("move", "[MACHINE|stop]", "move this session to another machine, with its conversation and its code"),
    c("rewind", "", "go back to an earlier message, with or without the files"),
    c("retry", "", "go on from where the model failed"),
    c("undo", "", "put back the files the last turn changed"),
    c("fork", "", "go on in a copy, from here or an earlier message"),
    c("diff", "[turn]", "all changes in this folder, yours too; with turn, only those of the last turn"),
    c("pr", "[LINK|diff|look|update|comment TEXT|post]", "a session about a pull request: open one, get what is new, comment on it"),
    c("pair", "", "see what the agent writes beside the conversation, as it writes it"),
    c("app", "[copilot] [MESSAGE]", "open this session in the desktop app, or with a message a new one; /app copilot is the GitHub Copilot app"),
    c("review", "[WHAT]", "look for bugs in the changes here"),
    c("reviews", "", "the changes the agent sent you to review; /send-review asks it for one"),
    c("init", "", "write an AGENTS.md for this project"),
    c("side", "[new] [QUESTION]", "a chat beside this one, which reads it and which it doesn't see"),
    c("btw", "QUESTION", "ask something there right away"),
    c("compact", "[WHAT TO KEEP|with TEXT|show|part]", "put the conversation aside, with a summary or your own words in its place"),
    c("session", "checkpoints [NUMBER]", "the checkpoints of this session: read what an earlier /compact made of it"),
    c("uncompact", "", "put back what the last /compact put aside"),
    c("context", "", "what fills the context"),
    c("usage", "", "the AI credits and tokens used: by this turn, the session and each model"),
    c("status", "", "the version, the session and how it is set up"),
    c("doctor", "", "check that everything it needs is there"),
    c("copy", "[code|output|command|id|NUMBER]", "copy an answer, part of it, or this session's ID"),
    c("find", "WORDS", "look for words in the conversation, the last first"),
    c("links", "", "what you keep about this session: status, tags, links, pull requests"),
    c("unread", "", "mark this session as unread, until you come back to it"),
    c("archive", "", "put this session away, with those under it"),
    c("archived", "[WORDS]", "the sessions you put away, to bring one back"),
    c("delete", "", "delete this session for good"),
    c("rename", "NAME", "name this session"),
    c("export", "[FILE]", "write the conversation to a Markdown file"),
    c("tasks", "", "what is at work: agents, commands, tool calls; x stops one, Enter opens it"),
    c("every", "TIME MESSAGE", "send a message again and again, such as /every 10m"),
    c("after", "TIME MESSAGE", "send a message once, later"),
    c("schedules", "", "messages that are sent later"),
    c("queue", "", "messages that wait for the turn to end"),
    c("add-dir", "FOLDER", "another folder that belongs to the work"),
    c("skills", "[add SOURCE|on NAME|off NAME]", "the skills: run, add, switch, update, remove (/NAME runs one)"),
    c("agents", "[NAME]", "list the named agents, or start a new session as one"),
    c("profile", "[NAME]", "list the profiles, or start a new session with one"),
    c("kinds", "[NAME [KEY VALUE]|add NAME of KIND]", "the model, tools and prompt of each kind of chat: sessions, side and intent chats, @ask and your own"),
    c("plugins", "[add SOURCE|remove NAME|on NAME|off NAME]", "the plugins: see, add, update, switch, remove"),
    c("use-config", "[copilot|claude|agy [off]]", "use what you have set up in Copilot CLI, Claude Code or Antigravity here too"),
    c("mcp", "[on NAME|off NAME]", "the MCP servers: sign in, turn on and off for good, one or all"),
    c("trust", "", "load this project's instructions, skills and servers"),
    c("login", "", "sign in to GitHub Copilot"),
    c("detach", "", "leave while the model goes on"),
    c("quit", "", "leave, and end the session unless another window has it open"),
];

/// Names that people know from elsewhere.
const ALIASES: &[(&str, &str)] = &[
    ("exit", "quit"),
    ("clear", "new"),
    ("reset", "new"),
    ("continue", "resume"),
    ("sessions", "resume"),
    ("branch", "fork"),
    ("unarchive", "archived"),
    ("child", "sub"),
    ("config", "settings"),
    ("models", "model"),
    ("allow-all", "yolo"),
    ("cost", "usage"),
    ("stats", "usage"),
    ("loop", "every"),
    ("search", "find"),
    ("bashes", "tasks"),
    ("agent", "agents"),
    ("profiles", "profile"),
    ("kind", "kinds"),
    ("prompt", "kinds"),
    ("output-style", "kinds"),
    ("signin", "login"),
    ("checkpoint", "rewind"),
    ("cwd", "cd"),
    ("machines", "machine"),
    ("remote", "machine"),
    ("share", "export"),
    ("plugin", "plugins"),
    ("subagents", "agents"),
    ("use", "use-config"),
    ("inherit", "use-config"),
    ("schedule", "schedules"),
    ("background", "detach"),
    ("bg", "detach"),
    ("diagnose", "doctor"),
    ("version", "status"),
    ("pull", "pr"),
    ("pr-comments", "pr"),
    ("tree", "intents"),
    ("todo", "intents"),
    ("todos", "intents"),
    ("reasoning", "effort"),
    ("approvals", "permissions"),
    ("allowed-tools", "permissions"),
    ("reset-allowed-tools", "permissions"),
    ("compress", "compact"),
    ("credits", "usage"),
    ("tokens", "usage"),
    ("history", "resume"),
    ("memory", "context"),
    ("instructions", "context"),
    ("env", "status"),
    ("name", "rename"),
    ("title", "rename"),
    ("keys", "help"),
    ("shortcuts", "help"),
    ("keybindings", "help"),
    ("commands", "help"),
    ("jobs", "tasks"),
    ("q", "quit"),
];

/// Commands from elsewhere that are a setting here, with its name.
const SETTINGS: &[(&str, &str)] = &[
    ("theme", "theme"),
    ("sandbox", "sandbox"),
    ("autocompact", "compact_at"),
    ("statusline", "status_command"),
    ("footer", "status_command"),
    ("notifications", "notify"),
    ("vim", "editor_mode"),
];

/// The setting that a command stands for.
pub(crate) fn setting_of(name: &str) -> Option<&'static str> {
    SETTINGS.iter().find(|a| a.0 == name).map(|a| a.1)
}

/// Every built-in command, in the order of the help.
/// What `/app` does in the desktop app itself.
pub const APP_THERE: &str =
    "open this session or pull request in the GitHub Copilot app; with a message, a new one there";

pub fn builtins() -> &'static [Builtin] {
    BUILTINS
}

/// The other names that begin with `start`, each with what it stands for.
pub(crate) fn others(start: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let mut found: Vec<_> = ALIASES
        .iter()
        .filter(|a| a.0.starts_with(start))
        .copied()
        .collect();
    found.sort_unstable_by_key(|a| a.0.len());
    found.into_iter()
}

/// The command that `name` stands for.
pub(crate) fn known(name: &str) -> Option<&'static str> {
    let own = BUILTINS.iter().map(|b| b.name).find(|n| *n == name);
    own.or_else(|| ALIASES.iter().find(|a| a.0 == name).map(|a| a.1))
}

/// What `/doctor` runs.
pub(crate) const DOCTOR: &str = "cheaphand doctor";

pub(crate) const INIT: &str = "Write an AGENTS.md at the root of this repository, for coding agents that have never seen it: how to build it, run it, test all of it and one test, and lint it; how it is laid out where that isn't plain from the names; and the conventions and traps that someone would get wrong. Read the code and the scripts, and try each command you write down. Keep it under a page and leave out what holds for any project. If there is one already, correct and tighten it.";

pub(crate) fn review(what: &str) -> String {
    let what = if what.is_empty() {
        "the changes in the working tree, or, where there are none, those of this branch against the one it came from"
    } else {
        what
    };
    format!(
        "Review {what}. Look for bugs, cases that aren't handled and security holes. Read the code around the changes, and check each suspicion before you report it. List what matters with file and line, the worst first, and say how each goes wrong. If there is nothing, say so. Change no files."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_means_one_thing() {
        let mut names: Vec<_> = BUILTINS.iter().map(|b| b.name).collect();
        names.extend(ALIASES.iter().chain(SETTINGS).map(|a| a.0));
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n);
        for (_, to) in ALIASES {
            assert!(BUILTINS.iter().any(|b| b.name == *to), "{to}");
        }
    }

    #[test]
    fn the_tree_goes_by_its_name() {
        assert_eq!(known("tree"), Some("intents"));
    }

    #[test]
    fn the_docs_have_them_all() {
        let docs = include_str!("../../../docs/commands.md");
        for b in BUILTINS {
            let takes = b.takes.replace('|', "\\|");
            let line = format!("| `{}` | ", format!("/{} {takes}", b.name).trim());
            assert!(docs.contains(&line), "docs/commands.md has no line {line}");
        }
        for (name, to) in ALIASES {
            assert!(docs.contains(&format!("`/{name}`")), "/{name} for /{to}");
        }
    }
}
