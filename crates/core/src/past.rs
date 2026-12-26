//! What was said in other sessions, cheaphand's own and those of Copilot CLI: finding it, and
//! reading the part around a place. All of it is only read, and there is no index to keep: a plain
//! look through the files is quick enough, the latest first.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cheaphand_text::{change_pastes, cut, first_line, one_line, plural, tilde};
use serde_json::Value;

use crate::between::{conversation_path, read_from_other};
use crate::config::Env;
use crate::core::{said, tool_line};
use crate::elsewhere::{kept_in, list_foreign};
use crate::export::AGENT_MARK;
use crate::json::Json;
use crate::store::{list_sessions, load_session, now_ms};

/// The longest that a search takes that somebody waits for in a list, and one by a command. What is
/// older than it came to is told.
const PATIENCE: Duration = Duration::from_secs(4);
const MORE_PATIENCE: Duration = Duration::from_secs(30);
/// Sessions that are told of where nobody says how many, and places in each.
const SESSIONS: usize = 8;
const PLACES: usize = 2;
/// Places that are told of when one session is searched.
const PLACES_IN_ONE: usize = 10;
/// Places in one session that are looked at closely.
const CLOSELY: usize = 60;
/// Letters around a place that is found, of the part that is read, of those around it, and in all.
const SNIPPET: usize = 160;
const WHOLE: usize = 2400;
const NEXT_TO_IT: usize = 500;
const IN_ALL: usize = 4500;
/// How what an agent gets begins. It says that nobody told the agent this, and a search doesn't find
/// what earlier searches found.
pub const FROM_PAST: &str = "[from other sessions]";
/// The variable that names the session whose agent runs a command.
pub const LOOKS_FOR: &str = "CHEAPHAND_SESSION";
/// The commands that look into other sessions.
const COMMANDS: [&str; 2] = ["cheaphand sessions find", "cheaphand sessions read"];

/// A session that can be looked into.
#[derive(Debug, Clone, Default)]
pub struct Past {
    pub id: String,
    pub title: String,
    pub cwd: PathBuf,
    pub used: u64,
    pub created: u64,
    /// The program that keeps it, or empty for cheaphand, and the file with what was said.
    pub by: String,
    file: PathBuf,
}

/// Who a part of a conversation is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    User,
    Agent,
    /// The agent of another session.
    Other,
    /// The user or the agent: older files don't say which.
    Either,
    Ran,
    Output,
}

impl Who {
    const fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Other => "another session",
            Self::Either => "said",
            Self::Ran => "agent ran",
            Self::Output => "output",
        }
    }

    /// Whether somebody said it, which counts for more than what a command printed.
    const fn said(self) -> bool {
        !matches!(self, Self::Ran | Self::Output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    /// The line of the file that it begins in, from 1.
    at: usize,
    who: Who,
    text: String,
}

// ---------------------------------------------------------------- what is looked for

/// What is looked for, as a model or a person writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// Words and phrases, in small letters.
    words: Vec<String>,
    /// Words that the title has.
    title: Vec<String>,
    /// A part of the folder's path.
    folder: String,
    /// Only sessions that were used from here on, and begun before that.
    after: u64,
    before: u64,
    /// Only those of Copilot CLI, or only cheaphand's.
    cli: Option<bool>,
}

/// The beginning of the day that `text` names.
fn day(text: &str, now: &jiff::Zoned) -> Option<u64> {
    let ago = |n: i64, unit: &str| {
        let s = match unit {
            "d" => jiff::Span::new().try_days(n),
            "w" => jiff::Span::new().try_weeks(n),
            "m" | "mo" => jiff::Span::new().try_months(n),
            "y" => jiff::Span::new().try_years(n),
            _ => return None,
        };
        now.date().checked_sub(s.ok()?).ok()
    };
    let date = match text {
        "today" => now.date(),
        "yesterday" => ago(1, "d")?,
        _ => {
            let digits = text.find(|c: char| !c.is_ascii_digit());
            match digits.map(|at| text.split_at(at)) {
                Some((n, unit)) if !unit.starts_with('-') => ago(n.parse().ok()?, unit)?,
                // A month stands for its first day.
                _ if text.len() == 7 => format!("{text}-01").parse().ok()?,
                _ => text.get(..10)?.parse().ok()?,
            }
        }
    };
    let begin = date.to_zoned(now.time_zone().clone()).ok()?;
    Some(begin.timestamp().as_millisecond().max(0) as u64)
}

