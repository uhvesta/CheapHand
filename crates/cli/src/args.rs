//! The command line.

use std::ffi::OsString;
use std::path::PathBuf;

use cheaphand_protocol::{AgentMode, Permissions};
use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

/// A lean coding agent on the Copilot runtime.
///
/// Without a command it talks to you in this folder. Settings are in ~/.cheaphand/config.json.
#[derive(Debug, Parser)]
#[command(name = "cheaphand", version = cheaphand_protocol::VERSION, args_conflicts_with_subcommands = true)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub verb: Option<Verb>,
    #[command(flatten)]
    pub task: Task,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum Output {
    /// The answer alone.
    #[default]
    Text,
    /// One JSON object at the end: the answer, whether it went well, and what it used.
    Json,
    /// Every event as a JSON line while it happens.
    Stream,
}

#[derive(Debug, Args)]
pub(crate) struct Task {
    /// The first message
    pub message: Vec<String>,

    /// Do one task and print the answer. What is piped in goes along, or is the message with -
    #[arg(short, long, value_name = "MESSAGE", conflicts_with = "message")]
    pub print: Option<String>,
    /// What -p prints
    #[arg(
        long,
        value_name = "FORMAT",
        default_value = "text",
        hide_default_value = true
    )]
    pub output: Output,
    /// The same as --output stream
    #[arg(long, hide = true)]
    pub json: bool,

    /// Go on with the last session here
    #[arg(short = 'c', long = "continue", conflicts_with = "resume")]
    pub go_on: bool,
    /// Go on with a session, which the start of its ID names; without one, pick from the list of all
    #[arg(short, long, value_name = "ID", num_args = 0..=1, default_missing_value = "")]
    pub resume: Option<String>,

    /// The model to use
    #[arg(
        short,
        long,
        value_name = "NAME",
        default_value = "",
        hide_default_value = true
    )]
    pub model: String,
    /// How hard the model thinks, for one that offers it
    #[arg(
        long,
        value_name = "LEVEL",
        default_value = "",
        hide_default_value = true
    )]
    pub effort: String,

    /// chat, plan (look around and write a plan first) or autopilot (go on until it is done)
    #[arg(long, value_name = "MODE")]
    pub mode: Option<AgentMode>,
    /// The same as --mode plan
    #[arg(long, conflicts_with = "mode")]
    pub plan: bool,
    /// The same as --mode autopilot
    #[arg(long, conflicts_with_all = ["mode", "plan"])]
    pub autopilot: bool,
    /// Work until this is met, checked after each turn
    #[arg(long, value_name = "GOAL", conflicts_with_all = ["message", "print"])]
    pub goal: Option<String>,
    /// Follow the instructions of this named agent
    #[arg(
        long,
        value_name = "NAME",
        default_value = "",
        hide_default_value = true
    )]
    pub agent: String,
    /// Go by this profile: its prompt and its tools
    #[arg(
        long,
        value_name = "NAME",
        default_value = "",
        hide_default_value = true
    )]
    pub profile: String,
    /// Work on a branch of this name in a folder of its own, beside the repository
    #[arg(short, long, value_name = "BRANCH", conflicts_with_all = ["go_on", "resume"])]
    pub worktree: Option<String>,
    /// How many turns autopilot or a goal may take by itself, 0 for no limit
    #[arg(long, value_name = "N")]
    pub max_turns: Option<u64>,

    /// How many AI credits each message, or a goal, may use before it wraps up, 0 for no limit
    #[arg(long, value_name = "N")]
    pub max_credits: Option<u64>,
    /// What runs without asking: ask, edits, auto, all or never
    #[arg(long, value_name = "MODE")]
    pub permissions: Option<Permissions>,
    /// Run every tool call without asking: the same as --permissions all
    #[arg(long, conflicts_with = "permissions")]
    pub yolo: bool,
    /// Let this run without asking, such as 'bash(npm test:*)' or server/tool
    #[arg(long, value_name = "RULE")]
    pub allow: Vec<String>,
    /// Always ask about this
    #[arg(long, value_name = "RULE")]
    pub ask: Vec<String>,
    /// Never run this
    #[arg(long, value_name = "RULE")]
    pub deny: Vec<String>,
    /// Another folder that belongs to the work
    #[arg(long = "add-dir", value_name = "DIR")]
    pub dirs: Vec<PathBuf>,

    /// Work on another machine: user@box, or user@box:FOLDER. ssh takes you there
    #[arg(long, value_name = "HOST", conflicts_with = "connect")]
    pub host: Option<String>,
    /// Work through a port or socket that you forwarded to a server's own
    #[arg(long, value_name = "PORT|PATH")]
    pub connect: Option<String>,

    /// Load what this folder brings (instructions, skills, plugins, hooks, MCP) from now on
    #[arg(long, global = true)]
    pub trust: bool,
    /// Work in DIR
    #[arg(short = 'C', long = "cd", value_name = "DIR", global = true)]
    pub dir: Option<PathBuf>,
}

