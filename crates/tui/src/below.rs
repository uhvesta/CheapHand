//! What stands over the message box, such as the commands that go with what is typed and the
//! messages that wait. And what the lines over and under it say.

use cheaphand_protocol::{AgentMode, GoalState, Permissions};
use cheaphand_text::{duration, plural};
use cheaphand_view::{Chat, Menu};

use crate::keys::named;
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit, width_of};
use crate::panel::{mark_more, names, row};
use crate::screen::Screen;
use crate::select::{Hit, Target};
use crate::tree::wait_line;

/// The lines of a list that completes what is typed, however many it has, so that nothing moves
/// with each letter; and most lines of what waits, and of one message of it.
const TYPED_ROWS: usize = 8;
const LINE_ROWS: usize = 6;
const MESSAGE_ROWS: usize = 3;
/// What the keys at the bottom are left of the line when there is more to say beside them.
const FOR_KEYS: usize = 30;

pub(crate) const ACCENT: Look = Look::of(Ink::Accent);
pub(crate) const WARN: Look = Look::of(Ink::Warn);
pub(crate) const PILOT: Look = Look::of(Ink::Pilot);
pub(crate) const SHELL: Look = Look::of(Ink::Shell);

/// `lines` two columns in.
pub(crate) fn within(lines: Vec<Line>) -> impl Iterator<Item = Line> {
    lines.into_iter().map(|l| l.after("  ", TEXT))
}

impl Screen {
    /// What stands over the message box, in at most `room` lines. What can be clicked in them goes
    /// into `hits`, by its row in them.
    pub fn above(&mut self, width: usize, room: usize) -> Vec<Line> {
        let mut out = if let Some(m) = self.chat.menu.as_ref().filter(|m| m.typed) {
            let (lines, hits) = completes(m, width, room);
            self.hits.extend(hits);
            lines
        } else if let Some(p) = self.chat.opened_paste() {
            let (lines, hits) = self.peek.draw(p, width, room);
            self.hits.extend(hits);
            lines
        } else if self.shows_keys {
            keys(width, self.mac)
        } else {
            let (lines, hits) = waits(&self.chat, width, self.mac);
            self.hits.extend(hits);
            lines
        };
        out.truncate(room);
        self.hits.retain(|h| h.row < room);
        out
    }

    /// Whether something stands over the message box to be picked or read.
    pub fn covers(&self) -> bool {
        let c = &self.chat;
        self.shows_keys || c.menu.as_ref().is_some_and(|m| m.typed) || c.opened_paste().is_some()
    }

    /// The color of how the session works, and first of all of that everything runs. A command of
    /// the user's own has another.
    pub fn mode_look(&self) -> Look {
        if self.chat.shell().is_some() {
            return SHELL;
        }
        match (self.chat.permissions, self.chat.mode) {
            (Permissions::All, _) => WARN,
            (_, AgentMode::Autopilot) => PILOT,
            (_, AgentMode::Plan) => ACCENT,
            (_, AgentMode::Chat) => QUIET,
        }
    }

    /// The line over the message box: the folder and what the session is about, and at the right
    /// what waits or goes on by itself.
    pub fn over(&self, width: usize) -> Line {
        let c = &self.chat;
        let mut right: Vec<(String, Look)> = Vec::new();
        if self.up > 0 {
            right.push(if self.fresh {
                ("↓ new text below, End shows it".to_owned(), ACCENT)
            } else {
                let text = format!("↓ {} below, End goes there", plural(self.up, "line"));
                (text, QUIET)
            });
        }
        if self.waiting > 0 {
            right.push((format!("{}, /inbox", wait_line(self.waiting)), WARN));
        }
        if let Some(g) = &c.goal {
            let text = if g.state == GoalState::Paused {
                "goal paused".to_owned()
            } else {
                format!("goal, turn {}", g.turns + 1)
            };
            right.push((text, PILOT));
        }
        if !c.host.is_empty() {
            right.push((format!("on {}", c.host), TEXT));
        }
        let works = c.work_line();
        if !works.is_empty() && !c.of_agent && c.still_at_work().is_none() {
            right.push((format!("{works} at work, /tasks"), QUIET));
        }
        if !c.schedules.is_empty() {
            right.push((format!("{} scheduled", c.schedules.len()), QUIET));
        }
        let room = width.saturating_sub(MARGIN + 1);
        while right.len() > 1 && wide(&right) > room {
            right.pop();
        }
        let mut left = Vec::new();
        // The machine stands at the right.
        let place = c.place();
        let folder = place.strip_prefix(&c.host).unwrap_or(&place);
        let folder = folder.trim_start_matches(':');
        for text in [folder, self.status.as_deref().unwrap_or(&c.title)] {
            if !text.is_empty() {
                left.push((text.to_owned(), QUIET));
            }
        }
        apart(&left, &right, width)
    }