impl Query {
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::at(text, &jiff::Zoned::now())
    }

    fn at(text: &str, now: &jiff::Zoned) -> Result<Self, String> {
        let mut q = Self::default();
        let mut rest = text.trim();
        while !rest.is_empty() {
            // `title:"two words"` is one, as a phrase by itself is.
            let quote = rest.find('"');
            let space = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (key, word);
            match quote.filter(|q| *q < space) {
                Some(q) if q == 0 || rest[..q].ends_with(':') => {
                    let (inner, after) = rest[q + 1..]
                        .split_once('"')
                        .unwrap_or((&rest[q + 1..], ""));
                    (key, word) = (rest[..q].trim_end_matches(':'), inner.trim());
                    rest = after.trim_start();
                }
                _ => {
                    let one = &rest[..space];
                    (key, word) = one
                        .split_once(':')
                        .filter(|(_, v)| !v.is_empty())
                        .unwrap_or(("", one));
                    rest = rest[space..].trim_start();
                }
            }
            q.take(&key.to_lowercase(), word, now)?;
        }
        Ok(q)
    }

    fn take(&mut self, key: &str, word: &str, now: &jiff::Zoned) -> Result<(), String> {
        let small = word.to_lowercase();
        if small.is_empty() {
            return Ok(());
        }
        let when = || {
            day(&small, now).ok_or_else(|| {
                format!("{key}: takes a day such as 2026-01-31, yesterday or 7d, and not {word:?}")
            })
        };
        match key {
            "" => self.words.push(small),
            "title" => self.title.push(small),
            "in" | "folder" => self.folder = small.trim_end_matches('/').to_owned(),
            "after" | "since" => self.after = when()?,
            "before" | "until" => self.before = when()?,
            "from" if small.contains("copilot") => self.cli = Some(true),
            "from" if small.contains("cheaphand") => self.cli = Some(false),
            // A word with a colon in it, such as `std::fs` or an address.
            _ => self.words.push(format!("{key}:{small}")),
        }
        Ok(())
    }

    fn fits(&self, p: &Past, home: &str) -> bool {
        let title = p.title.to_lowercase();
        let folder = p.cwd.display().to_string().to_lowercase();
        self.cli.is_none_or(|c| c != p.by.is_empty())
            && p.used >= self.after
            && (self.before == 0 || p.created.min(p.used) < self.before)
            && self.title.iter().all(|w| title.contains(w))
            && (folder.contains(&self.folder)
                || tilde(&folder, &home.to_lowercase()).contains(&self.folder))
    }

    /// Which of the words are in `text`, one bit for each.
    fn mask(&self, text: &str) -> u64 {
        let text = text.to_lowercase();
        self.bits(|w| text.contains(w))
    }

    fn bits(&self, has: impl Fn(&str) -> bool) -> u64 {
        let words = self.words.iter().take(64).enumerate();
        words
            .filter(|(_, w)| has(w))
            .fold(0, |m, (i, _)| m | 1 << i)
    }

    fn all(&self) -> u64 {
        self.bits(|_| true)
    }

    /// The words as they may stand in a line of JSON whose ASCII letters were made small.
    fn raw(&self) -> Vec<Vec<String>> {
        let forms = |w: &String| {
            let mut all = vec![w.clone(), w.to_uppercase()];
            // The first letter alone may be a capital.
            let mut cs = w.chars();
            all.extend(cs.next().map(|c| c.to_uppercase().chain(cs).collect()));
            for f in &mut all {
                f.make_ascii_lowercase();
                let quoted = Value::from(f.as_str()).to_string();
                quoted[1..quoted.len() - 1].clone_into(f);
            }
            all.dedup();
            all
        };
        self.words.iter().take(64).map(forms).collect()
    }
}

// ---------------------------------------------------------------- the files

/// A line of the runtime's records that says something.
#[derive(Debug, Clone, Copy)]
struct Line {
    at: usize,
    from: u64,
    len: usize,
    /// The words that seem to be in it.
    mask: u64,
    said: bool,
}

/// What was said in a session, as far as it was looked at.
enum Told {
    /// cheaphand's own file, which has all that its user saw.
    Text(Vec<Part>),
    /// The runtime's records, which Copilot CLI's sessions have, and cheaphand's that ran without a
    /// server.
    Records(File, Vec<Line>),
}

/// The kinds of records that are part of the conversation.
fn is_told(line: &[u8]) -> Option<bool> {
    let kind = line.strip_prefix(b"{\"type\":\"");
    let Some(kind) = kind else {
        // Written in another order, so it has to be looked at.
        return line.starts_with(b"{").then_some(true);
    };
    let is = |k: &str| kind.starts_with(k.as_bytes()) && kind.get(k.len()) == Some(&b'"');
    if is("user.message") || is("assistant.message") {
        Some(true)
    } else {
        is("tool.execution_complete").then_some(false)
    }
}

impl Told {
    /// Those parts that have one of the words, or all if there are none.
    fn read(env: &Env, home: &Path, p: &Past, q: &Query) -> Option<Self> {
        if p.by.is_empty()
            && let Ok(text) = fs::read(conversation_path(home, &p.id))
        {
            return Some(Self::Text(parts_of(&String::from_utf8_lossy(&text))));
        }
        let own = || kept_in(env).join(&p.id).join("events.jsonl");
        let own = Some(&p.file)
            .filter(|f| !f.as_os_str().is_empty())
            .cloned()
            .unwrap_or_else(own);
        let f = File::open(own).ok()?;
        let words = q.raw();
        let mut lines = Vec::new();
        let mut r = BufReader::with_capacity(1 << 20, f);
        let (mut line, mut from, mut at) = (Vec::new(), 0, 0);
        loop {
            line.clear();
            // The last one may still be on its way.
            if r.read_until(b'\n', &mut line).ok()? == 0 || line.last() != Some(&b'\n') {
                break;
            }
            at += 1;
            let len = line.len();
            if let Some(said) = is_told(&line) {
                let mut mask = 0;
                if !words.is_empty() {
                    line.make_ascii_lowercase();
                    let text = String::from_utf8_lossy(&line);
                    for (i, forms) in words.iter().enumerate() {
                        if forms.iter().any(|f| text.contains(f.as_str())) {
                            mask |= 1 << i;
                        }
                    }
                }
                if mask != 0 || words.is_empty() {
                    lines.push(Line {
                        at,
                        from,
                        len,
                        mask,
                        said,
                    });
                }
            }
            from += len as u64;
        }
        Some(Self::Records(r.into_inner(), lines))
    }

    fn len(&self) -> usize {
        match self {
            Self::Text(all) => all.len(),
            Self::Records(_, all) => all.len(),
        }
    }

    /// The place in the file of the `i`th.
    fn at(&self, i: usize) -> usize {
        match self {
            Self::Text(all) => all[i].at,
            Self::Records(_, all) => all[i].at,
        }
    }

