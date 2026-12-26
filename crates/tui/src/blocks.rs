//! What each entry of the conversation looks like.

use cheaphand_protocol::{ContextPart, FileChange, VERSION};
use cheaphand_text::{
    Passage, count, duration, first_line, has_pastes, lines_of, passages, plural, without_paths,
};
use cheaphand_view::{
    Body, Brief, Call, CallState, DiffPainter, Entry, Painter, Shown, Step, Table, Token, clean,
    guess, in_use, lang_of, plain_command, steps_of, tail_lines,
};

use compact_str::format_compact;

use crate::line::{
    FAINT, Ground, Ink, Line, Look, PILL, QUIET, RULE, Span, TEXT, code_spans, fit, flow, marked,
    width_of, wrap, wrap_code,
};
use crate::markdown::{finished, markdown};

/// How much of a tool call shows until the user asks for all of it.
const FEW_ARGS: usize = 6;
const FEW_OUTPUT: usize = 5;
const FEW_STEPS: usize = 4;
/// Sessions that show of those that were laid out.
const FEW_PIECES: usize = 12;
/// Lines of a change that show at first.
const FEW_CHANGES: usize = 12;
/// How much of the output those few lines are looked for in.
const FEW_BYTES: usize = 16 << 10;
/// Lines of output, and of a diff, worth laying out at all. The rest is in the session.
const MOST_OUTPUT: usize = 2000;
const MOST_DIFF: usize = 3000;

const ACCENT: Look = Look::of(Ink::Accent);
const DANGER: Look = Look::of(Ink::Danger);
const OK: Look = Look::of(Ink::Ok);

/// The lines of an entry, kept until it changes.
#[derive(Debug, Default)]
pub(crate) struct Drawn {
    pub lines: Vec<Line>,
    pub key: u64,
    rev: u64,
    width: usize,
    shown: Shown,
    /// How many entries share its line.
    share: usize,
    live: bool,
    /// It stands for what was said before a summary, until that comes in its place.
    pub aside: bool,
    /// What its turn took, under it.
    cost: Option<String>,
    /// Empty lines between it and what comes next.
    pub gap: usize,
    /// Of an answer that is being written: the text before `done_at` made the first `done` lines,
    /// which what follows won't change.
    done_at: usize,
    done: usize,
    /// It is in a piece of code there, of which each line is finished once it has its end.
    code: Option<Painter>,
}

impl Drawn {
    /// Lays `e` out for `width` columns, if anything changed since the last time.
    pub fn update(
        &mut self,
        e: &Entry,
        width: usize,
        shown: Shown,
        place: &str,
        cost: Option<String>,
    ) {
        let same = self.key == e.key
            && self.width == width
            && self.shown == shown
            && self.share == 1
            && self.cost == cost;
        if same && self.rev == e.rev && self.live == e.live && !self.lines.is_empty() {
            return;
        }
        if let (true, Body::Answer(text)) = (e.live, &e.body) {
            if !same || !self.live {
                (self.done_at, self.done, self.code) = (0, 0, None);
                self.lines.clear();
            }
            self.grow(text, width);
        } else {
            self.lines = draw(e, width, shown, place);
            if let (Some(c), Body::Compacted(_)) = (&cost, &e.body) {
                // It is the summary that took this, and not a turn.
                let first = &mut self.lines[0];
                first.add(format!(" · {c}"), QUIET);
                *first = first.cut(0, width)[1].clone();
            } else if let Some(c) = &cost {
                self.lines
                    .extend(marked("  ", TEXT, wrap(c, inner(width), FAINT)));
            }
        }
        if !e.live {
            // It stays as long as the conversation does.
            self.lines.shrink_to_fit();
        }
        self.cost = cost;
        self.aside = matches!(e.body, Body::Pill(_));
        (self.key, self.rev, self.width) = (e.key, e.rev, width);
        (self.shown, self.live, self.share) = (shown, e.live, 1);
    }

    /// The line that this entry shares with those after it, `share` with itself. `what` gives what
    /// is on it.
    pub fn share(&mut self, e: &Entry, width: usize, share: usize, what: impl FnOnce() -> Brief) {
        // Entries that have ended don't change any more, so how many there are is enough.
        if (self.key, self.width, self.share) != (e.key, width, share) {
            self.lines = marked(
                "* ",
                OK.bold(),
                vec![brief(&what(), CallState::Done, inner(width))],
            );
        }
        (self.key, self.width, self.share) = (e.key, width, share);
    }

