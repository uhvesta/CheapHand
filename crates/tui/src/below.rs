//! What stands between the transcript and the message box: a list to pick from or a question, and
//! the messages that wait. And what the last line says.

use cheaphand_protocol::{AgentMode, GoalState, Permissions};
use cheaphand_text::{count, duration, first_line, plural};
use cheaphand_view::{Asked, Menu, Subject, plain_command};

use crate::blocks::draw_diff;
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit, width_of, wrap};
use crate::screen::Screen;
use crate::select::{Hit, Target};
use crate::todo::wait_line;

/// Most lines of a list, of what a question is about, and of the messages that wait.
const LIST_ROWS: usize = 10;
const QUESTION_ROWS: usize = 12;
const QUEUE_ROWS: usize = 3;

const ACCENT: Look = Look::of(Ink::Accent);
const WARN: Look = Look::of(Ink::Warn);

/// `lines` two columns in.
fn within(lines: Vec<Line>) -> impl Iterator<Item = Line> {
    lines.into_iter().map(|l| l.after("  ", TEXT))
}

impl Screen {
    /// At most `room` lines. What can be clicked in them goes into `hits`, by its row in them.
    pub fn below(&mut self, width: usize, room: usize) -> Vec<Line> {
        let mut out = if let Some(m) = &self.chat.menu {
            let (lines, hits) = list(m, self.chat.about_chosen(), width, room);
            self.hits.extend(hits);
            lines
        } else if let Some(p) = self.chat.opened_paste() {
            let (lines, hits) = self.peek.draw(p, width, room);
            self.hits.extend(hits);
            lines
        } else if let Some(q) = self.chat.questions.first() {
            let more = self.chat.questions.len() - 1;
            let who = q.agent.as_ref().and_then(|id| self.chat.task_of(id));
            let who = who.map(|task| first_line(task, 40));
            let (lines, hits) = question(
                q,
                (&self.chat.covers(), &self.chat.host),
                who,
                more,
                self.chat.enter_does().0,
                width,
                room,
            );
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

    /// What the left of the last line says: what goes on.
    pub fn state(&self) -> Line {
        let c = &self.chat;
        let spin = || {
            const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
            FRAMES[(c.now / 120 % 10) as usize]
        };
        if c.warned() {
            return Line::of("Ctrl-C again leaves", WARN);
        }
        if let Some(why) = &c.cut {
            let why = why.trim_end_matches('.');
            let text = if why.is_empty() {
                format!("Connecting to {} again", c.host)
            } else {
                format!("Connecting to {} again: {why}", c.host)
            };
            return Line::of(text, WARN);
        }
        if c.gone {
            return Line::of("The server is gone", WARN);
        }
        if let Some(t) = c.flashed() {
            return Line::of(t, ACCENT);
        }
        if !c.questions.is_empty() {
            return match c.enter_does().1 {
                s if s.is_empty() => Line::of("Waiting for you", WARN),
                s => Line::of(s, WARN),
            };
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
            return Line::of(text, ACCENT);
        }
        if !c.session.is_empty() && !c.ready && !c.ended {
            return Line::of(format!("{} Starting the Copilot runtime", spin()), ACCENT);
        }
        if !c.tasks.is_empty() {
            let text = format!(
                "{} in the background, /tasks",
                plural(c.tasks.len(), "command")
            );
            return Line::of(text, FAINT);
        }
        if let Some(s) = &self.status {
            return Line::of(s.clone(), FAINT);
        }
        let title = if c.title.is_empty() {
            c.place()
        } else {
            c.title.clone()
        };
        Line::of(title, FAINT)
    }

    /// What its right says, in at most `room` columns: how the session works, the model and the
    /// context. What runs without asking is always there.
    pub fn facts(&self, room: usize) -> Line {
        let c = &self.chat;
        let mut parts: Vec<(String, Look)> = Vec::new();
        match c.mode {
            AgentMode::Chat => {}
            m => parts.push((m.name().to_owned(), ACCENT.bold())),
        }
        if let Some(g) = &c.goal {
            let text = if g.state == GoalState::Paused {
                "goal paused".to_owned()
            } else {
                format!("goal, turn {}", g.turns + 1)
            };
            parts.push((text, ACCENT.bold()));
        }
        match c.permissions {
            Permissions::Ask => {}
            Permissions::All => parts.push((c.permissions.label().to_uppercase(), WARN.bold())),
            Permissions::Auto => parts.push((c.permissions.label().to_owned(), WARN)),
            p => parts.push((p.label().to_owned(), ACCENT)),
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

fn list(m: &Menu, about: Option<&str>, width: usize, room: usize) -> (Vec<Line>, Vec<Hit>) {
    let mut out = Vec::new();
    let mut hits = Vec::new();
    if !m.title.is_empty() {
        let mut l = Line::of(fit(&m.title, width.saturating_sub(4)), TEXT.bold());
        match m.sought.as_deref() {
            Some("") => l.add("  type to search", FAINT),
            Some(s) => {
                l.add("  ", FAINT);
                l.add(s, ACCENT);
            }
            None => {}
        }
        out.push(l);
    }
    let mut tail = Vec::new();
    let inner = width.saturating_sub(4).max(1);
    for a in about.into_iter().chain(m.about.iter().map(String::as_str)) {
        let text = plain_command(a).replace('\n', "↵");
        tail.extend(within(wrap(&text, inner, FAINT)));
    }
    let keys = match (m.typed, m.has_levels(), m.both.is_some()) {
        (true, ..) => "  Enter takes it, Tab writes it out, Esc closes the list",
        (_, true, _) => "  Enter picks, Left and Right set the effort, Esc leaves it as it is",
        _ if m.has_sessions() => {
            "  Enter or a click opens it, Ctrl-T marks it as unread or read, Esc leaves it as it is"
        }
        _ => "  Enter or a click picks, Esc leaves it as it is",
    };
    tail.push(Line::of(fit(keys, width), FAINT));
    let both = m.both.map(|on| {
        let mut l = Line::of(
            if on { "  [x] " } else { "  [ ] " },
            if on { ACCENT } else { QUIET },
        );
        l.add(
            format!("Use for all new {}", m.whom),
            if on { TEXT } else { QUIET },
        );
        let about = format!("  {}  Tab", m.others);
        l.add(fit(&about, width.saturating_sub(30)), FAINT);
        l
    });
    let room = room.saturating_sub(usize::from(both.is_some())).max(1);
    let items = m.shown();
    // The choices come before the words on them.
    let rows = LIST_ROWS
        .min(items.len())
        .min(room.saturating_sub(out.len()).max(1));
    tail.truncate(room.saturating_sub(out.len() + rows));
    let from = (m.at + 1).saturating_sub(rows);
    let wide = items.iter().map(|i| width_of(&i.label)).max().unwrap_or(0);
    let hints = items.iter().any(|i| !i.hint.is_empty());
    let most = if hints { 48.min(width / 2) } else { inner };
    let wide = wide.clamp(12, most.max(12));
    for (i, item) in items.iter().enumerate().skip(from).take(rows) {
        hits.push(Hit::new(out.len(), 0..width, Target::Choice(i)));
        let on = i == m.at;
        let mut l = Line::of(if on { "› " } else { "  " }, ACCENT.bold());
        let label = fit(&first_line(&plain_command(&item.label), wide), wide);
        let pad = " ".repeat(wide + 2 - width_of(&label));
        l.add(
            label,
            match (on, item.unread) {
                (true, _) => ACCENT.bold(),
                (_, true) => TEXT.bold(),
                _ => TEXT,
            },
        );
        l.add(pad, TEXT);
        let hint = plain_command(&item.hint).replace('\n', " ");
        let left = width.saturating_sub(wide + 5);
        if on && item.levels.len() > 1 {
            for (n, level) in item.levels.iter().enumerate() {
                let is = n == item.level;
                let shown = if is {
                    format!("[{level}] ")
                } else {
                    format!("{level} ")
                };
                l.add(shown, if is { ACCENT.bold() } else { FAINT });
            }
            let taken = item.levels.iter().map(|e| width_of(e) + 1).sum::<usize>() + 3;
            l.add(fit(&format!(" {hint}"), left.saturating_sub(taken)), FAINT);
        } else {
            l.add(fit(&hint, left), FAINT);
        }
        out.push(l);
    }
    if items.is_empty() {
        out.push(Line::of("  Nothing fits.", QUIET));
    } else if items.len() > rows {
        let last = from + rows;
        let text = format!("  {} to {last} of {}", from + 1, items.len());
        tail.insert(0, Line::of(text, FAINT));
        tail.truncate(room.saturating_sub(out.len()));
    }
    if let Some(b) = both {
        hits.push(Hit::new(out.len(), 0..width, Target::Both));
        out.push(b);
    }
    out.extend(tail);
    (out, hits)
}

fn question(
    q: &Asked,
    (covers, host): (&str, &str),
    who: Option<String>,
    more: usize,
    at: Option<usize>,
    width: usize,
    room: usize,
) -> (Vec<Line>, Vec<Hit>) {
    let inner = width.saturating_sub(3).max(1);
    let (head, body, why) = match &q.subject {
        Subject::Permission {
            tool, detail, why, ..
        } => {
            let head = match tool.as_str() {
                "sign-in" => "Allow this?".to_owned(),
                "edit" => "Change this file?".to_owned(),
                "write" => "Write this file?".to_owned(),
                "read" => "Read this file?".to_owned(),
                _ if host.is_empty() => format!("Run {tool}?"),
                _ => format!("Run {tool} on {host}?"),
            };
            let body = match detail.split_once("\n@@ ") {
                Some((path, change)) if matches!(tool.as_str(), "edit" | "write") => {
                    let mut ls = wrap(&plain_command(path), inner, TEXT.bold());
                    draw_diff(&format!("@@ {change}"), inner, &mut ls);
                    ls
                }
                _ => wrap(&plain_command(detail), inner, TEXT),
            };
            (head, body, why.as_str())
        }
        Subject::Question { text, .. } => {
            let head = "The model asks".to_owned();
            (head, wrap(text, inner, TEXT.bold()), "")
        }
    };
    let mut l = Line::of(head, WARN.bold());
    if more > 0 {
        l.add(format!("  and {more} more after this"), FAINT);
    }
    if let Some(who) = who {
        l.add(format!("  for the sub-agent: {who}"), FAINT);
    }
    let choices = q.choices(covers);
    let mut answers = Vec::new();
    let mut hits = Vec::new();
    for (i, c) in choices.iter().enumerate() {
        let on = Some(i) == at;
        let mark = if on { "› " } else { "  " };
        let mut first = Line::of(mark, WARN.bold());
        first.add(format!("{} ", c.key), WARN.bold());
        let look = if on { TEXT.bold() } else { TEXT };
        // What an answer allows has to be read whole.
        let label = wrap(
            &plain_command(&c.label),
            inner.saturating_sub(4).max(8),
            look,
        );
        let fits = label.len() == 1 && label[0].width() + width_of(&c.about) + 6 < width;
        for (k, part) in label.into_iter().enumerate() {
            let mut row = if k == 0 {
                std::mem::take(&mut first)
            } else {
                Line::of("    ", TEXT)
            };
            row.spans.extend(part.spans);
            if k == 0 && fits && !c.about.is_empty() {
                row.add(format!("  {}", c.about), FAINT);
            }
            hits.push(Hit::new(answers.len(), 0..row.width(), Target::Answer(i)));
            answers.push(row);
        }
    }
    let mut out = vec![l];
    if !why.is_empty() {
        out.extend(within(wrap(why, inner, QUIET)).take(3));
    }
    // Every answer has to be in view, and what is approved as well: when the middle doesn't fit,
    // the end shows too.
    let rows = QUESTION_ROWS
        .min(room.saturating_sub(out.len() + answers.len()))
        .max(3);
    let hidden = if body.len() > rows {
        body.len() + 1 - rows
    } else {
        0
    };
    let head = if hidden > 0 { rows / 2 } else { body.len() };
    for (i, b) in body.into_iter().enumerate() {
        if hidden > 0 && i == head {
            let text = format!("  … {hidden} more lines: Ctrl-O shows them above");
            out.push(Line::of(fit(&text, width), WARN));
        }
        if i < head || i >= head + hidden {
            out.push(b.after("  ", TEXT));
        }
    }
    for h in &mut hits {
        h.row += out.len();
    }
    out.extend(answers);
    (out, hits)
}
