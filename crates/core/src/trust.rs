//! What a trusted project may do with its files, as they were when the user trusted it. A download
//! that changes them later, such as a `git pull`, was seen by nobody, so what has more power than
//! words waits for another `/trust`: settings, hooks, servers, tools and plugins, and the scripts in
//! the project that these name.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::{Config, ConfigError, hold, make_home, read_object, write_whole};
use crate::json::Json;
use crate::kit::THEIRS;
use crate::place::Place;
use crate::shell::{resolve, tracked};
use crate::skills::names_in;
use crate::theirs::{Tool, strict};

/// The files that make commands run without a question, or run something themselves.
const POWERS: [&str; 9] = [
    ".cheaphand/config.json",
    ".cheaphand/hooks",
    ".cheaphand/plugins",
    ".cheaphand/profiles",
    ".cheaphand/tools",
    ".github/hooks",
    ".github/mcp.json",
    ".mcp.json",
    ".vscode/mcp.json",
];

/// Files and folders of these that name programs to run.
const RUNNERS: [&str; 6] = [
    ".cheaphand/hooks",
    ".cheaphand/tools",
    ".github/hooks",
    ".github/mcp.json",
    ".mcp.json",
    ".vscode/mcp.json",
];

/// The same for a program whose setup is used here, in its own files.
///
/// What Claude Code's hooks run is mostly in one folder, and one script there may run another.
fn powers_of(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::Copilot => &[
            ".github/copilot/settings.json",
            ".github/copilot/settings.local.json",
        ],
        Tool::Claude => &[
            ".claude/settings.json",
            ".claude/settings.local.json",
            ".claude/hooks",
        ],
        Tool::Agy => &[".agents/mcp_config.json"],
    }
}

/// Most files that are written down one by one. Those after them count as one.
const MOST_FILES: usize = 5000;
/// How many versions of a file stay trusted, for one who goes back and forth between branches.
const MOST_VERSIONS: usize = 50;

fn book(home: &Path) -> PathBuf {
    home.join("trust.json")
}

/// The files that have power, and what they hold.
#[derive(Default)]
struct Powers {
    /// By their paths from the root, with a sum of what is in each.
    list: Vec<(String, String)>,
    /// Folders that were gone through, since a link may lead around in a circle.
    been: Vec<PathBuf>,
    /// What came after too many, and where.
    rest: Option<(String, Sha256)>,
    /// How many of them have power by where they are. The rest are scripts that these name.
    placed: usize,
}

impl Powers {
    fn of(place: &Place, uses: &[Tool]) -> Self {
        let root = place.root();
        let mut all = Self::default();
        // Claude Code has settings in the folder where a session is as well.
        let own = |d: &Path| {
            let d = d.strip_prefix(root).unwrap_or(d).to_owned();
            let some = powers_of(Tool::Claude).iter();
            some.map(move |p| d.join(p).to_string_lossy().into_owned())
        };
        let below = place.folders().filter(|d| *d != root);
        let below = below.filter(|_| uses.contains(&Tool::Claude));
        let theirs = uses.iter().flat_map(|t| powers_of(*t));
        let theirs: Vec<String> = { theirs.map(|p| (*p).to_owned()) }
            .chain(below.flat_map(own))
            .collect();
        let theirs = || theirs.iter().map(String::as_str);
        for p in POWERS.into_iter().chain(theirs()) {
            all.gather(root, p, &root.join(p));
            if let Some((name, sum)) = all.rest.take() {
                all.list.push((name, hex(&sum.finalize())));
            }
        }
        all.placed = all.list.len();
        let mut scripts: Vec<String> = Vec::new();
        let known = Tracked::new();
        for p in RUNNERS.into_iter().chain(theirs()) {
            named_in(root, &root.join(p), &known, &mut scripts);
        }
        scripts.retain(|s| !all.list.iter().any(|(f, _)| f == s));
        if !scripts.is_empty() {
            // What Git doesn't have was made here, like a server that is built, and doesn't come
            // with a download.
            let known = known.get_or_init(|| tracked(root));
            for s in scripts {
                if known.as_ref().is_some_and(|k| !k.contains(&s)) {
                    continue;
                }
                let at = root.join(&s);
                match own_scripts(&at) {
                    Some(runs) => all.add(root, &s, &at, runs.as_bytes()),
                    None => all.gather(root, &s, &at),
                }
                // Past the most of them each still goes by its name.
                if let Some((_, sum)) = all.rest.take() {
                    all.list.push((s, hex(&sum.finalize())));
                }
            }
        }
        all
    }