    /// Shows nothing: the entry is on another's line.
    pub fn hide(&mut self) {
        *self = Self::default();
    }

    /// Lays out what is new of an answer that is being written. The blocks that are finished stay
    /// as they are, so a piece of a long answer costs no more than one of a short one.
    fn grow(&mut self, text: &str, width: usize) {
        self.lines.truncate(self.done);
        if self.code.is_some() {
            self.grow_code(text, width);
            if self.code.is_some() {
                return;
            }
        }
        let rest = &text[self.done_at..];
        let cut = finished(rest);
        if cut > 0 {
            self.put_block(&rest[..cut], width);
            self.done_at += cut;
            self.done = self.lines.len();
        }
        let rest = &rest[cut..];
        let begun = rest.trim_start_matches('\n').strip_prefix("```");
        if let Some((lang, _)) = begun.and_then(|r| r.split_once('\n')) {
            let painter = Painter::new(lang.trim());
            // One that says no language may be told by its text, and a diff is another thing.
            if painter.knows() {
                if !self.lines.is_empty() {
                    self.lines.push(Line::default().after("  ", TEXT));
                }
                let ahead = rest.len() - rest.trim_start_matches('\n').len();
                self.done_at += ahead + 3 + lang.len() + 1;
                self.done = self.lines.len();
                self.code = Some(painter);
                self.grow_code(text, width);
                if self.code.is_none() {
                    self.put_block(&text[self.done_at..], width);
                }
                return;
            }
        }
        self.put_block(rest, width);
    }

    /// The same within a piece of code, up to its end.
    fn grow_code(&mut self, text: &str, width: usize) {
        let Some(painter) = &mut self.code else {
            return;
        };
        let room = inner(width) - 2;
        let put = |lines: &mut Vec<Line>, l: &str, p: &mut Painter| {
            let l = clean(l);
            let all = flow(&code_spans(p.paint(&l), Ink::Code), room);
            lines.extend(marked(
                "  ",
                TEXT,
                all.into_iter().map(|l| l.after("  ", TEXT)).collect(),
            ));
        };
        // Empty lines at the end of the code don't show, so they wait for what comes after them.
        let mut waits = 0;
        let mut at = self.done_at;
        loop {
            let rest = &text[at..];
            let Some((l, _)) = rest.split_once('\n') else {
                if rest.trim_end() != "```" && !rest.trim().is_empty() {
                    let mut p = painter.clone();
                    for l in text[self.done_at..].split('\n') {
                        put(&mut self.lines, l, &mut p);
                    }
                }
                return;
            };
            at += l.len() + 1;
            if l.trim() == "```" {
                (self.done_at, self.done, self.code) = (at, self.lines.len(), None);
                return;
            }
            if l.trim().is_empty() {
                waits += 1;
                continue;
            }
            for _ in 0..std::mem::take(&mut waits) {
                put(&mut self.lines, "", painter);
            }
            put(&mut self.lines, l, painter);
            (self.done_at, self.done) = (at, self.lines.len());
        }
    }

    fn put_block(&mut self, text: &str, width: usize) {
        let ls = marked("  ", TEXT, markdown(text, inner(width)));
        if ls.is_empty() {
            return;
        }
        if !self.lines.is_empty() {
            self.lines.push(Line::default().after("  ", TEXT));
        }
        self.lines.extend(ls);
    }
}

fn inner(width: usize) -> usize {
    width.saturating_sub(2).max(2)
}