    /// The line under the message box: how the session works and what runs without asking, which
    /// are always there, then what goes on or which keys help, and at the right the model.
    /// With `elsewhere` what was just done is told in another place.
    pub fn under(&self, width: usize, elsewhere: bool) -> Line {
        let c = &self.chat;
        let (state, urgent) = self.state(elsewhere);
        let mut left = Vec::new();
        let shell = c.shell();
        if !urgent && !c.of_agent {
            left.push(match shell {
                Some(s) => (s.label().to_owned(), SHELL),
                None => turns(mode_part(c.mode), c.next.mode.map(mode_part)),
            });
            let part = |p| match runs_part(p, c.mode) {
                // The color of the mode, whose name isn't there.
                (name, look) if shell.is_some() && look.ink != Ink::Warn => (name, QUIET),
                part => part,
            };
            left.push(turns(part(c.permissions), c.next.permissions.map(part)));
        }
        left.extend(state);
        // What goes on and which key stops it come first: it is news, and the facts are there again.
        let room = width.saturating_sub(MARGIN + 1);
        let helps = self.helps();
        // So does the way out of a mode.
        let first = helps.first().filter(|_| shell.is_some() && !urgent);
        let first = first.map_or(0, |(key, does)| width_of(key) + width_of(does) + 4);
        let right = self.facts(room.saturating_sub(wide(&left) + first + 2));
        let mut l = apart(&left, &right, width);
        // The keys take what is left between the two.
        let free = room.saturating_sub(wide(&left) + wide(&right) + 2);
        let mut keys = Line::default();
        for (key, does) in helps {
            let key = named(key, self.mac);
            if keys.width() + width_of(&key) + width_of(does) + 4 > free {
                break;
            }
            keys.add(" · ", QUIET);
            keys.add(key, QUIET.bold());
            keys.add(format!(" {does}"), QUIET);
        }
        if keys.width() > 0 {
            let at = MARGIN + wide(&left);
            let [mut a, _, c] = l.cut(at, at + keys.width());
            a.spans.extend(keys.spans);
            a.spans.extend(c.spans);
            l = a;
        }
        l
    }