    /// Adds the files at or below `at`. `power` is where they belong.
    fn gather(&mut self, root: &Path, power: &str, at: &Path) {
        if at.is_dir() {
            let real = at.canonicalize().unwrap_or_else(|_| at.to_owned());
            if self.been.contains(&real) {
                return;
            }
            if at.is_symlink() {
                let to = fs::read_link(at).unwrap_or_default();
                self.add(root, power, at, to.as_os_str().as_encoded_bytes());
            }
            // What lies elsewhere comes with no download of this project, and may be a whole disk.
            let own = root.canonicalize().is_ok_and(|r| real.starts_with(r));
            if !own && self.list.len() >= MOST_FILES {
                return;
            }
            self.been.push(real);
            let names = fs::read_dir(at).into_iter().flatten().flatten();
            let mut names: Vec<_> = names.map(|e| e.path()).collect();
            names.sort();
            for n in names.iter().filter(|n| !n.ends_with(".git")) {
                self.gather(root, power, n);
            }
        } else if at.is_file()
            && let Ok(bytes) = fs::read(at)
        {
            self.add(root, power, at, &bytes);
        }
    }

    fn add(&mut self, root: &Path, power: &str, at: &Path, bytes: &[u8]) {
        let name = at.strip_prefix(root).unwrap_or(at).to_string_lossy();
        if self.list.len() < MOST_FILES {
            self.list
                .push((name.into_owned(), hex(&Sha256::digest(bytes))));
            return;
        }
        let (_, sum) = self
            .rest
            .get_or_insert_with(|| (format!("{power} (the rest)"), Sha256::new()));
        sum.update(name.as_bytes());
        sum.update(Sha256::digest(bytes));
    }
}

/// What a `package.json` has to run. The rest of it changes with every package.
fn own_scripts(at: &Path) -> Option<String> {
    if at.file_name()? != "package.json" {
        return None;
    }
    let all: Value = serde_json::from_str(&fs::read_to_string(at).ok()?).ok()?;
    Some(all.at("scripts").to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a command names.
pub(crate) enum Names {
    /// A file, or whatever else is there.
    At(PathBuf),
    /// A folder, or one that something is taken from which can't be told, as in `hooks/*.sh`.
    Below(PathBuf),
    /// A file with this at the end of its path, in a folder that can't be told.
    Ends(String),
    /// What `npm run x` or `make x` goes by.
    Recipe(PathBuf),
}

/// What Git has of a project, read once and only if something asks.
type Tracked = std::cell::OnceCell<Option<Vec<String>>>;

/// Adds the files of the project that the JSON files at `at` name, such as the script that a hook
/// runs.
fn named_in(root: &Path, at: &Path, known: &Tracked, out: &mut Vec<String>) {
    let Ok(top) = root.canonicalize() else { return };
    let own = |p: &Path| {
        let real = p.canonicalize().ok()?;
        Some(real.strip_prefix(&top).ok()?.to_owned())
    };
    let all = || {
        known
            .get_or_init(|| tracked(root))
            .clone()
            .unwrap_or_else(|| here(&top))
    };
    let mut add = |f: String| {
        if !out.contains(&f) {
            out.push(f);
        }
    };
    each_named(root, at, &mut |n| match n {
        Names::At(p) | Names::Recipe(p) => {
            if let Some(f) = own(&p).filter(|_| p.is_file()) {
                add(f.to_string_lossy().into_owned());
            }
        }
        Names::Below(d) => {
            let Some(d) = own(&d).filter(|d| !d.as_os_str().is_empty()) else {
                return;
            };
            let its = |f: &String| Path::new(f).starts_with(&d) && may_run(&top, Path::new(f));
            all().into_iter().filter(its).for_each(&mut add);
        }
        Names::Ends(end) => {
            let its = |f: &String| Path::new(f).ends_with(&end);
            all().into_iter().filter(its).for_each(&mut add);
        }
    });
}

/// The files of a project that Git knows nothing of, up to a point.
fn here(top: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(d) = dirs.pop() {
        let all = fs::read_dir(top.join(&d)).into_iter().flatten().flatten();
        for n in all.map(|e| e.file_name()) {
            let own = d.join(&n);
            let Ok(kind) = top.join(&own).symlink_metadata() else {
                continue;
            };
            if kind.is_dir() && ![".git", "node_modules"].iter().any(|o| n == *o) {
                dirs.push(own);
            } else if kind.is_file() {
                out.push(own.to_string_lossy().into_owned());
            }
        }
        if out.len() > MOST_FILES {
            break;
        }
    }
    out
}

/// Whether the file `f` of the project in `top` looks like something to run, where a command names a
/// folder that it is in. Whoever formats all in `src` runs none of that.
fn may_run(top: &Path, f: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let ends = |all: &[&str]| f.extension().is_some_and(|e| all.iter().any(|a| e == *a));
    let mut dirs = f.parent().into_iter().flat_map(Path::components);
    let dirs: Vec<_> = dirs
        .by_ref()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    let of_tools = || dirs.iter().any(|d| d.starts_with('.'));
    let at = top.join(f);
    let begins = || {
        use std::io::Read;
        let mut two = [0; 2];
        fs::File::open(&at).is_ok_and(|mut f| f.read_exact(&mut two).is_ok() && &two == b"#!")
    };
    ends(&["sh", "bash", "zsh", "ksh", "fish"])
        || dirs.iter().any(|d| d == "hooks")
        || of_tools() && ends(&["py", "js", "mjs", "cjs", "ts", "rb", "pl", "php", "lua"])
        || at
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0 && begins())
}

/// Whether a hook or a server of the project at `root`, or a hook of the user's in `home`, names `at`
/// or something in it. It needn't be there yet. Those that sessions have from other programs were
/// written there for the runtime. With `beside` it may be any file of the same folder.
pub(crate) fn is_run(home: &Path, root: &Path, at: &Path, beside: bool) -> bool {
    let is = |p: &Path| p.starts_with(at) || beside && p.parent() == at.parent() && p.is_file();
    let mut found = false;
    let mut look = |n: Names| {
        found = found
            || match n {
                Names::At(p) => resolve(&p).is_some_and(|p| is(&p)),
                Names::Below(d) => resolve(&d).is_some_and(|d| {
                    let own = at.strip_prefix(root).unwrap_or(at);
                    d != root && (d.starts_with(at) || at.starts_with(&d) && may_run(root, own))
                }),
                Names::Ends(end) => at.ends_with(end),
                // Those are changed all the time, for other things.
                Names::Recipe(_) => false,
            };
    };
    let own = RUNNERS.iter().chain(powers_of(Tool::Agy));
    for at in own.map(|r| root.join(r)).chain([home.join("hooks")]) {
        each_named(root, &at, &mut look);
    }
    let cache = home.join("cache/hooks");
    for d in names_in(&cache).iter().filter(|n| n.starts_with(THEIRS)) {
        each_named(root, &cache.join(d), &mut look);
    }
    found
}

/// Tells `out` of all that a word in the JSON files at `at` may stand for.
fn each_named(root: &Path, at: &Path, out: &mut dyn FnMut(Names)) {
    let files = if at.is_dir() {
        let names = fs::read_dir(at).into_iter().flatten().flatten();
        names.map(|e| e.path()).collect()
    } else {
        vec![at.to_owned()]
    };
    let json = files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "json"));
    for f in json.filter(|f| f.is_file()) {
        let text = fs::read_to_string(f).unwrap_or_default();
        let all = serde_json::from_str(&strict(&text)).unwrap_or(Value::Null);
        scripts(root, &all, "", out);
    }
}