fn draw(e: &Entry, width: usize, shown: Shown, place: &str) -> Vec<Line> {
    let w = inner(width);
    let whole = shown == Shown::All;
    match &e.body {
        Body::Hello => greeting(place, width),
        Body::User(t) => {
            let mut ls = marked("› ", ACCENT.bold(), said(t, w, TEXT, whole));
            let room = width.saturating_sub(width_of(&e.sent) + 1);
            if let Some(l) = ls.first_mut().filter(|l| l.width() + 2 <= room)
                && !e.sent.is_empty()
            {
                l.add(" ".repeat(room - l.width()), TEXT);
                l.add(e.sent.as_str(), QUIET);
            }
            if e.waits {
                ls.push(Line::of("  read at the next step", FAINT));
            }
            for l in &mut ls {
                l.ground = Ground::Said;
            }
            ls
        }
        Body::Answer(t) => marked("  ", TEXT, markdown(t, w)),
        Body::Thinking(t) => thinking(t, w, e.live, whole),
        Body::Call(c) => call(c, w, shown),
        Body::Note(t) => marked("· ", QUIET, wrap(t, w, QUIET)),
        Body::Error(t) => marked("! ", Look::of(Ink::Warn).bold(), wrap(t, w, TEXT)),
        Body::Changed { files, diff, .. } => {
            marked("± ", ACCENT.bold(), changed(files, diff, w, shown))
        }
        Body::Summary { head, text } => {
            let mut ls = wrap(head, w, QUIET);
            if whole {
                ls.extend(markdown(text, w));
            } else {
                let open = " Open this to read it.";
                ls = wrap(&format!("{head}{open}"), w, QUIET);
            }
            marked("· ", QUIET, ls)
        }
        Body::Pill(p) => {
            let more = if p.asked {
                "reading it…"
            } else {
                "scroll up to read"
            };
            let held = cheaphand_text::count(p.before);
            let head = format!("{} · {held} tokens · {more}", p.head());
            let ls = wrap(&head, w, ACCENT);
            marked("▸ ", ACCENT.bold(), ls)
        }
        Body::Compacted(s) => {
            let (head, new, [begins, command, ends]) = s.lines();
            let w = w.saturating_sub(2);
            let look = |text: String, look| Span {
                text: text.into(),
                look,
            };
            let mut last = Line::of(&begins, QUIET);
            last.spans.push(look(command, ACCENT));
            last.spans.push(look(ends, QUIET));
            let mut ls = vec![Line::of(head, QUIET)];
            ls.extend(marked("│ ", FAINT, vec![Line::of(fit(new, w), QUIET)]));
            ls.extend(marked("└ ", FAINT, vec![last.cut(0, w)[1].clone()]));
            if whole {
                ls.push(Line::default());
                ls.extend(markdown(&s.text, w + 2));
            }
            marked("● ", ACCENT, ls)
        }
        Body::Aside { question, answer } => {
            let mut ls = said(question, w, ACCENT, false);
            if answer.is_empty() {
                ls.push(Line::of("…", FAINT));
            } else {
                ls.extend(markdown(answer, w));
            }
            marked("? ", ACCENT.bold(), ls)
        }
        Body::Context {
            parts,
            loaded,
            limit,
            compact_at,
            profile,
        } => {
            let mut ls = context(parts, *limit, *compact_at, w);
            if !profile.is_empty() {
                let text = format!("Its prompt and tools are those of the profile \"{profile}\".");
                ls.extend(wrap(&text, w, FAINT));
            }
            ls.extend(pieces(loaded, w));
            marked("· ", QUIET, ls)
        }
        Body::Usage(t) => marked("· ", QUIET, usage(t, w)),
    }
}

/// A message, with a pill for each long text that was pasted into it, or with `whole` that text.
fn said(message: &str, w: usize, look: Look, whole: bool) -> Vec<Line> {
    if !has_pastes(message) {
        return wrap(&without_paths(message), w, look);
    }
    let mut out = Vec::new();
    // The line that is being put together.
    let mut line: Vec<Span> = Vec::new();
    for p in passages(message) {
        match p {
            Passage::Typed(t) => {
                for (i, part) in clean(&without_paths(t)).split('\n').enumerate() {
                    if i > 0 {
                        out.extend(flow(&std::mem::take(&mut line), w));
                    }
                    let text = part.into();
                    line.push(Span { text, look });
                }
            }
            Passage::Pasted(p) => {
                // It isn't broken where there is a line for it.
                let text = format!("[{}]", p.label()).replace(' ', "\u{a0}");
                line.push(Span {
                    text: text.into(),
                    look: PILL,
                });
                if whole {
                    out.extend(flow(&std::mem::take(&mut line), w));
                    let text = p.text.trim_end_matches('\n');
                    let some = first_lines(text, MOST_OUTPUT);
                    let some = &some[..some.floor_char_boundary(MOST_OUTPUT * 100)];
                    out.extend(wrap_code(some, guess(some), w, TEXT));
                    if some.len() < text.len() {
                        let more = lines_of(&text[some.len()..]);
                        out.push(Line::of(format!("… {} more", plural(more, "line")), FAINT));
                    }
                }
            }
        }
    }
    if line.iter().any(|s| !s.text.is_empty()) {
        out.extend(flow(&line, w));
    }
    out
}

/// The first `n` lines of `text`.
fn first_lines(text: &str, n: usize) -> &str {
    let end = text.match_indices('\n').nth(n - 1);
    end.map_or(text, |(at, _)| &text[..at])
}

