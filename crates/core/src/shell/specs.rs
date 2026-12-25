//! Which files of a repository a command of Git is about: the paths and patterns in its words.

use std::path::Path;

use super::places::{Places, patterned, tidy};
use super::search::{GIT_VALUED, Given, Part, may, parts, surely, surely_path};

/// The commands that search files or name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    Grep,
    /// `ls-files`.
    Files,
    /// `diff --name-only`.
    Changes,
}

/// One path or pattern.
#[derive(Debug)]
struct Spec {
    bars: bool,
    /// From the top of the repository, once for each folder the script may be in. `None` is one that
    /// nobody can tell.
    paths: Vec<Option<String>>,
    fold: bool,
    /// `*` stops at a `/`.
    glob: bool,
    literal: bool,
    /// It ends in `/`, so it is about what is in a folder and no file.
    folder: bool,
}

pub(super) struct Specs {
    list: Vec<Spec>,
    /// The folders the script may be in, from the top. Without a path it is about these.
    at: Vec<String>,
    /// Files that Git doesn't have count too.
    pub others: bool,
}

/// What is in front of a path: `:!`, `:/` or `:(top,icase)`.
struct Magic<'a> {
    bars: bool,
    top: bool,
    fold: bool,
    glob: bool,
    literal: bool,
    /// Something that isn't known here.
    odd: bool,
    path: &'a str,
}

fn magic(text: &str) -> Magic<'_> {
    let mut m = Magic {
        bars: false,
        top: false,
        fold: false,
        glob: false,
        literal: false,
        odd: false,
        path: text,
    };
    let Some(rest) = text.strip_prefix(':') else {
        return m;
    };
    m.path = rest;
    if let Some((names, path)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
        m.path = path;
        for n in names.split(',') {
            match n {
                "exclude" => m.bars = true,
                "top" => m.top = true,
                "icase" => m.fold = true,
                "glob" => m.glob = true,
                "literal" => m.literal = true,
                _ => m.odd = true,
            }
        }
        return m;
    }
    while let Some(c) = m.path.chars().next().filter(|c| "/!^".contains(*c)) {
        m.path = &m.path[1..];
        m.top |= c == '/';
        m.bars |= c != '/';
    }
    // `:` alone, or something that is to come.
    m.odd = !m
        .path
        .starts_with(|c: char| c.is_alphanumeric() || "._-*?[ ".contains(c));
    m
}

impl Specs {
    pub fn read(ask: Ask, places: &Places<'_>, words: &[Given<'_>]) -> Self {
        let top = places.project();
        let from = |p: &Path| {
            let p = p.strip_prefix(top).ok()?;
            Some(p.to_string_lossy().into_owned())
        };
        let mut out = Self {
            list: Vec::new(),
            at: places.at().filter_map(|p| from(&p)).collect(),
            others: false,
        };
        let mut brought = ask != Ask::Grep;
        let mut plain = Vec::new();
        for p in parts(GIT_VALUED, false, words) {
            match p {
                Part::Plain(g, end) => plain.push((g, end)),
                Part::Either(g) | Part::More(g) => plain.push((g, false)),
                Part::Option(name, _) => {
                    let n = name.as_str();
                    brought |= matches!(n, "-e" | "-f");
                    out.others |= match ask {
                        Ask::Grep => matches!(n, "--untracked" | "--no-index"),
                        Ask::Files => matches!(n, "-o" | "--others" | "-i" | "--ignored"),
                        // What it had once is as good as told by `git show`.
                        Ask::Changes => false,
                    };
                }
            }
        }
        if !brought && !plain.is_empty() && !plain[0].0.many {
            plain.remove(0);
        }
        // Before `--` stands a version and no path.
        let ended = plain.iter().any(|(_, end)| *end) || words.iter().any(|w| w.text == "--");
        for (g, end) in plain {
            let m = magic(g.text);
            let odd = !end && !m.bars && g.text.contains([':', '^', '~', '@']);
            let path = m.bars || patterned(m.path) || places.is_there(g.text);
            let version = !end && (ended || odd || !path);
            if version {
                continue;
            }
            let paths = if m.odd {
                vec![None]
            } else if m.top {
                // Git takes that as it is, so `./a` leaves out nothing.
                let path = tidy(m.path);
                let plain = path == m.path.trim_end_matches('/');
                vec![(plain || !m.bars).then_some(path)]
            } else {
                let of = |p: std::path::PathBuf| {
                    let p = tidy(&p.to_string_lossy());
                    Some(
                        Path::new(&p)
                            .strip_prefix(top)
                            .ok()?
                            .to_string_lossy()
                            .into_owned(),
                    )
                };
                let whole = m.path.starts_with(['/', '~', '$']);
                if whole {
                    places.named(m.path).into_iter().map(of).collect()
                } else {
                    places.at().map(|at| of(at.join(m.path))).collect()
                }
            };
            out.list.push(Spec {
                bars: m.bars,
                paths,
                fold: m.fold,
                glob: m.glob,
                literal: m.literal,
                folder: m.path.ends_with(['/', '.']),
            });
        }
        if ask == Ask::Changes && out.list.iter().all(|s| s.bars) {
            out.at = vec![String::new()];
        }
        if words.iter().any(|w| w.open) {
            (out.list, out.at, out.others) = (Vec::new(), vec![String::new()], true);
        }
        out
    }

    /// Whether the file at `path` from the top is one of them.
    pub fn take(&self, path: &str) -> bool {
        let mut lets = self.list.iter().filter(|s| !s.bars).peekable();
        let any = if lets.peek().is_some() {
            lets.any(|s| s.may(path))
        } else {
            self.at.iter().any(|at| below(at, path))
        };
        any && !self.list.iter().any(|s| s.bars && s.surely(path))
    }
}

/// Whether `path` is `at` or in it.
fn below(at: &str, path: &str) -> bool {
    at.is_empty()
        || path
            .strip_prefix(at)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

impl Spec {
    fn may(&self, path: &str) -> bool {
        self.paths.iter().any(|p| {
            p.as_ref().is_none_or(|p| {
                let low = |t: &str| t.to_lowercase();
                below(&low(p), &low(path)) || may(p, path) || may(&format!("{p}/*"), path)
                    // `**/x` is `x` too.
                    || may(&p.replace("**/", "*"), path)
            })
        })
    }

    fn surely(&self, path: &str) -> bool {
        let low = |t: &str| {
            if self.fold {
                t.to_lowercase()
            } else {
                t.to_owned()
            }
        };
        !self.paths.is_empty()
            && self.paths.iter().all(|p| {
                p.as_ref().is_some_and(|p| {
                    let (p, path) = (low(p), low(path));
                    // Whether nothing leaves out all depends on what else there is.
                    if p.is_empty() {
                        return false;
                    }
                    if self.literal || !(patterned(&p) || p.contains('\\')) {
                        below(&p, &path) && !(self.folder && p == path)
                    } else if self.glob {
                        surely_path(&p, &path)
                    } else {
                        // Of two in a row Git makes something else, now and then.
                        !p.contains("**") && surely(&p, &path)
                    }
                })
            })
    }
}
