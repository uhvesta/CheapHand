//! The lists of what a session has: modes and rules, servers, background commands, schedules.

use cheaphand_protocol::{AgentMode, Command, Keep, Permissions, Rule, Verdict};
use cheaphand_text::{duration, first_line, plural, span, tilde};

use super::Chat;
use crate::entry::Body;
use crate::menu::{Item, Menu, Pick};

fn verdict(v: Verdict) -> &'static str {
    match v {
        Verdict::Allow => "allow",
        Verdict::Ask => "ask",
        Verdict::Deny => "deny",
    }
}

fn now(is: bool, about: &str) -> String {
    if is {
        format!("{about}  (now)")
    } else {
        about.to_owned()
    }
}

impl Chat {
    fn kept_in(&self, k: Keep) -> String {
        match k {
            Keep::Session => "in this session".to_owned(),
            Keep::Project => self.covers(),
            Keep::User => "everywhere".to_owned(),
        }
    }

    /// Where a rule holds that is kept for this place: the repository, or the folder that is in
    /// none.
    pub fn covers(&self) -> String {
        let f = &self.folder;
        let root = [&f.main, &f.root, &self.cwd];
        let root = root
            .into_iter()
            .find(|r| !r.is_empty())
            .map_or("", String::as_str);
        if self.folder.space || root.is_empty() {
            return "in this session's folder".to_owned();
        }
        format!("in {}", tilde(root, &self.home))
    }

    pub(super) fn offer_modes(&mut self) {
        let about = |m| match m {
            AgentMode::Chat => "it does what you ask, and stops",
            AgentMode::Plan => "it looks around and writes a plan first",
            AgentMode::Autopilot => "it goes on by itself until the task is done",
        };
        let mode = self.mode;
        let items = AgentMode::ALL
            .map(|m| Item::new(m.name(), now(m == mode, about(m)), Pick::Mode(m)))
            .to_vec();
        self.menu = Some(Menu::new("How it works", items).starting(|p| *p == Pick::Mode(mode)));
    }

    /// The permission modes and the rules.
    pub(super) fn offer_permissions(&mut self) {
        let mode = self.permissions;
        let mut items: Vec<_> = Permissions::ALL
            .map(|p| Item::new(p.name(), now(p == mode, p.about()), Pick::Permissions(p)))
            .into();
        for r in &self.rules {
            let label = format!("{} {}", verdict(r.verdict), r.rule);
            items.push(Item::new(
                label,
                self.kept_in(r.keep),
                Pick::Rule(r.clone()),
            ));
        }
        let about = vec![format!(
            "Rules come before the mode: /allow RULE, /ask RULE and /deny RULE add one, such as /allow bash(npm test:*). With project before the rule it is kept {}, with everywhere for all.",
            self.covers()
        )];
        self.menu = Some(
            Menu::new("What runs without asking", items)
                .about(about)
                .for_all(self.permissions_of_others())
                .starting(|p| *p == Pick::Permissions(mode)),
        );
    }

    pub(super) fn offer_rule(&mut self, r: Rule) {
        let title = format!(
            "{} {}, {}",
            verdict(r.verdict),
            r.rule,
            self.kept_in(r.keep)
        );
        let items = vec![
            Item::new("Take it away", "", Pick::Forget(r)),
            Item::new("Leave it", "", Pick::Nothing),
        ];
        self.menu = Some(Menu::new(title, items));
    }

    /// `/allow`, `/ask` and `/deny`.
    pub(super) fn name_rule(&mut self, v: Verdict, rest: &str) {
        let (first, more) = rest.split_once(' ').unwrap_or((rest, ""));
        let (keep, rule) = match first {
            "project" => (Keep::Project, more.trim()),
            "everywhere" | "user" => (Keep::User, more.trim()),
            _ => (Keep::Session, rest),
        };
        if rule.is_empty() {
            return self.error(format!(
                "Give it a rule: /{} [project|everywhere] RULE, such as bash(npm test:*) or server/tool.",
                verdict(v)
            ));
        }
        self.tell(Command::Rule {
            verdict: v,
            rule: rule.to_owned(),
            keep,
            remove: false,
        });
        self.show_when_told(super::Shows::Rules, Command::Rules);
    }

    // ------------------------------------------------------------ MCP servers

    pub(super) fn offer_servers(&mut self) {
        if self.servers.is_empty() {
            let text = if self.folder.mcp_servers.is_empty() {
                "No MCP servers are set up here. Add one in a shell with cheaphand mcp add NAME COMMAND."
            } else {
                "The MCP servers start with your first message."
            };
            return self.note(text);
        }
        let items = self
            .servers
            .iter()
            .map(|s| {
                let hint = match s.status.as_str() {
                    "connected" => plural(s.tools.len(), "tool"),
                    "needs-auth" => "wants you to sign in".to_owned(),
                    "failed" if !s.error.is_empty() => {
                        format!("failed: {}", first_line(&s.error, 100))
                    }
                    "pending" => "starting".to_owned(),
                    "disabled" => "off".to_owned(),
                    other => other.to_owned(),
                };
                Item::new(s.name.clone(), hint, Pick::Server(s.name.clone()))
            })
            .collect();
        self.menu = Some(Menu::new("MCP servers", items));
    }