/// What a new session begins with, in the folder `place`: in a box, with two columns where there is
/// room for them.
fn greeting(place: &str, width: usize) -> Vec<Line> {
    const KEYS: [(&str, &str); 5] = [
        ("/", "commands, and /help for all of it"),
        ("@", "name a file"),
        ("!", "run a command yourself"),
        ("Shift-Tab", "chat, plan or autopilot"),
        ("Ctrl-P", "what runs without asking"),
    ];
    let boxed = width >= 44;
    // What the box takes at both sides.
    let inner = if boxed { width - 6 } else { width };
    let head = [
        Line::of(format!("cheaphand {VERSION}"), TEXT.bold()),
        Line::of(fit(place, inner), QUIET),
    ];
    let key = |(name, about): (&str, &str), room: usize| {
        let mut l = Line::of(format!("{name:<11}"), TEXT);
        l.add(fit(about, room.saturating_sub(11)), QUIET);
        l
    };
    let left = head.iter().map(Line::width).max().unwrap_or(0);
    let mut out: Vec<Line> = if boxed && inner >= left + 5 + 11 + 33 {
        let head = [Line::default()].into_iter().chain(head);
        let mut head = head.chain(std::iter::repeat(Line::default()));
        KEYS.iter()
            .map(|k| {
                let mut l = head.next().unwrap_or_default();
                l.add(" ".repeat(left + 2 - l.width()), TEXT);
                l.add("│  ", RULE);
                l.spans.extend(key(*k, inner - l.width()).spans);
                l
            })
            .collect()
    } else {
        let keys = KEYS.iter().map(|k| key(*k, inner));
        head.into_iter()
            .chain([Line::default()])
            .chain(keys)
            .collect()
    };
    if boxed {
        for l in &mut out {
            let pad = " ".repeat(inner - l.width());
            *l = std::mem::take(l).after("│  ", RULE);
            l.add(pad, TEXT);
            l.add("  │", RULE);
        }
        let rule = "─".repeat(width - 2);
        out.insert(0, Line::of(format!("╭{rule}╮"), RULE));
        out.push(Line::of(format!("╰{rule}╯"), RULE));
    }
    out
}

fn thinking(text: &str, w: usize, live: bool, whole: bool) -> Vec<Line> {
    let look = FAINT.italic();
    let t = clean(text.trim());
    if whole {
        return marked("~ ", look, wrap(&t, w, look));
    }
    // The latest line while it thinks, and how it began afterwards.
    let shown = if live {
        t.rsplit('\n').next().unwrap_or_default().to_owned()
    } else {
        first_line(&t, 400)
    };
    let mut ls = wrap(&shown.replace("**", ""), w, look);
    if ls.len() > 1 {
        let head = fit(&ls[0].text(), w.saturating_sub(2));
        let head = head.trim_end_matches([' ', '…']);
        ls = vec![Line::of(format!("{head} …"), look)];
    }
    marked("~ ", look, ls)
}

fn ink_of(s: CallState) -> Ink {
    match s {
        CallState::Asking => Ink::Warn,
        CallState::Running => Ink::Accent,
        CallState::Done => Ink::Ok,
        CallState::Failed | CallState::Denied => Ink::Danger,
    }
}

fn mark_of(c: &Call) -> &'static str {
    match c.tool.as_str() {
        "!" => "! ",
        "bash" => "$ ",
        "edit" | "write" => "± ",
        _ => "* ",
    }
}

/// A call on one line.
fn brief(b: &Brief, state: CallState, w: usize) -> Line {
    let change = b.change.map(|(add, del)| {
        let some = |n: usize, text: String| if n > 0 { text } else { String::new() };
        (
            some(add, format!("  +{add}")),
            some(del, format!("{}−{del}", if add > 0 { " " } else { "  " })),
        )
    });
    let used = change
        .as_ref()
        .map_or(0, |(a, d)| width_of(a) + width_of(d));
    let room = w.saturating_sub(used);
    let verb = if b.verb.is_empty() {
        String::new()
    } else {
        format!("{} ", b.verb)
    };
    let what = format!("{verb}{}", b.what);
    // Both get what they need where there is room, and the note never more than the half.
    let note = if b.note.is_empty() {
        String::new()
    } else {
        let left = room.saturating_sub(width_of(&what) + 2).max(room / 2);
        format!("  {}", fit(&b.note, left.saturating_sub(2)))
    };
    let shown = fit(&what, room.saturating_sub(width_of(&note)));
    let mut l = if verb.is_empty() || !shown.starts_with(&verb) {
        Line::of(shown, TEXT)
    } else {
        let mut l = Line::of(verb.clone(), QUIET);
        l.add(shown[verb.len()..].to_owned(), TEXT);
        l
    };
    if let Some((add, del)) = change {
        l.add(add, OK);
        l.add(del, DANGER);
    }
    l.add(
        note,
        match state {
            CallState::Failed | CallState::Denied => DANGER,
            CallState::Asking => Look::of(Ink::Warn),
            _ => FAINT,
        },
    );
    l
}

