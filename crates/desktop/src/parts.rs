//! review-base's own page of a review in this window, with both of its looks: GitHub's and VS
//! Code's. It is fed from what the session changed, in this window's colors.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use cheaphand_protocol::{Commit, Side, Spot, Stands, Thread, pull_of};
use cheaphand_view::clean;
use gpui::{App, Hsla, Rgba, component};
use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use rb_app::skin::{Skin, wear};
use rb_app::theme;
use rb_app::ui::primer;
use serde_json::{Value, json};
use tca::BoxFuture;
use tokio::sync::{mpsc, oneshot, watch};

use crate::aside::Page;
use crate::changes::{Changes, Kind};
use crate::look::{Look, MONO, SANS};

/// The one review that a [`Feed`] knows.
pub const NAME: &str = "session";

/// What was done in the pieces, for the window to take on.
pub enum Post {
    Comment {
        at: Spot,
        text: String,
    },
    Reply {
        id: u64,
        text: String,
    },
    Resolve {
        id: u64,
        on: bool,
    },
    /// The agent is to get what waits.
    Send,
    /// What waits is to go on GitHub.
    Finish,
    /// More is known of a file, and its comments have other places.
    Moved,
}

/// A post, and what to tell once the comments show it, or why they can't.
pub type Posted = (Post, oneshot::Sender<Result<(), String>>);

/// Both sides of a file, as far as its diff tells.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sides {
    pub name: String,
    pub from: Option<String>,
    pub status: &'static str,
    pub add: usize,
    pub del: usize,
    pub old: String,
    pub new: String,
    /// The lines that show: those of the new version, and those that are gone, with their text.
    pub here: Vec<u32>,
    pub gone: Vec<(u32, String)>,
    /// Lines are left out, and nobody looked for them yet.
    pub partly: bool,
    /// It isn't the file of the checkout any more.
    pub odd: bool,
    /// Tells one state of its changes from another.
    pub changes: u64,
}

/// What stands for a line that the diff leaves out.
fn stand_in(n: u32) -> String {
    format!("\u{b7} line {n}")
}

impl Sides {
    /// Fills in what the diff leaves out, from the file as it is now. It stays as it is if that
    /// isn't the file of the diff any more.
    fn fill(&mut self, text: &str) {
        self.partly = false;
        self.odd = true;
        // As the lines of the diff are written.
        let text = clean(text).replace('\t', "    ");
        let lines: Vec<&str> = text.lines().collect();
        let mut new = String::new();
        let mut last = 0;
        for (i, l) in self.new.lines().enumerate() {
            let Some(is) = lines.get(i) else { return };
            if l != *is && l != stand_in(i as u32 + 1) {
                return;
            }
            last = i + 1;
            new.push_str(is);
            new.push('\n');
        }
        // The lines between the parts are alike in both.
        let mut old = String::new();
        for l in self.old.lines() {
            let n = l.strip_prefix("\u{b7} line ").and_then(|n| n.parse().ok());
            let is = n.and_then(|n: usize| lines.get(n.checked_sub(1)?));
            old.push_str(is.unwrap_or(&l));
            old.push('\n');
        }
        for l in &lines[last..] {
            for side in [&mut old, &mut new] {
                side.push_str(l);
                side.push('\n');
            }
        }
        self.here = (1..=lines.len() as u32).collect();
        (self.old, self.new) = (old, new);
        self.odd = false;
    }
}

