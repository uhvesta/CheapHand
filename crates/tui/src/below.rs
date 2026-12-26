//! What stands over the message box, such as the commands that go with what is typed and the
//! messages that wait. And what the last line says.

use cheaphand_protocol::{AgentMode, GoalState, Permissions};
use cheaphand_text::{count, duration, first_line, plural};
use cheaphand_view::{Menu, plain_command};

use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit, width_of};
use crate::panel::{mark_more, names, row};
use crate::screen::Screen;
use crate::select::{Hit, Target};
use crate::todo::wait_line;

/// The lines of a list that completes what is typed, however many it has, so that nothing moves
/// with each letter; and most of the messages that wait.
const TYPED_ROWS: usize = 8;
const QUEUE_ROWS: usize = 3;

pub(crate) const ACCENT: Look = Look::of(Ink::Accent);
pub(crate) const WARN: Look = Look::of(Ink::Warn);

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
            keys(width)
        } else {
            let queue = &self.chat.queue;
            let mut out = Vec::new();
            for q in queue.iter().take(QUEUE_ROWS) {
                let text = first_line(&plain_command(&q.text), width);
                let mut l = Line::of("  next: ", FAINT);
                l.add(fit(&text, width.saturating_sub(9)), QUIET);
                out.push(l);
            }
            if queue.len() > QUEUE_ROWS {
                let more = queue.len() - QUEUE_ROWS;
                out.push(Line::of(format!("  … {more} more"), FAINT));
            }
            out
        };
        out.truncate(room);
        self.hits.retain(|h| h.row < room);
        out
    }

    /// What the left of the last line says: how the session works and what runs without asking,
    /// which are always there, and what goes on.
    pub fn left(&self) -> Line {
        let c = &self.chat;
        let (state, urgent) = self.state();
        if urgent {
            return state;
        }
        let mode = match c.mode {
            AgentMode::Chat => ("Chat", QUIET),
            AgentMode::Plan => ("Plan", ACCENT.bold()),
            AgentMode::Autopilot => ("Autopilot", ACCENT.bold()),
        };
        let runs = match c.permissions {
            Permissions::Ask => (c.permissions.label().to_owned(), QUIET),
            Permissions::All => (c.permissions.label().to_uppercase(), WARN.bold()),
            Permissions::Auto => (c.permissions.label().to_owned(), WARN),
            p => (p.label().to_owned(), ACCENT),
        };
        let mut l = Line::of(mode.0, mode.1);
        l.add(" · ", FAINT);
        l.add(runs.0, runs.1);
        if state.width() > 0 {
            l.add(" · ", FAINT);
            l.spans.extend(state.spans);
        }
        l
    }

    /// What goes on, and whether that has the line to itself.
    fn state(&self) -> (Line, bool) {
        let c = &self.chat;
        let spin = || {
            const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            FRAMES[(c.now / 120 % 10) as usize]
        };
        if c.warned() {
            return (Line::of("Ctrl-C again leaves", WARN), true);
        }
        if let Some(why) = &c.cut {
            let why = why.trim_end_matches('.');
            let text = if why.is_empty() {
                format!("Connecting to {} again", c.host)
            } else {
                format!("Connecting to {} again: {why}", c.host)
            };
            return (Line::of(text, WARN), true);
        }
        if c.gone {
            return (Line::of("The server is gone", WARN), true);
        }
        if let Some(t) = c.flashed() {
            return (Line::of(t, ACCENT), true);
        }
        if !c.questions.is_empty() {
            return (Line::of("A question waits", WARN), false);
        }
        if c.busy || c.compacting {
            let took = c.now.saturating_sub(c.since) / 1000 * 1000;
            let what = if c.compacting {
                "Summarizing"
            } else {
                "Working"
            };
            let agents = match c.agents_at_work() {
                0 => String::new(),
                n => format!(", {}", plural(n, "agent")),
            };
            let time = duration(took).replace(".0s", "s");
            // One that was asked for goes on by itself.
            let esc = match c.busy {
                true if !self.hint.is_empty() => ", Ctrl-C stops",
                true => ", Esc stops",
                false => "",
            };
            let text = format!("{} {what} {time}{agents}{esc}", spin());
            return (Line::of(text, ACCENT), false);
        }
        if c.runs_own() {
            let text = format!("{} Your command runs, Esc stops it", spin());
            return (Line::of(text, ACCENT), false);
        }
        if !c.session.is_empty() && !c.ready && !c.ended {
            return (
                Line::of(format!("{} Starting the Copilot runtime", spin()), ACCENT),
                false,
            );
        }
        if !c.tasks.is_empty() {
            let text = format!(
                "{} in the background, /tasks",
                plural(c.tasks.len(), "command")
            );
            return (Line::of(text, FAINT), false);
        }
        if let Some(s) = &self.status {
            return (Line::of(s.clone(), FAINT), false);
        }
        let title = if c.title.is_empty() {
            c.place()
        } else {
            c.title.clone()
        };
        (Line::of(title, FAINT), false)
    }

    /// What its right says, in at most `room` columns: the goal, the model and the context.
    pub fn facts(&self, room: usize) -> Line {
        let c = &self.chat;
        let mut parts: Vec<(String, Look)> = Vec::new();
        if let Some(g) = &c.goal {
            let text = if g.state == GoalState::Paused {
                "goal paused".to_owned()
            } else {
                format!("goal, turn {}", g.turns + 1)
            };
            parts.push((text, ACCENT.bold()));
        }
        if self.vim.normal && c.setting("editor_mode") == "vim" {
            parts.push(("NORMAL".to_owned(), ACCENT.bold()));
        }
        if !c.host.is_empty() {
            parts.push((format!("on {}", c.host), ACCENT));
        }
        if self.waiting > 0 {
            parts.insert(0, (format!("{}, /inbox", wait_line(self.waiting)), WARN));
        }
        let needed = parts.len();
        if !c.schedules.is_empty() {
            parts.push((format!("{} scheduled", c.schedules.len()), FAINT));
        }
        parts.extend(c.spend().map(|s| (s, FAINT)));
        if !c.model.is_empty() {
            let effort = if c.effort.is_empty() {
                String::new()
            } else {
                format!(" {}", c.effort)
            };
            parts.push((format!("{}{effort}", c.short_name(&c.model)), FAINT));
        }
        let u = c.usage;
        if u.limit > 0 {
            let full = if u.compact_at > 0 {
                u.compact_at
            } else {
                u.limit
            };
            // It is worth knowing when a summary is near.
            let look = if u.context * 10 >= full * 9 {
                WARN
            } else {
                FAINT
            };
            parts.push((format!("{}/{}", count(u.context), count(full)), look));
        }
        let wide = |p: &[(String, Look)]| p.iter().map(|p| width_of(&p.0) + 3).sum::<usize>();
        while parts.len() > needed && wide(&parts) > room + 3 {
            // The context says more than the model, which seldom changes.
            parts.remove(needed);
        }
        let mut l = Line::default();
        for (i, (text, look)) in parts.into_iter().enumerate() {
            if i > 0 {
                l.add(" · ", FAINT);
            }
            l.add(text, look);
        }
        l
    }
}

/// The keys at a glance, in as many columns as there is room for.
fn keys(width: usize) -> Vec<Line> {
    const KEYS: [(&str, &str); 24] = [
        ("/", "commands"),
        ("@", "name a file"),
        ("!", "run a command"),
        ("Shift-Tab", "chat, plan, autopilot"),
        ("Ctrl-P", "what runs unasked"),
        ("Alt-P", "pick a model"),
        ("Esc", "stop"),
        ("Esc Esc", "go back to a message"),
        ("Ctrl-C twice", "leave"),
        ("Shift-Enter", "new line, or Ctrl-J"),
        ("Ctrl-Q", "send after this turn"),
        ("Ctrl-S", "set the message aside"),
        ("Up, Ctrl-R", "earlier messages"),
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
                l.add(format!("  {key:<12} "), ACCENT);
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
