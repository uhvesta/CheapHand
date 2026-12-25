//! The settings as this window shows them: the ones that people change first, in its own words, and
//! under that all others as the server tells of them.

use cheaphand_protocol::{Permissions, SettingKind, SettingView};
use cheaphand_view::Chat;

/// How a setting is changed here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// A switch.
    Flag(bool),
    /// One of a few, each as it is written and as it is said.
    Pick(Vec<(String, String)>),
    /// Any of a few.
    Some(Vec<(String, String)>),
    /// Text, a number or a list, which is written.
    Write,
    /// A list of its own opens for it.
    Open,
    /// It can only be changed in the file.
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub key: String,
    pub name: String,
    pub about: String,
    pub value: String,
    pub how: How,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    /// Only shows once more is asked for.
    pub more: bool,
    pub lines: Vec<Line>,
}

/// The settings that are this window's, and not those of the machine that a session is on.
pub const LOOKS: [&str; 2] = ["theme", "colorblind"];

/// What runs without asking, in the words that are used for it everywhere in the window.
pub const fn runs(p: Permissions) -> &'static str {
    match p {
        Permissions::Ask => "Asks first",
        Permissions::Edits => "Edits run",
        Permissions::Auto => "Auto-approve",
        Permissions::All => "Everything runs",
        Permissions::Never => "Never asks",
    }
}