    /// What it says there, which may be several things for one line.
    fn parts(&mut self, i: usize) -> Vec<Part> {
        match self {
            Self::Text(all) => vec![all[i].clone()],
            Self::Records(f, all) => {
                let l = all[i];
                let mut line = vec![0; l.len];
                let read = f
                    .seek(SeekFrom::Start(l.from))
                    .and_then(|_| f.read_exact(&mut line));
                let v = read.ok().and_then(|()| serde_json::from_slice(&line).ok());
                v.map(|v| parts_in(l.at, &v)).unwrap_or_default()
            }
        }
    }

    /// The best places for the words, and which of the words are really there.
    fn best(&mut self, q: &Query, most: usize) -> (Vec<Part>, u64, usize) {
        // By how many words, then who said it, then the latest.
        let mut order: Vec<(u32, bool, usize)> = (0..self.len())
            .filter_map(|i| {
                let (mask, said) = match self {
                    Self::Text(all) => (q.mask(&all[i].text), all[i].who.said()),
                    Self::Records(_, all) => (all[i].mask, all[i].said),
                };
                let found = matches!(self, Self::Text(all) if i > 0
                    && all[i].who == Who::Output
                    && is_a_look(&all[i - 1]));
                (mask != 0 && !found).then(|| (mask.count_ones(), said, i))
            })
            .collect();
        order.sort_unstable_by(|a, b| b.cmp(a));
        let count = order.len();
        let (mut out, mut there): (Vec<(u64, Part)>, u64) = (Vec::new(), 0);
        for (_, _, i) in order.into_iter().take(CLOSELY) {
            for p in self.parts(i) {
                let mask = q.mask(&p.text);
                if mask == 0 || is_a_look(&p) {
                    continue;
                }
                // Another place for the same is only of use while there is room.
                if out.len() < most || mask & !there != 0 {
                    out.push((mask, p));
                }
                there |= mask;
            }
            if out.len() >= most && there == q.all() {
                break;
            }
        }
        out.sort_by_key(|(m, p)| (std::cmp::Reverse(m.count_ones()), !p.who.said()));
        out.truncate(most.max(1));
        (out.into_iter().map(|(_, p)| p).collect(), there, count)
    }
}

/// What a record of the runtime says.
fn parts_in(at: usize, v: &Value) -> Vec<Part> {
    let d = v.at("data");
    let part = |who, text: String| Part { at, who, text };
    let mut out = match v.text("type") {
        "user.message" => {
            let text = d.text("content");
            match read_from_other(text) {
                Some((_, text)) => vec![part(Who::Other, text.to_owned())],
                None => vec![part(
                    Who::User,
                    change_pastes(&said(text), |p| Some(p.text.to_owned())),
                )],
            }
        }
        "assistant.message" => {
            let calls = d.list("toolRequests").iter().map(|r| {
                let (tool, args) = tool_line(r.text("name"), r.at("arguments"));
                let sign = if tool == "bash" { "$" } else { tool.as_str() };
                part(Who::Ran, format!("{sign} {args}"))
            });
            let mut all = vec![part(Who::Agent, d.text("content").to_owned())];
            all.extend(calls);
            all
        }
        "tool.execution_complete" => {
            let text = [
                d.at("result").text("content"),
                d.at("error").text("message"),
            ];
            vec![part(Who::Output, text.concat())]
        }
        _ => Vec::new(),
    };
    out.retain(|p| !p.text.trim().is_empty());
    out
}

/// The parts of a conversation that cheaphand wrote down.
fn parts_of(text: &str) -> Vec<Part> {
    let marked = text.contains(AGENT_MARK);
    let mut out: Vec<Part> = Vec::new();
    let mut who = Who::Agent;
    let mut fence = "";
    let mut fresh = true;
    let begin = |who: &mut Who, fresh: &mut bool, w: Who| (*who, *fresh) = (w, true);
    for (i, line) in text.lines().enumerate() {
        if !fence.is_empty() {
            if line == fence {
                fence = "";
                begin(&mut who, &mut fresh, Who::Agent);
                continue;
            }
        } else if line == AGENT_MARK {
            begin(&mut who, &mut fresh, Who::Agent);
            continue;
        } else if line == "## You" {
            begin(
                &mut who,
                &mut fresh,
                if marked { Who::User } else { Who::Either },
            );
            continue;
        } else if line.starts_with("## From the session \"") {
            begin(&mut who, &mut fresh, Who::Other);
            continue;
        } else if line.starts_with("```") && who != Who::User {
            let end = line.trim_start_matches('`');
            if end.is_empty() || end == "text" {
                fence = &line[..line.len() - end.len()];
                begin(
                    &mut who,
                    &mut fresh,
                    if end.is_empty() {
                        Who::Ran
                    } else {
                        Who::Output
                    },
                );
                continue;
            }
        }
        if fresh && line.trim().is_empty() {
            continue;
        }
        if std::mem::take(&mut fresh) {
            out.push(Part {
                at: i + 1,
                who,
                text: line.to_owned(),
            });
        } else if let Some(p) = out.last_mut() {
            p.text.push('\n');
            p.text.push_str(line);
        }
    }
    for p in &mut out {
        p.text.truncate(p.text.trim_end().len());
    }
    out
}

// ---------------------------------------------------------------- looking

/// The session `id` and those that it works for, each handed off by the next.
pub fn working_for(home: &Path, id: &str) -> Vec<String> {
    let mut all = vec![id.to_owned()];
    while let Some(s) = all.last().and_then(|id| load_session(home, id)) {
        let from = s.origin.from;
        if s.origin.how != "handed" || all.contains(&from) {
            break;
        }
        all.push(from);
    }
    all
}