pub(crate) fn scripts(root: &Path, v: &Value, cwd: &str, out: &mut dyn FnMut(Names)) {
    match v {
        Value::Array(l) => l.iter().for_each(|v| scripts(root, v, cwd, out)),
        Value::Object(o) => {
            let own = in_project(v.text("cwd"));
            let cwd = if own.is_empty() { cwd } else { &own };
            o.values().for_each(|v| scripts(root, v, cwd, out));
        }
        Value::String(s) => named_by(root, s, cwd, out),
        _ => {}
    }
}

/// Every word that a command may have, as a shell reads it.
pub(crate) fn words_in(line: &str) -> impl Iterator<Item = String> + use<> {
    // `"$DIR"/x.sh` is one word, and in `sh -c 'x.sh'` there is one in quotes. So both ways count.
    let bare: String = line.replace("\\\n", "").replace(['"', '\'', '\\'], "");
    let split = |s: &str| -> Vec<String> {
        let ends = |c: char| c.is_whitespace() || "\"'`;|&()<>{}=,:".contains(c);
        let words = s.split(ends).filter(|w| !w.is_empty());
        words.map(str::to_owned).collect()
    };
    let mut words = split(line);
    words.extend(split(&bare));
    // A name with a blank in it.
    words.push(bare);
    whole_words(line, 0, &mut words);
    words.sort();
    words.dedup();
    words.into_iter()
}

/// Adds the words of `line` without their quotes, each with what is filled in there and with its
/// blanks, and those of a command that is one of them.
fn whole_words(line: &str, deep: usize, out: &mut Vec<String>) {
    let all: Vec<char> = line.replace("\\\n", "").chars().collect();
    let (mut word, mut quote, mut i) = (String::new(), None, 0);
    let mut words = Vec::new();
    while let Some(&c) = all.get(i) {
        match (c, quote) {
            ('$', q) if q != Some('\'') && matches!(all.get(i + 1), Some('(' | '{')) => {
                let end = closes(&all, i + 1);
                word.extend(&all[i..end]);
                i = end;
                continue;
            }
            ('\\', q) if q != Some('\'') => {
                i += 1;
                word.extend(all.get(i));
            }
            (c, Some(q)) if c == q => quote = None,
            ('"' | '\'', None) => quote = Some(c),
            (c, None) if c.is_whitespace() || ";|&()<>=".contains(c) => {
                words.push(std::mem::take(&mut word));
            }
            _ => word.push(c),
        }
        i += 1;
    }
    words.push(word);
    words.retain(|w| !w.is_empty());
    for w in &words {
        if deep < 3 && w != line && w.contains([' ', '\n', '\t', ';', '"', '\'']) {
            whole_words(w, deep + 1, out);
        }
    }
    out.extend(words);
}

/// Where the bracket at `from` ends, just after it.
fn closes(all: &[char], from: usize) -> usize {
    let mut open = 0;
    for (i, c) in all.iter().enumerate().skip(from) {
        match c {
            '(' | '{' => open += 1,
            ')' | '}' => open -= 1,
            _ => {}
        }
        if open == 0 {
            return i + 1;
        }
    }
    all.len()
}

