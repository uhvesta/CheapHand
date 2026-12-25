//! The settings as this window shows them: the ones that people change first, in its own words, and
//! under that all others as the server tells of them.

use cheaphand_protocol::{SettingKind, SettingView};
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

type Said = (&'static str, &'static str, &'static str, Choices);
type Choices = &'static [(&'static str, &'static str)];

const FEW: &[(&str, &[Said])] = &[
    (
        "New sessions",
        &[
            ("model", "Model", "", &[]),
            (
                "effort",
                "How hard it thinks",
                "For models that let you choose.",
                &[
                    ("", "Its own way"),
                    ("low", "Low"),
                    ("medium", "Medium"),
                    ("high", "High"),
                ],
            ),
            (
                "permissions",
                "Runs without asking",
                "",
                &[
                    ("ask", "Only reading"),
                    ("edits", "Edits too"),
                    ("auto", "What fits your ask"),
                    ("all", "Everything"),
                    ("never", "Reading, and never asks"),
                ],
            ),
            (
                "mode",
                "Begins with",
                "",
                &[
                    ("chat", "Chat"),
                    ("plan", "A plan"),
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
                "What tools did",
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
                "Tell you",
                "",
                &[
                    ("away", "While you're elsewhere"),
                    ("always", "Always"),
                    ("off", "Never"),
                ],
            ),
            (
                "notify_on",
                "About",
                "",
                &[
                    ("done", "Finished"),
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
                "Summarize them by itself",
                "So that they can go on.",
                &[],
            ),
            (
                "compact_at",
                "Once this full",
                "More settings also take a share such as 60%, or tokens such as 400k.",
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

/// Where the rest goes, by key, with a name that people know.
const MORE: &[(&str, &[(&str, &str)])] = &[
    (
        "Safety",
        &[
            ("sandbox", "Keep commands in a sandbox"),
            ("sandbox_network", "Let the sandbox use the network"),
            ("allow", "Always runs"),
            ("ask", "Always asks"),
            ("deny", "Never runs"),
            ("trusted", "Trusted folders"),
            ("snapshots", "Remember files before each message"),
        ],
    ),
    (
        "Agent",
        &[
            ("questions", "Let it ask you things"),
            ("agents", "Let it use sub-agents"),
            ("agent_depth", "Levels of sub-agents"),
            ("plan_model", "Model for plans"),
            ("judge_model", "Model that checks commands"),
            ("autopilot_turns", "Autopilot goes on by itself, times"),
            ("goal_turns", "Most turns for a goal"),
            ("most_credits", "Most AI credits at a stretch"),
            ("bash_timeout", "Seconds a command may run"),
            ("output_limit", "Bytes of output it reads"),
        ],
    ),
    (
        "Prompt and context",
        &[
            ("profile", "Profile"),
            ("profile_rules", "Profiles by model"),
            ("prompt_file", "A prompt of your own"),
            ("compact_at", "Summarize once this full"),
            ("compact_rules", "The same by model"),
            ("compact_keep", "Every summary keeps"),
        ],
    ),
    (
        "Skills, plugins and servers",
        &[
            ("skill_dirs", "More folders of skills"),
            ("skills_off", "Skills switched off"),
            ("plugins", "More plugins"),
            ("plugins_off", "Plugins switched off"),
            ("mcp_servers", "MCP servers"),
            ("tools", "More of Copilot's tools"),
        ],
    ),
    (
        "This computer",
        &[
            ("machines", "Other machines"),
            ("notify_command", "Command for each notification"),
            ("provider", "A model provider of your own"),
            ("runtime", "Copilot runtime"),
        ],
    ),
    (
        "In the terminal",
        &[
            ("editor_mode", "Keys of the message box"),
            ("status_command", "Command for the status line"),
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
/// under more.
pub fn parts(c: &Chat) -> Vec<Part> {
    let all = &c.settings.settings;
    let find = |key: &str| all.iter().find(|s| s.key == key);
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
        let there = lines.iter().filter_map(|(key, says)| {
            named.push(key);
            Some(line(find(key)?, says))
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