impl Task {
    /// The session that is named to go on with.
    pub fn named(&self) -> Option<&str> {
        self.resume.as_deref().filter(|id| !id.is_empty())
    }

    /// Whether one is to be picked from the list.
    pub fn lists(&self) -> bool {
        self.resume.as_deref() == Some("")
    }

    pub fn agent_mode(&self) -> Option<AgentMode> {
        match (self.plan, self.autopilot) {
            (true, _) => Some(AgentMode::Plan),
            (_, true) => Some(AgentMode::Autopilot),
            _ => self.mode,
        }
    }

    pub fn permission_mode(&self) -> Option<Permissions> {
        if self.yolo {
            Some(Permissions::All)
        } else {
            self.permissions
        }
    }

    pub fn format(&self) -> Output {
        if self.json {
            Output::Stream
        } else {
            self.output
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum Verb {
    /// Run the local server alone, for other front ends (a session starts it by itself)
    Serve {
        /// Exit once nobody needs the server
        #[arg(long)]
        leave: bool,
        /// Listen on this port of this machine as well, for one that is forwarded by hand. It wants
        /// the token in ~/.cheaphand/token
        #[arg(long, value_name = "N")]
        port: Option<u16>,
    },
    /// Join the input and output to the server here, for a cheaphand on another machine
    #[command(hide = true)]
    Bridge,
    /// Say where names in code are defined, for the server
    #[command(hide = true)]
    Names,
    /// End the server and every session in it
    Stop,
    /// Sign in to GitHub Copilot, if no GitHub sign-in is found by itself
    Login,
    /// Install the Copilot runtime cheaphand needs (from npm)
    Setup,
    /// Look for what is missing, and print what a bug report needs
    Doctor,
    /// This folder's sessions
    Sessions {
        #[command(subcommand)]
        change: Option<SessionsChange>,
        /// Those of every folder
        #[arg(long)]
        all: bool,
    },
    /// The skills there are here, on and off
    #[command(alias = "skill")]
    Skills {
        #[command(subcommand)]
        change: Option<PluginChange>,
    },
    /// The MCP servers a session here starts
    Mcp {
        #[command(subcommand)]
        change: Option<McpChange>,
    },
    /// The plugins there are here, on and off
    #[command(alias = "plugins")]
    Plugin {
        #[command(subcommand)]
        change: Option<PluginChange>,
    },
    /// Use what you have set up in Copilot CLI, Claude Code or Antigravity here too
    #[command(alias = "use")]
    UseConfig {
        /// copilot, claude or agy. Without one it tells which of them are used
        name: Option<String>,
        /// off uses nothing of it any more
        #[arg(value_parser = ["on", "off", "show"])]
        how: Option<String>,
        /// Say yes to all that is shown
        #[arg(long, short)]
        yes: bool,
    },
    /// The settings, one of them, or a change to it
    Config {
        key: Option<String>,
        value: Vec<String>,
    },
    /// The tree of sessions that have an intent, with how far each is
    #[command(alias = "todo")]
    Intents {
        /// All that is known of it, as JSON
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        change: Option<OfIntents>,
    },
    /// The models your account can use
    Models,
    /// The system prompt of a session here
    Prompt {
        /// With this profile, and not the one for the model in the settings
        #[arg(
            long,
            value_name = "NAME",
            default_value = "",
            hide_default_value = true
        )]
        profile: String,
    },
    /// The profiles, or the whole file of one, to copy and change
    #[command(alias = "profile")]
    Profiles { name: Option<String> },
    /// For the agent of a session: send the change here to its user, to review it
    Review {
        /// As short as that of a pull request; without one the review keeps its own
        #[arg(
            long,
            value_name = "TEXT",
            default_value = "",
            hide_default_value = true
        )]
        title: String,
        /// A description in Markdown (- reads it from standard input)
        #[arg(long, value_name = "TEXT", allow_hyphen_values = true)]
        body: Option<String>,
        /// The branch it is to go into, if that isn't the main one
        #[arg(
            long,
            value_name = "BRANCH",
            default_value = "",
            hide_default_value = true
        )]
        base: String,
    },
    /// Completions for a shell
    Completions { shell: Shell },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SessionsChange {
    /// Find what was said in the sessions of every folder, those of Copilot CLI too
    Find {
        /// Words, "a phrase", in:FOLDER, title:WORD, after:DAY, before:DAY, from:copilot or
        /// from:cheaphand. Without words it is the latest sessions
        what: Vec<String>,
        /// How many sessions to tell of
        #[arg(short = 'n', value_name = "COUNT")]
        most: Option<usize>,
    },
    /// Read what was said in a session, one of Copilot CLI too
    Read {
        /// The start of its id, or its title. ID#N is a place in it, as find names them
        session: String,
        /// Only the places with these words
        words: Vec<String>,
        /// All that was said there, and not only its end
        #[arg(long, conflicts_with = "words")]
        all: bool,
        /// How many places to tell of
        #[arg(short = 'n', value_name = "COUNT")]
        most: Option<usize>,
    },
    /// Delete sessions and all that was said in them
    Remove {
        /// The start of an id is enough
        #[arg(required_unless_present = "older")]
        id: Vec<String>,
        /// All that weren't used for so many days, in every folder
        #[arg(long, value_name = "DAYS", conflicts_with = "id")]
        older: Option<u64>,
    },
    /// For the agent of a session: put away what it handed off or started and no longer needs
    Archive {
        /// Its id or its title
        #[arg(required = true)]
        session: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum McpChange {
    List,
    /// Copy the servers that are set up for you in Copilot CLI and Claude Code
    Import,
    /// Add a server: a command with its arguments, or an address
    Add {
        name: String,
        /// A variable for the command, as NAME=VALUE ($NAME in VALUE is read from the environment)
        #[arg(short, long, value_name = "NAME=VALUE")]
        env: Vec<String>,
        /// A header for the address, as NAME: VALUE
        #[arg(short = 'H', long, value_name = "NAME: VALUE")]
        header: Vec<String>,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Take a server out of the settings
    Remove {
        name: String,
    },
    /// Turn a server on again, by its name, or all but those that are off one by one
    #[command(alias = "enable")]
    On {
        /// Its name, or all
        name: String,
    },
    /// Turn a server off for good, wherever it comes from, or all of them
    #[command(alias = "disable")]
    Off {
        /// Its name, or all
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum PluginChange {
    List,
    /// Add one: a folder, a Git address, OWNER/REPO[:PATH] on GitHub, or NAME@ and a marketplace
    #[command(alias = "install")]
    Add {
        source: String,
    },
    /// Fetch one again from where it came from, or all of them
    Update {
        name: Option<String>,
    },
    #[command(alias = "uninstall")]
    Remove {
        name: String,
    },
    /// Let new sessions load it again
    #[command(alias = "enable")]
    On {
        name: String,
    },
    /// Keep it, and don't load it
    #[command(alias = "disable")]
    Off {
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum OfIntents {
    /// For the agent of a session: lay out a goal there as drafts, as the skill lay-out says
    Lay {
        /// - reads it from standard input
        #[arg(value_parser = ["-"])]
        from: String,
    },
}

/// The words of the command line. One that begins like a command and goes on is a message, as in
/// `cheaphand stop the timer when the page closes`. A folder may have a name that isn't UTF-8.
pub(crate) fn words(argv: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    const ALONE: [&str; 12] = [
        "bridge", "help", "serve", "stop", "login", "setup", "doctor", "sessions", "skills",
        "models", "prompt", "review",
    ];
    let mut out: Vec<_> = argv.into_iter().collect();
    let word = |n: usize| out.get(n).map(|w| w.to_string_lossy());
    let two = word(1).zip(word(2));
    const OF_SKILLS: [&str; 6] = ["list", "add", "update", "remove", "on", "off"];
    let own = |a: &str, b: &str| {
        b.starts_with('-')
            || (a == "sessions" && matches!(b, "find" | "read" | "remove" | "archive"))
            || (a == "skills" && OF_SKILLS.contains(&b))
    };
    if two.is_some_and(|(a, b)| ALONE.contains(&&*a) && !own(&a, &b)) {
        out.insert(1, "--".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    fn parse(line: &str) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(words(line.split(' ').map(OsString::from)))
    }

    #[test]
    fn the_command_line_makes_sense() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_message_may_begin_like_a_command() {
        assert!(matches!(
            parse("cheaphand stop").unwrap().verb,
            Some(Verb::Stop)
        ));
        let c = parse("cheaphand stop the timer").unwrap();
        assert!(c.verb.is_none() && c.task.message == ["stop", "the", "timer"]);
        let c = parse("cheaphand review the timer").unwrap();
        assert!(c.verb.is_none() && c.task.message.len() == 3);
        assert!(matches!(
            parse("cheaphand review --title x --body -").unwrap().verb,
            Some(Verb::Review { body: Some(b), .. }) if b == "-"
        ));
        let c = parse("cheaphand -m x fix it").unwrap();
        assert_eq!((c.task.model.as_str(), c.task.message.len()), ("x", 2));
        assert!(matches!(
            parse("cheaphand sessions --all").unwrap().verb,
            Some(Verb::Sessions { all: true, .. })
        ));
    }

    #[test]
    fn modes_and_their_short_forms() {
        let t = |l: &str| parse(l).unwrap().task;
        assert_eq!(t("cheaphand --plan").agent_mode(), Some(AgentMode::Plan));
        assert_eq!(
            t("cheaphand --yolo --autopilot x").permission_mode(),
            Some(Permissions::All)
        );
        assert_eq!(
            t("cheaphand --permissions edits").permission_mode(),
            Some(Permissions::Edits)
        );
        assert_eq!(t("cheaphand --allow a --allow b").allow, ["a", "b"]);
        assert!(parse("cheaphand --permissions yes").is_err());
        assert!(parse("cheaphand --plan --autopilot").is_err());
    }

    #[test]
    fn a_server_with_arguments_of_its_own() {
        let c = parse("cheaphand mcp add files -e A=b npx -y some-server --root /").unwrap();
        let Some(Verb::Mcp {
            change: Some(McpChange::Add {
                name, env, command, ..
            }),
        }) = c.verb
        else {
            panic!()
        };
        assert_eq!((name.as_str(), env.len()), ("files", 1));
        assert_eq!(command, ["npx", "-y", "some-server", "--root", "/"]);
    }
}