/// A question to the user, and under it what came of it.
fn asked(c: &Call, w: usize, whole: bool) -> Vec<Line> {
    let running = c.state == CallState::Running;
    let took = if running || c.ms < 1000 {
        String::new()
    } else {
        duration(c.ms).replace(".0s", "s")
    };
    let verb = c.brief().verb;
    let head = vec![
        Span {
            text: format_compact!("{verb} "),
            look: TEXT.bold(),
        },
        Span {
            text: plain_command(&c.args).into(),
            look: QUIET,
        },
    ];
    let room = w.saturating_sub(width_of(&took) + 3).max(8);
    let mut ls = flow(&head, room);
    if !whole && ls.len() > 1 {
        let l = fit(
            &first_line(&c.args, w),
            room.saturating_sub(width_of(&verb) + 1),
        );
        ls = vec![Line::of(format!("{verb} "), TEXT.bold())];
        ls[0].add(l, QUIET);
    }
    if !took.is_empty() {
        let pad = w.saturating_sub(ls[0].width() + width_of(&took) + 1);
        ls[0].add(" ".repeat(pad), TEXT);
        ls[0].add(took, FAINT);
    }
    let (said, _) = c.result();
    let said = clean(said.trim()).into_owned();
    let mut under: Vec<_> = said
        .lines()
        .flat_map(|l| wrap(l, w.saturating_sub(2).max(1), QUIET))
        .collect();
    if !whole && under.len() > FEW_ARGS + 1 {
        let more = under.len() - FEW_ARGS;
        under.truncate(FEW_ARGS);
        under.push(Line::of(format!("… {}", plural(more, "more line")), FAINT));
    }
    let n = under.len();
    for (i, l) in under.into_iter().enumerate() {
        ls.push(l.after(if i + 1 < n { "│ " } else { "└ " }, FAINT));
    }
    let (mark, look) = match c.state {
        CallState::Running => ("○ ", QUIET),
        s => ("● ", Look::of(ink_of(s))),
    };
    marked(mark, look, ls)
}

fn call(c: &Call, w: usize, shown: Shown) -> Vec<Line> {
    if c.tool == "ask" {
        return asked(c, w, shown == Shown::All);
    }
    let look = Look::of(ink_of(c.state)).bold();
    let whole = shown == Shown::All;
    if shown == Shown::Line {
        let b = c.brief();
        let mark = match b.verb.as_ref() {
            _ if c.is_agent() => mark_of(c),
            "" => mark_of(c),
            "Read" | "Reading" => "* ",
            _ => "± ",
        };
        let mut ls = vec![brief(&b, c.state, w)];
        ls.extend(laid(c, w));
        return marked(mark, look, ls);
    }
    let shell = if c.is_shell() { "sh" } else { "" };
    let mut top = Vec::new();
    if c.is_agent() {
        let b = c.brief();
        let mut l = Line::of(format!("{} ", b.verb), QUIET);
        l.add(fit(&b.what, w.saturating_sub(l.width())), TEXT);
        top.push(l);
        let facts = c.sub.facts(&c.sub.model, true);
        if !facts.is_empty() {
            top.push(Line::of(fit(&facts, w), FAINT));
        }
    }
    let mut ls = wrap_code(&plain_command(&c.head()), shell, w, TEXT);
    if !whole && ls.len() > FEW_ARGS + 1 {
        let more = ls.len() - FEW_ARGS;
        ls.truncate(FEW_ARGS);
        ls.push(Line::of(format!("… {}", plural(more, "more line")), FAINT));
    }
    if c.is_agent() {
        // Unless it was all said in the line on it.
        if c.brief().what != c.args.trim() {
            top.append(&mut ls);
        }
        ls = top;
        steps(c, w, whole, &mut ls);
    }
    let (body, status) = c.result();
    let lang = c.lang();
    if c.is_diff() || c.shows_diff() {
        let mut all = Vec::new();
        draw_diff(body, &lang, w, &mut all);
        let more = all.len().saturating_sub(FEW_CHANGES);
        if !whole && more > 1 {
            all.truncate(FEW_CHANGES);
            all.push(Line::of(format!("… {}", plural(more, "more line")), FAINT));
        }
        ls.extend(all);
    } else if c.tool == "read" && c.state == CallState::Done && !whole {
        // A file is there to look at; how much was read is enough here.
        ls.push(Line::of(plural(body.lines().count(), "line"), FAINT));
    } else if !body.trim().is_empty() {
        output(body, &lang, w, whole, &mut ls);
    }
    if !status.is_empty() {
        let look = if c.state == CallState::Done {
            FAINT
        } else {
            DANGER
        };
        ls.push(Line::of(fit(&status, w), look));
    }
    marked(mark_of(c), look, ls)
}

