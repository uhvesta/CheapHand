//! The lists of what a session has: modes and rules, servers, background commands, schedules.

use cheaphand_protocol::{
    AgentMode, Command, Keep, McpServer, Permissions, Rule, TaskInfo, Verdict,
};
use cheaphand_text::{duration, first_line, plural, span, tilde};

use super::questions::plain_rule;
use super::{Chat, Shows};
use crate::menu::{Item, Menu, Pick};

fn verdict(v: Verdict) -> &'static str {
    match v {
        Verdict::Allow => "allow",
        Verdict::Ask => "ask",
        Verdict::Deny => "deny",
    }
}

/// What a rule does, before what it is about.
fn said(v: Verdict) -> &'static str {
    match v {
        Verdict::Allow => "Always run",
        Verdict::Ask => "Always ask about",
        Verdict::Deny => "Never run",
    }
}

/// The tools that a word alone means.
const TOOLS: &[&str] = &[
    "bash",
    "edits",
    "shell",
    "edit",
    "write",
    "read",
    "web_fetch",
    "web_search",
];

/// How a command begins, as rules see it: without its quotes. An error where no rule would fit it.
fn begins(text: &str) -> Result<String, &'static str> {
    // Some put the whole command into quotes.
    let of = |q: char| text.strip_prefix(q)?.strip_suffix(q);
    let whole = ['"', '\'', '`'].into_iter().find_map(of);
    let text = whole
        .filter(|t| t.contains(' ') && !t.contains(['"', '\'', '`']))
        .unwrap_or(text);
    let (mut out, mut quote) = (String::new(), None);
    let mut all = text.chars().peekable();
    while let Some(c) = all.next() {
        let runs = c == '`' || c == '$' && all.peek() == Some(&'(');
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None | Some('"'), '\\') => out.extend(all.next()),
            _ if runs && quote != Some('\'')
                || quote.is_none() && matches!(c, ';' | '&' | '|' | '<' | '>' | '\n') =>
            {
                return Err(
                    "A rule is about one command by itself, without signs such as && or | or >. Write one for each command.",
                );
            }
            (_, c) => out.push(c),
        }
    }
    if quote.is_some() {
        return Err("A quote in it has no end.");
    }
    if out.split_once('=').is_some_and(|(name, _)| is_name(name)) {
        return Err(
            "Begin with the program. What is set before it, as in X=1 make, is asked about.",
        );
    }
    Ok(out)
}

/// The rule in what the user wrote, which mostly is how a command begins.
fn rule_of(text: &str, is_server: impl Fn(&str) -> bool) -> Result<String, &'static str> {
    if let Some(tool) = text.strip_prefix("tool ") {
        return Ok(tool.trim().to_owned());
    }
    // What is wrong with one is told by who reads it.
    let is_rule = text.split_once('(').is_some_and(|(tool, _)| is_name(tool));
    let of_server = text
        .split_once('/')
        .is_some_and(|(s, t)| is_server(s) && (t == "*" || is_name(t)));
    if let Some(tool) = TOOLS.iter().find(|t| t.eq_ignore_ascii_case(text)) {
        return Ok((*tool).to_owned());
    }
    if is_rule || of_server {
        return Ok(text.to_owned());
    }
    let begins = begins(text)?;
    Ok(match begins.trim_end_matches([' ', '*', ':']) {
        // A star alone would be every command there is.
        "" => String::new(),
        b => format!("bash({b}:*)"),
    })
}

fn is_name(s: &str) -> bool {
    let good = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
    !s.is_empty() && s.chars().all(good)
}

fn now(is: bool, about: &str) -> String {
    if is {
        format!("{about}  (now)")
    } else {
        about.to_owned()
    }
}