/// Every session but those in `own`, the latest first, and how many can't be read. What an agent handed off
/// for itself isn't among them.
pub fn all_past(env: &Env, home: &Path, own: &[String]) -> (Vec<Past>, usize) {
    let known = list_sessions(home);
    let others = list_foreign(env, home, &known);
    let mut all: Vec<_> = { known.into_iter() }
        .filter(|s| !own.contains(&s.id) && s.origin.how != "handed")
        .map(|s| Past {
            title: s.called(),
            id: s.id,
            cwd: s.cwd,
            used: s.used,
            created: s.created,
            ..Past::default()
        })
        .collect();
    let lost = others.iter().filter(|f| !f.cant.is_empty()).count();
    let whole = others.into_iter().filter(|f| f.cant.is_empty());
    all.extend(whole.map(|f| Past {
        id: f.id,
        title: f.title,
        cwd: f.cwd,
        used: f.used,
        created: f.created,
        by: f.by,
        file: f.file,
    }));
    all.sort_by_key(|p| std::cmp::Reverse(p.used));
    (all, lost)
}

/// A session in which something was found.
#[derive(Debug, Clone)]
struct Found {
    /// Which of those that were looked through.
    n: usize,
    /// How many of the words it has, and how many stand together.
    words: u32,
    together: u32,
    parts: Vec<Part>,
}