/// The sessions that an agent laid out, with what each is for.
fn laid(c: &Call, w: usize) -> Vec<Line> {
    let all = c.laid().unwrap_or_default();
    let few = if all.len() > FEW_PIECES + 1 {
        FEW_PIECES
    } else {
        all.len()
    };
    let from = |deep: usize| (deep * 2).min(w / 3);
    let wide = all[..few].iter().map(|p| from(p.deep) + width_of(&p.title));
    let wide = wide.max().unwrap_or(0).min(w * 2 / 5);
    let mut out = Vec::new();
    for p in &all[..few] {
        let mut l = Line::of(" ".repeat(from(p.deep)), TEXT);
        l.add("· ", QUIET);
        l.add(fit(&p.title, (wide + 2).saturating_sub(l.width())), TEXT);
        l.add(" ".repeat((wide + 4).saturating_sub(l.width())), TEXT);
        l.add(fit(&p.says, w.saturating_sub(l.width())), QUIET);
        out.push(l);
    }
    if all.len() > few {
        let more = all.len() - few;
        out.push(Line::of(format!("… {more} more"), FAINT));
    }
    out
}

/// The output, or its end, which is what matters while a command runs and mostly afterwards.
fn output(body: &str, lang: &str, w: usize, whole: bool, ls: &mut Vec<Line>) {
    let from = if whole {
        0
    } else {
        body.ceil_char_boundary(body.len().saturating_sub(FEW_BYTES))
    };
    let (head, rest) = body.split_at(from);
    let rows = clean(rest.trim_end());
    let (tail, mut hidden) = tail_lines(&rows, MOST_OUTPUT);
    hidden += head.matches('\n').count();
    // What the tool says of the part that it read isn't the file's.
    let (tail, part) = match tail.rsplit_once('\n') {
        Some((code, l)) if !lang.is_empty() && l.starts_with("[lines ") => (code, Some(l)),
        _ => (tail, None),
    };
    let mut out = wrap_code(tail, lang, w, QUIET);
    out.extend(part.iter().flat_map(|l| wrap(l, w, FAINT)));
    if !whole && out.len() > FEW_OUTPUT + usize::from(hidden == 0) {
        hidden += out.len() - FEW_OUTPUT;
        out.drain(..out.len() - FEW_OUTPUT);
    }
    if hidden > 0 {
        ls.push(Line::of(
            format!("… {} above", cheaphand_view::lines_of(hidden, body)),
            FAINT,
        ));
    }
    ls.extend(out);
}

/// The sub-agent's commands, the last ones unless all are asked for, each on one line.
fn steps(c: &Call, w: usize, whole: bool, ls: &mut Vec<Line>) {
    let steps = Step::flat(&c.steps);
    let from = if whole {
        0
    } else {
        steps.len().saturating_sub(FEW_STEPS)
    };
    if from > 0 {
        let text = format!("… {} before", steps_of(steps[..from].iter().map(|s| s.1)));
        ls.push(Line::of(text, FAINT));
    }
    for (depth, s) in &steps[from..] {
        // What a sub-agent's own did stands further in.
        let pad = " ".repeat(2 + 2 * depth);
        let room = w.saturating_sub(pad.len() + 4).max(1);
        let look = Look::of(ink_of(s.state)).bold();
        let mark = match s.tool.as_str() {
            "bash" => "$",
            _ => "*",
        };
        let mut l = Line::of(format!("{pad}{mark} "), look);
        let text = plain_command(&s.line()).into_owned();
        l.add(fit(&first_line(&text, room), room), QUIET);
        ls.push(l);
        if whole && !s.output.trim().is_empty() {
            let rows = clean(s.output.trim_end());
            for o in tail_lines(&rows, MOST_OUTPUT).0.split('\n') {
                ls.push(Line::of(format!("{pad}  {}", fit(o, room)), FAINT));
            }
        }
    }
}