/// What [`Chat::covers`] says of a folder that was made for one session.
pub(super) const OWN_FOLDER: &str = "in this session's folder";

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
            return OWN_FOLDER.to_owned();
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

    /// The permission modes, and the way to the rules.
    pub(super) fn offer_permissions(&mut self) {
        let mode = self.permissions;
        let mut items: Vec<_> = Permissions::ALL
            .map(|p| Item::new(p.label(), now(p == mode, p.about()), Pick::Permissions(p)))
            .into();
        let rules = match self.rules.len() {
            0 => "none yet".to_owned(),
            n => plural(n, "rule"),
        };
        items.push(Item::new("Exceptions", rules, Pick::Rules));
        self.menu = Some(
            Menu::new("What runs without asking in this session", items)
                .starting(|p| *p == Pick::Permissions(mode)),
        );
    }

    /// What always runs, is always asked about or never runs, whatever the mode is.
    pub(super) fn offer_rules(&mut self) {
        let rules = self.rules.iter().map(|r| {
            let label = format!("{} {}", said(r.verdict), plain_rule(&r.rule));
            Item::new(label, self.kept_in(r.keep), Pick::Rule(r.clone()))
        });
        let items: Vec<_> = rules.collect();
        if items.is_empty() {
            return self.note("There are no exceptions. Answer \"don't ask again\" to a question to make one, or write what is to run, such as /allow npm test. /ask and /deny work the same way.");
        }
        let about = "/allow npm test adds one, and so do /ask and /deny. With project or everywhere before the command it is kept.";
        self.menu =
            Some(Menu::new("Exceptions to what is asked", items).about(vec![about.to_owned()]));
    }

    pub(super) fn offer_rule(&mut self, r: Rule) {
        let title = format!(
            "{} {}, {}",
            said(r.verdict),
            plain_rule(&r.rule),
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
        let known = |s: &str| {
            self.servers.iter().any(|v| v.name == s)
                || self.folder.mcp_servers.iter().any(|v| v == s)
        };
        let rule = match rule_of(rule, known) {
            Ok(r) if rule != "tool" => r,
            Ok(_) => String::new(),
            Err(why) => return self.error(why),
        };
        if rule.is_empty() {
            let v = verdict(v);
            return self.error(format!(
                "Write the command behind it, such as /{v} npm test, or a tool, such as /{v} edit."
            ));
        }
        let text = format!("{} {}, {}.", said(v), plain_rule(&rule), self.kept_in(keep));
        self.tell_open(Command::Rule {
            verdict: v,
            rule,
            keep,
            remove: false,
        });
        if self.ready {
            self.flash(text);
        }
    }

    // ------------------------------------------------------------ MCP servers

    /// `/mcp`, which lists them, and `/mcp on`, `off` and `login` with a name.
    pub(super) fn name_server(&mut self, rest: &str) {
        let (what, name) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let name = name.trim();
        if self.session.is_empty() {
            return self.flash("The session isn't open yet.");
        }
        match (what, name) {
            // How they are is known before the session is ready, which may wait for one of them.
            ("" | "list", "") => {
                self.shows = Some(Shows::Servers);
                self.tell(Command::Mcp);
            }
            ("on" | "enable" | "off" | "disable", "") => self.error(format!(
                "Say which one: /mcp {what} NAME, or /mcp {what} all."
            )),
            ("on" | "enable", _) => self.switch_server(name, true),
            ("off" | "disable", _) => self.switch_server(name, false),
            ("login", n) if !n.is_empty() => self.tell_open(Command::McpLogin {
                name: n.to_owned(),
            }),
            _ => self.error(
                "/mcp takes on NAME, off NAME or login NAME, and nothing for the list. NAME may be all.",
            ),
        }
    }

    /// Turns a server on or off for every session, or with `all` or an empty name all of them.
    pub(super) fn switch_server(&mut self, name: &str, on: bool) {
        let is = |s: &&McpServer| s.name == name;
        // One that is called so is meant before all of them.
        let all = name.is_empty() || (name == "all" && !self.servers.iter().any(|s| is(&s)));
        let what = if all { "" } else { name };
        self.flash(match (all, on) {
            (true, true) => {
                "MCP servers are on again, but those you turned off one by one.".to_owned()
            }
            (true, false) => {
                "All MCP servers are off, in every session, until you turn them on.".to_owned()
            }
            (false, true) if self.servers_off => {
                format!("{name} comes back when you turn MCP servers on: /mcp on all.")
            }
            (false, true) => format!("{name} is on, in every session."),
            (false, false) => format!("{name} is off, in every session, until you turn it on."),
        });
        self.tell(Command::McpSwitch {
            name: what.to_owned(),
            on,
        });
    }

    pub(super) fn offer_servers(&mut self) {
        if self.servers.is_empty() && !self.servers_off {
            let text = if self.folder.mcp_servers.is_empty() {
                let path = tilde(&self.settings.path, &self.home);
                format!(
                    "No MCP servers are set up here. Add one under \"mcp_servers\" in {}, or in a terminal with cheaphand mcp add NAME COMMAND.",
                    if path.is_empty() {
                        "the settings"
                    } else {
                        &path
                    }
                )
            } else {
                "The MCP servers start with your first message.".to_owned()
            };
            return self.note(text);
        }
        let all_off = self.servers_off;
        let mut items: Vec<_> = self
            .servers
            .iter()
            .map(|s| {
                let hint = match s.status.as_str() {
                    _ if all_off && s.off => {
                        "off, and stays off when the rest comes back".to_owned()
                    }
                    // The runtime doesn't always say which it has.
                    "connected" if s.tools.is_empty() => "on".to_owned(),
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
        let all = |on| Pick::ServerSwitch(String::new(), on);
        items.push(if all_off {
            let stay = self.servers.iter().any(|s| s.off);
            let hint = if stay {
                "but those you turned off one by one"
            } else {
                ""
            };
            Item::new("Turn MCP servers on", hint, all(true))
        } else {
            let hint = "in every session, also those added later";
            Item::new("Turn all of them off", hint, all(false))
        });
        let title = if all_off {
            "MCP servers are all off"
        } else {
            "MCP servers"
        };
        self.menu = Some(Menu::new(title, items));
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
        let (label, hint, on) = match (self.servers_off, s.off) {
            (true, true) => ("Bring it back with the others", "", true),
            (true, false) => ("Keep it off when the others come back", "", false),
            _ if off => ("Turn it on", "in every session", true),
            _ => (
                "Turn it off",
                "in every session, until you turn it on",
                false,
            ),
        };
        items.push(Item::new(
            label,
            hint,
            Pick::ServerSwitch(name.to_owned(), on),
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

    /// The server tells of a command when it begins, and not how long it runs meanwhile.
    pub(super) fn tasks_are(&mut self, mut list: Vec<TaskInfo>) {
        let live = self.ready && !self.is_past();
        for t in &mut list {
            t.ms = match self.tasks.iter().find(|o| o.id == t.id) {
                Some(old) => old.ms,
                None if live => self.now,
                None => 0,
            };
        }
        self.tasks = list;
    }

    pub(super) fn offer_tasks(&mut self) {
        if self.tasks.is_empty() {
            return self.note("No command runs in the background.");
        }
        let items = self
            .tasks
            .iter()
            .map(|t| {
                let hint = match t.ms {
                    // It began before this window looked.
                    0 => t.status.clone(),
                    since => format!("{}, {}", t.status, duration(self.now - since)),
                };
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
        let line = self.line();
        if line.is_empty() {
            return self.note(
                "Nothing waits. While the model works, what you send waits for its next step, and with Ctrl-Q for the end of the turn.",
            );
        }
        let items = line
            .iter()
            .map(|w| {
                Item::new(
                    first_line(&w.text, 100),
                    w.when.name(),
                    Pick::Unqueue(w.which),
                )
            })
            .collect();
        self.menu = Some(Menu::new("Pick one to take it back", items));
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
