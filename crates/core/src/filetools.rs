//! The tools of a lean session that work on files: `read`, `edit` and `write`.

use std::fs::{self, File};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use similar::{DiffTag, TextDiff};

use crate::config::{expand_home, replace_file};
use crate::job::text_of;
use crate::json::Json;
use crate::runtime::MOST_PICTURE;
use crate::shell::resolve;
use crate::text::{is_image, plural};

/// Most lines of a file at once, unless the model asks for more.
const MOST_LINES: u64 = 2000;
/// Longer files aren't changed or compared: it would take long, and nobody would read it.
const MOST_FILE: u64 = 20 * 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileCall {
    Read {
        path: PathBuf,
        /// The first line to show, from 1.
        from: u64,
        lines: u64,
    },
    Edit {
        path: PathBuf,
        edits: Vec<Replace>,
    },
    Write {
        path: PathBuf,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Replace {
    old: String,
    new: String,
}

/// What came of it: what the model is told, and what the user sees where that is more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Worked {
    pub text: String,
    pub shown: String,
}

/// The file that a call was judged by, and approved: where it really is, and what a new one would be
/// put in place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    at: Option<PathBuf>,
    held: Option<u64>,
}

/// What a file holds, in short, unless it isn't there or is too long to be compared.
pub fn stamp_of(path: &Path) -> Option<u64> {
    let short = fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MOST_FILE);
    short
        .then(|| fs::read(path).ok())
        .flatten()
        .map(|b| stamp(&b))
}

/// The same for what it holds.
pub fn stamp(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

/// The first of these that there is: small models write a name in more than one way.
fn either<'a>(args: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| args.at(k).as_str())
}

const PATH: [&str; 3] = ["path", "file_path", "file"];
const OLD: [&str; 4] = ["old", "oldText", "old_string", "old_str"];
const NEW: [&str; 4] = ["new", "newText", "new_string", "new_str"];
const TEXT: [&str; 3] = ["content", "text", "file_text"];

fn replaces(args: &Value) -> Result<Vec<Replace>, String> {
    let one = |v: &Value| {
        let old = either(v, &OLD).filter(|o| !o.is_empty());
        let old = old.ok_or("\"old\" is missing: the text to replace, as it is in the file")?;
        let new = either(v, &NEW).ok_or("\"new\" is missing: the text to put in its place")?;
        Ok(Replace {
            old: old.to_owned(),
            new: new.to_owned(),
        })
    };
    let written;
    let edits = match args.at("edits") {
        // The list as text.
        Value::String(s) => {
            written = serde_json::from_str(s).unwrap_or(Value::Null);
            &written
        }
        v => v,
    };
    match edits {
        Value::Array(list) if !list.is_empty() => list.iter().map(one).collect(),
        v if v.is_object() => Ok(vec![one(v)?]),
        // One replacement without a list around it.
        _ if either(args, &OLD).is_some() => Ok(vec![one(args)?]),
        _ => Err("\"edits\" is missing: a list of {\"old\", \"new\"}".to_owned()),
    }
}

impl FileCall {
    /// What the model asks for, or what is wrong with it. Paths count from `cwd`.
    pub fn parse(tool: &str, args: &Value, cwd: &Path, home: &Path) -> Result<Self, String> {
        let named = either(args, &PATH)
            .map(str::trim)
            .filter(|p| !p.is_empty() && !p.contains('\0'))
            .ok_or("\"path\" is missing")?;
        let mut path = cwd.join(expand_home(named, home));
        // The way that users name a file in a message.
        if let Some(p) = named.strip_prefix('@')
            && !path.exists()
        {
            path = cwd.join(expand_home(p, home));
        }
        match tool {
            "read" => Ok(Self::Read {
                path,
                from: args.num("offset").max(1),
                lines: match args.num("limit") {
                    0 => MOST_LINES,
                    n => n,
                },
            }),
            "edit" => Ok(Self::Edit {
                path,
                edits: replaces(args)?,
            }),
            _ => Ok(Self::Write {
                path,
                text: either(args, &TEXT)
                    .ok_or("\"content\" is missing: all that the file is to hold")?
                    .to_owned(),
            }),
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Read { path, .. } | Self::Edit { path, .. } | Self::Write { path, .. } => path,
        }
    }

