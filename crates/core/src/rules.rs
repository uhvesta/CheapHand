//! Which tool calls run, which are asked about and which are refused.
//!
//! A deny rule wins over an ask rule and that over an allow rule. What no rule fits goes by the
//! mode. A bash command is taken apart first, and runs without a question only if each part may.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use cheaphand_protocol::{AgentMode, Keep, Permissions, Rule, Verdict};
use thiserror::Error;

use crate::glob::fits;
use crate::shell::{self, Here, Look, Reader, Script, Simple, Word};
use crate::theirs::{Missing, told};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RuleError {
    #[error("{0:?} is no rule; write bash(git status:*), bash, server/tool or server/*")]
    Shape(String),
}

/// `bash`, `bash(TEXT)`, `server/tool`, `server/*` or `server`.
///
/// `edits` lets run what the mode of that name does: changes of the project's files by any tool.
/// `bash(git push)` is that command alone, `bash(git push:*)` also with anything after it, and
/// another `*` stands for any text.
#[derive(Debug, Clone, Eq)]
pub struct RuleText {
    tool: String,
    command: Option<String>,
    /// It is one of another program, which asks about more than its rules say. So it lets run only
    /// what stays in the project and is told of nothing else to run.
    theirs: bool,
    /// It lets something run, and is no other rule by that.
    lets: bool,
}

impl PartialEq for RuleText {
    fn eq(&self, o: &Self) -> bool {
        (&self.tool, &self.command, self.theirs) == (&o.tool, &o.command, o.theirs)
    }
}

impl FromStr for RuleText {
    type Err = RuleError;

    fn from_str(s: &str) -> Result<Self, RuleError> {
        Self::read(s, false)
    }
}

impl RuleText {
    /// Reads a rule. One of `theirs`, which is from another program, may be about a server or a tool
    /// with a blank in its name, as those have them.
    pub(crate) fn read(s: &str, theirs: bool) -> Result<Self, RuleError> {
        let t = s.trim();
        let bad = || RuleError::Shape(t.to_owned());
        let (tool, command) = match t.split_once('(') {
            Some((tool, rest)) => (
                tool.trim(),
                Some(rest.strip_suffix(')').ok_or_else(bad)?.trim()),
            ),
            None => (t, None),
        };
        // The names that other tools have for it.
        let tool = if tool.eq_ignore_ascii_case("bash") || tool == "shell" {
            "bash"
        } else if tool == "sessions" {
            // Looking into one and telling it something go by the same name.
            "session"
        } else {
            tool
        };
        let blanks = theirs && tool.contains('/');
        let odd = |c: char| (c.is_whitespace() && !(blanks && c == ' ')) || "(),".contains(c);
        let good = !tool.is_empty() && !tool.contains(odd);
        if !good || (command.is_some() && tool != "bash") || command == Some("") {
            return Err(bad());
        }
        Ok(Self {
            tool: tool.to_owned(),
            command: command
                .filter(|c| *c != "*" && *c != ":*")
                .map(str::to_owned),
            theirs,
            lets: false,
        })
    }
}

impl fmt::Display for RuleText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.command {
            Some(c) => write!(f, "{}({c})", self.tool),
            None => f.write_str(&self.tool),
        }
    }
}

impl RuleText {
    fn fits_tool(&self, tool: &str) -> bool {
        fits(&self.tool, tool)
            // Elsewhere a server's tools go by names without other signs in them.
            || (self.theirs && tool.contains('/') && fits_as_told(&self.tool, tool, self.lets))
            || tool
                .split_once('/')
                .is_some_and(|(server, _)| server == self.tool)
    }

    fn fits_line(&self, line: &str) -> bool {
        let Some(c) = &self.command else { return true };
        match c.strip_suffix(":*") {
            Some(stem) if stem.contains('*') => {
                fits(stem, line) || fits(&format!("{stem} *"), line)
            }
            Some(stem) => {
                line == stem || line.strip_prefix(stem).is_some_and(|r| r.starts_with(' '))
            }
            None => fits(c, line),
        }
    }

    /// Whether it fits a command as written, or what is left without `nohup` and the like.
    fn fits_command(&self, c: &Simple, whole: &str) -> bool {
        self.command.is_none()
            || self.fits_line(&c.line())
            || self.fits_line(&bare(c))
            || self.fits_line(whole.trim())
            || self.fits_line(&line(&shell::bared(c)))
    }

    /// Whether the command `c` may hold what the rule is about where it can't be seen for sure.
    /// `around` says that something in the script runs what it is given.
    fn may_fit(&self, c: &Simple, around: bool, whole: &str) -> bool {
        let Some(command) = &self.command else {
            return true;
        };
        let words: Vec<&str> = command
            .trim_end_matches(":*")
            .split([' ', '*'])
            .filter(|w| !w.is_empty())
            .collect();
        // All of its words, in their order.
        let mut left = words.iter();
        let mut next = left.next();
        let text = if around { whole } else { &c.line() };
        for t in tokens(text) {
            if next.is_some_and(|w| is_named(t, w)) {
                next = left.next();
            }
        }
        if next.is_none() {
            return true;
        }
        // One of those words is only known when it runs.
        let bare = shell::bared(c);
        let Some(first) = bare.first() else {
            return false;
        };
        let open = |n: usize| bare.iter().take(n).any(|w| !w.plain());
        if !first.plain() || (shell::runs_anything(&first.text) && open(bare.len())) {
            return mentions(whole, self) || !first.plain();
        }
        words.first() == Some(&first.text.as_str()) && open(words.len())
    }
}

/// `lets` says that the rule lets something run. Two servers can be told by one name, so that is for
/// the one that goes by its own.
fn fits_as_told(rule: &str, tool: &str, lets: bool) -> bool {
    let (Some(rule), Some(tool)) = (rule.split_once('/'), tool.split_once('/')) else {
        return false;
    };
    !lets && fits(rule.0, &told(tool.0)) && fits(rule.1, &told(tool.1))
        || fits(rule.0, tool.0) && fits(rule.1, &told(tool.1))
}

fn bare(c: &Simple) -> String {
    line(shell::unwrapped(&c.words))
}

fn line(words: &[Word]) -> String {
    words
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What is to be done with a tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    Run,
    /// Ask the user. `why` says why this one, where it isn't plain, and `suggest` are rules that
    /// would let it through.
    Ask {
        why: String,
        suggest: Vec<String>,
    },
    /// A second model decides whether it is what the user asked for.
    Judge {
        suggest: Vec<String>,
    },
    Refuse {
        why: String,
    },
}

/// The rule for changes of the project's files, whatever makes them.
pub(crate) const EDITS: &str = "edits";

/// Where commands run, for what counts as inside the project.
#[derive(Debug, Clone, Default)]
pub struct Ground {
    pub cwd: PathBuf,
    /// The project that it is all about, where that isn't the folder it works in.
    pub about: Option<PathBuf>,
    pub user_home: PathBuf,
    /// The project's folder, and others that belong to the work.
    pub roots: Vec<PathBuf>,
    /// The user has said that what is in the project may run.
    pub trusted: bool,
    /// Cheaphand's own folder.
    pub home: PathBuf,
    /// Where the session keeps its own things, in that folder.
    pub kept: PathBuf,
    /// The folders of the skills there are.
    pub skills: Vec<PathBuf>,
    /// Where commands look for programs: what `PATH` holds.
    pub path: String,
    /// The file with options for every `rg`: what `RIPGREP_CONFIG_PATH` holds.
    pub ripgreprc: String,
}

impl Ground {
    /// `look` keeps what is seen of the project while one call is judged, and `text` is that: it says
    /// whether the call is for the project that this is about.
    fn here<'a>(&'a self, look: &'a Look, text: &str) -> Here<'a> {
        let named = |a: &&PathBuf| text.contains(&*a.to_string_lossy());
        let about = self.about.as_ref().filter(named);
        Here {
            cwd: &self.cwd,
            about: about.unwrap_or(&self.cwd),
            home: &self.user_home,
            own: &self.home,
            path: &self.path,
            ripgreprc: &self.ripgreprc,
            look,
            trusted: self.trusted && (self.about.is_none() || about.is_some()),
        }
    }

    /// Whether a command changes nothing, wherever it looks.
    pub fn only_looks(&self, command: &str) -> bool {
        let look = Look::default();
        shell::only_looks(&shell::parse(command), self.here(&look, command))
    }

    /// Whether the file is there for the model to read, wherever it lies.
    fn is_page(&self, path: &str) -> bool {
        shell::is_page(path, &self.kept) || shell::is_of_skill(path, &self.skills)
    }

    /// Whether `path`, counted from the folder of the session, is inside the project.
    fn has(&self, path: &str) -> bool {
        self.has_from(&self.cwd, path)
    }