/// The folder that `word` begins with, and what comes after all in it that only a shell can fill in.
/// `None` for one that stands there as it is.
fn around_unknown(word: &str) -> Option<(String, String)> {
    let all: Vec<char> = word.chars().collect();
    let odd = |c: &char| "$`*?[".contains(*c);
    let first = all.iter().position(odd)?;
    let mut end = first;
    let mut i = first;
    while i < all.len() {
        i = match all[i] {
            '$' if matches!(all.get(i + 1), Some('(' | '{')) => closes(&all, i + 1),
            '$' => {
                let name = |c: &&char| c.is_alphanumeric() || **c == '_';
                i + 1 + all[i + 1..].iter().take_while(name).count()
            }
            '`' => {
                let to = all[i + 1..].iter().position(|c| *c == '`');
                to.map_or(all.len(), |n| i + n + 2)
            }
            c if odd(&c) => i + 1,
            _ => {
                i += 1;
                continue;
            }
        };
        end = i;
    }
    let before: String = all[..first].iter().collect();
    let dir = before.rsplit_once('/').map_or("", |(d, _)| d);
    Some((dir.to_owned(), all[end..].iter().collect()))
}

/// Tells `out` of all that a word of the command `line` may stand for, as a shell reads it that begins
/// in `cwd`, or in the project's folder.
fn named_by(root: &Path, line: &str, cwd: &str, out: &mut dyn FnMut(Names)) {
    let mut words: Vec<String> = words_in(&in_project(line)).collect();
    // `~/code/project/x.sh`, or however else it says where the project is.
    if let Some(name) = root.file_name() {
        let name = format!("/{}/", name.to_string_lossy());
        let cut = |w: &String| Some(w.split_once(&name)?.1.to_owned());
        let own: Vec<_> = words.iter().filter_map(cut).collect();
        words.extend(own.into_iter().filter(|w| !w.is_empty()));
    }
    let odd: Vec<_> = words.iter().filter_map(|w| around_unknown(w)).collect();
    words.extend(odd.iter().map(|(d, _)| d.clone()).filter(|d| !d.is_empty()));
    let ends = odd.into_iter().map(|(_, end)| end);
    let mut ends: Vec<_> = ends.filter(|e| !e.trim_matches('/').is_empty()).collect();
    ends.sort();
    ends.dedup();
    // `cd .claude && cd hooks && ./x.sh`
    let mut from = vec![root.to_owned(), root.join(cwd)];
    let mut dirs: Vec<PathBuf> = Vec::new();
    for _ in 0..2 {
        for f in from.clone() {
            for w in &words {
                let d = f.join(w);
                if !from.contains(&d) && from.len() < MOST_FROM && d.is_dir() {
                    from.push(d.clone());
                    dirs.push(d);
                }
            }
        }
    }
    for f in &from {
        words.iter().for_each(|w| out(Names::At(f.join(w))));
    }
    let has = |all: &[&str]| words.iter().any(|w| all.contains(&w.as_str()));
    // `node tools/x` and `python3 -m tools.x`
    let short = |w: &&String| !w.rsplit('/').next().unwrap_or_default().contains('.');
    let mut short: Vec<_> = words
        .iter()
        .filter(short)
        .map(|w| (w.clone(), &SCRIPTS[..]))
        .collect();
    let module = |w: &&String| w.contains('.') && !w.contains('/');
    let modules = words.iter().filter(module).map(|w| w.replace('.', "/"));
    short.extend(modules.map(|w| (w, &[".py", "/__main__.py"][..])));
    if has(&LANGUAGES) {
        for (f, (w, ends)) in from
            .iter()
            .flat_map(|f| short.iter().take(100).map(move |s| (f, s)))
        {
            ends.iter()
                .for_each(|e| out(Names::At(f.join(format!("{w}{e}")))));
        }
    }
    for (programs, files) in RECIPES {
        if has(programs) {
            for f in from
                .iter()
                .flat_map(|d| files.iter().map(move |f| d.join(f)))
            {
                out(Names::Recipe(f));
            }
        }
    }
    for d in dirs {
        // What `node` and `python3` run of one.
        for f in ["index.js", "__main__.py"] {
            out(Names::At(d.join(f)));
        }
        out(Names::Below(d));
    }
    for end in ends {
        let own = end.trim_start_matches('/');
        let there: Vec<_> = { from.iter().map(|f| f.join(own)) }
            .filter(|p| p.is_file())
            .collect();
        if there.is_empty() && own.len() < end.len() {
            out(Names::Ends(own.to_owned()));
        }
        there.into_iter().for_each(|p| out(Names::At(p)));
    }
}

/// Programs that find a script by a part of its name, and what they add to it.
const LANGUAGES: [&str; 10] = [
    "bun", "deno", "node", "nodejs", "python", "python3", "ts-node", "tsx", "uv", "uvx",
];
const SCRIPTS: [&str; 8] = [
    ".js",
    ".cjs",
    ".mjs",
    ".ts",
    ".tsx",
    ".py",
    "/index.ts",
    "/index.mjs",
];

