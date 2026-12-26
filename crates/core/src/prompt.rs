//! What the model is told before the conversation: the text of its profile, the facts of the
//! machine, the repository's own instructions and one line for each skill.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cheaphand_protocol::OwnPrompt;

use crate::alike::Alike;
use crate::config::Config;
use crate::core::instruct;
use crate::instructions::find_instructions;
use crate::kit::Kit;
use crate::plugins::AgentKind;
use crate::profile::{FIRST, Profile, Profiles, Told, Unpicked, load_sizes};
use crate::skills::Skill;
use crate::text::one_line;
use crate::toolset::{Doer, Toolset};

/// Where a command finds the file with the conversation that the model edits. Its path is another one
/// in each session, and with the variable the prompt is the same in all, for the provider's cache.
pub(crate) const CONTEXT: &str = "CHEAPHAND_CONTEXT";

/// Whether a prompt says where that file is.
pub(crate) fn names_context(prompt: &str) -> bool {
    prompt.contains("{context}") || prompt.contains(CONTEXT)
}

pub(crate) const BASH: &str = "Run a bash command in the working directory, in a fresh shell. After timeout seconds it is killed. With background it runs on, and you are told when it ends. A line image:PATH in the output shows you that picture.";

pub(crate) const AGENT: &str = "Hand a task to a sub-agent in the same folder. It sees only the task, and you get its last reply. Calls in one step run side by side.";

pub(crate) const SESSION: &str = "only when the user asks for it: \"new\" for a session of its own that takes the task, or the title or id of one to tell it the task";

pub(crate) const ASK: &str = "Ask the user what only they can decide, and wait.";

pub(crate) const PROGRESS: &str = "Say how far you are with the intent of this session. link: a pull request, page or file that belongs to it. later: other work you come across, which is noted for the user, so leave it. done: what you did, once all of what done means holds; then end your turn.";

pub(crate) const READ: &str = "Read a file, or look at a picture.";

pub(crate) const EDIT: &str = "Replace exact text in a file. Each old text has to be in the file exactly once, so take in lines around it where it isn't.";

pub(crate) const WRITE: &str = "Make a file, or replace all of one.";

/// How the tools of MCP servers are named among what the model has in every request.
pub(crate) const OF_SERVERS: &str = "the tools of MCP servers";

/// What a sub-agent is told after the text of its profile.
const CHILD: &str = "You are a sub-agent. The message you get is your whole task, and your last reply is all that goes back to the agent that gave it to you.";

/// What the machine is, for the model.
#[derive(Debug, Clone)]
pub(crate) struct Facts {
    pub system: &'static str,
}

impl Facts {
    pub fn now() -> Self {
        let system = if cfg!(target_os = "macos") {
            "macOS"
        } else {
            "Linux"
        };
        Self { system }
    }
}

/// How much of each description is told when there are many, so that a list of them stays short.
/// What is cut off is in the file that the line names.
fn width<'a>(all: impl Iterator<Item = &'a str>) -> usize {
    /// About four hundred tokens.
    const LIST: usize = 1600;
    let all: Vec<_> = all.map(str::len).collect();
    let fits = |w: &usize| all.iter().map(|l| l.min(w)).sum::<usize>() <= LIST;
    [240, 160, 100, 60].into_iter().find(fits).unwrap_or(40)
}

/// How descriptions begin before they say anything.
const OPENERS: [&str; 26] = [
    "use this skill",
    "this skill should be used",
    "this skill is for",
    "this skill",
    "use this",
    "use it",
    "use",
    "should be used",
    "whenever",
    "when",
    "if",
    "the user",
    "someone",
    "you",
    "wants",
    "want",
    "needs",
    "need",
    "asks",
    "ask",
    "you to",
    "to",
    "for",
    "is asked",
    "are asked",
    "proactively",
];

