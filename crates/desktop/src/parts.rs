//! review-base's own pieces in this window: its diffs, its file tree and its comments, fed from
//! what the session changed, in this window's colors.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use cheaphand_protocol::{Side, Spot, Stands, Thread};
use gpui::{App, Hsla, Rgba, component};
use kb_app::backend::Reply;
use kb_app::remote::{Response, Transport};
use rb_app::skin::{Skin, wear};
use rb_app::theme;
use rb_app::ui::primer;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::changes::{Changes, Kind};
use crate::look::{Look, MONO, SANS};

/// The one review that a [`Feed`] knows.
pub const NAME: &str = "session";

/// What was done in the pieces, for the window to take on.
pub enum Post {
    Comment { at: Spot, text: String },
    Reply { id: u64, text: String },
    Resolve { id: u64, on: bool },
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
            ..Sides::default()
        })
        .collect();
    let mut at: HashMap<usize, (u32, u32)> = HashMap::new();
    for l in &c.lines {
        let Some(f) = out.get_mut(l.file) else {
            continue;
        };
        match l.kind {
            Kind::Said if l.text.starts_with("new file") => f.status = "added",
            Kind::Said if l.text.starts_with("deleted file") => f.status = "deleted",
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
                    let stand_in = format!("\u{b7} line {new}\n");
                    f.old.push_str(&stand_in);
                    f.new.push_str(&stand_in);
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
    out
}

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

#[derive(Default)]
struct Known {
    files: Vec<Sides>,
    comments: Vec<Value>,
    seen: HashSet<String>,
}

/// Answers the pieces as `rb web` would, from memory.
#[derive(Clone)]
pub struct Feed {
    known: Arc<Mutex<Known>>,
    posts: mpsc::UnboundedSender<Posted>,
}

impl Feed {
    pub fn new(c: &Changes) -> (Self, mpsc::UnboundedReceiver<Posted>) {
        let (posts, rx) = mpsc::unbounded_channel();
        let known = Known {
            files: sides(c),
            ..Known::default()
        };
        let known = Arc::new(Mutex::new(known));
        (Self { known, posts }, rx)
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes on another reading of the same changes.
    pub fn renew(&self, c: &Changes) {
        self.known().files = sides(c);
    }

    /// Takes on the comments as they are now.
    pub fn tell(&self, threads: &[&Thread]) {
        let mut k = self.known();
        // A file that is as it was again has only its comments to show.
        k.files.retain(|f| f.status != "as it was");
        for t in threads {
            if !k.files.iter().any(|f| f.name == t.at.file) {
                k.files.push(Sides {
                    name: t.at.file.clone(),
                    status: "as it was",
                    new: format!("{}\n", t.code),
                    here: vec![1],
                    ..Sides::default()
                });
            }
        }
        let show = |t: &&Thread| {
            let f = k.files.iter().find(|f| f.name == t.at.file)?;
            let (side, line, away) = drawn(f, t);
            let said = |s: &cheaphand_protocol::Said| {
                json!({
                    "author": if s.agent { "cheaphand" } else { "You" },
                    "body": s.text,
                    "changed": s.changed.as_ref().map(|c| json!({"path": c.file, "line": c.line})),
                })
            };
            let (first, more) = t.said.split_first()?;
            let mut c = said(first);
            if away {
                let ticks = if t.code.contains('`') { "``" } else { "`" };
                let was = format!("Line {}: {ticks} {} {ticks}", t.at.line, t.code.trim());
                c["body"] = format!("{was}\n\n{}", first.text).into();
            }
            c["id"] = t.id.into();
            c["path"] = t.at.file.as_str().into();
            c["line"] = line.into();
            c["side"] = if side == Side::Old { "base" } else { "head" }.into();
            c["outdated"] = (t.gone || f.status == "as it was").into();
            c["resolved"] = (t.stands == Stands::Resolved).into();
            c["draft"] = (t.stands == Stands::Unsent).into();
            c["awaits"] = (t.stands == Stands::Sent).into();
            let mut replies: Vec<Value> = more.iter().map(said).collect();
            if t.stands == Stands::Open {
                let body = "_No answer to this one. Reply to ask again._";
                replies.push(json!({"author": "cheaphand", "body": body}));
            }
            c["replies"] = replies.into();
            Some(c)
        };
        let all = threads.iter().filter_map(show).collect();
        k.comments = all;
    }

    fn read(&self, path: &str) -> Response {
        let (what, query) = path.split_once('?').unwrap_or((path, ""));
        let ask: HashMap<_, _> = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k, decoded(v)))
            .collect();
        let k = self.known();
        let review = json!({"name": NAME, "number": 1, "title": "Changes", "status": "open"});
        match what {
            "/api/reviews" => ok(&json!({"reviews": [review]})),
            "/api/review" => {
                let files = k.files.iter().map(|f| {
                    let mut h = DefaultHasher::new();
                    (&f.old, &f.new).hash(&mut h);
                    json!({
                        "path": f.name, "from": f.from,
                        "status": if f.status == "as it was" { "added" } else { f.status },
                        "added": f.add, "removed": f.del,
                        "seen": k.seen.contains(&f.name), "hash": format!("{:x}", h.finish()),
                    })
                });
                let files: Vec<_> = files.collect();
                ok(&json!({"review": review, "files": files, "comments": k.comments}))
            }
            "/api/file" => {
                let name = ask.get("p").map_or("", String::as_str);
                let Some(f) = k.files.iter().find(|f| f.name == name) else {
                    return no("There is no such file in the diff.");
                };
                let base = ask.get("side").is_some_and(|s| s == "base");
                Response {
                    status: 200,
                    body: if base { &f.old } else { &f.new }.clone().into_bytes(),
                }
            }
            _ => no("That isn't kept here."),
        }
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
            "/api/reply" => Post::Reply { id, text: text() },
            "/api/resolve" => Post::Resolve {
                id,
                on: v["resolved"] == true,
            },
            "/api/clear" => {
                let mut k = self.known();
                for p in v["paths"].as_array().into_iter().flatten() {
                    let p = p.as_str().unwrap_or_default().to_owned();
                    if v["undo"] == true {
                        k.seen.remove(&p);
                    } else {
                        k.seen.insert(p);
                    }
                }
                return Ok(None);
            }
            _ => return Err("That can't be done here.".to_owned()),
        }))
    }
}

impl Transport for Feed {
    fn get(&self, path: String) -> Reply<Response> {
        let answer = self.read(&path);
        Box::pin(async move { Ok(answer) })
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
    let hex = |c: Hsla| {
        let c = Rgba::from(c);
        let byte = |x: f32| (x * 255.).round() as u32;
        byte(c.r) << 16 | byte(c.g) << 8 | byte(c.b)
    };
    let raised = if l.dark { l.raised } else { l.panel };
    let colors = [
        (primer::BG, l.ground),
        (primer::BG_MUTED, raised),
        (primer::BG_INSET, l.side),
        (primer::FG, l.text),
        (primer::FG_MUTED, l.faint),
        (primer::ACCENT, l.accent),
        (primer::SUCCESS, l.good),
        (primer::SUCCESS_EMPHASIS, l.picked),
        (primer::SUCCESS_HOVER, l.accent),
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
        (primer::HUNK, l.faint),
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
    t.selection = l.selected;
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
        let s = &sides(&c)[0];
        assert_eq!(s.old, "· line 1\n· line 2\none\ntwo\nthree\n");
        assert_eq!(s.new, "· line 1\n· line 2\none\n2\nthree\n");
        assert_eq!(decoded("src%2Fa%20b.rs"), "src/a b.rs");
    }
}