    /// The keys that help right now.
    fn helps(&self) -> &'static [(&'static str, &'static str)] {
        let c = &self.chat;
        let empty = self.editor.is_empty();
        if c.shell().is_some() && !self.covers() {
            &[("Esc", "leaves shell mode"), ("Enter", "runs it as you")]
        } else if c.menu.is_some() {
            &[("Tab", "completes"), ("Esc", "closes")]
        } else if self.covers() || self.vim.normal {
            &[]
        } else if c.of_agent && empty {
            &[("Esc", "goes back")]
        } else if c.of_agent {
            &[("Enter", "tells it that")]
        } else if c.busy && !empty {
            &[
                ("Enter", "next step"),
                ("Ctrl-Q", "after it"),
                ("Alt-M", "now"),
            ]
        } else if self.cursor.is_some() {
            &[("Enter", "opens it"), ("Ctrl-Y", "copies it")]
        } else if c.busy {
            &[]
        } else if empty {
            &[("/", "commands"), ("?", "keys"), ("Shift-Tab", "mode")]
        } else {
            &[("@", "names a file")]
        }
    }

    /// What keeps the server from being asked anything.
    pub(crate) fn away(&self) -> Option<String> {
        let c = &self.chat;
        let Some(why) = &c.cut else {
            return c.gone.then(|| "The server is gone".to_owned());
        };
        let why = why.trim_end_matches('.');
        Some(if c.host.is_empty() {
            why.to_owned()
        } else if why.is_empty() {
            format!("Connecting to {} again", c.host)
        } else {
            format!("Connecting to {} again: {why}", c.host)
        })
    }

    /// What goes on, and whether that has the line to itself.
    fn state(&self, elsewhere: bool) -> (Option<(String, Look)>, bool) {
        let c = &self.chat;
        // There Escape leaves the mode first.
        let shell = c.shell().is_some();
        let spin = || {
            const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            FRAMES[(c.now / 120 % 10) as usize]
        };
        if c.warned() {
            return (Some(("Ctrl-C again leaves".into(), WARN)), true);
        }
        if let Some(text) = self.away() {
            return (Some((text, WARN)), true);
        }
        if let Some(t) = c.flashed().filter(|_| !elsewhere) {
            return (Some((t.into(), ACCENT)), true);
        }
        if !c.questions.is_empty() {
            return (Some(("A question waits".into(), WARN)), false);
        }
        if c.busy || c.compacting {
            let took = c.now.saturating_sub(c.since) / 1000 * 1000;
            let what = if c.compacting {
                "Summarizing"
            } else {
                "Working"
            };
            let time = duration(took).replace(".0s", "s");
            let esc = match c.busy {
                _ if c.of_agent || shell => "",
                _ if !self.hint.is_empty() => ", Ctrl-C stops",
                _ => ", Esc stops",
            };
            let text = format!("{} {what} {time}{esc}", spin());
            return (Some((text, ACCENT)), false);
        }
        if c.runs_own() {
            let stops = match self.hint {
                _ if shell => "",
                "" => ", Esc stops it",
                _ => ", Ctrl-C stops it",
            };
            let text = format!("{} Your command runs{stops}", spin());
            return (Some((text, ACCENT)), false);
        }
        // The turn is over, and they aren't.
        if let Some(works) = c.still_at_work() {
            let list = if c.of_agent { "" } else { ", /tasks" };
            let text = format!("{} {works}{list}", spin());
            return (Some((text, ACCENT)), false);
        }
        if !c.session.is_empty() && !c.ready && !c.ended {
            let text = format!("{} Starting the Copilot runtime", spin());
            return (Some((text, ACCENT)), false);
        }
        (None, false)
    }

    /// What its right says, in at most `room` columns: what was spent, the context and the model.
    fn facts(&self, room: usize) -> Vec<(String, Look)> {
        let c = &self.chat;
        let mut parts: Vec<(String, Look)> = Vec::new();
        if self.vim.normal && c.setting("editor_mode") == "vim" {
            parts.push(("NORMAL".to_owned(), ACCENT.bold()));
        }
        let needed = parts.len();
        parts.extend(c.spend().map(|s| (s, QUIET)));
        let spent = parts.len() - needed;
        let u = c.usage;
        if u.limit > 0 {
            // It is worth knowing when a summary is near.
            let look = if u.near() { WARN } else { QUIET };
            parts.push((u.brief(), look));
        }
        let mut waits = false;
        if !c.model.is_empty() {
            let name = |model: &str, effort: &str| {
                let name = c.short_name(model);
                let gap = if effort.is_empty() { "" } else { " " };
                (format!("{name}{gap}{effort}"), QUIET)
            };
            let next = &c.next;
            waits = next.model.is_some() || next.effort.is_some();
            let then = waits.then(|| {
                // How hard the old one thinks says nothing of another.
                let kept = if next.model.is_some() { "" } else { &c.effort };
                name(
                    next.model.as_deref().unwrap_or(&c.model),
                    next.effort.as_deref().unwrap_or(kept),
                )
            });
            parts.push(turns(name(&c.model, &c.effort), then));
        }
        // Where there is room for it, the second number says what it is.
        if let Some(at) = parts.iter().position(|p| p.0 == u.brief()) {
            let more = u.told().len().saturating_sub(parts[at].0.len());
            if wide(&parts) + more + FOR_KEYS <= room {
                parts[at].0 = u.told();
            }
        }
        if spent > 0 && wide(&parts) > room {
            parts.remove(needed);
        }
        // The context says more than the model, which seldom changes; but one that was picked and
        // isn't there yet has to be told.
        if waits && wide(&parts) > room && parts.len() > needed + 1 {
            parts.remove(needed);
        }
        if wide(&parts) > room && parts.len() > needed + 1 {
            parts.pop();
        }
        // Where there is no room for both, the one that comes is the news.
        if waits
            && wide(&parts) > room
            && let Some((text, _)) = parts.last_mut()
            && let Some(at) = text.find("→ ")
        {
            text.drain(..at);
        }
        if wide(&parts) > room {
            parts.truncate(needed);
        }
        parts
    }
}