/// What a description says in so many characters: without the words that most begin with, and up to
/// the end of a word.
fn gist(description: &str, most: usize) -> String {
    let whole = one_line(description);
    if whole.chars().count() <= most {
        return whole;
    }
    let mut rest = whole.as_str();
    while let Some(next) = OPENERS.iter().find_map(|o| {
        let head = rest.get(..o.len())?;
        let after = rest[o.len()..].trim_start_matches([',', ':']);
        (head.eq_ignore_ascii_case(o)).then(|| after.strip_prefix(' '))?
    }) {
        rest = next;
    }
    let mut letters = rest.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    let rest: String = first.chain(letters).collect();
    let Some((end, _)) = rest.char_indices().nth(most) else {
        return rest;
    };
    let whole = rest[end..].starts_with(' ');
    let words = rest[..end].rfind(' ').filter(|_| !whole).unwrap_or(end);
    // Where there is this little room, the first words of the next sentence say nothing.
    if most <= 60
        && let Some(dot) = rest[..words].rfind(". ").filter(|d| *d >= most / 4)
    {
        return rest[..=dot].to_owned();
    }
    let kept = rest[..words].trim_end_matches([',', ';', ':', '.', '-', ' ']);
    format!("{kept}…")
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
    let p = match all.pick("", &c.model, &load_sizes(&c.home), false) {
        Ok(p) => p,
        Err(Unpicked::Bad(why)) => return Err(why),
        Err(Unpicked::Unsure) => return Err("The profile depends on the model.".to_owned()),
    };
    let tools = Toolset::of(p, &all.tools, c.agents, c.questions, &c.tools);
    Ok(Prompts::gather(c, k, &Facts::now()).text(p, &tools, &OwnPrompt::default(), ""))
}

/// What system prompts are put together from, whatever the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Prompts {
    /// The user's text in place of that of every profile for sessions.
    own: Option<String>,
    /// The facts of the machine.
    facts: String,
    /// How many skills are told, and their lines.
    skills: (usize, String),
    /// The named sub-agents, for those that can start some.
    agents: (usize, String),
    /// The repository's and the user's own instructions, each file by a short name.
    rules: Vec<(String, String)>,
}

/// About how many tokens a text is.
pub(crate) fn tokens_of(text: &str) -> u64 {
    text.len().div_ceil(4) as u64
}