/// The two versions of each file. Lines that the diff leaves out are stand-ins, alike on both sides
/// and unlike each other, so that comparing the two finds the same changes again.
pub fn sides(c: &Changes) -> Vec<Sides> {
    let mut out: Vec<Sides> = c
        .files
        .iter()
        .map(|f| Sides {
            name: f.name.clone(),
            status: "modified",
            add: f.add,
            del: f.del,
            partly: true,
            ..Sides::default()
        })
        .collect();
    let mut at: HashMap<usize, (u32, u32)> = HashMap::new();
    for l in &c.lines {
        let Some(f) = out.get_mut(l.file) else {
            continue;
        };
        match l.kind {
            Kind::Said if l.text.starts_with("new file") => {
                (f.status, f.partly) = ("added", false);
            }
            Kind::Said if l.text.starts_with("deleted file") => {
                (f.status, f.partly) = ("deleted", false);
            }
            Kind::Said => {
                if let Some(from) = l.text.strip_prefix("rename from ") {
                    f.status = "renamed";
                    f.from = Some(from.to_owned());
                }
            }
            Kind::File | Kind::Place => {}
            Kind::Same | Kind::Added | Kind::Removed => {
                let (old, new) = at.entry(l.file).or_default();
                let skipped = match (l.old, l.new) {
                    (Some(n), _) => n.saturating_sub(*old + 1),
                    (_, Some(n)) => n.saturating_sub(*new + 1),
                    _ => 0,
                };
                for _ in 0..skipped {
                    *old += 1;
                    *new += 1;
                    let it = stand_in(*new) + "\n";
                    f.old.push_str(&it);
                    f.new.push_str(&it);
                }
                if l.kind != Kind::Added {
                    *old += 1;
                    f.old.push_str(&l.text);
                    f.old.push('\n');
                }
                if l.kind == Kind::Removed {
                    f.gone.push((*old, l.text.clone()));
                } else {
                    *new += 1;
                    f.here.push(*new);
                    f.new.push_str(&l.text);
                    f.new.push('\n');
                }
            }
        }
    }
    for f in &mut out {
        let mut h = DefaultHasher::new();
        (f.status, &f.old, &f.new).hash(&mut h);
        f.changes = h.finish();
    }
    out
}

/// A time that is none: it is after all others, and isn't shown.
const LATER: u64 = 1 << 62;

/// Where a comment is drawn, and whether that isn't its own line.
fn drawn(f: &Sides, t: &Thread) -> (Side, u32, bool) {
    let want = t.at.line;
    let near = |all: &mut dyn Iterator<Item = u32>| all.min_by_key(|n| n.abs_diff(want));
    if t.at.side == Side::Old {
        let same = f.gone.iter().filter(|g| g.1 == t.code).map(|g| g.0);
        if let Some(n) = near(&mut { same }) {
            return (Side::Old, n, false);
        }
    }
    let new = near(&mut f.here.iter().copied());
    if let Some(n) = new {
        return (Side::New, n, t.gone || t.at.side == Side::Old || n != want);
    }
    let old = near(&mut f.gone.iter().map(|g| g.0));
    (Side::Old, old.unwrap_or(1), true)
}

/// A file of the checkout as it is now, by its path in it.
pub type Reader = Arc<dyn Fn(&str) -> BoxFuture<Result<String, String>> + Send + Sync>;

/// What the server knows of the names in the code of the checkout, by a question for it.
pub type Namer = Arc<dyn Fn(Value) -> BoxFuture<Result<Value, String>> + Send + Sync>;

/// How the page gets at the checkout that its changes are in.
#[derive(Clone)]
pub struct Checkout {
    pub read: Reader,
    pub names: Namer,
}

/// The most text of files that goes along with a question, as they are other than on the disk.
const MOST_OVER: usize = 8 << 20;

/// What the page may ask about names. It asks as soon as it shows, and nothing is read for that
/// before somebody goes to a definition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Wanted {
    /// Which reading of the changes this is about.
    of: u64,
    /// For the lines there are now, and for those that are gone.
    names: [bool; 2],
    /// All definitions by name, for where that doesn't tell.
    symbols: [bool; 2],
    /// The file with the name that they are wanted for.
    about: String,
}

/// The files that were looked at, each with what it held then.
pub type Seen = HashMap<String, String>;

#[derive(Default)]
struct Known {
    files: Vec<Sides>,
    threads: Vec<Thread>,
    seen: Seen,
    /// What is said of the review itself, its commits and its description.
    row: Value,
    commits: Value,
    context: Value,
    /// The other files of the checkout.
    tree: Vec<String>,
}