    pub(super) fn offer_server(&mut self, name: &str) {
        let Some(s) = self.servers.iter().find(|s| s.name == name) else {
            return;
        };
        let mut items = Vec::new();
        if s.status == "needs-auth" {
            items.push(Item::new(
                "Sign in",
                "opens in your browser",
                Pick::ServerLogin(name.to_owned()),
            ));
        }
        if !s.tools.is_empty() {
            items.push(Item::new(
                "See its tools",
                plural(s.tools.len(), "tool"),
                Pick::ServerTools(name.to_owned()),
            ));
        }
        let off = s.status == "disabled";
        items.push(Item::new(
            if off { "Turn it on" } else { "Turn it off" },
            "for this session",
            Pick::ServerSwitch(name.to_owned(), off),
        ));
        if !off && s.status != "connected" {
            items.push(Item::new(
                "Try again",
                "",
                Pick::ServerSwitch(name.to_owned(), true),
            ));
        }
        let about = if s.error.is_empty() {
            Vec::new()
        } else {
            vec![s.error.clone()]
        };
        self.menu = Some(Menu::new(name, items).about(about));
    }

    pub(super) fn tell_tools(&mut self, name: &str) {
        let Some(s) = self.servers.iter().find(|s| s.name == name) else {
            return;
        };
        let text = format!("Tools of {name}:\n  {}", s.tools.join("\n  "));
        self.note(text);
    }

    // ------------------------------------------------------------ what goes on by itself

    pub(super) fn offer_tasks(&mut self) {
        if self.tasks.is_empty() {
            return self.note("No command runs in the background.");
        }
        let items = self
            .tasks
            .iter()
            .map(|t| {
                let hint = format!("{}, {}", t.status, duration(t.ms));
                Item::new(first_line(&t.command, 80), hint, Pick::Task(t.id.clone()))
            })
            .collect();
        self.menu = Some(Menu::new("Commands in the background", items));
    }

    pub(super) fn offer_task(&mut self, id: &str) {
        let Some(t) = self.tasks.iter().find(|t| t.id == id) else {
            return self.flash("It has ended.");
        };
        let items = vec![
            Item::new(
                "See its output",
                "the last lines",
                Pick::TaskOutput(id.to_owned()),
            ),
            Item::new("Stop it", "", Pick::Kill(id.to_owned())),
        ];
        let about = vec![format!("Its output goes to {}", t.log)];
        self.menu = Some(Menu::new(first_line(&t.command, 80), items).about(about));
    }

    pub(super) fn show_output(&mut self, id: &str) {
        let Some(t) = self.tasks.iter().find(|t| t.id == id) else {
            return self.flash("It has ended.");
        };
        let log = t.log.replace('\'', "'\\''");
        self.tell(Command::Shell {
            command: format!("tail -n 200 '{log}'"),
            share: false,
        });
    }

    pub(super) fn offer_schedules(&mut self) {
        if self.schedules.is_empty() {
            return self.note("Nothing is scheduled. /every 10m MESSAGE sends one again and again, and /after 10m MESSAGE once.");
        }
        let items = self
            .schedules
            .iter()
            .map(|s| {
                let every = span(s.seconds);
                let hint = if s.once {
                    format!("once, after {every}")
                } else {
                    format!("every {every}")
                };
                Item::new(first_line(&s.text, 80), hint, Pick::Schedule(s.clone()))
            })
            .collect();
        self.menu = Some(Menu::new("Scheduled messages", items));
    }

    /// `/every` and `/after`.
    pub(super) fn schedule(&mut self, rest: &str, once: bool) {
        let (time, text) = rest.split_once(' ').unwrap_or((rest, ""));
        let text = text.trim();
        let Some(seconds) = seconds_of(time).filter(|_| !text.is_empty()) else {
            let name = if once { "after" } else { "every" };
            return self.error(format!(
                "Say when and what: /{name} 10m MESSAGE. Times are like 90s, 10m, 2h or 1h30m."
            ));
        };
        self.send(Command::Schedule {
            text: text.to_owned(),
            seconds,
            once,
        });
    }

    pub(super) fn offer_queue(&mut self) {
        if self.queue.is_empty() {
            return self.note(
                "No message waits. While the model works, Ctrl-Q sends one once the turn is over.",
            );
        }
        let items = self
            .queue
            .iter()
            .map(|q| Item::new(first_line(&q.text, 100), "", Pick::Unqueue(q.id)))
            .collect();
        self.menu = Some(Menu::new("Pick a message to take it back", items));
    }

    /// `/btw`.
    pub(super) fn ask_aside(&mut self, text: &str) {
        if text.is_empty() {
            return self.error("Ask something: /btw QUESTION. The conversation doesn't see it.");
        }
        if !self.ready {
            return self.flash("The session isn't open yet.");
        }
        let body = Body::Aside {
            question: text.to_owned(),
            answer: String::new(),
        };
        self.add(body).live = true;
        self.tell(Command::Btw {
            text: text.to_owned(),
        });
    }
}

/// The seconds in `90s`, `10m`, `2h` or `1h30m`. A number alone is minutes.
fn seconds_of(s: &str) -> Option<u64> {
    if let Ok(m) = s.parse::<u64>() {
        return m.checked_mul(60).filter(|m| *m > 0);
    }
    let mut total: u64 = 0;
    let mut number = String::new();
    for c in s.chars() {
        let unit = match c {
            '0'..='9' => {
                number.push(c);
                continue;
            }
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86_400,
            _ => return None,
        };
        let n: u64 = std::mem::take(&mut number).parse().ok()?;
        total = total.checked_add(n.checked_mul(unit)?)?;
    }
    (number.is_empty() && total > 0).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::seconds_of;

    #[test]
    fn times_are_read() {
        for (s, n) in [
            ("90s", Some(90)),
            ("10m", Some(600)),
            ("1h30m", Some(5400)),
            ("5", Some(300)),
            ("0m", None),
            ("10x", None),
            ("m", None),
            ("1h30", None),
            ("", None),
            ("99999999999999999999h", None),
        ] {
            assert_eq!(seconds_of(s), n, "{s}");
        }
    }
}