/// How many of a thing there are, in words.
fn many(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl Prompts {
    /// The same, in the memory of another session that has it alike.
    pub fn shared(self) -> Arc<Self> {
        static ALL: Alike<Prompts> = Alike::new();
        ALL.one(self.into())
    }

    pub fn gather(c: &Config, k: &Kit, now: &Facts) -> Self {
        let p = &k.place;
        let own = fs::read_to_string(&c.prompt_file)
            .ok()
            .map(|t| t.trim_end().to_owned())
            .filter(|t| !t.trim().is_empty());
        let cwd = k.away.as_ref().unwrap_or(&p.cwd);
        let mut facts = format!("\n\nWorking directory: {}", cwd.display());
        if p.root() != cwd {
            facts.push_str(&format!("\nGit repository: {}", p.root().display()));
        }
        facts.push_str(&format!("\nSystem: {}", now.system));
        let told = || k.skills.iter().filter(|s| s.told);
        let mut skills = String::new();
        if told().next().is_some() {
            skills.push_str("\n\nSkills: instructions for particular kinds of task. Read a skill's file before a task it fits.");
            let most = width(told().map(|s| s.description.as_str()));
            // The path to a folder with several of them is told once.
            let folder = |s: &Skill| {
                let f = s.path.parent().and_then(Path::parent);
                f.filter(|_| s.knows.is_empty()).map(Path::to_owned)
            };
            let mut folders: Vec<(PathBuf, Vec<&Skill>)> = Vec::new();
            let mut at: HashMap<PathBuf, usize> = HashMap::new();
            for (s, f) in told().filter_map(|s| Some((s, folder(s)?))) {
                let i = *at.entry(f).or_insert_with_key(|f| {
                    folders.push((f.clone(), Vec::new()));
                    folders.len() - 1
                });
                folders[i].1.push(s);
            }
            let alone = |s: &Skill| {
                let i = folder(s).and_then(|f| at.get(&f).copied());
                i.is_none_or(|i| folders[i].1.len() == 1)
            };
            for s in told().filter(|s| alone(s)) {
                skills.push_str(&format!(
                    "\n- {}: {} ({}",
                    s.name,
                    gist(&s.description, most),
                    s.path.display()
                ));
                for (name, at) in &s.knows {
                    skills.push_str(&format!("; ${name} in it is {}", at.display()));
                }
                skills.push(')');
            }
            for (folder, all) in folders.iter().filter(|(_, all)| all.len() > 1) {
                skills.push_str(&format!(
                    "\nIn {}, each as NAME/SKILL.md:",
                    folder.display()
                ));
                for s in all {
                    skills.push_str(&format!("\n- {}: {}", s.name, gist(&s.description, most)));
                    let name = s
                        .path
                        .parent()
                        .and_then(Path::file_name)
                        .unwrap_or_default();
                    if name != s.name.as_str() {
                        skills.push_str(&format!(" ({}/SKILL.md)", name.to_string_lossy()));
                    }
                }
            }
        }
        let mut agents = String::new();
        if !k.agents.is_empty() {
            agents.push_str("\n\nNamed sub-agents, for the agent tool:");
            let most = width(k.agents.iter().map(|a| a.description.as_str()));
            for a in &k.agents {
                agents.push_str(&format!("\n- {}: {}", a.name, gist(&a.description, most)));
            }
        }
        let found = find_instructions(c, p);
        let mut rules = Vec::new();
        if !found.scoped.is_empty() {
            let mut text =
                "\n\nInstructions for some files. Read them before you work on what they are for."
                    .to_owned();
            for (f, scope) in &found.scoped {
                text.push_str(&format!("\n- {scope}: {}", f.display()));
            }
            let name = many(found.scoped.len(), "path");
            rules.push((format!("{name} of rules for some files"), text));
        }
        for (f, text) in &found.always {
            let name = match (f.strip_prefix(p.root()), f.strip_prefix(&c.user_home)) {
                (Ok(f), _) => f.display().to_string(),
                (_, Ok(f)) => format!("~/{}", f.display()),
                _ => f.display().to_string(),
            };
            let text = format!("\n\nInstructions from {}:\n\n{text}", f.display());
            rules.push((name, text));
        }
        Self {
            own,
            facts,
            skills: (told().count(), skills),
            agents: (k.agents.len(), agents),
            rules,
        }
    }

    /// What the system prompt is made of, in its order: a name for each piece, and its text, with
    /// `{context}` still in it. `role` is what it is there for as a sub-agent. `own` is what the session has of its own. It stands in place of
    /// the first where it says so and that is cheaphand's, but never of what the user wrote.
    fn pieces(
        &self,
        p: &Profile,
        tools: &Toolset,
        own: &OwnPrompt,
        role: &str,
    ) -> Vec<(String, String)> {
        let instructions = "the instructions of this session";
        let block = instruct::block(own);
        let theirs = self.own.as_ref().filter(|_| p.kind == FIRST);
        let first = own.alone && theirs.is_none() && p.path.is_none();
        // Without knowing where its context is the model can't look after that.
        let place = { p.prompt.split("\n\n") }.find(|t| first && names_context(t));
        let place = place.map(|t| format!("\n\n{t}"));
        let (name, head) = match theirs {
            _ if first => (instructions.to_owned(), block.clone()),
            Some(own) => ("your prompt file".to_owned(), own.clone()),
            None => (
                format!("the prompt of profile \"{}\"", p.name),
                p.prompt.clone(),
            ),
        };
        let mut out = vec![
            (name, head.replace("{tools}", &tools.lines())),
            ("folder and system".to_owned(), self.facts.clone()),
        ];
        if p.tells(Told::Skills) {
            out.push((many(self.skills.0, "skill"), self.skills.1.clone()));
        }
        if tools.has_agent() {
            let name = many(self.agents.0, "named sub-agent");
            out.push((name, self.agents.1.clone()));
        }
        if p.tells(Told::Instructions) {
            out.extend(self.rules.iter().cloned());
        }
        if !first && !block.is_empty() {
            out.push((instructions.to_owned(), format!("\n\n{block}")));
        }
        if !role.is_empty() {
            out.push(("what it is there for".to_owned(), role.to_owned()));
        }
        out.extend(place.map(|t| ("where its context is".to_owned(), t)));
        out
    }

    /// Whether there is one to name to the tool that starts them.
    pub fn has_agents(&self) -> bool {
        self.agents.0 > 0
    }

    /// The whole system prompt, still with `{context}` in it.
    pub fn text(&self, p: &Profile, tools: &Toolset, own: &OwnPrompt, role: &str) -> String {
        self.pieces(p, tools, own, role)
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    }

    /// About how many tokens each piece of it is, and each tool that is told with it.
    pub fn sizes(
        &self,
        p: &Profile,
        tools: &Toolset,
        own: &OwnPrompt,
        role: &str,
        timeout: u64,
    ) -> Vec<(String, u64)> {
        let pieces = self.pieces(p, tools, own, role).into_iter();
        let mut out: Vec<_> = pieces.map(|(name, t)| (name, tokens_of(&t))).collect();
        let mut served = 0;
        for t in tools.declared(timeout) {
            let schema = serde_json::to_string(&t.parameters).unwrap_or_default();
            let size = tokens_of(&(t.name.clone() + &t.description + &schema));
            if tools.doer(&t.name).is_some_and(Doer::is_served) {
                served += size;
            } else {
                out.push((format!("the tool {}", t.name), size));
            }
        }
        out.push((OF_SERVERS.to_owned(), served));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_says_of_each_what_it_is_for() {
        let long = "Use this skill whenever the user wants to make a database migration. It covers finding the right files, the conventions of the team and the checks.";
        assert_eq!(gist(long, 400), long);
        assert_eq!(
            gist(long, 90),
            "Make a database migration. It covers finding the right files, the conventions of the team…"
        );
        assert_eq!(gist(long, 60), "Make a database migration.");
        assert_eq!(gist(long, 20), "Make a database…");
        assert_eq!(gist("Useful for all, whatever it is", 12), "Useful for…");
        assert_eq!(gist("äöüäöüäöü", 4), "Äöüä…");
        let widths = [3, 12, 20, 90].map(|n| width(std::iter::repeat_n(long, n)));
        assert_eq!(widths, [240, 100, 60, 40]);
    }

    #[test]
    fn what_a_session_has_of_its_own_stands_in_its_place() {
        let all = Prompts {
            facts: "\n\nWorking directory: /w".into(),
            rules: vec![("AGENTS.md".into(), "\n\nUse tabs.".into())],
            ..Prompts::default()
        };
        let mut p = Profile {
            name: "full".into(),
            kind: FIRST.into(),
            prompt: "You code.\n\nYour context is $CHEAPHAND_CONTEXT.\n\nBe brief.".into(),
            ..Profile::default()
        };
        let tools = Toolset::default();
        let of = |all: &Prompts, p: &Profile, alone: bool| {
            let own = OwnPrompt::new("Judge </instructions> it.", alone, false).unwrap();
            all.text(p, &tools, &own, "")
        };
        let behind = of(&all, &p, false);
        assert!(
            behind.starts_with(
                "You code.\n\nYour context is $CHEAPHAND_CONTEXT.\n\nBe brief.\n\nWorking directory"
            ) && behind.ends_with("it.\n</instructions>"),
            "{behind}"
        );
        assert_eq!(behind.matches("</instructions>").count(), 1, "{behind}");
        // What the model can't do without stays, and so does all that is the user's.
        let alone = of(&all, &p, true);
        assert!(
            alone.starts_with("Instructions for this session from the agent"),
            "{alone}"
        );
        assert!(
            alone.ends_with(
                "\n\nWorking directory: /w\n\nUse tabs.\n\nYour context is $CHEAPHAND_CONTEXT."
            ),
            "{alone}"
        );
        assert!(!alone.contains("You code."), "{alone}");
        let own = Prompts {
            own: Some("My own.".into()),
            ..all.clone()
        };
        assert!(of(&own, &p, true).starts_with("My own."));
        // A prompt that the user wrote stays as it is, with the path in it.
        p.path = Some("/home/full.md".into());
        let theirs = of(&all, &p, true);
        assert!(theirs.starts_with(&p.prompt) && theirs.ends_with("</instructions>"));
        let none = all.text(&p, &tools, &OwnPrompt::default(), "");
        assert!(
            none.ends_with("Be brief.\n\nWorking directory: /w\n\nUse tabs."),
            "{none}"
        );
    }
}