impl Sides {
    /// Another one whenever its changes are.
    fn hash(&self) -> String {
        format!("{:x}", self.changes)
    }
}

impl Known {
    /// The comments as they are told, each where its line is now.
    fn comments(&self) -> Vec<Value> {
        let show = |t: &Thread| {
            // One on the whole change stands on no line.
            let whole = t.at.file.is_empty();
            let f = self.files.iter().find(|f| f.name == t.at.file);
            let (side, line, away) = match f {
                Some(f) => drawn(f, t),
                None if whole => (Side::New, 0, false),
                None => return None,
            };
            let said = |s: &cheaphand_protocol::Said| {
                json!({
                    "author": match (s.agent, s.by.as_str()) {
                        (false, _) => "You",
                        (true, "") => "cheaphand",
                        (true, by) => by,
                    },
                    "body": s.text,
                    "changed": s.changed.as_ref().map(|c| json!({"path": c.file, "line": c.line})),
                    "at": s.at / 1000,
                })
            };
            let (first, more) = t.said.split_first()?;
            let mut c = said(first);
            if first.at == 0 {
                // It comes after what is dated.
                c["at"] = (LATER + t.id).into();
            }
            if away {
                let ticks = if t.code.contains('`') { "``" } else { "`" };
                let was = format!("Line {}: {ticks} {} {ticks}", t.at.line, t.code.trim());
                c["body"] = format!("{was}\n\n{}", first.text).into();
            }
            c["id"] = t.id.into();
            c["path"] = t.at.file.as_str().into();
            c["line"] = line.into();
            c["side"] = if side == Side::Old { "base" } else { "head" }.into();
            c["outdated"] = (t.gone || f.is_some_and(|f| f.status == "as it was")).into();
            c["resolved"] = (t.stands == Stands::Resolved).into();
            c["draft"] = (t.stands == Stands::Unsent).into();
            c["awaits"] = (t.stands == Stands::Sent).into();
            let mut replies: Vec<Value> = more.iter().map(said).collect();
            if t.stands == Stands::Open {
                let body = "_No answer to this one. Reply to ask again._";
                let author = Some(t.with.as_str()).filter(|w| !w.is_empty());
                replies.push(json!({"author": author.unwrap_or("cheaphand"), "body": body}));
            }
            c["replies"] = replies.into();
            Some(c)
        };
        self.threads.iter().filter_map(show).collect()
    }
}

/// Answers the pieces as `rb web` would, from memory.
#[derive(Clone)]
pub struct Feed {
    known: Arc<Mutex<Known>>,
    checkout: Option<Checkout>,
    wanted: Arc<watch::Sender<Wanted>>,
    posts: mpsc::UnboundedSender<Posted>,
}

impl Feed {
    /// `checkout` gives what the diff leaves out, where there is one.
    pub fn new(c: &Changes, checkout: Option<Checkout>) -> (Self, mpsc::UnboundedReceiver<Posted>) {
        let (posts, rx) = mpsc::unbounded_channel();
        let known = Known {
            files: sides(c),
            row: json!({"name": NAME, "status": "open"}),
            ..Known::default()
        };
        let known = Arc::new(Mutex::new(known));
        let feed = Self {
            known,
            checkout,
            wanted: Arc::new(watch::Sender::new(Wanted::default())),
            posts,
        };
        (feed, rx)
    }

    /// Takes on what is said of the review. Whether that is something new.
    pub fn say(&self, p: &Page, of: &Around) -> bool {
        let (row, commits, context) = told(p, of);
        let mut k = self.known();
        let was = (&k.row, &k.commits, &k.context);
        let new = was != (&row, &commits, &context);
        (k.row, k.commits, k.context) = (row, commits, context);
        new
    }

    /// Takes on the names of the files that there are besides.
    pub fn list(&self, tree: Vec<String>) {
        self.known().tree = tree;
    }

    /// The files that were looked at, to know them again.
    pub fn seen(&self) -> Seen {
        self.known().seen.clone()
    }

    pub fn see(&self, seen: Seen) {
        self.known().seen = seen;
    }