/// Programs that run what a file has under a name, and those files.
const RECIPES: [(&[&str], &[&str]); 3] = [
    (&["bun", "npm", "pnpm", "yarn"], &["package.json"]),
    (&["gmake", "make"], &["GNUmakefile", "Makefile", "makefile"]),
    (&["just"], &["Justfile", "justfile"]),
];

/// Most folders that a command may be in where it names something.
const MOST_FROM: usize = 40;

/// The text with `.` for what stands for the project's folder, whose own name may have blanks.
fn in_project(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    let is_root = |what: &str| {
        let name: String = { what.chars() }
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        ["CLAUDE_PROJECT_DIR", "PWD"].contains(&&*name)
    };
    let asks = |what: &str| what.contains("--show-toplevel") || what.trim() == "pwd";
    let (mut out, mut i) = (String::new(), 0);
    while i < all.len() {
        let next = all.get(i + 1);
        let end = match all[i] {
            '$' if matches!(next, Some('(' | '{')) => closes(&all, i + 1),
            '$' => {
                let name = |c: &&char| c.is_alphanumeric() || **c == '_';
                i + 1 + all[i + 1..].iter().take_while(name).count()
            }
            '`' => {
                let to = all[i + 1..].iter().position(|c| *c == '`');
                to.map_or(i + 1, |n| i + n + 2)
            }
            _ => i + 1,
        };
        let what: String = all[i..end].iter().collect();
        let inner = what.trim_start_matches(['$', '(', '{', '`']);
        let is = match (all[i], next) {
            ('$', Some('(')) | ('`', _) => asks(inner.trim_end_matches([')', '`'])),
            ('$', _) => is_root(inner),
            _ => false,
        };
        out.push_str(if is { "." } else { &what });
        i = end;
    }
    out
}

/// The files of a trusted project that the user hasn't seen as they are now. A project from before
/// this was written down, or below a folder that is trusted, is taken as it is found.
pub(crate) fn changed(c: &Config, place: &Place) -> Vec<String> {
    let home = &c.home;
    let all_now = Powers::of(place, &c.uses);
    let placed = all_now.placed;
    let now = all_now.list;
    if now.is_empty() {
        return Vec::new();
    }
    let names = |all: &[(String, String)]| all.iter().map(|(f, _)| f.clone()).collect();
    let Ok(all) = read_object(&book(home)) else {
        // What was seen is lost, so nothing was.
        return names(&now);
    };
    let all = all.unwrap_or_default();
    let Some(known) = all.get(&*place.main.to_string_lossy()) else {
        // A repository in a trusted one came with it, such as a new module, and was seen by nobody.
        let around = |p: &Path| all.contains_key(&*p.to_string_lossy()) && p.join(".git").exists();
        if place.main.ancestors().skip(1).any(around) {
            return names(&now);
        }
        // Without the book nothing can be told apart, and trust was given.
        let _ = note(home, place, &now);
        return Vec::new();
    };
    let mut now = now;
    let seen = |(file, sum): &(String, String)| known.texts(file).contains(sum);
    if known.at(READS).is_null() && now[..placed].iter().all(seen) {
        // It was trusted when fewer scripts were found by their names. Nothing says that these are
        // others than they were then, so they are taken as they are, once.
        let new = |(file, _): &&(String, String)| known.at(file).is_null();
        let new: Vec<_> = now[placed..].iter().filter(new).cloned().collect();
        let _ = note(home, place, &new);
        now.retain(|n| !new.contains(n));
    }
    now.retain(|n| !seen(n));
    names(&now)
}

/// Says in the book, by a name that no file has, that names were read as they are now.
const READS: &str = "";

fn note(home: &Path, place: &Place, now: &[(String, String)]) -> Result<(), ConfigError> {
    make_home(home);
    let _held = hold(home);
    let path = book(home);
    let mut all = read_object(&path).ok().flatten().unwrap_or_default();
    let of = all
        .entry(place.main.to_string_lossy().into_owned())
        .or_insert_with(|| json!({}));
    for (file, sum) in now {
        let mut had = of.texts(file);
        had.retain(|s| s != sum);
        had.push(sum.clone());
        let more = had.len().saturating_sub(MOST_VERSIONS);
        had.drain(..more);
        of[file] = json!(had);
    }
    of[READS] = json!(["2"]);
    write_whole(&path, &Value::Object(all).to_string())
        .map_err(|source| ConfigError::Write { path, source })
}

impl Config {
    /// Trusts the project around `cwd` with its files as they are now.
    ///
    /// # Errors
    /// If that can't be written down.
    pub fn trust_project(&mut self, cwd: &Path) -> Result<(), ConfigError> {
        let place = Place::find(self, cwd);
        self.trust(place.root())?;
        note(&self.home, &place, &Powers::of(&place, &self.uses).list)
    }
}