/// What waits, each with when it is its turn, and the keys for it.
fn waits(c: &Chat, width: usize, mac: bool) -> (Vec<Line>, Vec<Hit>) {
    const PAD: usize = 7;
    let (mut out, mut hits) = (Vec::new(), Vec::new());
    let all = c.line();
    for (i, w) in all.iter().enumerate() {
        if out.len() + usize::from(i + 1 < all.len()) >= LINE_ROWS {
            let more = all.len() - i;
            out.push(Line::of(format!("  … {more} more, /queue"), FAINT));
            break;
        }
        let when = match w.when {
            _ if c.stays => "held",
            _ if i == 0 => "waits",
            _ => "then",
        };
        let rows: Vec<_> = w.text.lines().filter(|l| !l.trim().is_empty()).collect();
        let shown = MESSAGE_ROWS.min(LINE_ROWS - out.len()).min(rows.len());
        for (n, row) in rows.iter().take(shown).enumerate() {
            let mut l = Line::of(format!("  {:PAD$}", if n == 0 { when } else { "" }), FAINT);
            let left = rows.len() - shown;
            let more = if n + 1 == shown && left > 0 {
                format!(" … {}", plural(left, "more line"))
            } else {
                String::new()
            };
            let room = width.saturating_sub(PAD + 3 + width_of(&more));
            l.add(fit(row, room), QUIET);
            l.add(more, FAINT);
            hits.push(Hit::new(out.len(), 0..width, Target::Waits(w.which)));
            out.push(l);
        }
    }
    if !all.is_empty() {
        let (why, now) = c.waits_for();
        let back = if all.len() > 1 { "the last" } else { "it" };
        let mut keys = vec![why, format!("↑ takes {back} back to edit")];
        if c.ready {
            keys.push(format!("{} {now}", named("Alt-M", mac)));
        }
        // What the keys do has to be readable whole.
        let mut line = String::new();
        for k in keys {
            if !line.is_empty() && width_of(&line) + width_of(&k) + 6 > width {
                out.push(Line::of(format!("  {line}"), FAINT));
                line.clear();
            }
            let dot = if line.is_empty() { "" } else { " · " };
            line.push_str(dot);
            line.push_str(&fit(&k, width.saturating_sub(3)));
        }
        out.push(Line::of(format!("  {line}"), FAINT));
    }
    (out, hits)
}

fn mode_part(m: AgentMode) -> (String, Look) {
    let (name, look) = match m {
        AgentMode::Chat => ("Chat", TEXT),
        AgentMode::Plan => ("Plan", ACCENT),
        AgentMode::Autopilot => ("Autopilot", PILOT),
    };
    (name.to_owned(), look)
}

fn runs_part(p: Permissions, m: AgentMode) -> (String, Look) {
    match p {
        Permissions::All => (p.label().to_uppercase(), WARN.bold()),
        Permissions::Auto => (p.label().to_owned(), WARN),
        p => (p.label().to_owned(), mode_part(m).1),
    }
}

/// What holds now, and what was picked but holds only later.
fn turns(now: (String, Look), next: Option<(String, Look)>) -> (String, Look) {
    match next {
        Some((next, _)) => (format!("{} → {next}, queued", now.0), ACCENT),
        None => now,
    }
}

/// Where the text of the message box begins, and so that of the lines over and under it.
const MARGIN: usize = 2;

/// The columns that parts take with a dot between each two.
fn wide(parts: &[(String, Look)]) -> usize {
    let all = parts.iter().map(|p| width_of(&p.0) + 3);
    all.sum::<usize>().saturating_sub(3)
}