    /// The line of a file, as far as it was read.
    pub fn code(&self, at: &Spot) -> String {
        let k = self.known();
        let f = k.files.iter().find(|f| f.name == at.file);
        let text = f.map(|f| if at.side == Side::Old { &f.old } else { &f.new });
        let line = text.and_then(|t| t.lines().nth((at.line as usize).checked_sub(1)?));
        line.unwrap_or_default().to_owned()
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes on another reading of the same changes.
    pub fn renew(&self, c: &Changes) {
        // What was asked about the last reading is of no use any more.
        self.wanted.send_modify(|w| {
            *w = Wanted {
                of: w.of + 1,
                ..Wanted::default()
            }
        });
        let mut k = self.known();
        let mut old = std::mem::take(&mut k.files);
        k.files = sides(c);
        for f in &mut k.files {
            // What was filled in of one that is as it was stays.
            let same = |o: &Sides| o.name == f.name && o.changes == f.changes;
            if let Some(at) = old.iter().position(same) {
                *f = old.swap_remove(at);
            }
        }
    }

    /// Somebody is about to go to a definition, or waits for one.
    pub fn want(&self, base: bool) {
        self.wanted
            .send_if_modified(|w| !std::mem::replace(&mut w.names[usize::from(base)], true));
    }

    /// The names that are known don't tell of one in this file.
    pub fn want_all(&self, base: bool, file: &str) {
        self.wanted.send_if_modified(|w| {
            let new = !w.symbols[usize::from(base)];
            // What was there before is told with what is there now.
            w.symbols = [true, w.symbols[1] || base];
            if new {
                file.clone_into(&mut w.about);
            }
            new
        });
    }

    /// Takes on the comments as they are now.
    pub fn tell(&self, threads: &[&Thread]) {
        let mut k = self.known();
        // A file that is as it was again has only its comments to show.
        k.files.retain(|f| f.status != "as it was");
        for t in threads {
            if !t.at.file.is_empty() && !k.files.iter().any(|f| f.name == t.at.file) {
                k.files.push(Sides {
                    name: t.at.file.clone(),
                    status: "as it was",
                    new: format!("{}\n", t.code),
                    here: vec![1],
                    ..Sides::default()
                });
            }
        }
        k.threads = threads.iter().map(|t| (*t).clone()).collect();
    }

    fn read(&self, path: &str) -> Answer {
        let (what, query) = path.split_once('?').unwrap_or((path, ""));
        let ask: HashMap<_, _> = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k, decoded(v)))
            .collect();
        let base = ask.get("side").is_some_and(|s| s == "base");
        let text = |k: &str| ask.get(k).cloned().unwrap_or_default();
        if self.checkout.is_some() {
            let number = |k: &str| text(k).parse::<u32>().unwrap_or_default();
            let ask = match what {
                "/api/names" => {
                    let paths = ask.get("p").map(|p| vec![p.clone()]);
                    let changed = || {
                        let k = self.known();
                        k.files.iter().map(|f| f.name.clone()).collect()
                    };
                    json!({"get": "names", "paths": paths.unwrap_or_else(changed)})
                }
                "/api/uses" => json!({
                    "get": "uses", "path": text("p"), "line": number("line"), "col": number("col"),
                }),
                "/api/symbols" => json!({"get": "symbols", "uh": text("uh") != "0"}),
                _ => Value::Null,
            };
            if !ask.is_null() {
                return Answer::Names(ask, base);
            }
        }
        let k = self.known();
        Answer::Is(match what {
            "/api/reviews" => ok(&json!({"reviews": [k.row]})),
            "/api/review" => {
                let files = k.files.iter().map(|f| {
                    let hash = f.hash();
                    json!({
                        "path": f.name, "from": f.from,
                        "status": if f.status == "as it was" { "added" } else { f.status },
                        "added": f.add, "removed": f.del,
                        "seen": k.seen.get(&f.name) == Some(&hash), "hash": hash,
                    })
                });
                let files: Vec<_> = files.collect();
                ok(&json!({
                    "review": k.row, "files": files, "comments": k.comments(), "commits": k.commits,
                    "context": k.context, "tree": k.tree,
                }))
            }
            "/api/file" => {
                let name = ask.get("p").map_or("", String::as_str);
                return match (k.files.iter().find(|f| f.name == name), &self.checkout) {
                    (Some(f), None) => Answer::Is(f.side(base)),
                    (Some(f), _) if !f.partly => Answer::Is(f.side(base)),
                    (_, Some(_)) => Answer::Asks(name.to_owned(), base),
                    (None, None) => Answer::Is(no("There is no such file in the diff.")),
                };
            }
            // There is no code to look names up in.
            "/api/names" => ok(&json!({})),
            _ => no("That isn't kept here."),
        })
    }

    fn take(&self, path: &str, body: &[u8]) -> Result<Option<Post>, String> {
        let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        let text = || v["body"].as_str().unwrap_or_default().to_owned();
        let id = v["id"].as_u64().unwrap_or_default();
        Ok(Some(match path {
            "/api/comment" => Post::Comment {
                at: Spot {
                    file: v["path"].as_str().unwrap_or_default().to_owned(),
                    side: if v["side"] == "base" {
                        Side::Old
                    } else {
                        Side::New
                    },
                    line: v["line"].as_u64().unwrap_or_default() as u32,
                },
                text: text(),
            },
            "/api/remark" => Post::Comment {
                at: Spot::default(),
                text: text(),
            },
            "/api/give" => Post::Send,
            "/api/finish" => Post::Finish,
            "/api/reply" => Post::Reply { id, text: text() },
            "/api/resolve" => Post::Resolve {
                id,
                on: v["resolved"] == true,
            },
            "/api/clear" => {
                let mut k = self.known();
                let paths = v["paths"].as_array().into_iter().flatten();
                let some: Vec<&str> = paths.filter_map(Value::as_str).collect();
                // None named is all.
                let is = |f: &&Sides| some.is_empty() || some.contains(&f.name.as_str());
                let these = k.files.iter().filter(is);
                let these: Vec<_> = these.map(|f| (f.name.clone(), f.hash())).collect();
                for (name, hash) in these {
                    if v["undo"] == true {
                        k.seen.remove(&name);
                    } else {
                        k.seen.insert(name, hash);
                    }
                }
                return Ok(None);
            }
            _ => return Err("That can't be done here.".to_owned()),
        }))
    }
}

