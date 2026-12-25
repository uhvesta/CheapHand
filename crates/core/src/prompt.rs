//! What the model is told before the conversation: a short description of the harness, the facts
//! of the machine, the repository's own instructions and one line for each skill.

use std::fs;

use crate::config::Config;
use crate::kit::Kit;
use crate::plugins::AgentKind;
use crate::text::cut;

/// The description of the harness. `{context}` becomes the path of the conversation's file. It
/// states how things work and gives no rules on how to work.
const PROMPT: &str = "You are a coding agent. A small harness sends you this conversation, runs the tools you call and appends their results. Nothing else is decided for you: how you approach the task and how you use your context are up to you.

Your context is the file {context}, one JSON item per line, written before each command you run. Edit it with bash to remove, shorten or reorganize items, and the next thing you see is your version. Clearing out what you no longer need keeps you focused and costs less.

Each command's result ends with a meter: exit code, time, context size and model calls so far. When the task is done, reply without calling a tool; that ends your turn. Say what you did and where, and what you checked.";

pub(crate) const BASH: &str = "Run a bash command in the working directory, in a fresh shell. Returns stdout and stderr together. The command and all it started are killed after timeout seconds. With background it runs on without a limit: you get its log's path now, and are told when it ends.";

pub(crate) const AGENT: &str = "Hand a task to a sub-agent that starts with an empty context and the same bash. It sees only the task text, and you get its last reply. Several calls in one step run at the same time.";

pub(crate) const ASK: &str = "Ask the user, and wait for the answer. For decisions that are theirs, not for what you can find out.";

/// What a sub-agent is told after the same description of the harness.
const CHILD: &str = "You are a sub-agent. The message you get is your whole task, and your last reply is all that goes back to the agent that gave it to you.";

/// Most bytes of one instructions file that go in the prompt.
const MOST_INSTRUCTIONS: usize = 32_768;

/// What the machine is, for the model.
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    pub today: String,
    pub system: &'static str,
}

impl Facts {
    pub fn now() -> Self {
        let system = if cfg!(target_os = "macos") {
            "macOS"
        } else {
            "Linux"
        };
        Self {
            today: jiff::Zoned::now().date().to_string(),
            system,
        }
    }
}

/// The prompt of a sub-agent, with the instructions of its kind if it has one.
pub(crate) fn child_prompt(system: &str, kind: Option<&AgentKind>) -> String {
    let own = kind
        .map(|k| k.prompt.as_str())
        .filter(|p| !p.is_empty())
        .map(|p| format!("\n\n{p}"))
        .unwrap_or_default();
    format!("{system}\n\n{CHILD}{own}")
}

/// The system prompt of a session in a folder, as `cheaphand prompt` shows it.
pub fn system_prompt(c: &Config, k: &Kit) -> String {
    build_prompt(c, k, &Facts::now(), false)
}

/// The whole system prompt, still with `{context}` in it.
pub(crate) fn build_prompt(c: &Config, k: &Kit, facts: &Facts, child: bool) -> String {
    let p = &k.place;
    let own = fs::read_to_string(&c.prompt_file)
        .ok()
        .filter(|t| !t.trim().is_empty());
    let mut out = own.as_deref().map_or(PROMPT, str::trim_end).to_owned();
    out.push_str(&format!("\n\nWorking directory: {}", p.cwd.display()));
    if p.root() != p.cwd {
        out.push_str(&format!("\nGit repository: {}", p.root().display()));
    }
    out.push_str(&format!(
        "\nSystem: {}\nDate: {}",
        facts.system, facts.today
    ));
    if !k.skills.is_empty() {
        out.push_str("\n\nSkills: instructions for particular kinds of task. Read a skill's file before a task it fits.");
        for s in &k.skills {
            out.push_str(&format!(
                "\n- {}: {} ({})",
                s.name,
                cut(&s.description, 400),
                s.path.display()
            ));
        }
    }
    if c.agents && !child && !k.agents.is_empty() {
        out.push_str("\n\nNamed sub-agents, for the agent tool:");
        for a in &k.agents {
            out.push_str(&format!("\n- {}: {}", a.name, cut(&a.description, 400)));
        }
    }
    let mut files = vec![c.home.join("AGENTS.md")];
    if p.trusted {
        files.extend(p.instruction_files());
    }
    for f in files {
        let Ok(text) = fs::read_to_string(&f) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        let more = if text.len() > MOST_INSTRUCTIONS {
            "\n[cut here; the file is longer]"
        } else {
            ""
        };
        let text = text[..text.floor_char_boundary(MOST_INSTRUCTIONS)].trim();
        out.push_str(&format!(
            "\n\nInstructions from {}:\n\n{text}{more}",
            f.display()
        ));
    }
    out
}