    /// Whether nothing stays of what the file held.
    pub fn replaces(&self) -> bool {
        matches!(self, Self::Write { .. })
    }

    /// What it says with paths as they are in the folder `cwd`, which is shorter.
    pub fn short(text: &str, cwd: &Path) -> String {
        text.replace(&format!("{}/", cwd.display()), "")
    }

    /// The file as it is now.
    pub fn seen(&self) -> Seen {
        Seen {
            at: resolve(self.path()),
            // What an edit replaces is looked for anew.
            held: self.replaces().then(|| stamp_of(self.path())).flatten(),
        }
    }

    pub fn writes(&self) -> bool {
        !matches!(self, Self::Read { .. })
    }

    /// What it would change, for the user to look at, or why it can't be done.
    pub fn preview(&self) -> Result<String, String> {
        Ok(match self.change()? {
            Some((old, new)) => diff(&old, &new),
            None => String::new(),
        })
    }

    /// The file before and after, for those that change one.
    fn change(&self) -> Result<Option<(String, String)>, String> {
        match self {
            Self::Read { .. } => Ok(None),
            Self::Edit { path, edits } => {
                let old = whole(path)?;
                let new = replaced(&old, edits, path)?;
                Ok(Some((old, new)))
            }
            Self::Write { path, text } => {
                let old = match fs::metadata(path) {
                    Ok(m) if m.is_dir() => return Err(format!("{} is a folder", path.display())),
                    // What can't be compared is replaced all the same.
                    Ok(_) => whole(path).unwrap_or_default(),
                    Err(_) => String::new(),
                };
                Ok(Some((old, text.clone())))
            }
        }
    }

    /// Does it. At most `limit` bytes of a file are shown at once.
    pub fn run(&self, limit: usize) -> Result<Worked, String> {
        if let Self::Read { path, from, lines } = self {
            let text = read(path, *from, *lines, limit)?;
            return Ok(Worked {
                shown: text.clone(),
                text,
            });
        }
        let path = self.path();
        let there = path.exists();
        let (old, new) = self.change()?.unwrap_or_default();
        let failed = |e: io::Error| format!("{} can't be written: {e}", path.display());
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(failed)?;
        }
        // Somebody may have changed it since it was read, a moment ago.
        let still = || whole(path).unwrap_or_default() == old;
        if !replace_file(path, &new, still).map_err(failed)? {
            return Err(format!(
                "{} was changed by somebody else just now; read it again",
                path.display()
            ));
        }
        let did = match self {
            Self::Edit { edits, .. } if edits.len() == 1 => "changed".to_owned(),
            Self::Edit { edits, .. } => format!("changed in {} places", edits.len()),
            _ if there => format!("replaced, {} now", plural(new.lines().count(), "line")),
            _ => format!("made, {}", plural(new.lines().count(), "line")),
        };
        Ok(Worked {
            text: format!("{} {did}", path.display()),
            shown: diff(&old, &new),
        })
    }
}

fn open(path: &Path) -> Result<(File, u64), String> {
    let name = path.display();
    // Opening a pipe would wait for its other end.
    let m = fs::metadata(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => format!("there is no file {name}"),
        _ => format!("{name} can't be read: {e}"),
    })?;
    if m.is_dir() {
        return Err(format!("{name} is a folder; list it with bash"));
    }
    if !m.is_file() {
        return Err(format!("{name} is no ordinary file"));
    }
    let f = File::open(path).map_err(|e| format!("{name} can't be read: {e}"))?;
    Ok((f, m.len()))
}

/// The text of a file that is to be changed.
fn whole(path: &Path) -> Result<String, String> {
    let (mut f, size) = open(path)?;
    if size > MOST_FILE {
        return Err(format!(
            "{} is too big for this tool; change it with bash",
            path.display()
        ));
    }
    let mut text = String::new();
    f.read_to_string(&mut text).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidData => {
            format!("{} isn't UTF-8 text; change it with bash", path.display())
        }
        _ => format!("{} can't be read: {e}", path.display()),
    })?;
    Ok(text)
}