/// Reads a file of the checkout, and fills in what its diff leaves out. Gives its text if it isn't
/// changed.
async fn filled(
    known: &Mutex<Known>,
    read: &Reader,
    name: &str,
    posts: &mpsc::UnboundedSender<Posted>,
) -> Option<Result<String, String>> {
    let text = read(name).await;
    let mut k = known.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(f) = k.files.iter_mut().find(|f| f.name == name) else {
        // It is the same on both sides.
        return Some(text.map(|t| clean(&t).replace('\t', "    ")));
    };
    if !f.partly {
        return None;
    }
    f.fill(&text.unwrap_or_default());
    // Now they can stand on their own lines.
    if k.threads.iter().any(|t| t.at.file == name) {
        let _ = posts.send((Post::Moved, oneshot::channel().0));
    }
    None
}

impl Feed {
    /// Waits until somebody wants to know. Whether that is still about these changes.
    async fn wanted(mut is: watch::Receiver<Wanted>, base: bool, all: bool) -> bool {
        let of = is.borrow().of;
        let ready =
            |w: &Wanted| w.of != of || if all { w.symbols } else { w.names }[usize::from(base)];
        is.wait_for(ready).await.is_ok_and(|w| w.of == of)
    }

    /// Asks the server about names. The files that aren't on its disk as they are in the changes go
    /// along.
    fn names(&self, mut ask: Value, base: bool) -> Reply<Response> {
        let Some(checkout) = self.checkout.clone() else {
            return Box::pin(async { Ok(no("There is no code here.")) });
        };
        let (known, posts, is) = (
            self.known.clone(),
            self.posts.clone(),
            self.wanted.subscribe(),
        );
        Box::pin(async move {
            let all = ask["get"] == "symbols";
            if ask["get"] != "uses" && !Self::wanted(is.clone(), base, all).await {
                return Ok(ok(&json!({})));
            }
            if all {
                ask["about"] = is.borrow().about.as_str().into();
            }
            let files = |partly: bool| {
                let k = known.lock().unwrap_or_else(PoisonError::into_inner);
                let those = k.files.iter().filter(|f| !partly || f.partly);
                those.map(|f| f.name.clone()).collect::<Vec<_>>()
            };
            if base {
                // What stood there before can only be told from what is there.
                for name in files(true) {
                    filled(&known, &checkout.read, &name, &posts).await;
                }
            }
            let mut over = serde_json::Map::new();
            {
                let k = known.lock().unwrap_or_else(PoisonError::into_inner);
                let mut size = 0;
                for f in &k.files {
                    let gone = if base { "added" } else { "deleted" };
                    let text = match f.status {
                        "as it was" => continue,
                        s if s == gone => Value::Null,
                        "deleted" => f.old.as_str().into(),
                        "added" => f.new.as_str().into(),
                        _ if base => f.old.as_str().into(),
                        _ if f.odd => f.new.as_str().into(),
                        _ => continue,
                    };
                    size += text.as_str().map_or(0, str::len);
                    if size > MOST_OVER {
                        break;
                    }
                    over.insert(f.name.clone(), text);
                }
            }
            ask["over"] = over.into();
            Ok((checkout.names)(ask)
                .await
                .map_or_else(|why| no(&why), |v| ok(&v)))
        })
    }
}