/// A turn's files, and with them their diff once it is there.
fn changed(files: &[FileChange], diff: &str, w: usize, shown: Shown) -> Vec<Line> {
    let whole = shown == Shown::All;
    let mut head = Line::of(format!("{} changed ", plural(files.len(), "file")), QUIET);
    let (add, del) = files
        .iter()
        .fold((0, 0), |(a, d), f| (a + f.add, d + f.del));
    head.add(format!("+{add}"), OK);
    head.add(format!(" −{del}"), DANGER);
    if shown == Shown::Line {
        let names: Vec<_> = files
            .iter()
            .take(50)
            .map(|f| {
                let path = plain_command(&f.path).replace('\n', "↵");
                match f.kind.as_str() {
                    "added" => format!("{path} (new)"),
                    "deleted" => format!("{path} (deleted)"),
                    _ => path,
                }
            })
            .collect();
        let room = w.saturating_sub(width_of(&head.text()) + 2);
        head.add(format!("  {}", fit(&names.join(", "), room)), FAINT);
        return vec![head];
    }
    let mut out = vec![head];
    if whole && !diff.is_empty() {
        draw_diff(diff, "", w, &mut out);
        return out;
    }
    let most = if whole { 200 } else { 5 };
    let most = if files.len() == most + 1 {
        most + 1
    } else {
        most
    };
    for f in files.iter().take(most) {
        let path = plain_command(&f.path).replace('\n', "↵");
        let mut l = Line::of(fit(&path, w.saturating_sub(20).max(8)), TEXT);
        match f.kind.as_str() {
            "added" => l.add("  new", OK),
            "deleted" => l.add("  deleted", DANGER),
            _ => {}
        }
        l.add(format!("  +{} −{}", f.add, f.del), FAINT);
        out.push(l);
    }
    if files.len() > most {
        out.push(Line::of(format!("… {} more", files.len() - most), FAINT));
    }
    out
}

/// A diff, whose files are in the language `lang` unless they are named in it.
pub(crate) fn draw_diff(text: &str, lang: &str, w: usize, out: &mut Vec<Line>) {
    const HEADERS: [&str; 7] = [
        "new file",
        "deleted file",
        "rename from",
        "rename to",
        "Binary files",
        "old mode",
        "new mode",
    ];
    // Until its first change a file's part is headers, of which its names are enough.
    let mut head = true;
    let mut painter = DiffPainter::new(lang);
    // A change is approved by what shows, so nothing in it may hide.
    let text = text.replace("\r\n", "\n");
    let text = plain_command(&text);
    for (n, l) in text.lines().enumerate() {
        if n >= MOST_DIFF {
            let more = text.lines().count() - n;
            out.push(Line::of(format!("… {}", plural(more, "more line")), FAINT));
            return;
        }
        if let Some(names) = l.strip_prefix("diff --git ") {
            head = true;
            let name = names.rsplit_once(" b/").map_or(names, |x| x.1);
            painter = DiffPainter::new(lang_of(name));
            out.push(Line::default());
            out.push(Line::of(fit(name, w), TEXT.bold()));
        } else if l.starts_with("@@") {
            head = false;
            painter.hunk();
            out.push(Line::of(fit(l, w), ACCENT));
        } else if head {
            if HEADERS.iter().any(|h| l.starts_with(h)) {
                out.push(Line::of(fit(l, w), FAINT));
            }
        } else {
            let (mark, ink, ground): (_, fn(Token) -> Ink, _) = match l.as_bytes().first() {
                Some(b'+') => (OK, Ink::Came, Ground::Added),
                Some(b'-') => (DANGER, Ink::Went, Ground::Removed),
                _ => (QUIET, Ink::Code, Ground::None),
            };
            let mut spans = code_spans(painter.line(l), ink);
            if let Some(first) = spans.first_mut() {
                first.look = mark;
            }
            for mut x in flow(&spans, w) {
                x.ground = ground;
                out.push(x);
            }
        }
    }
}

/// What goes with every request, piece by piece.
fn pieces(loaded: &[ContextPart], w: usize) -> Vec<Line> {
    if loaded.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Line::default(), Line::of("In every request, about:", QUIET)];
    let most = w.saturating_sub(10);
    let names: Vec<_> = loaded.iter().map(|p| fit(&p.name, most)).collect();
    let name = names.iter().map(|n| width_of(n)).max().unwrap_or(0);
    for (p, n) in loaded.iter().zip(names) {
        let pad = " ".repeat(name - width_of(&n));
        let mut l = Line::of(format!("{n}{pad} "), TEXT);
        l.add(format!("{:>7}", count(p.tokens)), QUIET);
        out.push(l);
    }
    out
}