fn read(path: &Path, from: u64, lines: u64, limit: usize) -> Result<String, String> {
    let name = path.display();
    let (mut f, size) = open(path)?;
    if is_image(&path.to_string_lossy()) {
        return if size > MOST_PICTURE {
            Err(format!(
                "{name} is too big a picture to show; make a smaller copy"
            ))
        } else {
            // The engine puts the picture beside a line like this.
            Ok(format!("image:{name}"))
        };
    }
    let failed = |e: io::Error| format!("{name} can't be read: {e}");
    let mut start = Vec::new();
    f.by_ref()
        .take(8192)
        .read_to_end(&mut start)
        .map_err(failed)?;
    if start.contains(&0) {
        return Err(format!("{name} isn't text, but {size} bytes of data"));
    }
    f.rewind().map_err(failed)?;
    let mut f = BufReader::new(f);
    let mut out = Vec::new();
    let mut line = Vec::new();
    let (mut n, mut last, mut full) = (0, 0, false);
    loop {
        line.clear();
        if f.read_until(b'\n', &mut line).map_err(failed)? == 0 {
            break;
        }
        n += 1;
        if n < from || full {
            continue;
        }
        if n - from >= lines || out.len() + line.len() > limit {
            full = true;
            if !out.is_empty() {
                continue;
            }
            // Not even one line fits, so its start has to do.
            let end = line.floor_char_boundary_at(limit);
            out.extend_from_slice(&line[..end]);
            out.extend_from_slice(
                format!("\n[line {n} goes on for {} bytes]", line.len() - end).as_bytes(),
            );
        } else {
            out.extend_from_slice(&line);
        }
        last = n;
    }
    if n == 0 {
        return Ok("(the file is empty)".to_owned());
    }
    if from > n {
        return Err(format!("{name} has only {}", plural(n as usize, "line")));
    }
    // One that begins as text can have zeros further on.
    let mut text = text_of(&out);
    if last < n || from > 1 {
        let more = if last < n {
            format!("; offset {} goes on", last + 1)
        } else {
            String::new()
        };
        text = format!(
            "{}\n[lines {from} to {last} of {n}{more}]",
            text.trim_end_matches('\n')
        );
    }
    Ok(text)
}

/// Where bytes can be cut without splitting a character.
trait CharBoundary {
    fn floor_char_boundary_at(&self, most: usize) -> usize;
}

impl CharBoundary for Vec<u8> {
    fn floor_char_boundary_at(&self, most: usize) -> usize {
        let mut at = most.min(self.len());
        while at > 0 && at < self.len() && self[at] & 0xC0 == 0x80 {
            at -= 1;
        }
        at
    }
}

