//! What the model is told before the conversation: the text of its profile, the facts of the
//! machine, the repository's own instructions and one line for each skill.

use std::fs;

use crate::config::Config;
use crate::instructions::find_instructions;
use crate::kit::Kit;
use crate::plugins::AgentKind;
use crate::profile::{Profile, Profiles, Unpicked, load_sizes};
use crate::text::cut;
use crate::toolset::Toolset;

pub(crate) const BASH: &str = "Run a bash command in the working directory, in a fresh shell. Returns stdout and stderr together. The command and all it started are killed after timeout seconds. With background it runs on without a limit: you get its log's path now, and are told when it ends. A line image:PATH in the output shows you that picture.";

pub(crate) const AGENT: &str = "Hand a task to a sub-agent that starts with an empty context in the same folder. It sees only the task text, and you get its last reply. Several calls in one step run at the same time.";

pub(crate) const SESSION: &str = "only when the user asks for it: \"new\" for a session of its own that takes the task, or the title or id of one to tell it the task, or without a task to read it";

pub(crate) const ASK: &str = "Ask the user, and wait for the answer. For decisions that are theirs, not for what you can find out.";

pub(crate) const READ: &str = "Read a file: its text, or a picture to look at. Of a long file you get the first lines and are told how to go on.";

pub(crate) const EDIT: &str = "Replace exact text in a file. Each old text has to be in the file once, as it is there, with enough of the lines around it to be the only one. All are looked for in the file as it was before this call.";

pub(crate) const WRITE: &str =
    "Make a file with this content, or replace all of one. Folders that are missing are made.";

/// What a sub-agent is told after the text of its profile.
const CHILD: &str = "You are a sub-agent. The message you get is your whole task, and your last reply is all that goes back to the agent that gave it to you.";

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

/// How much of each description is told when there are many, so that a list of them stays short.
/// What is cut off is in the file that the line names.
fn width<'a>(all: impl Iterator<Item = &'a str>) -> usize {
    /// About a thousand tokens.
    const LIST: usize = 4000;
    let all: Vec<_> = all.map(str::len).collect();
    let fits = |w: &usize| all.iter().map(|l| l.min(w)).sum::<usize>() <= LIST;
    [400, 240, 160, 100].into_iter().find(fits).unwrap_or(60)
}

/// What is added to the prompt of a sub-agent: that it is one, and its kind's instructions.
pub(crate) fn of_child(kind: Option<&AgentKind>) -> String {
    format!("\n\n{CHILD}{}", of_kind(kind))
}

/// A named agent's instructions, if there are any.
pub(crate) fn of_kind(kind: Option<&AgentKind>) -> String {
    match kind.map(|k| k.prompt.as_str()).filter(|p| !p.is_empty()) {
        Some(p) => format!("\n\n{p}"),
        None => String::new(),
    }
}

/// The system prompt of a new session in a folder, as `cheaphand prompt` shows it. `profile` may
/// name one; otherwise the model in the settings picks it.
pub fn system_prompt(c: &Config, k: &Kit, profile: &str) -> Result<String, String> {
    let mut all = Profiles::clone(&k.profiles);
    if !profile.is_empty() {
        all.fix(profile);
    }
    all.check()?;
    let p = match all.pick(&c.model, &load_sizes(&c.home), false) {
        Ok(p) => p,
        Err(Unpicked::Bad(why)) => return Err(why),
        Err(Unpicked::Unsure) => return Err("The profile depends on the model.".to_owned()),
    };
    let tools = Toolset::of(p, &all.ways.tools, c.agents, c.questions, &c.tools);
    Ok(Prompts::gather(c, k, &Facts::now()).text(p, &tools))
}

/// What system prompts are put together from, whatever the profile.
#[derive(Debug, Clone, Default)]
pub(crate) struct Prompts {
    /// The user's text in place of every profile's.
    own: Option<String>,
    /// The facts of the machine, and the skills.
    facts: String,
    /// The named sub-agents, for those that can start some.
    agents: String,
    /// The repository's and the user's own instructions.
    rules: String,
}

impl Prompts {
    pub fn gather(c: &Config, k: &Kit, now: &Facts) -> Self {
        let p = &k.place;
        let own = fs::read_to_string(&c.prompt_file)
            .ok()
            .map(|t| t.trim_end().to_owned())
            .filter(|t| !t.trim().is_empty());
        let mut facts = format!("\n\nWorking directory: {}", p.cwd.display());
        if p.root() != p.cwd {
            facts.push_str(&format!("\nGit repository: {}", p.root().display()));
        }
        facts.push_str(&format!("\nSystem: {}\nDate: {}", now.system, now.today));
        let told = || k.skills.iter().filter(|s| s.told);
        if told().next().is_some() {
            facts.push_str("\n\nSkills: instructions for particular kinds of task. Read a skill's file before a task it fits.");
            let most = width(told().map(|s| s.description.as_str()));
            for s in told() {
                facts.push_str(&format!(
                    "\n- {}: {} ({}",
                    s.name,
                    cut(&s.description, most),
                    s.path.display()
                ));
                for (name, at) in &s.knows {
                    facts.push_str(&format!("; ${name} in it is {}", at.display()));
                }
                facts.push(')');
            }
        }
        let mut agents = String::new();
        if !k.agents.is_empty() {
            agents.push_str("\n\nNamed sub-agents, for the agent tool:");
            let most = width(k.agents.iter().map(|a| a.description.as_str()));
            for a in &k.agents {
                agents.push_str(&format!("\n- {}: {}", a.name, cut(&a.description, most)));
            }
        }
        let found = find_instructions(c, p);
        let mut rules = String::new();
        if !found.scoped.is_empty() {
            rules.push_str(
                "\n\nInstructions for some files. Read them before you work on what they are for.",
            );
            for (f, scope) in &found.scoped {
                rules.push_str(&format!("\n- {scope}: {}", f.display()));
            }
        }
        for (f, text) in &found.always {
            rules.push_str(&format!("\n\nInstructions from {}:\n\n{text}", f.display()));
        }
        Self {
            own,
            facts,
            agents,
            rules,
        }
    }

    /// The whole system prompt, still with `{context}` in it.
    pub fn text(&self, p: &Profile, tools: &Toolset) -> String {
        let head = self.own.as_deref().unwrap_or(&p.prompt);
        let mut out = head.replace("{tools}", &tools.lines());
        out.push_str(&self.facts);
        if tools.has_agent() {
            out.push_str(&self.agents);
        }
        out.push_str(&self.rules);
        out
    }
}