type Said = (&'static str, &'static str, &'static str, Choices);
type Named = (&'static str, &'static str, Option<&'static str>);
type Choices = &'static [(&'static str, &'static str)];

const FEW: &[(&str, &[Said])] = &[
    (
        "New sessions",
        &[
            ("model", "Model", "", &[]),
            (
                "effort",
                "How hard the model thinks",
                "For models that let you choose.",
                &[
                    ("", "As it is made"),
                    ("low", "Low"),
                    ("medium", "Medium"),
                    ("high", "High"),
                ],
            ),
            (
                "permissions",
                "What runs without asking",
                "What only reads always does. With Auto-approve another model decides.",
                &[
                    ("ask", runs(Permissions::Ask)),
                    ("edits", runs(Permissions::Edits)),
                    ("auto", runs(Permissions::Auto)),
                    ("all", runs(Permissions::All)),
                    ("never", runs(Permissions::Never)),
                ],
            ),
            (
                "mode",
                "How a session begins",
                "Plan looks around and writes a plan first.",
                &[
                    ("chat", "Chat"),
                    ("plan", "Plan"),
                    ("autopilot", "Autopilot"),
                ],
            ),
        ],
    ),
    (
        "Look",
        &[
            (
                "theme",
                "Colors",
                "",
                &[
                    ("auto", "As the system"),
                    ("light", "Light"),
                    ("dark", "Dark"),
                ],
            ),
            (
                "colorblind",
                "Blue and orange for changes",
                "In place of green and red.",
                &[],
            ),
            (
                "details",
                "How much of a tool's work shows",
                "A click always opens the rest.",
                &[
                    ("folded", "One line"),
                    ("some", "A few lines"),
                    ("all", "All"),
                ],
            ),
            (
                "paste_pill",
                "Fold what you paste",
                "A click on the pill opens it. The model gets all of it.",
                &[
                    ("10", "From 10 lines"),
                    ("50", "From 50 lines"),
                    ("0", "Never"),
                ],
            ),
            (
                "show_credits",
                "What each turn took, under it",
                "In AI credits and tokens. Otherwise it shows when you point at the end of a turn, and /usage has it all.",
                &[],
            ),
            (
                "pair",
                "Follow what the agent writes",
                "An editor beside the conversation.",
                &[],
            ),
        ],
    ),
    (
        "Notifications",
        &[
            (
                "notify",
                "Notify you",
                "",
                &[
                    ("away", "While you're elsewhere"),
                    ("always", "Always"),
                    ("off", "Never"),
                ],
            ),
            (
                "notify_on",
                "What to notify you of",
                "",
                &[
                    ("done", "Finished work"),
                    ("question", "Questions"),
                    ("error", "Errors"),
                ],
            ),
        ],
    ),
    (
        "Long conversations",
        &[
            (
                "compact",
                "Summarize long conversations",
                "So that they can go on.",
                &[],
            ),
            (
                "compact_at",
                "Summarize once the context is this full",
                "Under more settings it can be any share, or a number of tokens.",
                &[
                    ("", "When it must"),
                    ("50%", "50%"),
                    ("65%", "65%"),
                    ("80%", "80%"),
                ],
            ),
        ],
    ),
];

/// Where the rest goes, by key, with a name that people know, and with what is said of it where the
/// server's words would only say the name again.
const MORE: &[(&str, &[Named])] = &[
    (
        "Safety",
        &[
            ("sandbox", "Keep commands in a sandbox", None),
            (
                "sandbox_network",
                "Let the sandbox use the network",
                Some(""),
            ),
            (
                "allow",
                "What always runs",
                Some("Rules, such as bash(npm test:*) or server/tool."),
            ),
            (
                "ask",
                "What is always asked about",
                Some("Rules like those above."),
            ),
            (
                "deny",
                "What never runs",
                Some("Rules like those above, whatever else is allowed."),
            ),
            (
                "trusted",
                "Trusted folders",
                Some("Their instructions, skills, plugins and servers are loaded."),
            ),
            (
                "snapshots",
                "Remember files before each message",
                Some("So that /rewind can bring them back."),
            ),
        ],
    ),
    (
        "Agent",
        &[
            ("questions", "Let the model ask you questions", Some("")),
            ("agents", "Let the model use sub-agents", Some("")),
            ("agent_depth", "Levels of sub-agents", None),
            ("plan_model", "Model for plans", None),
            (
                "side_model",
                "Model for side chats",
                Some("Left empty, the session's own."),
            ),
            (
                "judge_model",
                "Model that checks commands",
                Some("With Auto-approve. Left empty, the session's own."),
            ),
            (
                "autopilot_turns",
                "How often autopilot goes on by itself",
                Some("Before it stops for you. 0 is no limit."),
            ),
            (
                "goal_turns",
                "Turns for a goal at most",
                Some("Then it pauses. 0 is no limit."),
            ),
            (
                "most_credits",
                "AI credits for one message at most",
                Some("For autopilot and goals, which wrap up then. 0 is no limit."),
            ),
            (
                "bash_timeout",
                "Seconds a command may run",
                Some("When the model names no limit."),
            ),
            (
                "output_limit",
                "Bytes of a command's output for the model",
                Some(""),
            ),
        ],
    ),
    (
        "Prompt and context",
        &[
            ("profile", "Prompt and tools", None),
            ("profile_rules", "Prompt and tools, by model", None),
            ("prompt_file", "A prompt of your own", None),
            (
                "compact_at",
                "Summarize once the context is this full",
                Some("A share such as 60%, or tokens such as 400k. Left empty, when it must."),
            ),
            ("compact_rules", "Summarize sooner or later, by model", None),
            (
                "compact_keep",
                "What every summary keeps",
                Some("In your words."),
            ),
        ],
    ),
    (
        "Skills, plugins and servers",
        &[
            ("skill_dirs", "More folders of skills", Some("")),
            ("skills_off", "Skills switched off", Some("")),
            ("plugins", "More plugins", Some("Or folders of them.")),
            ("plugins_off", "Plugins switched off", Some("")),
            ("mcp_servers", "MCP servers", Some("")),
            ("tools", "More of Copilot's tools", None),
        ],
    ),
    (
        "This computer",
        &[
            (
                "machines",
                "Other machines",
                Some("Their sessions show beside those here."),
            ),
            ("notify_command", "Command for each notification", None),
            ("provider", "A model provider of your own", None),
            (
                "runtime",
                "Copilot runtime",
                Some("The path of the program, if it isn't to be cheaphand's own."),
            ),
        ],
    ),
    (
        "In the terminal",
        &[
            ("editor_mode", "Keys of the message box", None),
            ("status_command", "Command for the status line", None),
        ],
    ),
];

fn pairs(c: Choices) -> Vec<(String, String)> {
    let one = |(value, name): &(&str, &str)| ((*value).to_owned(), (*name).to_owned());
    c.iter().map(one).collect()
}

fn how(s: &SettingView) -> How {
    match (s.key.as_str(), s.kind) {
        ("model" | "machines" | "plugins_off" | "skills_off", _) => How::Open,
        ("trusted", _) | (_, SettingKind::Object) => How::File,
        (_, SettingKind::Flag) => How::Flag(s.value == "true"),
        _ => How::Write,
    }
}

/// All settings that the server tells of, each once, but for one that is picked first and written
/// under more. `own` are those of this computer.
pub fn parts(c: &Chat, own: &[SettingView]) -> Vec<Part> {
    let all = &c.settings.settings;
    let find = |key: &str| {
        let from = if LOOKS.contains(&key) { own } else { all };
        from.iter().find(|s| s.key == key)
    };
    let mut out = Vec::new();
    let mut named: Vec<&str> = Vec::new();
    for (name, lines) in FEW {
        let mut into = Vec::new();
        for (key, says, about, choices) in *lines {
            let Some(s) = find(key) else { continue };
            named.push(key);
            let mut choices = pairs(choices);
            let how = if *key == "notify_on" {
                How::Some(choices)
            } else if choices.is_empty() {
                how(s)
            } else {
                // One that was written by hand shows as well.
                if !choices.iter().any(|c| c.0 == s.value) {
                    choices.push((s.value.clone(), s.value.clone()));
                }
                How::Pick(choices)
            };
            let value = if *key == "model" && !s.value.is_empty() {
                c.short_name(&s.value)
            } else {
                s.value.clone()
            };
            into.push(Line {
                key: s.key.clone(),
                name: (*says).to_owned(),
                about: (*about).to_owned(),
                value,
                how,
            });
        }
        out.push(Part {
            name,
            more: false,
            lines: into,
        });
    }
    let line = |s: &SettingView, name: &str| Line {
        key: s.key.clone(),
        name: name.to_owned(),
        about: s.about.clone(),
        value: s.value.clone(),
        how: how(s),
    };
    for (name, lines) in MORE {
        let there = lines.iter().filter_map(|(key, says, about)| {
            named.push(key);
            let mut line = line(find(key)?, says);
            if let Some(about) = about {
                (*about).clone_into(&mut line.about);
            }
            Some(line)
        });
        out.push(Part {
            name,
            more: true,
            lines: there.collect(),
        });
    }
    let rest = all.iter().filter(|s| !named.contains(&s.key.as_str()));
    out.push(Part {
        name: "Others",
        more: true,
        lines: rest.map(|s| line(s, &s.key.replace('_', " "))).collect(),
    });
    out.retain(|p| !p.lines.is_empty());
    out
}

/// The list in `value` with `one` in it, or without it.
pub fn toggled(value: &str, one: &str) -> String {
    let had = value.split(',').map(str::trim).filter(|v| !v.is_empty());
    let mut now: Vec<&str> = had.collect();
    let len = now.len();
    now.retain(|v| *v != one);
    if now.len() == len {
        now.push(one);
    }
    now.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_gets_and_loses_one() {
        assert_eq!(toggled("done, error", "error"), "done");
        assert_eq!(toggled("done", "error"), "done, error");
        assert_eq!(toggled("", "error"), "error");
    }
}