/// The text with every replacement made. Each is looked for in the text as it was.
fn replaced(text: &str, edits: &[Replace], path: &Path) -> Result<String, String> {
    let name = path.display();
    let mut spots = Vec::new();
    for (i, e) in edits.iter().enumerate() {
        let which = if edits.len() > 1 {
            format!("edit {}: ", i + 1)
        } else {
            String::new()
        };
        if e.old == e.new {
            return Err(format!("{which}\"old\" and \"new\" are the same"));
        }
        spots.push(
            find(text, e).map_err(|why| format!("{which}{why} in {name}; nothing was changed"))?,
        );
    }
    spots.sort_by_key(|s| s.0.start);
    if spots.windows(2).any(|w| w[0].0.end > w[1].0.start) {
        return Err(format!(
            "two of the edits overlap in {name}, so make them one; nothing was changed"
        ));
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (r, new) in spots {
        out.push_str(&text[at..r.start]);
        out.push_str(&new);
        at = r.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// Where the old text is, and what goes there.
fn find(text: &str, e: &Replace) -> Result<(Range<usize>, String), String> {
    let windows = text.contains("\r\n") && !e.old.contains('\r');
    let ends = |s: &str| {
        if windows {
            s.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            s.to_owned()
        }
    };
    let several = |n: usize| {
        format!("\"old\" is there {n} times, so add lines around the one that is meant;")
    };
    for (old, new) in [(e.old.clone(), e.new.clone()), (ends(&e.old), ends(&e.new))] {
        let mut found = text.match_indices(&old);
        if let Some((at, _)) = found.next() {
            return match found.count() {
                0 if windows => Ok((at..at + old.len(), ends(&new))),
                0 => Ok((at..at + old.len(), new)),
                n => Err(several(n + 1)),
            };
        }
    }
    let spots = like(text, &e.old);
    match spots.as_slice() {
        [r] => {
            let mut new = ends(&e.new);
            if !e.old.ends_with('\n') {
                new.truncate(new.trim_end_matches(['\r', '\n']).len());
            }
            Ok((r.clone(), new))
        }
        [] => Err(
            "\"old\" isn't there. It has to be the text of the file, so read it again. No match"
                .to_owned(),
        ),
        many => Err(several(many.len())),
    }
}

/// A line without what models get wrong in copying it: blanks at its end, and quotes, dashes and
/// spaces that only look like the plain ones.
fn plain(line: &str) -> String {
    line.trim_end()
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{3000}' => ' ',
            c => c,
        })
        .collect()
}

/// Whole lines that are the same as those of `old` but for such things.
fn like(text: &str, old: &str) -> Vec<Range<usize>> {
    let want: Vec<_> = old.lines().map(plain).collect();
    if want.iter().all(String::is_empty) {
        return Vec::new();
    }
    let mut at = 0;
    let have: Vec<_> = text
        .split_inclusive('\n')
        .map(|l| {
            let from = at;
            at += l.len();
            (from, l, plain(l))
        })
        .collect();
    let same = |w: &&[(usize, &str, String)]| w.iter().zip(&want).all(|(h, w)| h.2 == *w);
    let range = |w: &[(usize, &str, String)]| {
        let (from, line, _) = w.last()?;
        let line = if old.ends_with('\n') {
            line
        } else {
            line.trim_end_matches(['\r', '\n'])
        };
        Some(w.first()?.0..from + line.len())
    };
    have.windows(want.len())
        .filter(same)
        .filter_map(range)
        .collect()
}

/// The lines that differ, each place with a few around it.
fn diff(old: &str, new: &str) -> String {
    TextDiff::configure()
        .timeout(Duration::from_millis(500))
        .diff_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .missing_newline_hint(false)
        .to_string()
}

/// The line in `now` where the change begins that is nearest to `line`, counted from 1. One that is
/// far from it is not its own. With 0 it is the first change.
pub fn change_near(was: &str, now: &str, line: usize) -> Option<usize> {
    const NEAR: usize = 40;
    let d = TextDiff::configure()
        .timeout(Duration::from_millis(500))
        .diff_lines(was, now);
    let far = |r: std::ops::Range<usize>| {
        let at = line.saturating_sub(1);
        match (at < r.start, at >= r.end) {
            (true, _) => r.start - at,
            (_, true) => at - r.end,
            _ => 0,
        }
    };
    d.ops()
        .iter()
        .filter(|o| o.tag() != DiffTag::Equal)
        .map(|o| {
            let away = far(o.old_range()).min(far(o.new_range()));
            (away, o.new_range().start + 1)
        })
        .filter(|(away, _)| line == 0 || *away <= NEAR)
        .min_by_key(|(away, at)| if line == 0 { (0, *at) } else { (*away, *at) })
        .map(|(_, at)| at.min(now.lines().count().max(1)))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(dir: &Path, tool: &str, args: Value) -> Result<FileCall, String> {
        FileCall::parse(tool, &args, dir, Path::new("/home/u"))
    }

    /// Edits a file that holds `text`, and gives what it holds then.
    fn edit(text: &str, edits: Value) -> Result<String, String> {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("a.txt");
        fs::write(&at, text).unwrap();
        let c = call(t.path(), "edit", json!({"path": "a.txt", "edits": edits}))?;
        let shown = c.preview();
        let did = c.run(1000);
        assert_eq!(shown.is_ok(), did.is_ok());
        let now = fs::read_to_string(&at).unwrap();
        match did {
            Ok(w) => {
                assert_eq!(Ok(w.shown), shown);
                Ok(now)
            }
            Err(why) => {
                assert_eq!(now, text, "a failed edit changes nothing");
                Err(why.replace(&at.display().to_string(), "a.txt"))
            }
        }
    }

    #[test]
    fn edits_replace_exact_text() {
        let one = |old: &str, new: &str| json!([{"old": old, "new": new}]);
        assert_eq!(edit("a\nb\nc\n", one("b", "B")), Ok("a\nB\nc\n".into()));
        assert_eq!(
            edit(
                "a\nb\nc\n",
                json!([{"old": "c", "new": "C"}, {"old": "a\n", "new": ""}])
            ),
            Ok("b\nC\n".into())
        );
        for (text, edits, why) in [
            ("a a", one("a", "b"), "\"old\" is there 2 times"),
            ("a", one("x", "y"), "\"old\" isn't there"),
            ("a", one("a", "a"), "are the same"),
            ("a", one("", "x"), "\"old\" is missing"),
            (
                "abc",
                json!([{"old": "ab", "new": "x"}, {"old": "bc", "new": "y"}]),
                "overlap",
            ),
            (
                "abc",
                json!([{"old": "ab", "new": "x"}, {"old": "z", "new": "y"}]),
                "edit 2: ",
            ),
            ("a", json!([]), "\"edits\" is missing"),
            ("a", json!([{"old": "a"}]), "\"new\" is missing"),
        ] {
            let e = edit(text, edits).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }

    #[test]
    fn small_slips_in_the_old_text_are_forgiven() {
        let one = |old: &str, new: &str| json!([{"old": old, "new": new}]);
        // Line ends of Windows stay as they are.
        assert_eq!(
            edit("a\r\nb\r\nc\r\n", one("a\nb", "x\ny")),
            Ok("x\r\ny\r\nc\r\n".into())
        );
        assert_eq!(
            edit("a\r\nb\r\n", one("b", "b\nc")),
            Ok("a\r\nb\r\nc\r\n".into())
        );
        // Blanks at the end, and quotes that were made pretty.
        assert_eq!(
            edit("say(“hi”)  \nb\n", one("say(\"hi\")\nb", "say('ho')\nb")),
            Ok("say('ho')\nb\n".into())
        );
        assert_eq!(edit("x \ny\n", one("x\ny\n", "z\n")), Ok("z\n".into()));
        // But not the indentation, which may mean something.
        assert!(edit("  x\n", one("    x\n", "y\n")).is_err());
        assert!(
            edit("a \na \n", one("a\n", "b\n"))
                .unwrap_err()
                .contains("2 times")
        );
        assert!(edit("a\n\n\nb\n", one("\n\n\n\n", "x")).is_err());
    }

    #[test]
    fn arguments_are_read_as_models_write_them() {
        let d = Path::new("/w");
        let want = call(
            d,
            "edit",
            json!({"path": "a", "edits": [{"old": "x", "new": "y"}]}),
        );
        assert!(want.is_ok());
        for v in [
            json!({"file_path": "a", "old_string": "x", "new_string": "y"}),
            json!({"path": "a", "edits": "[{\"oldText\": \"x\", \"newText\": \"y\"}]"}),
            json!({"path": "@a", "edits": {"old": "x", "new": "y"}}),
        ] {
            assert_eq!(call(d, "edit", v.clone()), want, "{v}");
        }
        assert_eq!(
            call(d, "read", json!({"path": "~/a"})).unwrap().path(),
            Path::new("/home/u/a")
        );
        assert!(call(d, "read", json!({})).is_err());
        assert!(call(d, "write", json!({"path": "a"})).is_err());
    }

    fn see(dir: &Path, args: Value, limit: usize) -> Result<String, String> {
        call(dir, "read", args)?.run(limit).map(|w| w.text)
    }

    #[test]
    fn a_long_file_is_read_in_parts() {
        let t = tempfile::tempdir().unwrap();
        let text: String = (1..=5000).map(|n| format!("line {n}\n")).collect();
        fs::write(t.path().join("a"), &text).unwrap();
        let all = see(t.path(), json!({"path": "a"}), 1_000_000).unwrap();
        assert!(all.starts_with("line 1\n"));
        assert!(all.ends_with("line 2000\n[lines 1 to 2000 of 5000; offset 2001 goes on]"));
        let few = see(
            t.path(),
            json!({"path": "a", "offset": 4999, "limit": 9}),
            1000,
        );
        assert_eq!(
            few.unwrap(),
            "line 4999\nline 5000\n[lines 4999 to 5000 of 5000]"
        );
        let cut = see(t.path(), json!({"path": "a"}), 20).unwrap();
        assert_eq!(
            cut,
            "line 1\nline 2\n[lines 1 to 2 of 5000; offset 3 goes on]"
        );
        assert!(
            see(t.path(), json!({"path": "a", "offset": 5001}), 20)
                .unwrap_err()
                .ends_with("has only 5000 lines")
        );
        fs::write(t.path().join("one"), "é".repeat(100)).unwrap();
        assert_eq!(
            see(t.path(), json!({"path": "one"}), 5).unwrap(),
            "éé\n[line 1 goes on for 196 bytes]"
        );
    }

    #[test]
    fn what_isnt_text_is_named() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        fs::write(d.join("bin"), b"a\0b").unwrap();
        fs::write(d.join("empty"), "").unwrap();
        fs::write(d.join("a.png"), "x").unwrap();
        fs::write(d.join("latin"), b"\xe9\n").unwrap();
        let late = ["x\n".repeat(5_000).as_str(), "a\0b\n"].concat();
        fs::write(d.join("late"), late).unwrap();
        let late = see(d, json!({"path": "late", "offset": 5_001}), 1000).unwrap();
        assert!(late.starts_with("a\u{FFFD}b\n"), "{late:?}");
        let see = |p: &str| see(d, json!({"path": p}), 1000);
        assert!(
            see("bin")
                .unwrap_err()
                .ends_with("isn't text, but 3 bytes of data")
        );
        assert!(
            see(".")
                .unwrap_err()
                .ends_with("is a folder; list it with bash")
        );
        assert!(see("none").unwrap_err().starts_with("there is no file "));
        assert!(
            see("/dev/zero")
                .unwrap_err()
                .ends_with("is no ordinary file")
        );
        assert_eq!(see("empty").unwrap(), "(the file is empty)");
        assert_eq!(
            see("a.png").unwrap(),
            format!("image:{}/a.png", d.display())
        );
        assert_eq!(see("latin").unwrap(), "\u{FFFD}\n");
        let e = call(d, "edit", json!({"path": "latin", "old": "a", "new": "b"}));
        assert!(e.unwrap().run(9).unwrap_err().contains("isn't UTF-8"));
    }

    #[test]
    fn writing_makes_the_folders_and_keeps_a_link() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let write = |p: &str, text: &str| {
            let c = call(d, "write", json!({"path": p, "content": text})).unwrap();
            c.run(9)
                .map(|w| (w.text.replace(&format!("{}/", d.display()), ""), w.shown))
        };
        assert_eq!(
            write("x/y/a", "1\n2\n"),
            Ok((
                "x/y/a made, 2 lines".into(),
                "@@ -0,0 +1,2 @@\n+1\n+2\n".into()
            ))
        );
        std::os::unix::fs::symlink("x/y/a", d.join("l")).unwrap();
        assert_eq!(
            write("l", "1\n3\n"),
            Ok((
                "l replaced, 2 lines now".into(),
                "@@ -1,2 +1,2 @@\n 1\n-2\n+3\n".into()
            ))
        );
        assert!(d.join("l").is_symlink());
        assert_eq!(fs::read_to_string(d.join("x/y/a")).unwrap(), "1\n3\n");
        assert!(write("x", "").unwrap_err().ends_with("is a folder"));
        assert!(write("l/b", "").unwrap_err().contains("can't be written"));
    }
}