impl Transport for Feed {
    fn get(&self, path: String) -> Reply<Response> {
        let (name, base) = match self.read(&path) {
            Answer::Is(r) => return Box::pin(async move { Ok(r) }),
            Answer::Asks(name, base) => (name, base),
            Answer::Names(ask, base) => return self.names(ask, base),
        };
        let (known, posts) = (self.known.clone(), self.posts.clone());
        let checkout = self.checkout.clone();
        Box::pin(async move {
            let text = match checkout {
                Some(c) => filled(&known, &c.read, &name, &posts).await,
                None => None,
            };
            Ok(match text {
                Some(Ok(text)) => Response {
                    status: 200,
                    body: text.into_bytes(),
                },
                Some(Err(why)) => no(&why),
                None => {
                    let k = known.lock().unwrap_or_else(PoisonError::into_inner);
                    let f = k.files.iter().find(|f| f.name == name);
                    f.map_or_else(|| no("There is no such file."), |f| f.side(base))
                }
            })
        })
    }

    fn post(&self, path: String, body: Vec<u8>, _: &'static str) -> Reply<Response> {
        let post = self.take(&path, &body);
        let posts = self.posts.clone();
        Box::pin(async move {
            if let Some(post) = post? {
                let (tell, told) = oneshot::channel();
                let closed = || "The page was closed.".to_owned();
                posts.send((post, tell)).map_err(|_| closed())?;
                // The review is read again after this, and is to have it by then.
                told.await.map_err(|_| closed())??;
            }
            Ok(ok(&json!({})))
        })
    }
}

/// What there is to say right away, or the file to ask for, and which side of it.
enum Answer {
    Is(Response),
    Asks(String, bool),
    /// A question about names, about the lines that are gone with `true`.
    Names(Value, bool),
}

impl Sides {
    fn side(&self, base: bool) -> Response {
        Response {
            status: 200,
            body: if base { &self.old } else { &self.new }
                .clone()
                .into_bytes(),
        }
    }
}

/// What a page says besides its diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Around {
    /// How many comments wait to be sent.
    pub waits: usize,
    /// They can go on GitHub, since the session is about this pull request.
    pub posts: bool,
    /// Where the code is, as it is shown.
    pub folder: String,
}