    /// The same, counted from the folder `at`.
    fn has_from(&self, at: &Path, path: &str) -> bool {
        let to = |p: &Path| shell::resolve(p);
        !path.starts_with(['~', '$'])
            && to(&at.join(path)).is_some_and(|at| {
                self.roots
                    .iter()
                    .chain(&self.about)
                    .filter_map(|r| to(r))
                    .any(|r| at.starts_with(r))
            })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Rules {
    list: Vec<(Rule, RuleText)>,
    /// Those of the session that this is a chat beside, which are no others' to lift.
    above: Vec<(Rule, RuleText)>,
    /// What holds something back in other programs whose rules are among these, by their names, and
    /// can't here.
    missing: Vec<(String, Missing)>,
}

/// A tool call to judge. For `bash`, `detail` is the command.
#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub tool: &'a str,
    pub detail: &'a str,
    /// The file that one of cheaphand's own tools is to work on, and whether it changes it.
    pub file: Option<(&'a str, bool)>,
    /// The organization or the runtime wants a person to approve.
    pub must_ask: bool,
}

impl Rules {
    /// Adds a rule, unless it is there.
    pub fn add(&mut self, verdict: Verdict, rule: &str, keep: Keep) -> Result<(), RuleError> {
        self.add_from(verdict, rule, keep, "")
    }

    /// The same for one that is set up in the program `from`.
    pub fn add_from(
        &mut self,
        verdict: Verdict,
        rule: &str,
        keep: Keep,
        from: &str,
    ) -> Result<(), RuleError> {
        let mut text = RuleText::read(rule, !from.is_empty())?;
        text.lets = verdict == Verdict::Allow;
        self.list
            .retain(|(r, t)| !(*t == text && r.verdict == verdict && r.keep == Keep::Session));
        if !self
            .list
            .iter()
            .any(|(r, t)| *t == text && r.verdict == verdict)
        {
            self.list.push((
                Rule {
                    verdict,
                    rule: text.to_string(),
                    keep,
                    from: from.to_owned(),
                },
                text,
            ));
        }
        Ok(())
    }

    /// Lets nothing run any more for what these programs say. What they forbid stays so.
    pub(crate) fn stop_using(&mut self, titles: &[&str]) {
        let gone = |r: &Rule| r.verdict == Verdict::Allow && titles.contains(&r.from.as_str());
        self.list.retain(|(r, _)| !gone(r));
        for t in titles {
            let why = format!("the setup of {t}, which isn't used any more, may have let it do so");
            self.lack(t, Missing::all(&why));
        }
    }

    /// Something of the program `from` that holds back what `missing` is about can't be held against
    /// a call here.
    pub(crate) fn lack(&mut self, from: &str, missing: Missing) {
        self.missing.push((from.to_owned(), missing));
    }

    /// Why nobody can say that nothing forbids this call, or would have the user asked about it.
    pub(crate) fn unsure(&self, tool: &str, detail: &str) -> Option<&str> {
        let script = matches!(tool, "bash" | "shell").then(|| shell::parse(detail));
        let mut all = self.missing.iter();
        all.find_map(|(_, m)| m.may_hold(tool, script.as_ref()))
    }

    /// Takes a rule away, and says where it was kept.
    pub fn remove(&mut self, verdict: Verdict, rule: &str) -> Option<Rule> {
        let text: RuleText = rule.parse().ok()?;
        let at = self
            .list
            .iter()
            .position(|(r, t)| *t == text && r.verdict == verdict)?;
        Some(self.list.remove(at).0)
    }

    /// The program that this one is from, if it isn't one of cheaphand's.
    pub fn from(&self, verdict: Verdict, rule: &str) -> Option<&str> {
        let text = RuleText::read(rule, true).ok()?;
        let is = |(r, t): &&(Rule, RuleText)| {
            (r.verdict, &t.tool, &t.command) == (verdict, &text.tool, &text.command) && t.theirs
        };
        self.list.iter().find(is).map(|(r, _)| r.from.as_str())
    }

    /// All that hold, those from above too.
    pub fn list(&self) -> Vec<Rule> {
        let own = |a: &&(Rule, RuleText)| !self.has(a);
        let above = self.above.iter().filter(own);
        self.list
            .iter()
            .chain(above)
            .map(|(r, _)| r.clone())
            .collect()
    }

    /// Those that hold by themselves.
    pub fn own(&self) -> impl Iterator<Item = &Rule> {
        self.list.iter().map(|(r, _)| r)
    }

    fn has(&self, a: &(Rule, RuleText)) -> bool {
        let same = |(r, t): &(Rule, RuleText)| *t == a.1 && r.verdict == a.0.verdict;
        self.list.iter().any(same)
    }

    /// Whether this one comes from above alone.
    pub fn is_above(&self, verdict: Verdict, rule: &str) -> bool {
        let text = rule.parse::<RuleText>();
        let is = |a: &&(Rule, RuleText)| text.as_ref() == Ok(&a.1) && a.0.verdict == verdict;
        self.above.iter().find(is).is_some_and(|a| !self.has(a))
    }

    /// Goes by what is forbidden or asked about in the session above from now on. What was lifted
    /// there and is kept for others too is lifted here as well.
    pub fn hold(&mut self, above: &[Rule]) {
        let above = above.iter().filter(|r| r.verdict != Verdict::Allow);
        let above = above.filter_map(|r| {
            let text = RuleText::read(&r.rule, !r.from.is_empty()).ok()?;
            Some((r.clone(), text))
        });
        let was = std::mem::replace(&mut self.above, above.collect());
        for old in was.iter().filter(|(r, _)| r.keep != Keep::Session) {
            if !self.above.contains(old) {
                self.list.retain(|r| r != old);
            }
        }
    }

    fn of(&self, v: Verdict) -> impl Iterator<Item = &RuleText> {
        self.list
            .iter()
            .chain(&self.above)
            .filter(move |(r, _)| r.verdict == v)
            .map(|(_, t)| t)
    }

    pub fn judge(
        &self,
        call: Call<'_>,
        mode: AgentMode,
        permissions: Permissions,
        ground: &Ground,
    ) -> Judgement {
        let edits = |r: &RuleText| r.tool == EDITS && r.command.is_none();
        let by = match permissions {
            Permissions::Ask | Permissions::Never if self.of(Verdict::Allow).any(edits) => {
                Permissions::Edits
            }
            p => p,
        };
        let bash = call.tool == "bash" || call.tool == "shell";
        let script = bash.then(|| shell::parse(call.detail));
        if let Some(why) = self.denied(call.tool, call.detail, script.as_ref()) {
            return Judgement::Refuse { why };
        }
        let judged = match &script {
            Some(s) => self.judge_script(s, call, mode, by, ground),
            None => self.judge_tool(call, mode, by, ground),
        };
        match (judged, permissions) {
            (Judgement::Ask { why, .. }, Permissions::Never) => Judgement::Refuse {
                why: format!("{why} Nobody is here to approve it, and no rule allows it.")
                    .trim_start()
                    .to_owned(),
            },
            (j, _) => j,
        }
    }

    /// Why a deny rule keeps this from running, whoever else has let it.
    pub fn forbids(&self, tool: &str, detail: &str) -> Option<String> {
        self.of(Verdict::Deny).next()?;
        let script = matches!(tool, "bash" | "shell").then(|| shell::parse(detail));
        self.denied(tool, detail, script.as_ref())
    }

    /// Whether a rule has the user asked about this.
    pub fn is_asked_about(&self, tool: &str, detail: &str) -> bool {
        let script = matches!(tool, "bash" | "shell").then(|| shell::parse(detail));
        self.held_by(Verdict::Ask, tool, detail, script.as_ref())
            .is_some()
    }

    fn denied(&self, tool: &str, whole: &str, script: Option<&Script>) -> Option<String> {
        let r = self.held_by(Verdict::Deny, tool, whole, script)?;
        Some(format!("The user's rule {r} doesn't let it run."))
    }

    fn held_by(
        &self,
        v: Verdict,
        tool: &str,
        whole: &str,
        script: Option<&Script>,
    ) -> Option<&RuleText> {
        let mut all = self.of(v);
        match script {
            None => all.find(|r| r.command.is_none() && r.fits_tool(tool)),
            Some(s) => {
                let fits = |r: &RuleText| {
                    r.command.is_none() || s.commands.iter().any(|c| r.fits_command(c, whole))
                };
                let named = all.find(|r| (r.tool == "bash" || r.fits_tool("bash")) && fits(r));
                // Looking into other sessions goes by the rules for those as well.
                named.or_else(|| {
                    let r = self.of(v).find(|r| r.fits_tool("session"));
                    r.filter(|_| shell::looks_elsewhere(whole))
                })
            }
        }
    }

    fn judge_tool(
        &self,
        call: Call<'_>,
        mode: AgentMode,
        permissions: Permissions,
        ground: &Ground,
    ) -> Judgement {
        let any = |v| {
            self.of(v)
                .find(|r| r.command.is_none() && r.fits_tool(call.tool))
        };
        // A yes to one file is none to all there are: a rule on the tool would let it write anywhere.
        let suggest = || match call.file {
            Some(_) => Vec::new(),
            None => vec![call.tool.to_owned()],
        };
        let ask = |why: String| Judgement::Ask {
            why,
            suggest: suggest(),
        };
        if call.must_ask {
            return Judgement::Ask {
                why: "Your organization wants a person to approve this.".to_owned(),
                suggest: Vec::new(),
            };
        }
        if let Some(r) = any(Verdict::Ask) {
            return ask(format!("Your rule {r} says to ask."));
        }
        if any(Verdict::Allow).is_some()
            || (permissions == Permissions::All && mode != AgentMode::Plan)
        {
            return Judgement::Run;
        }
        // A tool for files may do what a command could with the same file.
        if let Some((path, writes)) = call.file {
            let page = !writes && ground.is_page(path);
            let secret = !page && shell::opens_secret(path, ground.here(&Look::default(), path));
            if !writes {
                return if secret {
                    ask("It reads where keys or passwords are kept.".to_owned())
                } else {
                    Judgement::Run
                };
            }
            let edits = matches!(permissions, Permissions::Edits | Permissions::Auto);
            let look = Look::default();
            let inside = || shell::changes_inside(path, ground.here(&look, path), &ground.roots);
            if edits && mode != AgentMode::Plan && !secret && inside() {
                return Judgement::Run;
            }
        }
        match permissions {
            Permissions::Auto if mode != AgentMode::Plan => Judgement::Judge { suggest: suggest() },
            _ => ask(planning(mode)),
        }
    }

    fn judge_script(
        &self,
        s: &Script,
        call: Call<'_>,
        mode: AgentMode,
        permissions: Permissions,
        ground: &Ground,
    ) -> Judgement {
        let whole = call.detail;
        let look = Look::default();
        let here = ground.here(&look, whole);
        let ask = |why: String| Judgement::Ask {
            why,
            suggest: self.suggest(s, whole, ground, here),
        };
        let named = |v| {
            self.of(v)
                .filter(|r| r.tool == "bash" || r.fits_tool("bash"))
        };
        let elsewhere = |v| {
            let r = self.of(v).find(|r| r.fits_tool("session"));
            r.filter(|_| shell::looks_elsewhere(whole))
        };
        // It may hold such a command where it can't be seen for sure.
        let reader = Reader::of(s, here);
        let around = s.commands.iter().any(|c| {
            shell::bared(c)
                .first()
                .is_some_and(|f| shell::runs_anything(&f.text))
        });
        // Quotes in the middle of a word hide it from who looks for it, and not from a shell.
        let loose = whole.replace("\\\n", "").replace(['"', '\'', '\\'], "");
        // `$'\x72m'` could spell anything.
        let coded = whole.contains("$'") && whole.contains('\\');
        let inner = shell::inner(s);
        let hidden = |r: &&RuleText| {
            if s.opaque {
                return coded || mentions(whole, r) || mentions(&loose, r);
            }
            let holds = |t: &Script| {
                (t.opaque && mentions(&loose, r))
                    || t.commands.iter().any(|c| r.may_fit(c, false, &loose))
            };
            inner.iter().any(holds)
                || s.commands
                    .iter()
                    .filter(|c| around || !reader.command(c))
                    .any(|c| r.may_fit(c, around, whole) || (around && r.may_fit(c, true, &loose)))
        };
        if let Some(r) = named(Verdict::Deny).chain(named(Verdict::Ask)).find(hidden) {
            return ask(format!("It may do what your rule {r} is about."));
        }
        if call.must_ask {
            return Judgement::Ask {
                why: "Your organization wants a person to approve this.".to_owned(),
                suggest: Vec::new(),
            };
        }
        if let Some(r) = elsewhere(Verdict::Ask) {
            return ask(format!("Your rule {r} says to ask."));
        }
        for r in named(Verdict::Ask) {
            if r.command.is_none() || s.commands.iter().any(|c| r.fits_command(c, whole)) {
                return ask(format!("Your rule {r} says to ask."));
            }
        }
        if let Some(why) = shell::danger(s, &ground.cwd, &ground.user_home) {
            return Judgement::Ask {
                why: why.to_owned(),
                suggest: Vec::new(),
            };
        }
        if self.allowed(s, whole, ground, here) {
            return Judgement::Run;
        }
        // A search that comes past a file with keys isn't worth a question: the model can leave that
        // out, and where it means the file it names it.
        if permissions != Permissions::All {
            let keys = shell::keys_shown(s, here);
            if !keys.names.is_empty() {
                return Judgement::Refuse { why: keys.told() };
            }
        }
        let secret = shell::names_secrets(s, whole);
        if mode == AgentMode::Plan {
            return ask(planning(mode));
        }
        match permissions {
            Permissions::All => Judgement::Run,
            Permissions::Edits | Permissions::Auto
                if !secret && shell::only_edits(s, here, &ground.roots) =>
            {
                Judgement::Run
            }
            Permissions::Auto => Judgement::Judge {
                suggest: self.suggest(s, whole, ground, here),
            },
            _ if shell::only_looks(s, here) => ask(if secret {
                "It reads where keys or passwords are kept.".to_owned()
            } else {
                "It may read where keys or passwords are kept.".to_owned()
            }),
            _ => ask(String::new()),
        }
    }

    /// The rules that let commands run, without those of a program where something may hold this one
    /// back that can't be held against it here.
    fn lets(&self, s: &Script) -> Vec<&RuleText> {
        let held = { self.missing.iter() }.filter(|(_, m)| m.may_hold_what_is_let(s).is_some());
        let held: Vec<&str> = held.map(|(from, _)| from.as_str()).collect();
        { self.list.iter().chain(&self.above) }
            .filter(|(r, t)| r.verdict == Verdict::Allow && t.fits_tool("bash"))
            .filter(|(r, _)| r.from.is_empty() || !held.contains(&r.from.as_str()))
            .map(|(_, t)| t)
            .collect()
    }

    /// Whether rules and what only reads cover every part.
    fn allowed(&self, s: &Script, whole: &str, ground: &Ground, here: Here<'_>) -> bool {
        let rules = self.lets(s);
        if rules.iter().any(|r| r.command.is_none() && !r.theirs) {
            return true;
        }
        // An exact rule is for a command the user has seen, whatever is in it.
        if rules
            .iter()
            .any(|r| r.command.as_deref() == Some(whole.trim()) && !r.theirs)
        {
            return true;
        }
        let reader = Reader::of(s, here);
        if !reader.understood() {
            return false;
        }
        let open = !shell::names_secrets(s, whole);
        if open && shell::only_reads(s, here) {
            return true;
        }
        if let Some((s, whole)) = shell::without_pages(s, whole, |t| ground.is_page(t))
            && !shell::names_secrets(&s, &whole)
            && shell::only_reads(&s, here)
        {
            return true;
        }
        s.commands
            .iter()
            .all(|c| part_allowed(&rules, &reader, s, c, open, (ground, here)))
    }

    /// The rules that would let this through: one for each part that isn't allowed yet, or the whole
    /// command where its parts say too little.
    fn suggest(&self, s: &Script, whole: &str, ground: &Ground, here: Here<'_>) -> Vec<String> {
        let exact = || {
            let t = whole.trim();
            if t.contains(['\n', '*', '(', ')', ',']) || t.len() > 200 {
                Vec::new()
            } else {
                vec![format!("bash({t})")]
            }
        };
        let reader = Reader::of(s, here);
        if !reader.understood() {
            return exact();
        }
        let open = !shell::names_secrets(s, whole);
        let rules = self.lets(s);
        let mut out = Vec::new();
        for c in s
            .commands
            .iter()
            .filter(|c| !part_allowed(&rules, &reader, s, c, open, (ground, here)))
        {
            let outside = c.redirects.iter().any(|r| r.writes);
            // A rule on the program would let through what this one is asked about for.
            let special =
                shell::only_looks(s, here) || leaves(s, c, ground) || shell::hands_on(s, c);
            let Some(stem) = shell::stem(c).filter(|_| !outside && !special) else {
                return exact();
            };
            let rule = format!("bash({stem}:*)");
            if !out.contains(&rule) {
                out.push(rule);
            }
        }
        if out.len() > 4 { exact() } else { out }
    }
}

/// Whether a rule fits the command `c`, or it only reads. `open` says that no place with secrets is
/// named anywhere around it.
fn part_allowed(
    rules: &[&RuleText],
    reader: &Reader<'_>,
    script: &Script,
    c: &Simple,
    open: bool,
    (ground, here): (&Ground, Here<'_>),
) -> bool {
    let own = open && reader.settled() && reader.variables(c) && reader.words(c);
    // `bash(a b:*)` is about what the project's own `a b` does.
    let narrow = |r: &RuleText| {
        let stem = r.command.as_deref().and_then(|c| c.strip_suffix(":*"));
        stem.is_some_and(|s| s.contains(' ') && !s.contains('*'))
    };
    // `rm -rf build` was seen here, and `./x …` is a file here: elsewhere they are others.
    let placed = |r: &RuleText| {
        r.command.as_deref().is_some_and(|c| {
            let stem = c.strip_suffix(":*");
            let program = c.split([' ', ':']).next().unwrap_or_default();
            !c.contains('*') || stem.is_some_and(|s| !s.contains('*') && program.contains('/'))
        })
    };
    let stays = || open && !leaves(script, c, ground) && within(script, c, ground);
    let fits = |r: &RuleText| {
        (r.fits_line(&c.line()) || r.fits_line(&bare(c)))
            && (!r.theirs || stays())
            && !(narrow(r) && (leaves(script, c, ground) || shell::hands_on(script, c)))
            && !(placed(r) && goes(script, ground))
    };
    if !(own || c.assigns.is_empty() && reader.takes(c) && rules.iter().any(|r| fits(r))) {
        return false;
    }
    // A rule is about the program, not about where the shell writes what it says.
    let writes = Script {
        commands: vec![Simple {
            redirects: c.redirects.clone(),
            ..Simple::default()
        }],
        ..Script::default()
    };
    c.redirects.iter().all(|r| !r.writes)
        || shell::only_reads(&writes, here)
        || (!own && shell::only_edits(&writes, here, &ground.roots))
}

/// Options by which a program runs something else, or deletes what it finds.
const RUNS_MORE: [&str; 37] = [
    "--checkpoint-action",
    "--command",
    "--compress-program",
    "--editor",
    "--eval",
    "--exec",
    "--exec-path",
    "--ext-diff",
    "--extcmd",
    "--hostname-bin",
    "--import",
    "--info-script",
    "--loader",
    "--new-volume-script",
    "--node-options",
    "--open-files-in-pager",
    "--pager",
    "--pre",
    "--receive-pack",
    "--require",
    "--rsh",
    "--rsh-command",
    "--rsync-path",
    "--script-shell",
    "--shell",
    "--textconv",
    "--to-command",
    "--upload-pack",
    "--use-askpass",
    "--use-compress-program",
    "-delete",
    "-exec",
    "-execdir",
    "-fls",
    "-fprint",
    "-fprintf",
    "-ok",
];

/// The same in one letter, which means something else to other programs.
const RUNS_MORE_BY_LETTER: [(&str, &str); 5] = [
    ("git", "Ox"),
    ("rsync", "e"),
    ("tar", "FI"),
    ("bsdtar", "I"),
    ("zip", "T"),
];

/// Whether the words of a command have such an option among them. A long one may be cut short.
fn runs_more(program: &str, w: &str) -> bool {
    let name = w.split('=').next().unwrap_or_default();
    if let Some(long) = name.strip_prefix("--") {
        let filter = program == "split" && "--filter".starts_with(name);
        return filter || !long.is_empty() && RUNS_MORE.iter().any(|r| r.starts_with(name));
    }
    let by_letter = RUNS_MORE_BY_LETTER.iter().find(|r| r.0 == program);
    let has = |l: &str| w.starts_with('-') && w.chars().any(|c| l.contains(c));
    RUNS_MORE.contains(&name) || name == "-okdir" || by_letter.is_some_and(|r| has(r.1))
}

/// Folders in which a file says what runs, or what may.
const SAYS_WHAT_RUNS: [&str; 9] = [
    ".agents",
    ".claude",
    ".cheaphand",
    ".copilot",
    ".gemini",
    ".git",
    ".github",
    ".husky",
    ".vscode",
];

/// Whether all that the command `c` is told of is plain to see and in the project, and none of it
/// is something else to run. Other programs ask about the rest, whatever their rules let run.
fn within(s: &Script, c: &Simple, ground: &Ground) -> bool {
    let plain = |w: &Word| !w.dynamic && !w.runs && !w.braces && w.from.is_empty();
    let apart = |c: char| c.is_whitespace() || "=,:;'\"`()".contains(c);
    let Some(places) = places(s, ground) else {
        return false;
    };
    let roots: Vec<_> = { ground.roots.iter().chain(&ground.about) }
        .filter_map(|r| shell::resolve(r))
        .collect();
    let kept = |p: &Path| {
        let mut names = p.components().map(|c| c.as_os_str().to_string_lossy());
        names.any(|n| SAYS_WHAT_RUNS.iter().any(|s| n.eq_ignore_ascii_case(s)))
    };
    // Where something really is: a link in the project may lead out of it, or to what is kept there.
    let fine = |at: &Path| {
        shell::resolve(at).is_some_and(|to| {
            let mut own = roots.iter().filter_map(|r| to.strip_prefix(r).ok());
            own.any(|p| !kept(p))
        })
    };
    if !places.iter().all(|p| fine(p)) {
        return false;
    }
    let stays = |part: &str| {
        // `-I/usr/include` names a folder as well.
        let part = match part.find('/') {
            Some(at) if part.starts_with('-') => &part[at..],
            _ => part,
        };
        if part.is_empty() || part == "/dev/null" {
            return true;
        }
        !part.starts_with('~')
            && !kept(Path::new(part))
            && places.iter().all(|d| {
                let at = d.join(part);
                let named = part.contains('/') || part == ".." || at.is_symlink() || at.exists();
                !named || fine(&at)
            })
    };
    // What a pattern finds is only known by looking, so that is done for one folder.
    let finds = |w: &Word| {
        let (dir, last) = w.text.rsplit_once('/').unwrap_or((".", &w.text));
        !w.glob
            || !dir.contains(['*', '?', '['])
                && !last.starts_with('.')
                && places.iter().all(|d| {
                    let all = std::fs::read_dir(d.join(dir))
                        .into_iter()
                        .flatten()
                        .flatten();
                    all.map(|e| e.path()).all(|p| !p.is_symlink())
                })
    };
    let words = &c.words;
    // What `nohup` and the like are told to run, and what they are themselves.
    let inner = shell::unwrapped(words);
    let program = |w: &[Word]| -> String {
        let name = w.first().map_or("", |w| &w.text);
        name.rsplit('/').next().unwrap_or_default().to_lowercase()
    };
    let git = |w: &[Word]| {
        let sub = w.get(1).map_or("", |w| &w.text);
        // `git -c alias.x='!…' x` is any command there is, and settings say what others run.
        let clones = || sub == "clone" && w.iter().any(|w| w.text.starts_with("-u"));
        program(w) == "git" && (sub.starts_with('-') || GIT_RUNS_MORE.contains(&sub) || clones())
    };
    let of_ours = |w: &Word| {
        let at = ground.cwd.join(&w.text);
        let to = shell::resolve(&at).unwrap_or(at);
        let is = |p: &Path| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("cheaphand"))
        };
        // What it is told goes for the user's word.
        is(Path::new(&w.text)) || is(&to)
    };
    // These reach what is kept in a folder without its name.
    let takes_all = |w: &[Word]| {
        let deep = ["chgrp", "chmod", "chown", "mv", "rm", "rsync", "shred"];
        let holds = |w: &Word| {
            let in_it = |d: &PathBuf| {
                SAYS_WHAT_RUNS
                    .iter()
                    .any(|k| d.join(&w.text).join(k).exists())
            };
            places.iter().any(in_it)
        };
        deep.contains(&program(w).as_str()) && w.iter().skip(1).any(holds)
    };
    let visits = |c: &Simple| shell::moves(c).is_some();
    words.iter().all(|w| plain(w) && finds(w) && !w.text.contains("://"))
        && words.iter().all(|w| w.text.split(apart).all(stays))
        && ![words, inner].iter().any(|all| {
            let name = program(all);
            all.iter().skip(1).any(|w| runs_more(&name, &w.text))
        })
        && !git(words)
        && !git(inner)
        // A folder may be made to look like a repository whose settings run something.
        && !(program(inner) == "git" && s.commands.iter().any(visits))
        && !takes_all(inner)
        && !(program(inner) == "sed" && !shell::sed_is_tame(&inner[1..]))
        && !words.iter().any(of_ours)
        && !shell::hands_on(s, c)
        // Where a shell writes to or reads from is asked about by itself.
        && c.redirects.iter().all(|r| r.target.text == "/dev/null" || r.target.text.parse::<u8>().is_ok())
}

/// What Git itself runs other commands for, or keeps settings with that name some.
const GIT_RUNS_MORE: [&str; 5] = ["bisect", "config", "filter-branch", "hook", "submodule"];

/// Options that take a command to another folder, or to settings from elsewhere.
const LEAD_AWAY: [&str; 16] = [
    "-C",
    "--chdir",
    "--config",
    "--cwd",
    "--dir",
    "--directory",
    "--exec-path",
    "--git-dir",
    "--init-script",
    "--manifest-path",
    "--prefix",
    "--project",
    "--project-dir",
    "--rootdir",
    "--run_under",
    "--work-tree",
];

/// Whether the script goes to a folder outside of the project, or to one that nobody can tell:
/// `cd /elsewhere && npm test`.
fn goes(s: &Script, ground: &Ground) -> bool {
    places(s, ground).is_none()
}

/// The folders that the commands of a script may be in, all in the project, or `None`.
fn places(s: &Script, ground: &Ground) -> Option<Vec<PathBuf>> {
    let mut moves = s.commands.iter().filter_map(shell::moves).peekable();
    let named = |c: &Simple| {
        c.assigns.iter().any(|(n, _)| n == "CDPATH")
            || c.words.iter().any(|w| w.text.starts_with("CDPATH="))
    };
    if moves.peek().is_some() && s.commands.iter().any(named) {
        return None;
    }
    // Wherever it may be: one that fails goes nowhere.
    let mut at = vec![ground.cwd.clone()];
    for to in moves {
        let to = to.filter(|_| at.len() <= MOST_PLACES)?;
        if at.iter().any(|a| !ground.has_from(a, &to)) {
            return None;
        }
        let next: Vec<_> = at.iter().map(|a| a.join(&to)).collect();
        at.extend(next);
        at.sort();
        at.dedup();
    }
    Some(at)
}

/// Most folders that a script may be in before nobody follows any more.
const MOST_PLACES: usize = 16;

/// Whether `c`, a command of the script `s`, works outside of the project, as far as its words say:
/// after a `cd`, or `npm test --prefix /elsewhere`.
fn leaves(s: &Script, c: &Simple, ground: &Ground) -> bool {
    let out = |w: &str| !ground.has(w);
    // What comes after `--` is for a program within.
    let words: Vec<&str> = c.words.iter().map(|w| w.text.as_str()).collect();
    let own = words.split(|w| *w == "--").next().unwrap_or_default();
    goes(s, ground)
        || own.iter().enumerate().any(|(i, w)| {
            let (name, value) = match w.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None if w.starts_with("-C") && w.len() > 2 => (&w[..2], w.get(2..)),
                None => (*w, own.get(i + 1).copied()),
            };
            // `cargo --config 'a.b = "c"'` is a setting itself.
            LEAD_AWAY.contains(&name)
                && value.is_none_or(|v| out(v) || (name == "--config" && v.contains('=')))
        })
}