/// Looks through `all`. Gives what it found, the best first, and how many it came to look at.
fn search(
    env: &Env,
    home: &Path,
    all: &[Past],
    q: &Query,
    most: usize,
    patience: Duration,
) -> (Vec<Found>, usize) {
    let (next, whole) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found = Mutex::new(Vec::new());
    let (begun, want) = (Instant::now(), q.all().count_ones());
    let one = |n: usize| {
        let p = &all[n];
        let title = q.mask(&p.title);
        let (parts, there) = match Told::read(env, home, p, q) {
            Some(mut t) => {
                let (parts, there, _) = t.best(q, PLACES);
                (parts, there)
            }
            None => (Vec::new(), 0),
        };
        let best = parts.first().map_or(0, |b| q.mask(&b.text));
        ((title | there) != 0).then(|| Found {
            n,
            words: (title | there).count_ones(),
            together: best.count_ones().max(title.count_ones()),
            parts,
        })
    };
    std::thread::scope(|s| {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        for _ in 0..cores.min(8).min(all.len()) {
            s.spawn(|| {
                // The latest ones are looked at first, so once enough have all the words together,
                // no older one can come before them.
                while whole.load(Ordering::Relaxed) < most && begun.elapsed() < patience {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n >= all.len() {
                        return;
                    }
                    let Some(f) = one(n) else { continue };
                    if f.together == want {
                        whole.fetch_add(1, Ordering::Relaxed);
                    }
                    if let Ok(mut all) = found.lock() {
                        all.push(f);
                    }
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap_or_default();
    found.sort_by_key(|f| (std::cmp::Reverse((f.words, f.together)), f.n));
    (found, next.into_inner().min(all.len()))
}

/// The ids of the sessions in which all the words of `text` were said, the best first, each with
/// the place that shows it.
pub fn find_said(env: &Env, home: &Path, text: &str, most: usize) -> Vec<(String, String)> {
    let Ok(q) = Query::parse(text) else {
        return Vec::new();
    };
    if q.words.is_empty() {
        return Vec::new();
    }
    let (all, _) = all_past(env, home, &[]);
    let (found, _) = search(env, home, &all, &q, most, PATIENCE);
    let want = q.all().count_ones();
    let whole = found.into_iter().filter(|f| f.words == want).take(most);
    whole
        .map(|f| {
            let place = f.parts.first().map(|p| around(&p.text, &q, SNIPPET));
            (all[f.n].id.clone(), place.unwrap_or_default())
        })
        .collect()
}

/// The text around the first of the words in it, in one line.
fn around(text: &str, q: &Query, room: usize) -> String {
    let text = one_line(text);
    let small = text.to_lowercase();
    // Where small letters take another number of bytes, the place is only near.
    let at = q.words.iter().filter_map(|w| small.find(w.as_str())).min();
    let at = text[..text.floor_char_boundary(at.unwrap_or(0))]
        .chars()
        .count();
    let from = if at + room / 2 < room {
        0
    } else {
        at - room / 3
    };
    let end: String = text.chars().skip(from).collect();
    let sign = if from > 0 { "…" } else { "" };
    format!("{sign}{}", cut(&end, room))
}

/// How long ago something was, or the day if that is longer.
fn when(used: u64) -> String {
    match now_ms().saturating_sub(used) / 60_000 {
        0 => "just now".to_owned(),
        m @ 1..60 => format!("{m}m ago"),
        m @ 60..2880 => format!("{}h ago", m / 60),
        _ => {
            let t = jiff::Timestamp::from_millisecond(used as i64).unwrap_or_default();
            t.to_zoned(jiff::tz::TimeZone::system()).date().to_string()
        }
    }
}

/// Whether it is a look into other sessions, or what that found.
fn is_a_look(p: &Part) -> bool {
    p.text.starts_with(FROM_PAST)
        || (p.who == Who::Ran && COMMANDS.iter().any(|c| p.text.contains(c)))
}

fn head_of(p: &Past, user: &str) -> String {
    let title = match one_line(&p.title) {
        t if t.is_empty() => "(no title)".to_owned(),
        t => cut(&t, 80).replace('"', "'"),
    };
    format!(
        "\"{title}\" ({}, {}, {})",
        if p.by.is_empty() { "cheaphand" } else { &p.by },
        tilde(&p.cwd.display().to_string(), user),
        when(p.used)
    )
}

/// As much of an id as tells it from the others.
fn short<'a>(id: &'a str, all: &[Past]) -> &'a str {
    let head = id.get(..8).unwrap_or(id);
    let same = all.iter().filter(|p| p.id.starts_with(head)).count();
    if same > 1 { id } else { head }
}

/// A look into other sessions, for the commands `cheaphand sessions find` and `read`.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    pub env: &'a Env,
    pub home: &'a Path,
    /// The session that asks, if one does, and what it works for. They are no others.
    pub own: &'a [String],
    /// How many sessions or places are told of, if somebody says so.
    pub most: Option<usize>,
}

impl Look<'_> {
    fn user(&self) -> &str {
        self.env.get("HOME").map(String::as_str).unwrap_or_default()
    }

    /// The sessions that have what `text` looks for, or the latest where that has no words.
    ///
    /// # Errors
    /// Says what can't be looked for.
    pub fn find(&self, text: &str) -> Result<String, String> {
        let q = Query::parse(text)?;
        let (all, lost) = all_past(self.env, self.home, self.own);
        let mut out = self.look_for(&all, &q, text.trim());
        if lost > 0 {
            out.push_str(&format!(
                "\n{} of Copilot CLI can't be read, damaged or of a newer version, and {} left out.",
                plural(lost, "session"),
                if lost == 1 { "is" } else { "are" }
            ));
        }
        Ok(out)
    }

    /// What was said in `session`: around the place that stands behind a `#`, or where the words of
    /// `text` are, or else at its end. With `whole` it is all of it.
    ///
    /// # Errors
    /// Says why there is nothing to read.
    pub fn read(&self, session: &str, text: &str, whole: bool) -> Result<String, String> {
        let q = Query::parse(text)?;
        let (all, _) = all_past(self.env, self.home, self.own);
        let (name, at) = match session.rsplit_once('#') {
            Some((name, at)) if at.parse::<usize>().is_ok() => (name, at.parse().ok()),
            _ => (session, None),
        };
        let p = pick(self.home, &all, name.trim())?;
        let id = short(&p.id, &all);
        match at {
            _ if whole => self.all_of(&p),
            None if !q.words.is_empty() => self.places_in(&p, id, &q),
            _ => self.read_at(&p, id, at, &q),
        }
    }

    fn look_for(&self, all: &[Past], q: &Query, text: &str) -> String {
        let (user, most) = (self.user(), self.most.unwrap_or(SESSIONS).max(1));
        let fit: Vec<_> = all.iter().filter(|p| q.fits(p, user)).cloned().collect();
        let count = plural(fit.len(), "session");
        if fit.is_empty() {
            return format!(
                "No session fits. There are {} in all.",
                plural(all.len(), "other session")
            );
        }
        if q.words.is_empty() {
            let line = |p: &Past| format!("\n{} {}", short(&p.id, all), head_of(p, user));
            let most = self.most.map_or(2 * SESSIONS, |_| most);
            let list: String = fit.iter().take(most).map(line).collect();
            let what = if fit.len() > most {
                "the latest"
            } else {
                "the latest first"
            };
            return format!("{count}, {what}:{list}");
        }
        let (found, seen) = search(self.env, self.home, &fit, q, most, MORE_PATIENCE);
        let want = q.all().count_ones();
        let whole = found.iter().filter(|f| f.words == want).count();
        let late = if seen < fit.len() && whole < most {
            let to = fit.get(seen).map(|p| when(p.used)).unwrap_or_default();
            format!(
                "\nThat took long, so only the latest {seen} of {count} were looked through, down to {to}. Narrow it with in: or before: to see older ones."
            )
        } else {
            String::new()
        };
        if found.is_empty() {
            return format!("Nothing about {text:?} in {count}.{late}");
        }
        let head = match whole {
            0 => format!("None of {count} has all of {text:?}. The nearest:"),
            n if n >= most => format!("The latest sessions with {text:?}:"),
            n => format!("{n} of {count} with {text:?}:"),
        };
        let few = if whole == 0 { 3 } else { whole.min(most) };
        let mut out = head;
        for f in found.iter().take(few) {
            let p = &fit[f.n];
            out.push_str(&format!("\n- {}", head_of(p, user)));
            let id = short(&p.id, all);
            for part in &f.parts {
                out.push_str(&place(id, part, q));
            }
            if f.parts.is_empty() {
                out.push_str(&format!("\n  {id} (only its title)"));
            }
        }
        out + "\ncheaphand sessions read ID#N shows what was said around there." + &late
    }

    fn places_in(&self, p: &Past, id: &str, q: &Query) -> Result<String, String> {
        let head = head_of(p, self.user());
        let mut t =
            Told::read(self.env, self.home, p, q).ok_or_else(|| format!("{head}: {NOTHING}"))?;
        let (mut parts, _, count) = t.best(q, self.most.unwrap_or(PLACES_IN_ONE));
        if parts.is_empty() {
            return Ok(format!("{head} has none of these words."));
        }
        parts.sort_by_key(|p| p.at);
        let more = if count > parts.len() {
            format!(", the best {} of {count} places", parts.len())
        } else {
            String::new()
        };
        let lines: String = parts.iter().map(|p| place(id, p, q)).collect();
        Ok(format!("{head}{more}:{lines}"))
    }

    /// The part of a session around line `at` of its file, or its end.
    fn read_at(&self, p: &Past, id: &str, at: Option<usize>, q: &Query) -> Result<String, String> {
        let head = head_of(p, self.user());
        let mut t = Told::read(self.env, self.home, p, &Query::default())
            .ok_or_else(|| format!("{head}: {NOTHING}"))?;
        if t.len() == 0 {
            return Ok(format!("{head}. Nothing was said in it yet."));
        }
        let here = match at {
            Some(at) => (0..t.len()).rev().find(|i| t.at(*i) <= at).unwrap_or(0),
            None => t.len() - 1,
        };
        let show = |p: &Part, room: usize| {
            let long = p.text.chars().count() > room;
            let text = if long && !q.words.is_empty() && q.mask(&p.text) != 0 {
                around(&p.text, q, room)
            } else if long && at.is_none() && p.who.said() {
                // What matters of the last answer may well be its end.
                let skip = p.text.chars().count() - room;
                format!("…{}", p.text.chars().skip(skip).collect::<String>())
            } else {
                cut(&p.text, room)
            };
            format!("#{} {}: {text}", p.at, p.who.name())
        };
        let whole = |t: &mut Told, i: usize, room: usize| {
            let shown: Vec<_> = t.parts(i).iter().map(|p| show(p, room)).collect();
            shown.join("\n")
        };
        let mut out = vec![whole(&mut t, here, WHOLE)];
        let mut room = IN_ALL.saturating_sub(out[0].len());
        let (mut first, mut last) = (here, here);
        // One before and one after by turns, for as long as there is room.
        loop {
            let (before, after) = (first.checked_sub(1), last + 1);
            let mut moved = false;
            if let Some(i) = before {
                let text = whole(&mut t, i, NEXT_TO_IT);
                if text.len() <= room {
                    room -= text.len();
                    (first, moved) = (i, true);
                    if !text.is_empty() {
                        out.insert(0, text);
                    }
                }
            }
            if after < t.len() {
                let text = whole(&mut t, after, NEXT_TO_IT);
                if text.len() <= room {
                    room -= text.len();
                    (last, moved) = (after, true);
                    if !text.is_empty() {
                        out.push(text);
                    }
                }
            }
            if !moved {
                break;
            }
        }
        let mut on = Vec::new();
        if first > 0 {
            on.push(format!("before: {id}#{}", t.at(first - 1)));
        }
        if last + 1 < t.len() {
            on.push(format!("after: {id}#{}", t.at(last + 1)));
        }
        let on = if on.is_empty() {
            "That is all of it.".to_owned()
        } else {
            format!("To go on, {}.", on.join(", "))
        };
        Ok(format!("{head}\n{}\n{on}", out.join("\n")))
    }

    /// Everything that was said there, one part after another.
    fn all_of(&self, p: &Past) -> Result<String, String> {
        let mut out = head_of(p, self.user());
        let t = Told::read(self.env, self.home, p, &Query::default());
        let mut t = t.ok_or_else(|| format!("{out}: {NOTHING}"))?;
        for i in 0..t.len() {
            for p in t.parts(i) {
                out.push_str(&format!("\n#{} {}: {}", p.at, p.who.name(), p.text));
            }
        }
        Ok(out)
    }
}

fn place(id: &str, p: &Part, q: &Query) -> String {
    format!(
        "\n  {id}#{} {}: {}",
        p.at,
        p.who.name(),
        around(&p.text, q, SNIPPET)
    )
}

/// The session that `name` means: an id or the start of one, or a title.
fn pick(home: &Path, all: &[Past], name: &str) -> Result<Past, String> {
    let want = name.to_lowercase();
    if let Some(p) = all.iter().find(|p| p.id == want) {
        return Ok(p.clone());
    }
    // One that is in no list, such as a chat beside a session.
    if let Some(s) = load_session(home, name) {
        return Ok(Past {
            title: s.called(),
            id: s.id,
            cwd: s.cwd,
            used: s.used,
            created: s.created,
            ..Past::default()
        });
    }
    let is_id = want.len() >= 6 && want.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let tries: [&dyn Fn(&&Past) -> bool; 3] = [
        &|p| is_id && p.id.starts_with(&want),
        &|p| p.title.to_lowercase() == want,
        &|p| p.title.to_lowercase().contains(&want),
    ];
    for fits in tries {
        let fit: Vec<_> = all.iter().filter(fits).collect();
        match fit[..] {
            [] => {}
            [one] => return Ok(one.clone()),
            _ => {
                return Err(format!(
                    "Several sessions fit. Name one by its id:{}",
                    list(&fit, all)
                ));
            }
        }
    }
    let latest: Vec<_> = all.iter().collect();
    Err(format!(
        "No session is called that. The latest:{}",
        list(&latest, all)
    ))
}

fn list(some: &[&Past], all: &[Past]) -> String {
    let line = |p: &&Past| {
        format!(
            "\n- {} ({})",
            first_line(&one_line(&p.title), 80),
            short(&p.id, all)
        )
    };
    some.iter().take(SESSIONS).map(line).collect()
}

const NOTHING: &str = "What was said there can't be read here.";

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{Origin, SessionInfo, save_session};

    struct World {
        dir: tempfile::TempDir,
        env: Env,
    }

    impl World {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let at = |n: &str| dir.path().join(n).display().to_string();
            let env = [("HOME", at("")), ("COPILOT_HOME", at("copilot"))];
            let env = env.map(|(k, v)| (k.to_owned(), v.trim_end_matches('/').to_owned()));
            Self {
                env: Env::from(env),
                dir,
            }
        }

        fn home(&self) -> PathBuf {
            self.dir.path().join("home")
        }

        fn ours(&self, id: &str, title: &str, used: u64, how: &str) {
            let s = SessionInfo {
                id: id.into(),
                title: title.into(),
                cwd: self.dir.path().join("shop"),
                used: now_ms() - used,
                created: now_ms() - used,
                origin: Origin {
                    how: how.into(),
                    ..Origin::default()
                },
                ..SessionInfo::default()
            };
            save_session(&self.home(), &s).unwrap();
        }

        fn said(&self, id: &str, text: &str) {
            fs::write(conversation_path(&self.home(), id), text).unwrap();
        }

        fn cli(&self, id: &str, title: &str, events: &[Value]) {
            let d = self.dir.path().join("copilot/session-state").join(id);
            fs::create_dir_all(&d).unwrap();
            let record = format!(
                "id: {id}\ncwd: /elsewhere\nclient_name: github/cli\nname: {title}\ncreated_at: 2026-01-05T10:00:00Z\n"
            );
            fs::write(d.join("workspace.yaml"), record).unwrap();
            let start = json!({"type": "session.start", "data": {"sessionId": id, "version": 1}});
            let lines = [start].into_iter().chain(events.iter().cloned());
            let text: String = lines.map(|l| format!("{l}\n")).collect();
            fs::write(d.join("events.jsonl"), text).unwrap();
        }

        fn look(&self, find: &str, session: &str) -> String {
            let l = Look {
                env: &self.env,
                home: &self.home(),
                own: &["me".to_owned()],
                most: None,
            };
            let done = match session {
                "" => l.find(find),
                s => l.read(s, find, false),
            };
            done.unwrap_or_else(|e| format!("ERR {e}"))
        }
    }

    fn user(text: &str) -> Value {
        json!({"type": "user.message", "data": {"content": text, "transformedContent": format!("<now/> {text}")}})
    }

    fn agent(text: &str, command: &str) -> Value {
        let calls = if command.is_empty() {
            json!([])
        } else {
            json!([{"toolCallId": "1", "name": "bash", "arguments": {"command": command}}])
        };
        json!({"type": "assistant.message", "data": {"content": text, "toolRequests": calls}})
    }

    fn output(text: &str) -> Value {
        json!({"type": "tool.execution_complete", "data": {"toolCallId": "1", "success": true, "result": {"content": text}}})
    }

    const OURS: &str = "\n## You\n\nWhy does the tap fail?\n\n```\nnot a command\n```\n\n<!-- agent -->\n\n```\n$ gh run list\n```\n\n```text\nfailed: Permission denied\n```\n\nThe deploy key is only for reading.\n\n## From the session \"Docs\"\n\nUse v2.\n\n<!-- agent -->\n";

    #[test]
    fn a_question_is_taken_apart() {
        let now: jiff::Zoned = "2026-03-10T15:00[UTC]".parse().unwrap();
        let q = Query::at(
            r#"Tap "deploy KEY" in:~/Shop/ title:"the tap" after:2026-03-01 before:yesterday std::fs http://x from:copilot"#,
            &now,
        )
        .unwrap();
        assert_eq!(q.words, ["tap", "deploy key", "std::fs", "http://x"]);
        assert_eq!((&*q.title[0], &*q.folder), ("the tap", "~/shop"));
        assert_eq!(q.cli, Some(true));
        let at = |t: &str| crate::store::time_of(t);
        assert_eq!(q.after, at("2026-03-01T00:00:00Z"));
        assert_eq!(q.before, at("2026-03-09T00:00:00Z"));
        for (text, day) in [
            ("7d", "2026-03-03"),
            ("2w", "2026-02-24"),
            ("2026-02", "2026-02-01"),
        ] {
            let q = Query::at(&format!("since:{text}"), &now).unwrap();
            assert_eq!(q.after, at(&format!("{day}T00:00:00Z")), "{text}");
        }
        let bad = Query::at("after:soon", &now).unwrap_err();
        assert!(bad.starts_with("after: takes a day"), "{bad}");
        assert_eq!(Query::at("\"open", &now).unwrap().words, ["open"]);
    }

    #[test]
    fn what_was_said_is_found_in_both_and_read_there() {
        let w = World::new();
        w.ours("aaaaaaaa-1", "Fix the tap", 3_600_000, "");
        w.said("aaaaaaaa-1", OURS);
        w.cli(
            "bbbbbbbb-2",
            "Release work",
            &[
                user("Where is the \"deploy key\"?\nTell me."),
                agent("Let me look.", "gh secret list"),
                output("HOMEBREW 2026"),
                agent("The DEPLOY KEY is set.\n\nGroße Änderung: ÜBERALL.", ""),
            ],
        );
        w.ours("cccccccc-3", "Handed off", 1, "handed");
        w.said("cccccccc-3", "\n## You\n\ndeploy key\n");

        let got = w.look("deploy key", "");
        assert!(
            got.starts_with("2 of 2 sessions with \"deploy key\":\n"),
            "{got}"
        );
        for part in [
            "\n- \"Fix the tap\" (cheaphand, ~/shop, 1h ago)\n  aaaaaaaa#20 agent: The deploy key is only for reading.",
            "\n- \"Release work\" (Copilot CLI, /elsewhere, just now)\n  bbbbbbbb#5 agent: The DEPLOY KEY is set.",
            "\n  bbbbbbbb#2 user: Where is the \"deploy key\"? Tell me.",
        ] {
            assert!(got.contains(part), "{part}\n\n{got}");
        }
        // Quotes, letters beyond ASCII, what was run and what that printed.
        assert!(w.look("the \"deploy", "").contains("bbbbbbbb#2"));
        assert!(w.look("änderung überall", "").contains("bbbbbbbb#5"));
        assert!(
            w.look("secret", "")
                .contains("#3 agent ran: $ gh secret list")
        );
        assert!(w.look("denied", "").contains("#17 output: failed: Perm"));
        // A mark of the runtime isn't something that was said.
        assert!(w.look("bbbbbbbb", "").contains("Nothing about"));
        assert!(w.look("transformedContent", "").contains("Nothing about"));

        assert!(
            w.look("key title:release", "")
                .contains("1 of 1 session with")
        );
        assert!(!w.look("key from:cheaphand", "").contains("bbbbbbbb"));
        assert!(!w.look("key in:~/shop", "").contains("bbbbbbbb"));
        assert!(
            w.look("key before:2020-01-01", "")
                .contains("No session fits")
        );
        let near = w.look("deploy zebra", "");
        assert!(near.contains("None of 2 sessions has all of"), "{near}");
        assert!(near.contains("aaaaaaaa#20"), "{near}");
        let list = w.look("", "");
        assert!(
            list.contains("2 sessions, the latest first:\nbbbbbbbb"),
            "{list}"
        );

        let read = w.look("", "bbbbbbbb#3");
        assert_eq!(
            read,
            "\"Release work\" (Copilot CLI, /elsewhere, just now)\n#2 user: Where is the \"deploy key\"?\nTell me.\n#3 agent: Let me look.\n#3 agent ran: $ gh secret list\n#4 output: HOMEBREW 2026\n#5 agent: The DEPLOY KEY is set.\n\nGroße Änderung: ÜBERALL.\nThat is all of it."
        );
        let read = w.look("", "fix the tap");
        for part in [
            "#4 user: Why does the tap fail?\n\n```\nnot a command\n```\n",
            "#13 agent ran: $ gh run list\n",
            "#24 another session: Use v2.",
        ] {
            assert!(read.contains(part), "{part}\n\n{read}");
        }
        // One that is in no list is read by its id.
        assert!(w.look("", "cccccccc-3").contains("said: deploy key"));
        assert!(
            w.look("", "nowhere")
                .starts_with("ERR No session is called that.")
        );
        assert!(w.look("", "me").starts_with("ERR"), "it isn't another one");

        // As much as somebody wants.
        let (home, own) = (w.home(), Vec::new());
        let l = |most| Look {
            env: &w.env,
            home: &home,
            own: &own,
            most,
        };
        let one = l(Some(1)).find("deploy key").unwrap();
        assert!(
            !one.contains("Fix the tap") && one.contains("bbbbbbbb#5"),
            "{one}"
        );
        let list = l(Some(1)).find("").unwrap();
        assert_eq!(list.lines().count(), 2, "{list}");
        let all = l(None).read("bbbbbbbb", "", true).unwrap();
        assert!(
            all.starts_with("\"Release work\"")
                && all.ends_with("#5 agent: The DEPLOY KEY is set.\n\nGroße Änderung: ÜBERALL."),
            "{all}"
        );
    }

    #[test]
    fn a_search_finds_no_searches() {
        let w = World::new();
        let looked = "$ cheaphand sessions find walrus | head";
        w.ours("aaaaaaaa-1", "One", 5, "");
        w.said("aaaaaaaa-1", &format!("\n## You\n\nWho?\n\n```\n{looked}\n```\n\n```text\n  bbbbbbbb#2 user: a walrus\n```\n"));
        w.cli("bbbbbbbb-2", "Two", &[user("a walrus")]);
        w.cli(
            "cccccccc-3",
            "Three",
            &[
                agent("", &looked[2..]),
                output("[from other sessions] a walrus"),
            ],
        );
        let got = w.look("walrus", "");
        assert!(got.contains("bbbbbbbb#2"), "{got}");
        assert!(
            !got.contains("aaaaaaaa") && !got.contains("cccccccc"),
            "{got}"
        );
    }

    #[test]
    fn what_a_session_works_for_is_no_other() {
        let w = World::new();
        w.ours("a", "Main", 5, "");
        let mut s = load_session(&w.home(), "a").unwrap();
        (s.id, s.origin.how, s.origin.from) = ("b".into(), "handed".into(), "a".into());
        save_session(&w.home(), &s).unwrap();
        assert_eq!(working_for(&w.home(), "b"), ["b", "a"]);
        assert_eq!(working_for(&w.home(), "a"), ["a"]);
        assert_eq!(working_for(&w.home(), "gone"), ["gone"]);
    }

    #[test]
    fn a_long_one_is_read_in_pieces() {
        let w = World::new();
        let mut events = Vec::new();
        for n in 0..300 {
            events.push(user(&format!("question {n}")));
            events.push(output(&format!(
                "{} needle{n} {}",
                "x ".repeat(4000),
                "y".repeat(4000)
            )));
        }
        w.cli("dddddddd-4", "Long", &events);
        let got = w.look("needle7 question", "dddddddd");
        assert!(got.lines().count() == 1 + PLACES_IN_ONE, "{got}");
        assert!(got.contains(", the best 10 of "), "{got}");
        let got = w.look("needle123", "dddddddd#249");
        assert!(got.contains("needle123") && got.len() < 6000, "{got}");
        assert!(got.contains("To go on, before: dddddddd#2"), "{got}");
        let end = w.look("", "dddddddd");
        assert!(end.contains("question 299") && end.len() < 6000, "{end}");
        assert!(!end.contains("after:"));
    }

    #[test]
    fn damaged_ones_are_left_out_with_a_word_and_a_line_on_its_way_too() {
        let w = World::new();
        w.cli("eeeeeeee-5", "Good", &[user("walrus one")]);
        let all = w.dir.path().join("copilot/session-state");
        let at = all.join("eeeeeeee-5/events.jsonl");
        let mut text = fs::read_to_string(&at).unwrap();
        text.push_str(
            "{\"type\":\"user.message\",\"data\":{\"content\":\"\\ud800 walrus broken\"}}\n",
        );
        text.push_str("{\"type\":\"user.message\",\"data\":{\"content\":\"walrus tw");
        fs::write(&at, text).unwrap();
        fs::create_dir_all(all.join("bad")).unwrap();
        fs::write(all.join("bad/events.jsonl"), "?\n").unwrap();
        let got = w.look("walrus", "");
        assert!(
            got.contains("#2 user: walrus one") && !got.contains("walrus tw"),
            "{got}"
        );
        assert!(
            got.ends_with("1 session of Copilot CLI can't be read, damaged or of a newer version, and is left out."),
            "{got}"
        );
        assert!(w.look("", "eeeeeeee#99").contains("walrus one"));
    }

    #[test]
    fn a_file_from_before_marks_doesnt_claim_who_said_it() {
        let parts = parts_of(
            "\n## You\n\nhi\n\nHello.\n\n```\n$ ls\n```\n\n```text\na\n## You\n```\n\nDone.\n",
        );
        let who: Vec<_> = parts.iter().map(|p| (p.at, p.who)).collect();
        assert_eq!(
            who,
            [
                (4, Who::Either),
                (9, Who::Ran),
                (13, Who::Output),
                (17, Who::Agent)
            ]
        );
    }
}
