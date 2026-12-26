//! A tool call in one line: what it did, and how it ended.

use std::borrow::Cow;

use cheaphand_protocol::{Intent, Laid};
use cheaphand_text::{count, duration, first_line, plural};
use serde_json::Value;

use crate::code::lang_of;
use crate::entry::{Call, CallState, Step, SubAgent};
use crate::show::{clean, lines_of, plain_command};

/// What fits on the line of a call that is folded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brief {
    /// `Read`, `Edited` or `Wrote`, or whose work it is; empty for a command, which speaks for
    /// itself.
    pub verb: Cow<'static, str>,
    /// The files, the command or the tool and what it is given, on one line.
    pub what: String,
    /// Lines of a file that came and went, where that is known.
    pub change: Option<(usize, usize)>,
    /// How it goes, how it ended, or what it said if that is short.
    pub note: String,
}

/// One of the sessions that an agent laid out with an intent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Piece {
    /// The beginning of its id where it was there already, or `this` for the session itself.
    pub id: String,
    pub deep: usize,
    pub title: String,
    /// What done means, or what is to be found out first.
    pub says: String,
    /// It has to be found out first.
    pub needs: bool,
}

fn pieces(list: &[Laid], deep: usize, out: &mut Vec<Piece>) {
    for l in list {
        let i = Intent {
            text: l.intent.clone(),
            open: l.open.clone(),
            ..Intent::default()
        };
        out.push(Piece {
            id: l.id.clone(),
            deep,
            title: match l.title.as_str() {
                "" if l.id == "this" => "The goal".to_owned(),
                "" => l.id.clone(),
                t => first_line(t, LONG),
            },
            says: i.in_a_line(),
            needs: l.intent.is_empty() && !l.open.is_empty(),
        });
        pieces(&l.under, deep + 1, out);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deed {
    Read,
    Edit,
    Write,
}

impl Deed {
    fn verb(self, state: CallState) -> &'static str {
        match (self, state) {
            (Self::Read, CallState::Running) => "Reading",
            (Self::Read, _) => "Read",
            (Self::Edit, CallState::Running) => "Editing",
            (Self::Edit, CallState::Done) => "Edited",
            (Self::Edit, _) => "Edit",
            (Self::Write, CallState::Running) => "Writing",
            (Self::Write, CallState::Done) => "Wrote",
            (Self::Write, _) => "Write",
        }
    }
}

/// Longest text a line can have use for.
const LONG: usize = 400;

/// What a review is called that was sent again, since that says no title.
const AGAIN: &str = "the review";

impl Call {
    pub fn brief(&self) -> Brief {
        if let Some(m) = &self.session {
            return Brief {
                verb: match (self.state, m.new) {
                    (CallState::Asking, true) => "Make a session",
                    (CallState::Asking, false) => "Write to",
                    (_, true) => "Made the session",
                    (_, false) => "Wrote to",
                }
                .into(),
                what: first_line(&m.title, LONG),
                ..Brief::default()
            };
        }
        if let Some((title, change)) = self.sent() {
            return Brief {
                verb: if title == AGAIN {
                    "Updated"
                } else {
                    "Sent for review"
                }
                .into(),
                what: first_line(&title, LONG),
                change: Some(change),
                ..Brief::default()
            };
        }
        if self.tool == "progress" && self.state == CallState::Done {
            // How far it is stands beside the conversation.
            return Brief {
                verb: "Progress".into(),
                what: first_line(&self.args, LONG),
                ..Brief::default()
            };
        }
        if let Some(all) = self.laid() {
            let new = all.iter().filter(|p| p.id.is_empty()).count();
            let (verb, what) = match all.as_slice() {
                _ if new > 0 => (
                    "Laid out",
                    format!("{} under this one", plural(new, "chat")),
                ),
                [p] if p.id == "this" => ("Wrote down", "the goal of this session".to_owned()),
                [p] => (
                    "Wrote down",
                    format!("the intent of \u{201c}{}\u{201d}", p.title),
                ),
                _ => (
                    "Wrote down",
                    format!("the intents of {}", plural(all.len(), "chat")),
                ),
            };
            return Brief {
                verb: verb.into(),
                what,
                note: match all.iter().filter(|p| p.needs).count() {
                    0 => String::new(),
                    1 => "1 needs an intent first".to_owned(),
                    n => format!("{n} need an intent first"),
                },
                ..Brief::default()
            };
        }
        if self.tool == "ask" {
            return Brief {
                verb: match self.state {
                    CallState::Running => "Asking you".into(),
                    _ => "Asked you".into(),
                },
                what: first_line(&plain_command(&self.args), LONG),
                // All that was said, where there is room for it.
                note: match self.result().0.trim() {
                    said if self.state == CallState::Done && said.contains('\n') => {
                        clean(&said.replace('\n', " · ")).into_owned()
                    }
                    _ => self.ending(false),
                },
                ..Brief::default()
            };
        }
        if self.is_agent() {
            return Brief {
                verb: self.sub.says().into(),
                what: self.sub.title_or(self.said()),
                change: None,
                note: match self.doing() {
                    Some(now) => now,
                    None => self.ending(true),
                },
            };
        }
        let named = named(&self.tool, self.said(), self.state);
        let change = self.is_diff().then(|| changed_lines(&self.output));
        let (verb, what) = match named {
            Some((d, files)) => (d.verb(self.state), files),
            None if self.is_shell() => ("", self.said().to_owned()),
            None => ("", with_tool(&self.tool, self.said())),
        };
        Brief {
            verb: verb.into(),
            what: first_line(&plain_command(&what), LONG),
            change,
            note: self.ending(!verb.is_empty()),
        }
    }

    /// The language of what it shows: of the file that it read, or changed. Empty where that isn't
    /// one file, or its name says nothing.
    pub fn lang(&self) -> String {
        let Some((_, files)) = named(&self.tool, self.said(), self.state) else {
            return String::new();
        };
        let mut all = files.split(", ").filter(|f| !f.starts_with("lines "));
        let first = all.next().map_or("", lang_of);
        if all.all(|f| lang_of(f) == first) {
            first.to_owned()
        } else {
            String::new()
        }
    }

    /// What it laid out as sessions with intents, line by line as it stands below each other.
    pub fn laid(&self) -> Option<Vec<Piece>> {
        if self.tool != "bash" || self.state != CallState::Done {
            return None;
        }
        let told = self.args.split_once("intents lay")?.1;
        let list = told.get(told.find(['[', '{'])?..=told.rfind([']', '}'])?)?;
        self.output.contains("Laid out.").then_some(())?;
        let mut out = Vec::new();
        pieces(&Laid::read(list).ok()?, 0, &mut out);
        Some(out)
    }

    /// The title of the change that it sent the user for review, and how many lines came and went.
    pub fn sent(&self) -> Option<(String, (usize, usize))> {
        const SAID: &str = "Sent to the user for review: ";
        if self.tool != "bash" || self.state != CallState::Done {
            return None;
        }
        let said = self.output.lines().find_map(|l| l.strip_prefix(SAID))?;
        let count = |mark: char| {
            let digits = said.split(mark).nth(1)?;
            let end = digits.find(|c: char| !c.is_ascii_digit());
            digits[..end.unwrap_or(digits.len())].parse().ok()
        };
        let title = title_in(&self.args).unwrap_or_else(|| AGAIN.to_owned());
        Some((title, (count('+')?, count('\u{2212}')?)))
    }

    /// Whether all it did was to look at files.
    pub(crate) fn only_read(&self) -> bool {
        self.state == CallState::Done
            && matches!(
                named(&self.tool, self.said(), self.state),
                Some((Deed::Read, _))
            )
    }

    fn ending(&self, said: bool) -> String {
        let (body, status) = self.result();
        // That it went well shows without the words.
        let status = match status.strip_prefix("exit 0") {
            Some(rest) if self.state == CallState::Done => {
                rest.trim_start_matches(" · ").to_owned()
            }
            _ => status,
        };
        let with = |more: String| match (status.is_empty(), more.is_empty()) {
            (_, true) => status.clone(),
            (true, _) => more,
            _ => format!("{status} · {more}"),
        };
        match self.state {
            CallState::Asking => "asks".to_owned(),
            CallState::Running if self.tool == "ask" => String::new(),
            // It says what it waits for.
            CallState::Running if self.tool.contains('/') && !self.output.is_empty() => {
                self.output.lines().last().unwrap_or_default().to_owned()
            }
            CallState::Running => "running".to_owned(),
            CallState::Denied => status,
            CallState::Failed => {
                // Below what a server says the model reads how its tools are used.
                let ends = ["\n\nWhat it takes: ", " It has:\n"];
                let cut = ends.iter().filter_map(|e| body.find(e)).min();
                let served = self.tool.contains('/');
                let body = cut.filter(|_| served).map_or(body, |at| &body[..at]);
                let own = format!("{}: ", self.tool);
                let why = reason(body);
                with(why.strip_prefix(&own).unwrap_or(&why).to_owned())
            }
            CallState::Done if said => status,
            CallState::Done => {
                let body = clean(body.trim());
                match body.lines().count() {
                    0 => status,
                    1 if body.chars().count() <= 60 => with(body.into_owned()),
                    n => with(summed_up(&body).unwrap_or_else(|| lines_of(n, &body))),
                }
            }
        }
    }
}

/// What a command gives after `--title`.
fn title_in(command: &str) -> Option<String> {
    let rest = command.split_once("--title")?.1;
    let rest = rest.strip_prefix(['=', ' '])?.trim_start();
    let mut cs = rest.chars();
    let first = cs.next()?;
    let mut out = String::new();
    if !matches!(first, '"' | '\'') {
        return rest.split_whitespace().next().map(str::to_owned);
    }
    while let Some(c) = cs.next().filter(|c| *c != first) {
        match c {
            '\\' if first == '"' => out.extend(cs.next()),
            c => out.push(c),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What a step of a sub-agent did, in the same words.
pub(crate) fn step(s: &Step) -> String {
    if s.is_agent() {
        return format!("{} {}", s.sub.says(), s.sub.title_or(s.said()));
    }
    match named(&s.tool, s.said(), s.state) {
        Some((d, files)) => format!("{} {files}", d.verb(s.state)),
        None if s.tool == "bash" => s.said().to_owned(),
        None => with_tool(&s.tool, s.said()),
    }
}

fn with_tool(tool: &str, args: &str) -> String {
    match args.trim_end() {
        "" => tool.to_owned(),
        // The question says that it is one.
        args if tool == "ask" => args.to_owned(),
        args => format!("{tool} {args}"),
    }
}

impl SubAgent {
    /// Whose work it is.
    pub fn says(&self) -> String {
        if self.name.is_empty() {
            "Agent:".to_owned()
        } else {
            format!("Agent ({}):", self.name)
        }
    }

    /// What it is for, in a line. `task` is what it was given.
    pub fn title_or(&self, task: &str) -> String {
        if self.title.is_empty() {
            first_line(&plain_command(task), LONG)
        } else {
            self.title.clone()
        }
    }

    /// The model that it works with, and what that took so far where that is told.
    pub fn facts(&self, model: &str, tells: bool) -> String {
        let took = match self.used.credits().filter(|_| tells) {
            Some(n) if n > 0 => format!("{} credits", crate::spending::cost(n)),
            _ if self.used.input + self.used.output > 0 => {
                format!("{} tokens", count(self.used.input + self.used.output))
            }
            _ => String::new(),
        };
        let parts = [model, &took];
        let parts = parts.into_iter().filter(|p| !p.is_empty());
        parts.collect::<Vec<_>>().join(" \u{b7} ")
    }
}

impl Call {
    /// What a sub-agent does right now. `None` once it is done.
    pub fn doing(&self) -> Option<String> {
        let now = self
            .sub
            .works
            .then(|| doing(&self.steps, self.state, self.sub.seconds))?;
        Some(match self.sub.seconds {
            0 => now,
            s => format!("{} · {now}", so_long(s)),
        })
    }
}

/// So many seconds, without parts of one.
pub(crate) fn so_long(seconds: u64) -> String {
    duration(seconds * 1000).replace(".0s", "s")
}

/// So many seconds after it began a sub-agent without a step isn't only starting.
const STARTS: u64 = 5;

pub(crate) fn doing(steps: &[Step], state: CallState, seconds: u64) -> String {
    let runs = |s: &&Step| s.state == CallState::Running || s.sub.works;
    let all = Step::flat(steps);
    let asks = all.iter().any(|s| s.1.state == CallState::Asking);
    match steps.iter().rev().find(runs) {
        _ if asks || state == CallState::Asking => "waits for your answer".to_owned(),
        Some(s) => first_line(&plain_command(&s.line()), LONG),
        None if steps.is_empty() && seconds < STARTS => "starts".to_owned(),
        None if steps.is_empty() => "thinks".to_owned(),
        None => format!("thinks, after {}", plural(steps.len(), "step")),
    }
}

/// How many steps these are of a sub-agent, called commands where they are nothing else.
pub fn steps_of<'a>(steps: impl IntoIterator<Item = &'a Step>) -> String {
    let (mut n, mut others) = (0, false);
    for s in steps {
        n += 1;
        others |= s.tool != "bash";
    }
    plural(n, if others { "step" } else { "command" })
}

/// What is told first of what a tool was given, where the tool is none that is known here.
const TELLING: [&str; 16] = [
    "title",
    "task",
    "query",
    "question",
    "pattern",
    "name",
    "path",
    "file",
    "file_path",
    "url",
    "command",
    "prompt",
    "text",
    "message",
    "description",
    "id",
];

/// What a tool was given, for a line on it: paths as seen from the folder `cwd`, and in place of
/// JSON what says most. `None` where that is no other than `args`.
pub(crate) fn short(tool: &str, args: &str, cwd: &str, home: &str) -> Option<String> {
    const FEW: usize = 2;
    let near = |t: &str| {
        let mut t = t.to_owned();
        for (from, to) in [(cwd, ""), (home, "~/")] {
            if from.len() > 1 {
                let from = format!("{}/", from.trim_end_matches('/'));
                if to.is_empty() || !matches!(tool, "bash" | "!") {
                    t = t.replace(&from, to);
                }
            }
        }
        t
    };
    let is_here = |t: &str| !cwd.is_empty() && t.trim_end_matches('/') == cwd;
    let out = match tool {
        "ask" => return None,
        // It is told where it is, which its user knows.
        "agent" => match args.strip_prefix(&format!("In {cwd}, ")) {
            Some(rest) if !cwd.is_empty() => near(rest),
            _ => near(args),
        },
        "bash" | "!" => {
            let rest = args.trim_start().strip_prefix("cd ").and_then(|r| {
                let (to, rest) = r.split_once("&&")?;
                is_here(to.trim().trim_matches(['"', '\''])).then(|| rest.trim_start())
            });
            near(rest.unwrap_or(args))
        }
        _ => match serde_json::from_str::<Value>(args) {
            Ok(Value::Object(all)) => {
                let text = |v: &Value| {
                    let t = v.as_str().filter(|t| !t.trim().is_empty() && !is_here(t))?;
                    Some(first_line(&near(t), 200))
                };
                let told = TELLING.iter().filter_map(|k| text(all.get(*k)?));
                let mut told: Vec<_> = told.take(FEW).collect();
                if told.is_empty() {
                    let others = all.iter().filter_map(|(k, v)| match v {
                        Value::Number(n) => Some(format!("{k} {n}")),
                        v => text(v),
                    });
                    told = others.take(FEW).collect();
                }
                told.join(", ")
            }
            _ => near(args),
        },
    };
    (out != args).then_some(out)
}

/// The last line, where a check or a build says there how it went.
fn summed_up(output: &str) -> Option<String> {
    const SIGNS: [&str; 6] = [
        "passed",
        "success",
        "finished",
        "completed",
        "up to date",
        "0 errors",
    ];
    let last = output.lines().next_back()?.trim();
    let small = last.to_lowercase();
    let fits = last.chars().count() <= 100 && SIGNS.iter().any(|s| small.contains(s));
    fits.then(|| last.to_owned())
}

/// The line that says best what went wrong: the last that speaks of an error, else the last.
fn reason(output: &str) -> String {
    const SIGNS: [&str; 8] = [
        "error",
        "fail",
        "fatal",
        "denied",
        "not found",
        "no such",
        "panic",
        "cannot",
    ];
    let output = clean(output);
    let mut lines = output.lines().rev().map(str::trim);
    let bad = |l: &&str| {
        let l = l.to_lowercase();
        SIGNS.iter().any(|s| l.contains(s))
    };
    let found = lines.clone().take(200).find(bad);
    let line = found.or_else(|| lines.find(|l| !l.is_empty()));
    first_line(line.unwrap_or_default(), 200)
}

fn changed_lines(diff: &str) -> (usize, usize) {
    let of = |c| diff.lines().filter(|l| l.starts_with(c)).count();
    (of('+'), of('-'))
}

/// What a tool did to which files, where that is certain. A command is only named once it went
/// well: until then, and when it failed, what matters is the command.
fn named(tool: &str, args: &str, state: CallState) -> Option<(Deed, String)> {
    let deed = match tool {
        _ if args.trim().is_empty() => return None,
        "read" => Deed::Read,
        "edit" => Deed::Edit,
        "write" => Deed::Write,
        "bash" if state == CallState::Done => return of_command(args.trim()),
        _ => return None,
    };
    Some((deed, args.to_owned()))
}

// ---------------------------------------------------------------- shell commands

/// The word a shell would make of it, or what stands between two commands.
#[derive(Debug, PartialEq, Eq)]
enum Part {
    Word(String),
    Then,
    Pipe,
}

/// Takes a command apart. `None` for everything that isn't plain words, quotes, pipes and one
/// command after another: a shell does more with those than can be told here.
fn parts(command: &str) -> Option<Vec<Part>> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut cs = command.chars().peekable();
    while let Some(c) = cs.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_default();
                loop {
                    match cs.next()? {
                        '\'' => break,
                        c => w.push(c),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match cs.next()? {
                        '"' => break,
                        '$' | '`' | '\\' | '!' => return None,
                        c => w.push(c),
                    }
                }
            }
            ' ' | '\t' | '\n' | ';' | '&' | '|' => {
                out.extend(word.take().map(Part::Word));
                match c {
                    '\n' | ';' => out.push(Part::Then),
                    '&' if cs.next_if_eq(&'&').is_some() => out.push(Part::Then),
                    '|' if cs.peek() != Some(&'|') => out.push(Part::Pipe),
                    '&' | '|' => return None,
                    _ => {}
                }
            }
            '<' | '>' | '(' | ')' | '{' | '}' | '$' | '`' | '\\' | '#' | '!' => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word.map(Part::Word));
    Some(out)
}

fn of_command(command: &str) -> Option<(Deed, String)> {
    if let Some(found) = here_document(command) {
        return Some(found);
    }
    let parts = parts(command)?;
    let mut all: Option<Deed> = None;
    let mut files: Vec<String> = Vec::new();
    for one in parts.split(|p| *p == Part::Then) {
        if one.is_empty() {
            continue;
        }
        let mut fed = false;
        for stage in one.split(|p| *p == Part::Pipe) {
            let words: Vec<_> = stage
                .iter()
                .filter_map(|p| match p {
                    Part::Word(w) => Some(w.as_str()),
                    _ => None,
                })
                .collect();
            let (deed, its) = of_words(&words)?;
            // The first command of a pipe has the files, and the others only pick lines of them.
            if fed != its.is_empty()
                || (fed && deed == Deed::Edit)
                || all.is_some_and(|d| d != deed)
            {
                return None;
            }
            all = Some(deed);
            fed = true;
            for f in its {
                if !files.contains(&f) {
                    files.push(f);
                }
            }
        }
    }
    Some((all?, files.join(", ")))
}

/// What a command of plain words does, and to which files.
fn of_words(words: &[&str]) -> Option<(Deed, Vec<String>)> {
    let (name, rest) = words.split_first()?;
    let mut deed = Deed::Read;
    let mut files = Vec::new();
    let mut lines = None;
    let mut rest = rest.iter().copied().peekable();
    match *name {
        "cat" | "nl" | "bat" => {
            for w in rest {
                match w {
                    "-" => return None,
                    w if w.starts_with('-') => {}
                    w => files.push(w.to_owned()),
                }
            }
        }
        "head" | "tail" => {
            while let Some(w) = rest.next() {
                match w {
                    "-n" | "-c" => {
                        rest.next()?;
                    }
                    w if w.starts_with('-') => {
                        // `tail -f` waits for more, which is another thing.
                        if !w[1..].contains(|c: char| c.is_ascii_digit()) {
                            return None;
                        }
                    }
                    w => files.push(w.to_owned()),
                }
            }
        }
        "sed" => {
            let mut script = None;
            let mut quiet = false;
            while let Some(w) = rest.next() {
                match w {
                    "-n" => quiet = true,
                    "-E" | "-r" => {}
                    "-e" if script.is_none() => script = Some(rest.next()?),
                    // On a Mac the empty word after it is the ending of a copy that isn't kept.
                    "-i" => {
                        deed = Deed::Edit;
                        rest.next_if_eq(&"");
                    }
                    w if w.starts_with('-') => return None,
                    w if script.is_none() => script = Some(w),
                    w => files.push(w.to_owned()),
                }
            }
            let script = script?;
            let fits = match deed {
                Deed::Edit => harmless(script, "sdpaicy"),
                _ => quiet && harmless(script, "p"),
            };
            if !fits {
                return None;
            }
            lines = range(script);
        }
        _ => return None,
    }
    if let (Some((from, to)), Deed::Read, [file]) = (lines, deed, files.as_mut_slice()) {
        file.push_str(&format!(", lines {from} to {to}"));
    }
    Some((deed, files))
}

/// `1,80` of `1,80p`.
fn range(script: &str) -> Option<(u32, u32)> {
    let (from, to) = script.strip_suffix('p')?.split_once(',')?;
    Some((from.parse().ok()?, to.parse().ok()?))
}

/// Whether a script for `sed` has no commands but these, so that it neither runs anything nor
/// touches a file of its own.
fn harmless(script: &str, commands: &str) -> bool {
    /// Goes past the text up to the next `end`.
    fn past(cs: &mut std::iter::Peekable<std::str::Chars<'_>>, end: char) -> Option<()> {
        loop {
            match cs.next()? {
                '\\' => {
                    cs.next()?;
                }
                c if c == end => return Some(()),
                _ => {}
            }
        }
    }
    let mut cs = script.chars().peekable();
    let mut all = || -> Option<()> {
        loop {
            while cs.next_if(|c| " ;\n".contains(*c)).is_some() {}
            if cs.peek().is_none() {
                return Some(());
            }
            // Which lines: by number, or by a pattern.
            while let Some(c) = cs.next_if(|c| "/0123456789$,! ".contains(*c)) {
                if c == '/' {
                    past(&mut cs, '/')?;
                }
            }
            let c = cs.next()?;
            if !commands.contains(c) {
                return None;
            }
            match c {
                's' | 'y' => {
                    let end = cs.next()?;
                    past(&mut cs, end)?;
                    past(&mut cs, end)?;
                    while cs.next_if(|c| "gIip0123456789".contains(*c)).is_some() {}
                }
                'a' | 'i' | 'c' => while cs.next_if(|c| *c != '\n').is_some() {},
                _ => {}
            }
            if cs.peek().is_some_and(|c| !" ;\n".contains(*c)) {
                return None;
            }
        }
    };
    all().is_some()
}

/// `cat > FILE <<'EOF'`, the text, and nothing after its end.
fn here_document(command: &str) -> Option<(Deed, String)> {
    let (first, text) = command.split_once('\n')?;
    let rest = first.strip_prefix("cat ")?;
    // The two come in either order.
    let (mut deed, mut file, mut end) = (None, None, None);
    let mut rest = rest.trim();
    while !rest.is_empty() {
        let (kind, after) = if let Some(r) = rest.strip_prefix("<<") {
            ("<<", r)
        } else if let Some(r) = rest.strip_prefix(">>") {
            (">>", r)
        } else {
            (">", rest.strip_prefix('>')?)
        };
        let after = after.trim_start();
        let long = after.find([' ', '<', '>']).unwrap_or(after.len());
        let (word, left) = after.split_at(long);
        rest = left.trim_start();
        let slot = if kind == "<<" { &mut end } else { &mut file };
        if word.is_empty() || slot.replace(word).is_some() {
            return None;
        }
        match kind {
            ">" => deed = Some(Deed::Write),
            ">>" => deed = Some(Deed::Edit),
            _ => {}
        }
    }
    let (end, file) = (end?, file?);
    let bare = end.trim_matches(['\'', '"']);
    // Without quotes the shell still looks into the text.
    if bare == end && text.contains(['$', '`']) {
        return None;
    }
    let mut lines = text.lines();
    lines.by_ref().find(|l| *l == bare)?;
    let mut words = parts(file)?;
    match (
        words.pop(),
        words.is_empty(),
        lines.all(|l| l.trim().is_empty()),
    ) {
        (Some(Part::Word(file)), true, true) => Some((deed?, file)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn did(tool: &str, args: &str, state: CallState) -> String {
        step(&Step {
            tool: tool.into(),
            args: args.into(),
            short: short(tool, args, "/w/shop", "/home/me"),
            state,
            ..Step::default()
        })
    }

    fn of(command: &str) -> String {
        did("bash", command, CallState::Done)
    }

    #[test]
    fn what_the_user_answered_shows_in_the_line() {
        let note = |output: &str| {
            let c = Call {
                tool: "ask".into(),
                args: "About the shop".into(),
                state: CallState::Done,
                output: output.into(),
                ..Call::default()
            };
            c.brief().note
        };
        let several = "The user answered:\nDatabase: Postgres\nPayments: Card, Cash";
        assert_eq!(note(several), "Database: Postgres · Payments: Card, Cash");
        assert_eq!(note("The user answered: 3"), "3");
    }

    #[test]
    fn a_line_says_what_matters_and_no_more() {
        let runs = |tool: &str, args: &str| did(tool, args, CallState::Running);
        for (tool, args, line) in [
            (
                "bash",
                "cd /w/shop && cargo test -p /w/shop/api",
                "cargo test -p api",
            ),
            ("bash", "cd /w/other && ls", "cd /w/other && ls"),
            ("read", "/w/shop/src/a.rs", "Reading src/a.rs"),
            ("read", "/home/me/notes.md", "Reading ~/notes.md"),
            (
                "pair-start",
                r#"{"cwd":"/w/shop","wait":true}"#,
                "pair-start",
            ),
            (
                "issues",
                r#"{"cwd":"/w/shop","limit":5,"query":"is it\nopen"}"#,
                "issues is it …",
            ),
            ("issue", r#"{"number":12,"draft":false}"#, "issue number 12"),
            ("fetch", "", "fetch"),
        ] {
            assert_eq!(runs(tool, args), line);
        }
    }

    #[test]
    fn a_sub_agent_is_called_one() {
        let mut c = Call {
            tool: "agent".into(),
            args: "Look at every file\nand say what is odd".into(),
            sub: SubAgent::at_work(true),
            ..Call::default()
        };
        let line = |c: &Call| {
            let b = c.brief();
            format!("{} {} | {}", b.verb, b.what, b.note)
        };
        assert_eq!(line(&c), "Agent: Look at every file … | starts");
        c.sub.name = "rewind".into();
        c.sub.title = "Find what is odd".into();
        c.steps.push(Step {
            tool: "bash".into(),
            args: "cargo test".into(),
            ..Step::default()
        });
        assert_eq!(line(&c), "Agent (rewind): Find what is odd | cargo test");
        c.steps[0].state = CallState::Done;
        assert!(line(&c).ends_with("| thinks, after 1 step"));
        c.sub.works = false;
        c.state = CallState::Done;
        c.output = "All is well.\nagent done, 1 command".into();
        assert!(line(&c).ends_with("| agent done, 1 command"));
    }

    #[test]
    fn what_was_read_says_its_language() {
        for (tool, args, lang) in [
            ("read", "src/cart.rs", "rs"),
            ("read", "src/cart.rs, lines 1 to 200", "rs"),
            ("bash", "sed -n '1,80p' web/a.ts", "ts"),
            ("bash", "cat a.rs b.rs", "rs"),
            ("bash", "cat a.rs b.py", ""),
            ("bash", "cargo test", ""),
            ("edit", "Makefile", "make"),
        ] {
            let c = Call {
                tool: tool.into(),
                args: args.into(),
                state: CallState::Done,
                ..Call::default()
            };
            assert_eq!(c.lang(), lang, "{args}");
        }
    }

    #[test]
    fn commands_that_only_read_are_named() {
        for (command, line) in [
            ("cat src/cart.rs", "Read src/cart.rs"),
            ("cat a.rs 'b c.rs'", "Read a.rs, b c.rs"),
            ("cat a.rs && cat b.rs\ncat a.rs", "Read a.rs, b.rs"),
            ("nl -ba a.rs | sed -n '10,20p'", "Read a.rs"),
            ("sed -n '1,80p' a.rs", "Read a.rs, lines 1 to 80"),
            ("sed -n 5p a.rs", "Read a.rs"),
            ("head -n 20 a.rs", "Read a.rs"),
            ("cat a.rs | tail -5", "Read a.rs"),
        ] {
            assert_eq!(of(command), line);
        }
    }

    #[test]
    fn commands_that_change_a_file_are_named() {
        for (command, line) in [
            ("sed -i 's/a/b/g' a.rs", "Edited a.rs"),
            ("sed -i '' -e '4d; s/x - y/f(y)/' a.rs", "Edited a.rs"),
            ("sed -i '/old/d' a.rs b.rs", "Edited a.rs, b.rs"),
            ("cat > a.rs <<'EOF'\nlet $x;\nEOF", "Wrote a.rs"),
            ("cat <<EOF >> a.rs\nmore\nEOF\n", "Edited a.rs"),
        ] {
            assert_eq!(of(command), line);
        }
    }

    #[test]
    fn what_may_do_more_is_shown_as_it_is() {
        for command in [
            "cat",
            "cat -",
            "cat a.rs; rm a.rs",
            "cat a.rs > b.rs",
            "cat $(rm a)",
            "cat `rm a`",
            "cat \"$HOME/x\"",
            "cat a.rs || true",
            "cat a.rs & rm b",
            "cat a.rs | sh",
            "cat a.rs | sed -i 's/a/b/' c.rs",
            "tail -f log",
            "sed -n '1e rm x' a.rs",
            "sed -i 's/a/b/e' a.rs",
            "sed -i 's/a/b/w c' a.rs",
            "sed -i 'w c' a.rs",
            "sed '1d' a.rs",
            "sed -i -f script a.rs",
            "cat > a.rs <<EOF\n$(rm x)\nEOF",
            "cat > a.rs <<'EOF'\nx\nEOF\nrm a.rs",
            "cat > a.rs <<'EOF'\nx",
            "cat > $x <<'EOF'\nx\nEOF",
            "head",
            "rm a.rs",
        ] {
            assert_eq!(of(command), command);
        }
    }

    #[test]
    fn a_command_is_named_only_when_it_went_well() {
        for s in [CallState::Asking, CallState::Running, CallState::Failed] {
            assert_eq!(did("bash", "cat a.rs", s), "cat a.rs");
        }
        assert_eq!(did("read", "a.rs", CallState::Running), "Reading a.rs");
        assert_eq!(did("edit", "a.rs", CallState::Denied), "Edit a.rs");
    }

    fn call(tool: &str, state: CallState, output: &str, ms: u64) -> Brief {
        Call {
            tool: tool.into(),
            args: "a b".into(),
            state,
            output: output.into(),
            ms,
            ..Call::default()
        }
        .brief()
    }

    #[test]
    fn what_was_laid_out_is_listed() {
        let mut c = Call {
            tool: "bash".into(),
            args: "cheaphand intents lay - <<'EOF'\n[{\"title\": \"Pay\", \"open\": \"Which [bank]?\", \"under\": [{\"title\": \"Look\", \"intent\": \"What: x\\nDone when: A table\"}]}]\nEOF".into(),
            state: CallState::Done,
            output: "Laid out. They are drafts.\nexit 0".into(),
            ..Call::default()
        };
        let all = c.laid().unwrap();
        let line = |p: &Piece| (p.deep, p.title.clone(), p.says.clone(), p.needs);
        assert_eq!(
            line(&all[0]),
            (0, "Pay".into(), "Open: Which [bank]?".into(), true)
        );
        assert_eq!(
            line(&all[1]),
            (1, "Look".into(), "Done when: A table".into(), false)
        );
        assert_eq!(
            (c.brief().verb, c.brief().what),
            ("Laid out".into(), "2 chats under this one".into())
        );
        // The server may still refuse it.
        let mut later = c.clone();
        later.output = "Handed over. What came of it is told to you next.\nexit 0".into();
        assert!(later.laid().is_none() && later.brief().verb != "Laid out");
        let mut of = |list: &str| {
            c.args = format!("cheaphand intents lay - <<'EOF'\n{list}\nEOF");
            let b = c.brief();
            format!("{} {}", b.verb, b.what)
        };
        assert_eq!(
            of(r#"{"id": "this", "intent": "It sells"}"#),
            "Wrote down the goal of this session"
        );
        assert_eq!(
            of(r#"{"id": "1a2b", "title": "Pay", "intent": "Cards work"}"#),
            "Wrote down the intent of \u{201c}Pay\u{201d}"
        );
        c.output = "It can't be read".into();
        assert_eq!(c.laid(), None);
    }

    #[test]
    fn a_change_that_was_sent_for_review_is_named() {
        let of = |args: &str, output: &str| {
            let b = Call {
                tool: "bash".into(),
                args: args.into(),
                state: CallState::Done,
                output: output.into(),
                ..Call::default()
            }
            .brief();
            (b.verb.into_owned(), b.what, b.change)
        };
        let said =
            "Sent to the user for review: 2 files, +14 \u{2212}3 against main.\nexit 0; 0.1s";
        for (args, title) in [
            (
                r#"cd api && cheaphand review --title "Say \"no\" once" --body x"#,
                "Say \"no\" once",
            ),
            ("cheaphand review --title='It is'", "It is"),
            ("cheaphand review --title Once", "Once"),
            ("cheaphand review", AGAIN),
        ] {
            let verb = if title == AGAIN {
                "Updated"
            } else {
                "Sent for review"
            };
            let want = (verb.to_owned(), title.to_owned(), Some((14, 3)));
            assert_eq!(of(args, said), want);
        }
        assert_eq!(of("cheaphand review", "Nothing is changed").0, "");
    }

    #[test]
    fn the_end_of_the_line_says_how_it_ended() {
        use CallState::{Denied, Done, Failed, Running};
        for (tool, state, output, ms, note) in [
            ("bash", Done, "exit 0", 1, ""),
            ("bash", Done, "abc123\nexit 0", 1, "abc123"),
            ("bash", Done, "a\nb\nexit 0", 4200, "4.2s · 2 lines"),
            (
                "bash",
                Failed,
                "x\nerror: it broke\nmore\nexit 101",
                1,
                "exit 101 · error: it broke",
            ),
            ("bash", Failed, "one\ntwo\n\nexit 1", 1, "exit 1 · two"),
            ("bash", Running, "one\ntwo", 0, "running"),
            ("bash", Denied, "", 0, "not run"),
            (
                "edit",
                Failed,
                "there is no file a b",
                1,
                "there is no file a b",
            ),
            ("read", Done, "a\nb\nc", 1, ""),
            ("srv/tool", Done, "a\nb", 1, "2 lines"),
            ("srv/tool", Running, "", 0, "running"),
            (
                "srv/tool",
                Running,
                "srv is starting\n",
                0,
                "srv is starting",
            ),
            (
                "srv/tool",
                Failed,
                "It is closed\n\nWhat it takes: tool(a: string)\nFails on an error",
                1,
                "It is closed",
            ),
            (
                "srv/tool",
                Failed,
                "srv has no tool \"tool\". It has:\n- stop: Fails on an error",
                1,
                "srv has no tool \"tool\".",
            ),
            ("bash", Done, "a\nb\n\n24 passed\nexit 0", 1, "24 passed"),
            (
                "bash",
                Done,
                "a\n[... 1900 bytes left out; all of it is in /x ...]\nb\nexit 0",
                1,
                "over 3 lines",
            ),
        ] {
            assert_eq!(call(tool, state, output, ms).note, note, "{tool} {output}");
        }
        let edit = call("edit", Done, "@@ -1,2 +1,1 @@\n-a\n-b\n+c\n d\n", 1);
        assert_eq!((edit.verb.as_ref(), edit.change), ("Edited", Some((1, 2))));
    }
}