fn told(p: &Page, of: &Around) -> (Value, Value, Value) {
    let h = &p.head;
    let (repo, pr) = pull_of(&h.pull).unzip();
    let row = json!({
        "name": NAME,
        "number": h.number,
        "title": p.title,
        "status": h.status,
        "opened_by": h.by,
        "opened_at": h.at / 1000,
        "path": of.folder,
        "repo": repo,
        "pr": pr,
        "local": pr.is_none(),
        "kind": if of.posts { "external" } else { "self" },
        "branch": Some(&h.branch).filter(|b| !b.is_empty()),
        "base": h.base,
        "pending": of.waits,
        "link": Some(&p.url).filter(|u| !u.is_empty()),
    });
    let commit = |c: &Commit| {
        json!({
            "sha": c.sha, "author": c.by, "at": c.at / 1000, "subject": c.subject,
        })
    };
    let commits = h.commits.iter().map(commit).collect();
    let context = if h.body.trim().is_empty() {
        json!([])
    } else {
        json!([{
            "id": 0, "kind": "description", "body": clean(&h.body), "author": h.by,
            "at": h.at / 1000,
        }])
    };
    (row, commits, context)
}

fn ok(v: &Value) -> Response {
    Response {
        status: 200,
        body: v.to_string().into_bytes(),
    }
}

fn no(why: &str) -> Response {
    Response {
        status: 404,
        body: json!({"error": why}).to_string().into_bytes(),
    }
}