fn planning(mode: AgentMode) -> String {
    if mode == AgentMode::Plan {
        "This is planning, and it may change something.".to_owned()
    } else {
        String::new()
    }
}

/// Whether the word that a rule begins with stands anywhere in `text`.
fn mentions(text: &str, r: &RuleText) -> bool {
    let Some(c) = &r.command else { return true };
    let first = c
        .trim_end_matches(":*")
        .split([' ', '*'])
        .next()
        .unwrap_or_default();
    first.is_empty() || tokens(text).any(|w| is_named(w, first))
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || "-_./".contains(c)))
}

/// Whether the word `w` is `name`, or a path to it. A Mac finds a program by its name in other letters.
fn is_named(w: &str, name: &str) -> bool {
    let end = w
        .len()
        .checked_sub(name.len())
        .and_then(|at| w.split_at_checked(at));
    end.is_some_and(|(dir, last)| {
        last.eq_ignore_ascii_case(name) && (dir.is_empty() || dir.ends_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground() -> Ground {
        Ground {
            cwd: "/w/p".into(),
            user_home: "/home/me".into(),
            roots: vec!["/w/p".into()],
            trusted: true,
            ..Ground::default()
        }
    }

    fn rules(list: &[(Verdict, &str)]) -> Rules {
        let mut r = Rules::default();
        for (v, t) in list {
            r.add(*v, t, Keep::User).unwrap();
        }
        r
    }

    fn bash(r: &Rules, p: Permissions, command: &str) -> Judgement {
        r.judge(
            Call {
                tool: "bash",
                detail: command,
                file: None,
                must_ask: false,
            },
            AgentMode::Chat,
            p,
            &ground(),
        )
    }

    fn asks(j: &Judgement) -> bool {
        matches!(j, Judgement::Ask { .. })
    }

    /// Those let run less than the same rule of cheaphand's: only what stays in the project and names
    /// nothing else to run. What holds back does so in any case.
    #[test]
    fn rules_of_other_programs_stay_in_the_project() {
        let mut r = Rules::default();
        for (v, t) in [
            (Verdict::Allow, "bash(npm run:*)"),
            (Verdict::Allow, "bash(git:*)"),
            (Verdict::Allow, "bash(touch:*)"),
            (Verdict::Allow, "bash(find:*)"),
            (Verdict::Allow, "bash(gcc:*)"),
            (Verdict::Allow, "bash(tar:*)"),
            (Verdict::Allow, "bash(curl:*)"),
            (Verdict::Allow, "bash(make x y)"),
            (Verdict::Ask, "bash(git push:*)"),
            (Verdict::Deny, "bash(rm -rf:*)"),
        ] {
            r.add_from(v, t, Keep::User, "Claude Code").unwrap();
        }
        let runs = |c: &str| bash(&r, Permissions::Ask, c) == Judgement::Run;
        for c in [
            "npm run test",
            "npm run test -- --grep a/b",
            "git commit -m 'a: b'",
            "touch a sub/b",
            "touch ./a /w/p/b",
            "npm run test 2>&1",
            "npm run test 2>/dev/null",
            "gcc -Iinclude a.c",
            "make x y",
            "cd sub && npm run test",
        ] {
            assert!(runs(c), "{c}");
        }
        for c in [
            "touch /etc/x",
            "touch ../x",
            "touch sub/../../x",
            "touch ~/x",
            "touch $HOME/x",
            "touch \"$X\"",
            "touch $(cat list)",
            "touch {a,/etc/b}",
            "touch 'a'/../../x",
            "gcc -I/usr/include a.c",
            "gcc --include=/etc/passwd a.c",
            "git -C /tmp commit -m x",
            "git -c alias.x='!id' x",
            "git push origin main",
            "find . -exec touch a ';'",
            "find . -name x -delete",
            "tar cf a.tar . --checkpoint-action=exec=id",
            "curl https://example.com",
            "npm run test > out.txt",
            "npm run test < in.txt",
            "npm run test > /etc/out",
            "npm run test; make other",
            "make x z",
            "cd / && npm run test",
        ] {
            assert!(!runs(c), "{c}");
        }
        assert!(matches!(
            bash(&r, Permissions::All, "rm -rf a"),
            Judgement::Refuse { .. }
        ));
        // The user's own rule isn't bound so, and the other one stays theirs.
        r.add(Verdict::Allow, "bash(touch:*)", Keep::User).unwrap();
        assert_eq!(r.from(Verdict::Allow, "bash(touch:*)"), Some("Claude Code"));
        assert_eq!(bash(&r, Permissions::Ask, "npm run a"), Judgement::Run);
        // One for every command doesn't lift that either.
        let mut all = Rules::default();
        all.add_from(Verdict::Allow, "bash", Keep::User, "Claude Code")
            .unwrap();
        assert_eq!(bash(&all, Permissions::Ask, "make a"), Judgement::Run);
        assert!(asks(&bash(&all, Permissions::Ask, "make /etc/a")));
        assert!(asks(&bash(&all, Permissions::Ask, "make $(id)")));
    }

    #[test]
    fn reading_runs_and_the_rest_is_asked_about() {
        let r = Rules::default();
        assert_eq!(
            bash(&r, Permissions::Ask, "ls && git status"),
            Judgement::Run
        );
        assert_eq!(
            bash(&r, Permissions::Ask, "make"),
            Judgement::Ask {
                why: String::new(),
                suggest: vec!["bash(make)".into()]
            }
        );
        assert_eq!(
            bash(&r, Permissions::Ask, "make test; ls"),
            Judgement::Ask {
                why: String::new(),
                suggest: vec!["bash(make test:*)".into()]
            }
        );
        assert!(
            matches!(bash(&r, Permissions::Ask, "cat ~/.ssh/id_rsa"), Judgement::Ask { why, .. } if why.contains("keys"))
        );
    }

    #[test]
    fn what_is_left_for_the_user_needs_no_question() {
        let r = Rules::default();
        for c in [
            "cheaphand review",
            "cheaphand review --title \"Take the coupon off once\"",
            "cd api && cheaphand review --title='It`s' --base develop",
            "cheaphand review --title x --body - <<'EOF'\nWhy `x` is $1.\n\n- one\nEOF",
            "cheaphand intents lay - <<'EOF'\n{\"title\": \"a `b` $c\"}\nEOF",
            "cheaphand sessions find",
            "cheaphand sessions find '\"the tap\" in:shop' after:2w -n 50",
            "cheaphand sessions find .env id_rsa ~/.ssh | head -20",
            "cheaphand sessions read 1a2b3c4d#17",
            "cheaphand sessions read 1a2b3c4d --all | rg -n -i tap",
            "for w in tap leak; do cheaphand sessions find \"$w\"; done",
            "for id in $(cheaphand sessions find tap | rg -o '[0-9a-f]{8}#'); do cheaphand sessions read \"$id\"; done",
            "printf 'a\\nb\\n' | xargs -n1 cheaphand sessions read",
        ] {
            assert_eq!(bash(&r, Permissions::Ask, c), Judgement::Run, "{c}");
        }
        for c in [
            "cheaphand",
            "cheaphand reviews",
            "cheaphand -p review",
            "cheaphand review the code",
            "cheaphand review --title x --trust",
            "cheaphand review --title x > /etc/x",
            "cheaphand review --title x; rm -rf x",
            "cheaphand config set permissions all",
            "cheaphand intents",
            "cheaphand intents lay x",
            "cheaphand intents lay - > /etc/x",
            "cheaphand sessions remove 1a2b3c4d",
            "cheaphand sessions $x 1a2b3c4d",
            "cheaphand sessions find x > /etc/x",
            "cheaphand sessions find $(rm -rf x)",
            "cheaphand sessions find x; rm -rf x",
            "cheaphand sessions find x --trust",
            "printf x | xargs cheaphand sessions read --trust",
            "cheaphand --trust sessions find x",
            "cat .env; cheaphand sessions find .env",
        ] {
            assert!(asks(&bash(&r, Permissions::Ask, c)), "{c}");
        }
    }

    #[test]
    fn a_look_into_other_sessions_goes_by_their_rules() {
        for c in [
            "cheaphand sessions find x",
            "ls && /usr/bin/cheaphand 'sessions'  read x | head",
            "bash -c 'cheaphand sessions find x'",
            "echo $(cheaphand sessions read x)",
        ] {
            let r = rules(&[(Verdict::Deny, "sessions")]);
            let j = bash(&r, Permissions::All, c);
            assert!(matches!(j, Judgement::Refuse { .. }), "{c}: {j:?}");
            let r = rules(&[(Verdict::Ask, "session")]);
            assert!(asks(&bash(&r, Permissions::All, c)), "{c}");
        }
        let r = rules(&[(Verdict::Deny, "session")]);
        for c in ["cheaphand sessions", "ls sessions", "cheaphand review"] {
            assert!(!matches!(
                bash(&r, Permissions::All, c),
                Judgement::Refuse { .. }
            ));
        }
    }

    #[test]
    fn an_allow_rule_covers_its_command_and_not_its_neighbours() {
        let r = rules(&[
            (Verdict::Allow, "bash(npm test:*)"),
            (Verdict::Allow, "bash(git commit)"),
        ]);
        for s in [
            "npm test",
            "npm test -- --watch",
            "npm test | tail -5",
            "timeout 60 npm test",
            "npm test 2>&1",
            "npm test && ls",
            "git commit",
        ] {
            assert_eq!(bash(&r, Permissions::Ask, s), Judgement::Run, "{s}");
        }
        for s in [
            "npm tester",
            "npm test; rm x",
            "npm test $(rm x)",
            "npm test && npm publish",
            "git commit -m x",
            "npm test > /etc/x",
            "PATH=. npm test",
            "npm test `x`",
            "npm test | sh",
            "npm test & rm x",
            "npm test\nrm x",
            "npm test || rm x",
            "npm test <(rm x)",
            "npm test --prefix /elsewhere",
            "npm test --prefix=../other",
            "npm test --prefix ~/other",
            "npm --prefix /elsewhere test",
            "npm test -C/elsewhere",
            "npm test -C ../other",
            "npm test < /dev/tcp/example.com/80",
            "npm test < ~/.ssh/id_rsa",
            "cd /elsewhere && npm test",
            "cd .. && npm test",
            "command cd .. && npm test",
            "cd ../other; timeout 9 npm test",
            "npm() { rm x; }; npm test",
            "alias npm=rm; npm test",
            "npm_config_prefix=/x npm test",
            "./npm test",
            "/tmp/npm test",
        ] {
            assert!(asks(&bash(&r, Permissions::Ask, s)), "{s}");
        }
        for s in [
            "cd /w/p && npm test",
            "cd sub && npm test",
            "npm test --prefix sub",
            "npm test --prefix /w/p/sub -t x",
            "npm test -- --config=/x",
        ] {
            assert_eq!(bash(&r, Permissions::Ask, s), Judgement::Run, "{s}");
        }
        // What was seen here, or is a file here, is another one elsewhere.
        let r = rules(&[
            (Verdict::Allow, "bash(rm -rf build)"),
            (Verdict::Allow, "bash(make -C ../lib)"),
            (Verdict::Allow, "bash(./run.sh:*)"),
            (Verdict::Allow, "bash(npm:*)"),
            (Verdict::Allow, "bash(cd:*)"),
            (Verdict::Allow, "bash(command:*)"),
            (Verdict::Allow, "bash(pushd:*)"),
            (Verdict::Allow, "bash(popd:*)"),
            (Verdict::Allow, "bash(export:*)"),
        ]);
        for s in [
            "cd /elsewhere && rm -rf build",
            // Nothing is read there as if it were here.
            "cd -P ~/.config && cat gh/hosts.yml",
            "pushd ~/.config && cat gh/hosts.yml",
            "cd && rm -rf build",
            "cd -P /elsewhere && rm -rf build",
            "cd -L -e /elsewhere && rm -rf build",
            "cd -- /elsewhere && rm -rf build",
            "cd -P -- ../other && rm -rf build",
            "command cd /elsewhere && rm -rf build",
            "command -p cd -P /elsewhere && rm -rf build",
            "builtin cd /elsewhere && rm -rf build",
            "\\cd /elsewhere && rm -rf build",
            "pushd /elsewhere && rm -rf build",
            "pushd -n /elsewhere; pushd +1 && rm -rf build",
            "popd; rm -rf build",
            "cd - && rm -rf build",
            "cd \"$X\" && rm -rf build",
            "cd sub/$X && rm -rf build",
            "cd s* && rm -rf build",
            "cd $(cat where) && rm -rf build",
            "CDPATH=/elsewhere; cd sub && rm -rf build",
            "export CDPATH=/elsewhere; cd sub && rm -rf build",
            "cd ../other; ./run.sh x",
        ] {
            assert!(asks(&bash(&r, Permissions::Ask, s)), "{s}");
        }
        for s in [
            "rm -rf build && ls",
            "cd sub && rm -rf build",
            "cd -P sub && rm -rf build",
            "builtin cd -- sub && rm -rf build",
            "pushd sub && rm -rf build",
            "cd sub && cd deep && rm -rf build",
            "make -C ../lib | tail -5",
            "./run.sh x",
            "cd /elsewhere && npm test",
        ] {
            assert_eq!(bash(&r, Permissions::Ask, s), Judgement::Run, "{s}");
        }
        let r = rules(&[(Verdict::Allow, "bash(cargo test:*)")]);
        for s in [
            "cargo test --config 'target.x.runner=\"./x\"'",
            "cargo test --config=build.rustc=\"./x\"",
            "cargo test --manifest-path ../x/Cargo.toml",
        ] {
            assert!(asks(&bash(&r, Permissions::Ask, s)), "{s}");
        }
        assert_eq!(
            bash(
                &r,
                Permissions::Ask,
                "cargo test --manifest-path x/Cargo.toml -q"
            ),
            Judgement::Run
        );
    }

    #[test]
    fn a_yes_to_one_secret_is_none_to_all() {
        let r = Rules::default();
        for s in ["cat .env", "head ~/.ssh/config", "cat x | xargs cat"] {
            let j = bash(&r, Permissions::Ask, s);
            assert!(
                matches!(&j, Judgement::Ask { suggest, .. } if suggest.iter().all(|t| *t == format!("bash({s})"))),
                "{s}: {j:?}"
            );
        }
    }

    #[test]
    fn deny_wins_everywhere() {
        let r = rules(&[
            (Verdict::Allow, "bash"),
            (Verdict::Deny, "bash(git push:*)"),
            (Verdict::Deny, "bash(curl *)"),
            (Verdict::Ask, "bash(npm publish:*)"),
        ]);
        for p in Permissions::ALL {
            for s in [
                "git push",
                "ls; git push -f",
                "echo $(git push)",
                "nohup git push",
                "curl x",
            ] {
                assert!(
                    matches!(bash(&r, p, s), Judgement::Refuse { .. }),
                    "{p} {s}"
                );
            }
        }
        for s in [
            "git -C . push",
            "git -c a=b --no-pager push",
            "/usr/bin/git push",
            "env git push",
            "env -u X A=b git push",
            "timeout 5 /usr/bin/git push",
        ] {
            let j = bash(&r, Permissions::All, s);
            assert!(matches!(j, Judgement::Refuse { .. }), "{s}: {j:?}");
        }
        for s in [
            "bash -c 'git push'",
            "sh -c \"cd x && git -C . push\"",
            "echo git push | sh",
            "x=push; git $x",
            "g=git; $g push",
            "git \"$@\"",
            "python3 - <<'E'\nrun(['git', 'push'])\nE",
            "find . -exec git push \\;",
            "xargs git push",
            "/usr/bin/npm publish",
            "npm --prefix x publish",
            "bash -c 'npm publish'",
            r#"bash -c 'gi""t pu""sh'"#,
            r"bash -c 'g\it push'",
            "bash -lc 'g=git; $g push'",
            "bash -c \"sh -c 'x=push; git \\$x'\"",
            "eval 'g=git;' '$g push'",
            r#"python3 -c 'import os; os.system("gi""t push")'"#,
            r"$'\x67it' push",
            "GIT push",
            "git -c alias.p=push p",
        ] {
            let j = bash(&r, Permissions::All, s);
            assert!(asks(&j), "{s}: {j:?}");
        }
        for s in [
            "git status",
            "git commit -m x",
            "git commit -m \"$m\"",
            "grep -rn 'git push' docs",
            "npm test",
            "bash -c 'npm test'",
            "bash -c 'for f in a b; do echo \"$f\"; done'",
            "make $x",
            "python3 x.py",
        ] {
            assert_eq!(bash(&r, Permissions::All, s), Judgement::Run, "{s}");
        }
        assert!(asks(&bash(&r, Permissions::All, "npm publish")));
        // Where it can't be read for sure, a person looks.
        assert!(asks(&bash(
            &r,
            Permissions::All,
            "case x in x) git push;; esac"
        )));
        assert_eq!(
            bash(&r, Permissions::All, "case x in x) ls;; esac"),
            Judgement::Run
        );
    }

    #[test]
    fn a_chat_elsewhere_reads_what_it_is_about() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().canonicalize().unwrap();
        // The code may be in a folder of cheaphand's own as well.
        for at in ["code/shop", "home/spaces/old-oak/shop"] {
            let (code, own) = (top.join(at), top.join("home/spaces/new-elm"));
            for d in [&code.join("src"), &own, &top.join("other")] {
                std::fs::create_dir_all(d).unwrap();
            }
            for r in [&code, &top.join("other")] {
                assert!(crate::spaces::git(r, &["init", "-q"]).is_some());
            }
            for (f, text) in [("src/a.rs", "fn a() {}"), (".env", "KEY=1")] {
                std::fs::write(code.join(f), text).unwrap();
            }
            std::fs::write(own.join("try.py"), "1").unwrap();
            std::fs::write(top.join("home/token"), "x").unwrap();
            let ground = Ground {
                cwd: own.clone(),
                about: Some(code.clone()),
                user_home: top.clone(),
                roots: vec![own.clone()],
                home: top.join("home"),
                path: "/usr/bin:/bin".into(),
                ..Ground::default()
            };
            let c = code.display();
            let runs = |p, tool: &str, detail: &str, file| {
                let call = Call {
                    tool,
                    detail,
                    file,
                    must_ask: false,
                };
                let j = Rules::default().judge(call, AgentMode::Chat, p, &ground);
                j == Judgement::Run
            };
            for (s, want) in [
                (format!("cd {c} && git diff HEAD~1"), true),
                (format!("cd {c} && git log -3 && rg -n 'fn a' src"), true),
                (format!("cat {c}/src/a.rs; ls"), true),
                (format!("rg -n a {c}/src"), true),
                ("cat try.py".to_owned(), true),
                (format!("cat {c}/.env"), false),
                (format!("cd {c} && cargo test"), false),
                (format!("echo x > {c}/src/a.rs"), false),
                (format!("ls {c}; git -C {}/other log", top.display()), false),
                (format!("ls {c}; cat ../../token"), false),
            ] {
                assert_eq!(runs(Permissions::Ask, "bash", &s, None), want, "{s}");
            }
            // Its own folder is where it may change things, and the code is not.
            let [a, own] =
                [code.join("src/a.rs"), own.join("b.py")].map(|p| p.display().to_string());
            assert!(runs(Permissions::Ask, "read", "", Some((&a, false))));
            assert!(!runs(Permissions::Edits, "edit", "", Some((&a, true))));
            assert!(runs(Permissions::Edits, "write", "", Some((&own, true))));
            assert!(runs(Permissions::Edits, "bash", "echo x > c.py", None));
            assert!(!runs(
                Permissions::Edits,
                "bash",
                &format!("echo x > {a}"),
                None
            ));
        }
    }

    #[test]
    fn each_mode_lets_through_what_it_says() {
        let r = Rules::default();
        let g = tempfile::tempdir().unwrap();
        let ground = Ground {
            cwd: g.path().into(),
            user_home: "/home/me".into(),
            roots: vec![g.path().into()],
            trusted: true,
            ..Ground::default()
        };
        let go = |m, p, s: &str| {
            r.judge(
                Call {
                    tool: "bash",
                    detail: s,
                    file: None,
                    must_ask: false,
                },
                m,
                p,
                &ground,
            )
        };
        assert_eq!(
            go(AgentMode::Chat, Permissions::Edits, "echo x > a"),
            Judgement::Run
        );
        assert!(asks(&go(AgentMode::Chat, Permissions::Edits, "make")));
        assert!(
            matches!(go(AgentMode::Chat, Permissions::Auto, "make all"), Judgement::Judge { suggest } if suggest == ["bash(make all:*)"])
        );
        assert_eq!(
            go(AgentMode::Chat, Permissions::All, "make"),
            Judgement::Run
        );
        assert!(asks(&go(AgentMode::Chat, Permissions::All, "rm -rf ~")));
        assert!(matches!(
            go(AgentMode::Chat, Permissions::Never, "make"),
            Judgement::Refuse { .. }
        ));
        assert_eq!(
            go(AgentMode::Chat, Permissions::Never, "ls"),
            Judgement::Run
        );
        // While it plans, even a session that runs everything asks.
        assert!(asks(&go(AgentMode::Plan, Permissions::All, "echo x > a")));
        assert_eq!(go(AgentMode::Plan, Permissions::Ask, "ls"), Judgement::Run);
        let must = Call {
            tool: "bash",
            detail: "ls",
            file: None,
            must_ask: true,
        };
        assert!(asks(&r.judge(
            must,
            AgentMode::Chat,
            Permissions::All,
            &ground
        )));
    }

    #[test]
    fn work_on_files_goes_by_the_same_measure() {
        let g = tempfile::tempdir().unwrap();
        let ground = Ground {
            cwd: g.path().into(),
            user_home: "/home/me".into(),
            roots: vec![g.path().into()],
            trusted: true,
            ..Ground::default()
        };
        let inside = g.path().join("src/a.rs").display().to_string();
        let go = |r: &Rules, m, p, tool: &str, path: &str| {
            let call = Call {
                tool,
                detail: "",
                file: Some((path, tool != "read")),
                must_ask: false,
            };
            r.judge(call, m, p, &ground)
        };
        let none = Rules::default();
        let (chat, plan) = (AgentMode::Chat, AgentMode::Plan);
        for (m, p, tool, path, runs) in [
            (chat, Permissions::Ask, "read", "/etc/hosts", true),
            (plan, Permissions::Never, "read", &inside, true),
            (
                chat,
                Permissions::Ask,
                "read",
                "/home/me/.ssh/id_rsa",
                false,
            ),
            (chat, Permissions::All, "read", "/home/me/.ssh/id_rsa", true),
            (chat, Permissions::Ask, "edit", &inside, false),
            (chat, Permissions::Edits, "edit", &inside, true),
            (chat, Permissions::Auto, "write", &inside, true),
            (chat, Permissions::Edits, "write", "/etc/hosts", false),
            (chat, Permissions::All, "write", "/etc/hosts", true),
            (plan, Permissions::All, "edit", &inside, false),
            (plan, Permissions::Edits, "edit", &inside, false),
        ] {
            let j = go(&none, m, p, tool, path);
            assert_eq!(
                j == Judgement::Run,
                runs,
                "{m:?} {p:?} {tool} {path}: {j:?}"
            );
        }
        // By another name it is the same file.
        let keys = tempfile::tempdir().unwrap();
        std::fs::write(keys.path().join("id_rsa"), "").unwrap();
        std::os::unix::fs::symlink(keys.path().join("id_rsa"), g.path().join("notes")).unwrap();
        let link = g.path().join("notes").display().to_string();
        assert!(asks(&go(&none, chat, Permissions::Ask, "read", &link)));
        let hook = g.path().join(".git/hooks/x").display().to_string();
        assert!(asks(&go(&none, chat, Permissions::Edits, "write", &hook)));
        let j = go(&none, chat, Permissions::Auto, "write", "/etc/hosts");
        assert!(matches!(j, Judgement::Judge { suggest } if suggest.is_empty()));
        let r = rules(&[(Verdict::Allow, "edit"), (Verdict::Deny, "read")]);
        assert_eq!(go(&r, chat, Permissions::Ask, "edit", "/x"), Judgement::Run);
        let j = go(&r, chat, Permissions::All, "read", "/x");
        assert!(matches!(j, Judgement::Refuse { .. }));
    }

    /// What a session wrote down for its model is read without a question, and nothing else in
    /// cheaphand's folder is read or written that way, whatever that folder is called.
    #[test]
    fn only_what_was_written_down_for_the_model_is_read() {
        for name in [".cheaphand", "state"] {
            let t = tempfile::tempdir().unwrap();
            let top = t.path().canonicalize().unwrap();
            let (home, work) = (top.join(name), top.join("work"));
            let kept = home.join("sessions/1");
            for f in [
                "sessions/1/said.md",
                "sessions/1/pills/a1.md",
                "sessions/1/session.json",
                "sessions/1/pills/x.json",
                "sessions/2/said.md",
                "config.json",
                "token",
            ] {
                let at = home.join(f);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, "").unwrap();
            }
            std::fs::create_dir(&work).unwrap();
            std::fs::write(work.join("a"), "").unwrap();
            let link =
                |to: &str, at: PathBuf| std::os::unix::fs::symlink(home.join(to), at).unwrap();
            link("token", kept.join("pills/b2.md"));
            link("sessions/1/said.md", work.join("said"));
            let ground = Ground {
                cwd: work.clone(),
                user_home: top.clone(),
                // A chat beside a session has its own folder among them.
                roots: vec![work.clone(), kept.clone()],
                trusted: true,
                home: home.clone(),
                kept: kept.clone(),
                path: "/usr/bin:/bin".into(),
                ..Ground::default()
            };
            let go = |tool: &str, detail: &str, file: Option<(&str, bool)>| {
                let call = Call {
                    tool,
                    detail,
                    file,
                    must_ask: false,
                };
                let r = Rules::default();
                r.judge(call, AgentMode::Chat, Permissions::Edits, &ground) == Judgement::Run
            };
            let dir = kept.display().to_string();
            let page = format!("{dir}/said.md");
            for s in [
                "cat @P",
                "grep -n foo @P",
                "grep -n foo @P @D/pills/a1.md | head -5",
                "sed -n 1,20p '@P'",
                "tail -n 5 < @P",
            ] {
                let s = s.replace("@P", &page).replace("@D", &dir);
                assert!(go("bash", &s, None), "{s}");
            }
            for s in [
                "cat @D/session.json",
                "cat @D/pills/b2.md",
                "cat @D/pills/x.json",
                "cat @P @D/session.json",
                "cat @P; cat @D/session.json",
                "cat @P/../session.json",
                "cat @D/said.*",
                "cat @D/*",
                "cat @D/pills/*.md",
                "cat @D/pills/../session.json",
                "cat @D/{said.md,session.json}",
                "cat @PD/session.json",
                "x=@P; cat @D/../2/said.md",
                "cat @D/../2/said.md",
                "cat @D/../../token",
                "cat @H/token",
                "cat @H/config.json",
                "grep -r foo @D",
                "grep -r foo @H",
                "grep -rn foo @P @D",
                "grep -rn foo --include=said.md @D",
                "rg foo @D",
                "rg foo @P @H",
                "find @D -name '*.json' | xargs cat",
                "diff @P @D/session.json",
                "diff -r @D .",
                "cd @D && cat said.md session.json",
                "cd @D; cat session.json",
                "cat @P | tee @P",
                "echo x > @P",
                "echo x >> @P",
                "tee @P < a",
                "cat a > @D/pills/a1.md",
                "cp a @P",
                "cp @P @D/session.json",
                "mv a @P",
                "rm @P",
                "sed -i s/a/b/ @P",
                "touch @D/pills/c3.md",
                "mkdir @D/x",
                "echo x > @D/session.json",
                "echo x > @H/config.json",
                "cd @D && echo x > session.json",
                "echo x > said",
                "ln -s @H/token @D/pills/d4.md",
            ] {
                let s = s.replace("@P", &page).replace("@D", &dir);
                let s = s.replace("@H", &home.display().to_string());
                assert!(!go("bash", &s, None), "{s}");
            }
            // Nor for a session that was started in there, but for the checkout of a pull request.
            for (cwd, s, runs) in [
                ("", "cat token", false),
                ("sessions", "cat 2/said.md", false),
                ("", "grep -r foo .", false),
                ("sessions/2", "cat said.md", false),
                ("pulls", "cat 7.json", false),
                ("spaces/1/shop", "cat b", true),
                ("spaces/1/shop", "echo x > b", true),
                ("spaces/1/shop", "cat ../../../sessions/2/said.md", false),
                ("spaces", "cat ../token", false),
            ] {
                let cwd = home.join(cwd);
                std::fs::create_dir_all(&cwd).unwrap();
                std::fs::write(home.join("spaces/1/shop/b"), "").ok();
                let ground = Ground {
                    roots: vec![cwd.clone()],
                    cwd,
                    ..ground.clone()
                };
                let call = Call {
                    tool: "bash",
                    detail: s,
                    file: None,
                    must_ask: false,
                };
                let r = Rules::default();
                let j = r.judge(call, AgentMode::Chat, Permissions::Edits, &ground);
                assert_eq!(j == Judgement::Run, runs, "{name} {s}: {j:?}");
            }
            for (f, writes, runs) in [
                ("said.md", false, true),
                ("pills/a1.md", false, true),
                ("said.md", true, false),
                ("pills/a1.md", true, false),
                ("session.json", false, false),
                ("session.json", true, false),
                ("pills/b2.md", false, false),
                ("pills/../session.json", false, false),
                ("../2/said.md", false, false),
                ("../../token", false, false),
            ] {
                let path = kept.join(f).display().to_string();
                let tool = if writes { "write" } else { "read" };
                assert_eq!(go(tool, "", Some((&path, writes))), runs, "{tool} {path}");
            }
        }
    }

    #[test]
    fn tools_of_servers_have_rules_too() {
        let r = rules(&[
            (Verdict::Allow, "files/*"),
            (Verdict::Deny, "files/delete"),
            (Verdict::Allow, "maps"),
        ]);
        let go = |t: &str| {
            r.judge(
                Call {
                    tool: t,
                    detail: "{}",
                    file: None,
                    must_ask: false,
                },
                AgentMode::Chat,
                Permissions::Ask,
                &ground(),
            )
        };
        assert_eq!(
            (go("files/read"), go("maps/find")),
            (Judgement::Run, Judgement::Run)
        );
        assert!(matches!(go("files/delete"), Judgement::Refuse { .. }));
        assert_eq!(
            go("other/x"),
            Judgement::Ask {
                why: String::new(),
                suggest: vec!["other/x".into()]
            }
        );
    }

    #[test]
    fn suggestions_are_never_wider_than_they_look() {
        let r = Rules::default();
        let of = |s: &str| match bash(&r, Permissions::Ask, s) {
            Judgement::Ask { suggest, .. } => suggest,
            j => panic!("{s}: {j:?}"),
        };
        assert_eq!(
            of("cargo build --release && cargo test"),
            ["bash(cargo build:*)", "bash(cargo test:*)"]
        );
        assert_eq!(of("npm run lint"), ["bash(npm run lint:*)"]);
        assert_eq!(of("python3 x.py"), ["bash(python3 x.py)"]);
        assert_eq!(of("sudo reboot"), ["bash(sudo reboot)"]);
        assert_eq!(of("rm a"), ["bash(rm a)"]);
        assert_eq!(of("$X"), ["bash($X)"]);
        assert!(of("python3 - <<'E'\nx\nE").is_empty());
        assert_eq!(of("uv run pytest -q"), ["bash(uv run pytest:*)"]);
        assert_eq!(of("npm create vite x"), ["bash(npm create vite:*)"]);
        assert_eq!(of("nix build x"), ["bash(nix build:*)"]);
        // What else was allowed would be so anywhere.
        for s in ["cd -P sub", "pushd sub", "popd", "pushd /elsewhere"] {
            assert_eq!(of(s), [format!("bash({s})")]);
        }
        assert_eq!(
            of("cd -P sub && cargo test"),
            ["bash(cd -P sub && cargo test)"]
        );
        // A rule on what these begin with would let anything through.
        for s in [
            "python3.12 x.py",
            "/usr/bin/python3 x.py",
            "uv run python x.py",
            "uv run python3.12 x.py",
            "poetry run python x.py",
            "bundle exec ruby x",
            "npm exec node x",
            "pnpm tsx x",
            "npx tsx x.ts",
            "npx -y tsx x.ts",
            "busybox sh",
            "setsid make",
            "docker exec c sh",
            "docker run a",
            "kubectl exec p",
            "rustup run stable cargo test",
            "cargo +nightly test",
            "deno run x.ts",
            "git config core.pager x",
            "git submodule foreach x",
            "sed -i s/a/b/ x",
            "watch make",
            "gtimeout 5 make",
            "ccache gcc x.c",
            "cross-env X=1 make",
            "powershell.exe -c x",
            "cheaphand -p x",
            "claude -p x",
            "java -jar x.jar",
            "pipenv run python x.py",
            "conda run -n e make",
            "nix develop -c make",
            "gh alias set x y",
            "npm config set script-shell ./x",
            "npm init -y",
        ] {
            assert_eq!(of(s), [format!("bash({s})")]);
        }
    }

    #[test]
    fn all_edits_are_those_of_the_project() {
        let r = rules(&[(Verdict::Allow, "edits")]);
        for s in ["touch a", "cp a b", "mkdir -p x && mv a x"] {
            assert_eq!(bash(&r, Permissions::Ask, s), Judgement::Run, "{s}");
            assert_eq!(bash(&r, Permissions::Never, s), Judgement::Run, "{s}");
        }
        for s in ["cp a /etc/x", "cp ~/.ssh/id_rsa a", "make", "rm -rf /w"] {
            assert!(asks(&bash(&r, Permissions::Ask, s)), "{s}");
            let j = bash(&r, Permissions::Never, s);
            assert!(matches!(j, Judgement::Refuse { .. }), "{s}");
        }
        let file = |tool, path, mode| {
            let call = Call {
                tool,
                detail: "",
                file: Some((path, tool != "read")),
                must_ask: false,
            };
            r.judge(call, mode, Permissions::Ask, &ground())
        };
        assert_eq!(file("edit", "/w/p/a", AgentMode::Chat), Judgement::Run);
        let none = |j| matches!(j, Judgement::Ask { suggest, .. } if suggest.is_empty());
        for (tool, path) in [
            ("write", "/home/me/.bashrc"),
            ("edit", "/w/p/.git/hooks/pre-push"),
            ("read", "/home/me/.ssh/id_rsa"),
        ] {
            assert!(none(file(tool, path, AgentMode::Chat)), "{path}");
        }
        assert!(none(file("edit", "/w/p/a", AgentMode::Plan)));
        assert!(asks(&bash(&Rules::default(), Permissions::Ask, "touch a")));
    }

    #[test]
    fn every_suggestion_does_what_it_is_for() {
        for s in [
            "cargo build --release && cargo test",
            "npm run lint",
            "python3 x.py",
            "make x | tee /dev/null",
            "touch a",
            "FOO=1 make x",
            "npm test --prefix /elsewhere",
            "cat .env",
        ] {
            let mut r = Rules::default();
            let Judgement::Ask { suggest, .. } = bash(&r, Permissions::Ask, s) else {
                panic!("{s}")
            };
            for t in &suggest {
                r.add(Verdict::Allow, t, Keep::Session).unwrap();
            }
            assert_eq!(
                bash(&r, Permissions::Ask, s),
                Judgement::Run,
                "{s} with {suggest:?}"
            );
        }
    }

    #[test]
    fn a_rule_takes_no_program_along() {
        let r = rules(&[
            (Verdict::Allow, "bash(git push:*)"),
            (Verdict::Allow, "bash(git fetch:*)"),
            (Verdict::Allow, "bash(git rebase:*)"),
            (Verdict::Allow, "bash(go test:*)"),
            (Verdict::Allow, "bash(go list:*)"),
            (Verdict::Allow, "bash(make test:*)"),
            (Verdict::Allow, "bash(npm test:*)"),
        ]);
        for s in [
            "npm test --silent -- --shell",
            "git push -u origin HEAD",
            "git push --force-with-lease origin \"$b\"",
            "git push origin $(git branch --show-current)",
            "git fetch --all --tags --prune",
            "git rebase -i --autosquash main",
            "go test $(go list ./... | grep -v x) -run Exec",
            "make test -j4 ARGS='-k foo'",
        ] {
            assert_eq!(bash(&r, Permissions::Ask, s), Judgement::Run, "{s}");
        }
        for s in [
            "git push --receive-pack='touch x' .",
            "git push --rec 'touch x' .",
            "git push 'ext::sh -c touch% x'",
            "x='ext::sh -c touch% x'; git push \"$x\"",
            "for x in --exec=./x; do git push $x .; done",
            "git push $(echo --exec=./x) .",
            "git fetch --upload-pack ./x .",
            "git rebase -x 'touch x' main",
            "git rebase --ex='touch x' main",
            "go test -exec ./x ./...",
            "npm test --script-shell=./x",
            "npm test --script-sh ./x",
            "go test -toolexec=./x ./...",
            "make test SHELL=./x",
            "make test --eval='$(shell touch x)'",
            "make test X='$(shell touch x)'",
            "make test -f x",
        ] {
            let j = bash(&r, Permissions::Ask, s);
            assert!(asks(&j), "{s}");
            // What it offers is that one alone.
            if let Judgement::Ask { suggest, .. } = j {
                assert!(
                    suggest.iter().all(|r| !r.contains(":*")),
                    "{s}: {suggest:?}"
                );
            }
        }
        for s in [
            "fd -x touch",
            "sort -o a b",
            "man -P ./x ls",
            "sqlite3 a .tables",
        ] {
            let j = bash(&Rules::default(), Permissions::Ask, s);
            let exact = format!("bash({s})");
            assert!(
                matches!(&j, Judgement::Ask { suggest, .. } if *suggest == [exact]),
                "{s}: {j:?}"
            );
        }
    }

    #[test]
    fn a_rule_is_read_and_written_the_same() {
        for (s, t) in [
            ("Bash(git log:*)", "bash(git log:*)"),
            ("shell", "bash"),
            ("bash(*)", "bash"),
            (" a/b ", "a/b"),
        ] {
            assert_eq!(s.parse::<RuleText>().unwrap().to_string(), t);
        }
        for s in ["", "bash(", "bash()", "a b", "files(x)"] {
            assert!(s.parse::<RuleText>().is_err(), "{s}");
        }
        let mut r = rules(&[(Verdict::Allow, "bash(ls)")]);
        assert!(r.remove(Verdict::Deny, "bash(ls)").is_none());
        assert!(r.remove(Verdict::Allow, "Bash(ls)").is_some() && r.list().is_empty());
    }

    /// What another program's rule lets run stays in the project, and starts nothing else.
    #[test]
    fn a_rule_from_elsewhere_stays_in_the_project() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().canonicalize().unwrap();
        let root = top.join("p");
        for d in [".git/hooks", ".claude", "src", "../out"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("a"), "").unwrap();
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, root.join(at)).unwrap();
        link("../out", "link");
        link(".git", "g");
        link("src", "s");
        let ground = Ground {
            cwd: root.clone(),
            user_home: top.clone(),
            roots: vec![root.clone()],
            home: top.join("home"),
            ..Ground::default()
        };
        let mut r = Rules::default();
        for p in [
            "cp",
            "sed",
            "git",
            "nohup",
            "rm",
            "sort",
            "tar",
            "tee",
            "touch",
            "env",
            "cheaphand",
            "split",
        ] {
            r.add_from(Verdict::Allow, &format!("bash({p}:*)"), Keep::User, "x")
                .unwrap();
        }
        for (runs, line) in [
            (true, "touch src/y"),
            (true, "touch s/y"),
            (true, "rm -r src"),
            (true, "cp a b"),
            (true, "git push -u origin main"),
            (true, "tar cf a.tar src"),
            (true, "sort a"),
            (true, "cd src && touch y"),
            (true, "touch src/*"),
            (true, "sed s/a/b/ a"),
            (false, "cd .git && tee config"),
            (false, "cd g; touch y"),
            (false, "cd link && touch y"),
            (false, "cd src && touch ../.git/x"),
            (false, "cd src && git push"),
            (false, "touch */y"),
            (false, "rm -r *"),
            (false, "touch .g*/x"),
            (false, "rm -rf ."),
            (false, "rm -rf src/.."),
            (false, "sed '1e id' a"),
            (false, "sed s/x/id/e a"),
            (false, "touch link/y"),
            (false, "rm -r link/"),
            (false, "rm -r link"),
            (false, "touch g/config"),
            (false, "tee .git/config"),
            (false, "tee .GIT/config"),
            (false, "rm -r .git"),
            (false, "cp a .git/hooks/pre-commit"),
            (false, "tee .claude/settings.json"),
            (false, "tee src/../.claude/settings.json"),
            (false, "git config core.hooksPath x"),
            (false, "nohup git config core.hooksPath x"),
            (false, "nohup git -c alias.x='!id' x"),
            (false, "git clone -u ./x src y"),
            (false, "tar cf a.tar . -I id"),
            (false, "tar --use-comp=id -cf a.tar src"),
            (false, "sort --compress-program=id a"),
            (false, "sort --compress-prog id a"),
            (false, "split --filter=id a"),
            (false, "cheaphand use-config claude --yes"),
            (
                false,
                "env -u CHEAPHAND_SENDS cheaphand use-config claude --yes",
            ),
            (false, "nohup /opt/x/cheaphand -p x"),
        ] {
            assert_eq!(bash_in(&r, &ground, line) == Judgement::Run, runs, "{line}");
        }
    }

    fn bash_in(r: &Rules, ground: &Ground, command: &str) -> Judgement {
        let call = Call {
            tool: "bash",
            detail: command,
            file: None,
            must_ask: false,
        };
        r.judge(call, AgentMode::Chat, Permissions::Ask, ground)
    }
}