/// A line with parts at its left and at its right. What the left has no room for is cut.
fn apart(left: &[(String, Look)], right: &[(String, Look)], width: usize) -> Line {
    let end = width.saturating_sub(wide(right) + 1);
    let mut room = end.saturating_sub(MARGIN + if right.is_empty() { 0 } else { 2 });
    let mut l = Line::of(" ".repeat(MARGIN), TEXT);
    for (i, (text, look)) in left.iter().enumerate() {
        // One that would only be begun says nothing.
        if i > 0 && room < 7.min(width_of(text) + 3) {
            break;
        }
        if i > 0 {
            // Parts that go together have one color, and so does the dot between them.
            let same = left[i - 1].1.ink == look.ink;
            l.add(" · ", if same { *look } else { QUIET });
            room -= 3;
        }
        let text = fit(text, room);
        room -= width_of(&text);
        l.add(text, *look);
    }
    if right.is_empty() {
        return l;
    }
    l.add(" ".repeat(end.saturating_sub(l.width())), TEXT);
    for (i, (text, look)) in right.iter().enumerate() {
        l.add(if i > 0 { " · " } else { "" }, QUIET);
        l.add(fit(text, width.saturating_sub(l.width())), *look);
    }
    l
}

/// The keys at a glance, in as many columns as there is room for.
fn keys(width: usize, mac: bool) -> Vec<Line> {
    const KEYS: [(&str, &str); 25] = [
        ("/", "commands"),
        ("@", "name a file"),
        ("!", "run a shell command"),
        ("Shift-Tab", "chat, plan, autopilot"),
        ("Ctrl-P", "what runs unasked"),
        ("Alt-P", "pick a model"),
        ("Esc", "stop"),
        ("Esc Esc", "go back to a message"),
        ("Ctrl-C twice", "leave"),
        ("Shift-Enter", "new line, or Ctrl-J"),
        ("Ctrl-Q", "send after this turn"),
        ("Alt-M", "send it now"),
        ("Ctrl-S", "set the message aside"),
        ("Up, Ctrl-R", "take back, or earlier"),
        ("Ctrl-G", "write in your editor"),
        ("Ctrl-V", "paste a picture"),
        ("Ctrl-O", "open or fold all"),
        ("Ctrl-T", "open or fold thoughts"),
        ("Ctrl-F", "look for words"),
        ("Tab", "the block before"),
        ("Ctrl-Y", "copy the last answer"),
        ("Ctrl-B", "to the background"),
        ("PgUp, PgDn", "scroll"),
        ("Ctrl-L", "draw anew"),
        ("Ctrl-Z", "put cheaphand aside"),
    ];
    const WIDE: usize = 36;
    let columns = (width / WIDE).clamp(1, 3);
    let rows = KEYS.len().div_ceil(columns);
    (0..rows)
        .map(|r| {
            let mut l = Line::default();
            for (i, (key, about)) in KEYS.iter().skip(r).step_by(rows).enumerate() {
                let pad = (i * WIDE).saturating_sub(l.width());
                l.add(" ".repeat(pad), TEXT);
                l.add(format!("  {:<12} ", named(key, mac)), ACCENT);
                l.add(*about, QUIET);
            }
            l
        })
        .collect()
}

/// A list that completes what is being typed.
fn completes(m: &Menu, width: usize, room: usize) -> (Vec<Line>, Vec<Hit>) {
    let items = m.shown();
    let rows = TYPED_ROWS.min(room);
    let from = (m.at + 1).saturating_sub(rows);
    let wide = names(&items, width);
    let shown = items.iter().enumerate().skip(from).take(rows);
    let mut lines: Vec<_> = shown
        .map(|(i, item)| row(item, i == m.at, wide, width))
        .collect();
    let n = lines.len();
    mark_more(&mut lines, from > 0, items.len() > from + n, width);
    if items.is_empty() {
        let about = m.about.iter();
        lines.extend(about.map(|a| Line::of(format!("  {}", fit(a, width - 3)), QUIET)));
    }
    let first = rows.saturating_sub(lines.len());
    let mut out = vec![Line::default(); first];
    out.append(&mut lines);
    let hit = |k| Hit::new(first + k, 0..width, Target::Choice(from + k));
    (out, (0..n).map(hit).collect())
}