/// What fills the context, each kind with a bar as long as its share.
/// What the session used, with a column for each figure as far as there is room.
fn usage(t: &Table, w: usize) -> Vec<Line> {
    const COST: usize = 9;
    const TOKENS: usize = 9;
    let cost = if t.free { 0 } else { COST };
    let figures = cost + 2 * TOKENS;
    let rows = || t.parts.iter().flat_map(|p| &p.1);
    let long = rows().map(|r| 2 * r.depth + width_of(&r.name));
    let name = long
        .max()
        .unwrap_or(0)
        .max(t.parts.first().map_or(0, |p| width_of(&p.0)))
        .min(w.saturating_sub(figures))
        .max(8);
    let mut out = Vec::new();
    for (i, (title, rows)) in t.parts.iter().enumerate() {
        if i > 0 {
            out.push(Line::default());
        }
        let mut head = Line::of(fit(title, w), QUIET);
        // The figures say what they are once.
        if i == 0 {
            let pad = name.checked_sub(width_of(title)).unwrap_or_else(|| {
                out.push(std::mem::take(&mut head));
                name
            });
            head.add(" ".repeat(pad), QUIET);
            if !t.free {
                head.add(format!("{:>COST$}", "credits"), FAINT);
            }
            head.add(format!("{:>TOKENS$}{:>TOKENS$}", "in", "out"), FAINT);
        }
        out.push(head);
        for r in rows {
            let look = if r.sum { TEXT.bold() } else { TEXT };
            let pad = " ".repeat(2 * r.depth);
            let label = fit(&format!("{pad}{}", r.name), name);
            let mut l = Line::of(
                format!("{label}{}", " ".repeat(name - width_of(&label))),
                look,
            );
            if !t.free {
                l.add(format!("{:>COST$}", r.cost), look);
            }
            l.add(format!("{:>TOKENS$}{:>TOKENS$}", r.input, r.output), QUIET);
            out.push(l);
        }
    }
    for r in &t.remarks {
        out.push(Line::default());
        out.extend(wrap(r, w, FAINT));
    }
    out
}

fn context(parts: &[ContextPart], limit: u64, compact_at: u64, w: usize) -> Vec<Line> {
    let used: u64 = parts.iter().map(|p| p.tokens).sum();
    let head = in_use(used, limit, compact_at);
    let mut out = wrap(&head, w, QUIET);
    let name = parts.iter().map(|p| width_of(&p.name)).max().unwrap_or(0);
    let bar = w.saturating_sub(name + 12).min(40) as u64;
    for p in parts {
        let pad = " ".repeat(name - width_of(&p.name));
        let mut l = Line::of(format!("{}{pad} ", p.name), TEXT);
        l.add(format!("{:>7}  ", count(p.tokens)), QUIET);
        let long = (p.tokens * bar).div_ceil(limit.max(used).max(1)) as usize;
        l.add("█".repeat(long), ACCENT);
        l.add("░".repeat((bar as usize).saturating_sub(long)), FAINT);
        out.push(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_that_is_written_looks_as_it_does_at_once() {
        let text = "Look:\n\n```rust\nfn a() {\n    /* one\n\n\n two */ let x = \"y and a long line that is broken\";\n}\n\n```\n\nSo **that** is it.\n\n```py\nx = 1\n```\nBye\n\n```\nplain\n```\n";
        for step in [1, 3, 7, text.len()] {
            let mut d = Drawn::default();
            let mut at = 0;
            while at < text.len() {
                at = (at + step).min(text.len());
                d.grow(&text[..at], 30);
                // Code that isn't closed yet looks the same too.
                let whole = marked("  ", TEXT, markdown(&text[..at], inner(30)));
                let words = |ls: &[Line]| ls.iter().map(Line::text).collect::<Vec<_>>();
                let trim = |mut all: Vec<String>| {
                    while all.last().is_some_and(|l| l.trim().is_empty()) {
                        all.pop();
                    }
                    all
                };
                assert_eq!(
                    trim(words(&d.lines)),
                    trim(words(&whole)),
                    "{at}: {}",
                    &text[..at]
                );
            }
            let whole = marked("  ", TEXT, markdown(text, inner(30)));
            assert!(d.lines == whole, "{step}");
        }
    }
}