/// The line about files that changed.
pub(crate) fn told(changed: &[String]) -> Option<String> {
    let names = match changed {
        [] => return None,
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    };
    let is = if changed.len() == 1 { "is" } else { "are" };
    Some(format!(
        "{names} {is} not as you trusted {}, so this project's settings, hooks, servers, tools and plugins are left out. Look at what changed; /trust takes it.",
        if changed.len() == 1 { "it" } else { "them" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;
    use crate::kit::Kit;

    #[test]
    fn a_change_waits_for_another_look() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let root = t.join("p");
        let put = |f: &str, text: &str| {
            let at = root.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        };
        let server = |n: &str| format!(r#"{{"mcpServers": {{"{n}": {{"command": "x"}}}}}}"#);
        put(".git/HEAD", "");
        put(".mcp.json", &server("one"));
        put(".claude/skills/s/SKILL.md", "---\nname: s\n---\n");
        let home = t.join("home").display().to_string();
        let env = Env::from([("CHEAPHAND_HOME".into(), home)]);
        let mut c = Config::load(&env).unwrap();
        c.trust_project(&root).unwrap();
        let look = |c: &Config| Kit::gather(c, &env, &root);
        assert!(look(&c).mcp.contains_key("one") && look(&c).changed.is_empty());

        put(".cheaphand/config.json", r#"{"allow": ["bash"]}"#);
        put(".mcp.json", &server("two"));
        let k = look(&c);
        assert_eq!(k.changed, [".cheaphand/config.json", ".mcp.json"]);
        assert!(k.mcp.is_empty() && k.place.trusted && k.skills.len() == 5);
        let said = k.notes.join(" ");
        assert!(said.contains("config.json and .mcp.json are not as you trusted them"));

        c.trust_project(&root).unwrap();
        assert!(look(&c).mcp.contains_key("two"));
        // What was trusted once stays so, as on another branch.
        put(".mcp.json", &server("one"));
        assert!(look(&c).mcp.contains_key("one"));
        // Words are only words.
        put("AGENTS.md", "rules");
        assert!(look(&c).changed.is_empty());
    }

    /// A trusted project, and what changes in it.
    struct Ground {
        _t: tempfile::TempDir,
        top: PathBuf,
        env: Env,
    }

    impl Ground {
        fn new() -> Self {
            let t = tempfile::tempdir().unwrap();
            let top = t.path().canonicalize().unwrap();
            let home = top.join("home").display().to_string();
            let g = Self {
                _t: t,
                top,
                env: Env::from([("CHEAPHAND_HOME".into(), home)]),
            };
            g.put("p/.git/HEAD", "");
            g
        }

        fn put(&self, f: &str, text: &str) {
            let at = self.top.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }

        fn trust(&self, at: &str) {
            let mut c = Config::load(&self.env).unwrap();
            c.trust_project(&self.top.join(at)).unwrap();
        }

        fn look(&self, at: &str) -> Kit {
            let c = Config::load(&self.env).unwrap();
            Kit::gather(&c, &self.env, &self.top.join(at))
        }
    }

    /// Each brings something with power into a trusted project, and has to wait.
    #[test]
    fn nothing_new_comes_in_unseen() {
        let hook = |run: &str| format!(r#"{{"hooks": {{"preToolUse": [{{"bash": "{run}"}}]}}}}"#);
        let plugin = r#"{"name": "x"}"#;
        for (had, then, name) in [
            // New files, and files that others lead to.
            (
                vec![],
                vec![(".github/hooks/a.json", "{}")],
                ".github/hooks/a.json",
            ),
            (
                vec![],
                vec![(".cheaphand/plugins/x/plugin.json", plugin)],
                "plugin.json",
            ),
            (
                vec![(".cheaphand/plugins/x/plugin.json", plugin)],
                vec![(".cheaphand/plugins/x/bin/ls", "x")],
                "bin/ls",
            ),
            (
                vec![
                    ("tools/x/plugin.json", plugin),
                    (".cheaphand/plugins/l@", "../../tools/x"),
                ],
                vec![("tools/x/hooks.json", "{}")],
                ".cheaphand/plugins/l/hooks.json",
            ),
            (
                vec![(".cheaphand/plugins/l@", "../../tools/x")],
                vec![("tools/x/plugin.json", plugin)],
                ".cheaphand/plugins/l/plugin.json",
            ),
            (
                vec![
                    ("ci/.cheaphand/config.json", "{}"),
                    (".cheaphand@", "ci/.cheaphand"),
                ],
                vec![("ci/.cheaphand/config.json", "{ }")],
                ".cheaphand/config.json",
            ),
            // The scripts that hooks, tools and servers run.
            (
                vec![
                    (".github/hooks/a.json", &hook("./ci/lint.sh --all")),
                    ("ci/lint.sh", "1"),
                ],
                vec![("ci/lint.sh", "2")],
                "ci/lint.sh",
            ),
            (
                vec![(
                    ".github/hooks/a.json",
                    &hook("bash $CLAUDE_PROJECT_DIR/lint.sh"),
                )],
                vec![("lint.sh", "2")],
                "lint.sh",
            ),
            (
                vec![
                    (
                        ".cheaphand/tools/t.json",
                        r#"{"description": "a", "command": "ci/t|cat"}"#,
                    ),
                    ("ci/t", "1"),
                ],
                vec![("ci/t", "2")],
                "ci/t",
            ),
            (
                vec![
                    (
                        ".mcp.json",
                        r#"{"mcpServers": {"m": {"command": "node", "args": ["s.js"], "cwd": "srv"}}}"#,
                    ),
                    ("srv/s.js", "1"),
                ],
                vec![("srv/s.js", "2")],
                "srv/s.js",
            ),
        ] {
            let g = Ground::new();
            let put = |files: &[(&str, &str)]| {
                for (f, text) in files {
                    match f.strip_suffix('@') {
                        Some(f) => {
                            let at = g.top.join("p").join(f);
                            fs::create_dir_all(at.parent().unwrap()).unwrap();
                            std::os::unix::fs::symlink(text, at).unwrap();
                        }
                        None => g.put(&format!("p/{f}"), text),
                    }
                }
            };
            put(&had);
            g.trust("p");
            assert!(g.look("p").changed.is_empty(), "{name}");
            put(&then);
            let k = g.look("p");
            assert!(
                k.changed.iter().any(|c| c.ends_with(name)),
                "{name}: {:?}",
                k.changed
            );
            assert!(k.mcp.is_empty() && k.settings.is_none(), "{name}");
            assert!(!k.plugins.iter().any(|p| p.project), "{name}");
            g.trust("p");
            assert!(g.look("p").changed.is_empty(), "{name}");
        }
    }

    #[test]
    fn many_files_hide_none() {
        let g = Ground::new();
        for i in 0..MOST_FILES + 2 {
            g.put(&format!("p/.cheaphand/plugins/x/m/{i}"), "");
        }
        g.put("p/.mcp.json", "{}");
        g.trust("p");
        assert!(g.look("p").changed.is_empty());
        g.put("p/.mcp.json", "{ }");
        assert_eq!(g.look("p").changed.len(), 1);
        g.trust("p");
        g.put("p/.cheaphand/plugins/x/m/9999", "new");
        assert_eq!(g.look("p").changed, [".cheaphand/plugins (the rest)"]);
        // Nor a script that a hook runs, which comes after all of them.
        let hook = r#"{"hooks": {"preToolUse": [{"bash": "./lint.sh"}]}}"#;
        g.put("p/.github/hooks/a.json", hook);
        g.put("p/lint.sh", "1");
        g.trust("p");
        assert!(g.look("p").changed.is_empty());
        g.put("p/lint.sh", "2");
        assert_eq!(g.look("p").changed, ["lint.sh"]);
    }

    /// Who may write above a trusted folder, as in `/tmp`, says nothing about what is loaded in it.
    #[test]
    fn a_folder_around_or_within_has_a_trust_of_its_own() {
        let g = Ground::new();
        g.put("open/mine/a", "");
        g.trust("open/mine");
        assert!(g.look("open/mine").place.trusted);
        g.put("open/.git/HEAD", "");
        g.put(
            "open/.mcp.json",
            r#"{"mcpServers": {"m": {"command": "x"}}}"#,
        );
        let k = g.look("open/mine");
        assert!(!k.place.trusted && k.mcp.is_empty());

        // A link out of a trusted folder leads to another.
        g.trust("p");
        std::os::unix::fs::symlink("../open", g.top.join("p/l")).unwrap();
        assert!(!g.look("p/l").place.trusted);

        // A module that came along is not what was looked at, and one below a folder of projects is
        // taken as it is found.
        g.put("p/sub/.git", "gitdir: ../.git/modules/sub");
        g.put("p/sub/.mcp.json", "{}");
        assert_eq!(g.look("p/sub").changed, [".mcp.json"]);
        g.trust("p/sub");
        assert!(g.look("p/sub").changed.is_empty());
        g.put("code/a", "");
        g.trust("code");
        g.put("code/q/.git/HEAD", "");
        g.put("code/q/.mcp.json", "{}");
        assert!(g.look("code/q").changed.is_empty());

        // A book that can't be read tells nothing of what was seen.
        g.put("home/trust.json", "{");
        g.put("p/.mcp.json", "{}");
        assert_eq!(g.look("p").changed, [".mcp.json"]);
        g.trust("p");
        assert!(g.look("p").changed.is_empty());
    }

    /// What is built here doesn't come with a download, so it isn't asked about again and again.
    #[test]
    fn a_server_that_is_built_here_may_change() {
        let g = Ground::new();
        fs::remove_dir_all(g.top.join("p/.git")).unwrap();
        let git = |args: &[&str]| {
            let mut c = std::process::Command::new("git");
            c.current_dir(g.top.join("p")).args(args);
            assert!(c.output().unwrap().status.success());
        };
        git(&["init", "-q"]);
        let servers =
            r#"{"mcpServers": {"m": {"command": "node", "args": ["dist/s.js", "own.js"]}}}"#;
        g.put("p/.mcp.json", servers);
        g.put("p/own.js", "1");
        git(&["add", "."]);
        g.put("p/dist/s.js", "1");
        g.trust("p");
        g.put("p/dist/s.js", "2");
        assert!(g.look("p").changed.is_empty());
        g.put("p/own.js", "2");
        assert_eq!(g.look("p").changed, ["own.js"]);
    }

    #[test]
    fn one_from_before_is_taken_as_it_is_found() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        fs::create_dir_all(t.join("code/p/.git")).unwrap();
        fs::write(t.join("code/p/.mcp.json"), "{}").unwrap();
        let home = t.join("home").display().to_string();
        let mut c = Config::load(&Env::from([("CHEAPHAND_HOME".into(), home)])).unwrap();
        c.trust(&t.join("code")).unwrap();
        let place = Place::find(&c, &t.join("code/p"));
        assert!(place.trusted && changed(&c, &place).is_empty());
        fs::write(t.join("code/p/.mcp.json"), "{ }").unwrap();
        assert_eq!(changed(&c, &place), [".mcp.json"]);
    }

    /// However a hook names its script, that is one the user has seen.
    #[test]
    fn a_script_counts_however_it_is_named() {
        for line in [
            "\"$CLAUDE_PROJECT_DIR\"/.claude/hooks/x.sh",
            "\"${CLAUDE_PROJECT_DIR}\"/.claude/hooks/x.sh --all",
            "${CLAUDE_PROJECT_DIR:-.}/.claude/hooks/x.sh",
            "\"${CLAUDE_PROJECT_DIR:-$(pwd)}/.claude/hooks/x.sh\"",
            "cd .claude/hooks && ./x.sh",
            "cd \"$CLAUDE_PROJECT_DIR/.claude\" && bash hooks/x.sh",
            "bash -c 'cd .claude; exec hooks/x.sh'",
            "$(git rev-parse --show-toplevel)/.claude/hooks/x.sh",
            ".claude/ho\"ok\"s/x.sh",
            "PATH=.claude/hooks:$PATH x.sh",
            "${PWD:-.}/.claude/hooks/x.sh",
            "\"$(git rev-parse --show-toplevel 2>/dev/null)\"/.claude/hooks/x.sh",
            "`git -C . rev-parse --show-toplevel`/.claude/hooks/x.sh",
            "cd .claude && cd hooks && ./x.sh",
            "D=.claude/hooks; $D/x.sh",
            "D=.claude/hooks; ${D}/x.sh",
            "for d in .claude; do $d/hooks/x.sh; done",
            "$SOMEWHERE/hooks/x.sh",
            "for f in .claude/hooks/*.sh; do sh $f; done",
            "run-parts .claude/hooks",
            "run-parts --regex '.*' \"$CLAUDE_PROJECT_DIR/.claude/hooks\"",
            "find .claude -name '*.sh' -exec sh {} ';'",
            "~/pro jects/my p/.claude/hooks/x.sh",
            "\"$HOME/my p/.claude/hooks/x.sh\"",
            "/elsewhere/my\\ p/.claude/hooks/x.sh",
            "sh -c \"'$CLAUDE_PROJECT_DIR/.claude/hooks/x.sh' a\"",
        ] {
            let t = tempfile::tempdir().unwrap();
            // A blank in it makes two words of it.
            let root = t.path().join("my p");
            fs::create_dir_all(root.join(".git")).unwrap();
            fs::create_dir_all(root.join(".claude/hooks")).unwrap();
            fs::create_dir_all(root.join(".github/hooks")).unwrap();
            let hook =
                json!({"version": 1, "hooks": {"preToolUse": [{"type": "command", "bash": line}]}});
            fs::write(root.join(".github/hooks/a.json"), hook.to_string()).unwrap();
            fs::write(root.join(".claude/hooks/x.sh"), "true").unwrap();
            let home = t.path().join("home").display().to_string();
            let mut c = Config::load(&Env::from([("CHEAPHAND_HOME".into(), home)])).unwrap();
            c.trust_project(&root).unwrap();
            let place = Place::find(&c, &root);
            assert!(changed(&c, &place).is_empty());
            fs::write(root.join(".claude/hooks/x.sh"), "false").unwrap();
            assert_eq!(changed(&c, &place), [".claude/hooks/x.sh"], "{line}");
        }
    }

    /// A folder that a hook names for something else costs no trust with each change.
    #[test]
    fn what_a_hook_only_looks_at_may_change() {
        let hook = |run: &str| format!(r#"{{"hooks": {{"preToolUse": [{{"bash": "{run}"}}]}}}}"#);
        let g = Ground::new();
        g.put("p/src/a.ts", "1");
        g.put("p/src/my hooks/a b.sh", "1");
        g.put("p/web/x.sh", "1");
        g.put(
            "p/.github/hooks/a.json",
            &hook("prettier --check 'src/**/*.ts' . web"),
        );
        g.trust("p");
        g.put("p/src/a.ts", "2");
        assert!(g.look("p").changed.is_empty());
        g.put("p/web/x.sh", "2");
        assert_eq!(g.look("p").changed, ["web/x.sh"]);
        g.put("p/.github/hooks/a.json", &hook("sh 'src/my hooks/a b.sh'"));
        g.trust("p");
        g.put("p/src/my hooks/a b.sh", "2");
        assert_eq!(g.look("p").changed, ["src/my hooks/a b.sh"]);
    }
}