/// `%2F` and the like as what they stand for.
fn decoded(s: &str) -> String {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        let hex = |c: Option<u8>| (c? as char).to_digit(16);
        if c == b'%' {
            let (high, low) = (hex(b.next()), hex(b.next()));
            out.push((high.unwrap_or(0) * 16 + low.unwrap_or(0)) as u8);
        } else {
            out.push(c);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Gets the pieces' fields and keys ready.
pub fn init(cx: &mut App) {
    component::init(cx);
    rb_app::ui::piece_keys(cfg!(target_os = "macos"), cx);
}

/// Has the pieces draw in this window's colors and letters.
pub fn dress(l: &Look, cx: &mut App) {
    let ground = Rgba::from(l.ground);
    let hex = |c: Hsla| {
        // What can be seen through is what it looks like on this window's ground.
        let c = ground.blend(Rgba::from(c));
        let byte = |x: f32| (x * 255.).round() as u32;
        byte(c.r) << 16 | byte(c.g) << 8 | byte(c.b)
    };
    let raised = if l.dark { l.raised } else { l.panel };
    // Theirs, since green is what says open and go there.
    let green: Hsla = gpui::rgb(if l.dark { 0x0023_8636 } else { 0x001f_883d }).into();
    let more: Hsla = gpui::rgb(if l.dark { 0x002e_a043 } else { 0x001a_7f37 }).into();
    let colors = [
        (primer::BG, l.ground),
        (primer::BG_MUTED, raised),
        (primer::BG_INSET, l.side),
        (primer::FG, l.text),
        (primer::FG_MUTED, l.faint),
        (primer::ACCENT, l.accent),
        (primer::SUCCESS, l.good),
        (primer::SUCCESS_EMPHASIS, green),
        (primer::SUCCESS_HOVER, more),
        (primer::SUCCESS_BORDER, l.good),
        (primer::DANGER, l.bad),
        (primer::ATTENTION, l.warn),
        (primer::DONE, l.violet),
        (primer::BORDER, l.line),
        (primer::BORDER_MUTED, l.line),
        (primer::CONTROL, l.raised),
        (primer::CONTROL_HOVER, l.hover),
        (primer::NEUTRAL, l.faint),
        (primer::NEUTRAL_MUTED, l.faint),
        (primer::ON_COLOR, l.on_accent),
        (primer::FOLDER, l.faint),
        (primer::VIEWED, l.accent),
        (primer::RESOLVED, l.good),
        (primer::HUNK, l.accent),
        (primer::PICKED, l.warn),
        (primer::KEYWORD, l.keyword),
        (primer::STRING, l.string),
        (primer::NUMBER, l.number),
        (primer::TYPE, l.text),
        (primer::FUNCTION, l.text),
        (theme::TEXT, l.text),
        (theme::BRIGHT, l.text),
        (theme::MUTED, l.faint),
        (theme::BORDER, l.line),
        (theme::SHELL, l.ground),
        (theme::LINK, l.accent),
        (theme::CODE, l.text),
        (theme::CODE_BACK, l.text),
        (theme::CODE_BLOCK, l.raised),
        (theme::EDITOR, l.ground),
        (theme::SIDEBAR, l.panel),
        (theme::TABS, raised),
        (theme::CARD_BORDER, l.line),
        (theme::ICON_DIM, l.faint),
        (theme::FAINT, l.faint),
        (theme::ACCENT, l.picked),
        (theme::ON_ACCENT, l.on_accent),
        (theme::HOVER, l.hover),
        (theme::SELECTED, l.selected),
        (theme::SELECTED_DIM, l.hover),
        (theme::WIDGET, l.panel),
        (theme::ADDED, l.good),
        (theme::MODIFIED, l.warn),
        (theme::DELETED, l.bad),
        (theme::WAITING, l.warn),
        (theme::BUBBLE, l.raised),
        (theme::SEGMENTS, l.field),
        (theme::SEGMENT_ON, if l.dark { l.line } else { l.ground }),
        (theme::BUBBLE_MINE, l.selected),
        // What it names no color for: fields and quiet buttons, lines, menus, a peek, and the
        // names that are the same as the one under the pointer.
        (0x31_3131, l.ground),
        (0x3c_3c3c, l.line),
        (0x45_4545, l.line),
        (0x4b_4b4b, l.line),
        (0x33_3333, l.line),
        (0x58_5858, l.faint),
        (0x6b_6b6b, l.faint),
        (0x02_6ec1, l.accent),
        (0x22_2222, l.panel),
        (0x3a_3d41, l.hover),
        (0x1b_2733, l.panel),
        (0x22_3040, l.raised),
        (0x00_4972, l.selected),
        (0x57_5757, l.hover),
        // Code in words, and in the peek.
        (0x56_9cd6, l.keyword),
        (0xce_9178, l.string),
        (0x6a_9955, l.faint),
        (0xb5_cea8, l.number),
        (0x4e_c9b0, l.text),
        (0xdc_dcaa, l.text),
        (0x9c_dcfe, l.text),
    ];
    wear(Skin {
        colors: colors.into_iter().map(|(a, b)| (a, hex(b))).collect(),
        sans: Some(SANS),
        mono: Some(MONO),
    });
    if !cx.has_global::<component::Theme>() {
        return;
    }
    let mode = if l.dark {
        component::ThemeMode::Dark
    } else {
        component::ThemeMode::Light
    };
    component::Theme::change(mode, None, cx);
    let t = component::Theme::global_mut(cx);
    t.font_family = SANS.into();
    t.mono_font_family = MONO.into();
    t.background = l.ground;
    t.foreground = l.text;
    t.border = l.line;
    t.input = l.line;
    t.ring = l.accent;
    t.caret = l.text;
    t.selection = l.marked();
    t.muted_foreground = l.faint;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_gives_both_sides() {
        let c = Changes::read(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3,3 +3,3 @@\n one\n-two\n+2\n three\n",
        );
        let s = &mut sides(&c)[0];
        assert_eq!(s.old, "· line 1\n· line 2\none\ntwo\nthree\n");
        assert_eq!(s.new, "· line 1\n· line 2\none\n2\nthree\n");
        // Another file than the one of the diff leaves it as it is.
        let mut other = s.clone();
        other.fill("a\nb\none\ntwo\nthree\n");
        assert_eq!((&other.new, other.partly), (&s.new, false));
        s.fill("a\n\tb\none\n2\nthree\nfour\n");
        assert_eq!(s.old, "a\n    b\none\ntwo\nthree\nfour\n");
        assert_eq!(s.new, "a\n    b\none\n2\nthree\nfour\n");
        assert_eq!(s.here.len(), 6);
        assert_eq!(decoded("src%2Fa%20b.rs"), "src/a b.rs");
    }
}
