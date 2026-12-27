//! Markdown in lines.

use bumpalo::Bump;
use cheaphand_view::{clean, guess};
use compact_str::{CompactString, format_compact};
use pulldown_cmark::{Alignment, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd};

use crate::line::{
    FAINT, Ground, Ink, Join, Line, Look, QUIET, Styled, TEXT, flow, width_of, wrap, wrap_code,
};

/// Lays Markdown out in lines of `width` columns. It keeps the lines that it was written in, as
/// GitHub does for a comment.
pub(crate) fn markdown(text: &str, width: usize) -> Vec<Line> {
    lay(text, width, TEXT)
}

/// The same for a question.
pub(crate) fn asked(text: &str, width: usize, look: Look) -> Vec<Line> {
    lay(text, width, look)
}

/// The same for words within a line, whatever they begin with.
pub(crate) fn within_line(text: &str, width: usize, look: Look) -> Vec<Line> {
    // Behind this nothing begins a list or a heading.
    const LEAD: &str = ". ";
    let one = lay(
        &format!("{LEAD}{}", text.replace('\n', " ")),
        usize::MAX / 4,
        look,
    );
    let mut spans: Vec<_> = one.into_iter().flat_map(|l| l.spans).collect();
    if let Some(s) = spans.first_mut() {
        let rest = s.text.strip_prefix(LEAD.trim_end());
        s.text = rest.unwrap_or(&s.text).trim_start().into();
    }
    flow(&spans, width)
}

fn lay(text: &str, width: usize, look: Look) -> Vec<Line> {
    let text = clean(text);
    let arena = Bump::new();
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut w = Writer {
        arena: &arena,
        out: Vec::new(),
        width: width.max(4),
        frames: Vec::new(),
        spans: Vec::new(),
        looks: vec![look],
        lists: Vec::new(),
        code: None,
        table: None,
        link: None,
        begun: false,
    };
    for e in Parser::new_ext(&text, options) {
        w.event(e);
    }
    w.flush();
    w.out
}

/// How much of `text`, to which more may be added, is blocks that nothing after them changes: up to
/// the last empty line outside code after which plain text begins at the margin.
pub(crate) fn finished(text: &str) -> usize {
    let (mut last, mut at) = (0, 0);
    let (mut fence, mut blank) = (false, false);
    for line in text.split('\n') {
        let l = line.trim();
        let plain = line.starts_with(|c: char| c.is_alphabetic() || c == '#')
            || line.starts_with("```")
            || line.starts_with("**");
        if blank && !fence && plain {
            last = at;
        }
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = !fence;
        }
        blank = l.is_empty();
        at += line.len() + 1;
    }
    last.min(text.len())
}

/// What stands before the lines of a block inside another.
struct Frame {
    /// Before the first line, until that is written, and before every other.
    first: Option<CompactString>,
    rest: CompactString,
    look: Look,
}

struct Item {
    /// Its number, in a list that has them.
    number: Option<u64>,
    /// Its parts, or it and the next, have empty lines between them.
    loose: bool,
}

struct Table<'a> {
    align: Vec<Alignment>,
    rows: Vec<Vec<Vec<Piece<'a>>>>,
}

/// Text that isn't laid out yet. It is that of the Markdown itself, or in the arena where that
/// writes it in another way.
#[derive(Clone, Copy)]
struct Piece<'a> {
    text: &'a str,
    look: Look,
}

impl Styled for Piece<'_> {
    fn parts(&self) -> (&str, Look) {
        (self.text, self.look)
    }
}

struct Writer<'a> {
    arena: &'a Bump,
    out: Vec<Line>,
    width: usize,
    frames: Vec<Frame>,
    /// The text of the block that is being read.
    spans: Vec<Piece<'a>>,
    looks: Vec<Look>,
    lists: Vec<Item>,
    /// The language and the text of a code block.
    code: Option<(String, String)>,
    table: Option<Table<'a>>,
    /// Where a link goes, and where its text begins.
    link: Option<(CowStr<'a>, usize)>,
    /// Something of the current list item is written.
    begun: bool,
}

impl<'a> Writer<'a> {
    fn look(&self) -> Look {
        self.looks.last().copied().unwrap_or_default()
    }

    fn styled(&mut self, change: impl FnOnce(&mut Look)) {
        let mut l = self.look();
        change(&mut l);
        self.looks.push(l);
    }

    fn text(&mut self, text: &'a str, look: Look) {
        self.spans.push(Piece { text, look });
    }

    /// The text for as long as the writer needs it.
    fn held(&self, text: CowStr<'a>) -> &'a str {
        match text {
            CowStr::Borrowed(t) => t,
            t => self.arena.alloc_str(&t),
        }
    }

    fn event(&mut self, e: Event<'a>) {
        match e {
            Event::Start(t) => self.start(t),
            Event::End(t) => self.end(t),
            Event::Text(t) => match &mut self.code {
                Some((_, code)) => code.push_str(&t),
                None => self.text(self.held(t), self.look()),
            },
            Event::Code(t) => {
                let look = Look {
                    ink: Ink::Accent,
                    ..self.look()
                };
                self.text(self.held(t), look);
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                for (i, l) in self.held(t).trim_end_matches('\n').split('\n').enumerate() {
                    if i > 0 {
                        self.flush();
                    }
                    self.text(l, QUIET);
                }
            }
            Event::SoftBreak | Event::HardBreak => self.flush(),
            Event::Rule => {
                self.gap();
                let wide = self.room().min(40);
                self.put(Line::of("─".repeat(wide), FAINT));
            }
            Event::TaskListMarker(done) => {
                let look = if done { Look::of(Ink::Ok) } else { FAINT };
                self.text(if done { "[x] " } else { "[ ] " }, look);
            }
            Event::FootnoteReference(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                self.text(self.held(t), self.look());
            }
        }
    }

    fn start(&mut self, t: Tag<'a>) {
        match t {
            Tag::Paragraph => {
                // Only a list with empty lines between its items has paragraphs in them.
                if let Some(l) = self.lists.last_mut() {
                    l.loose = true;
                }
                self.gap();
            }
            Tag::Heading { .. } => {
                self.gap();
                self.styled(|l| l.bold = true);
            }
            Tag::HtmlBlock => self.gap(),
            Tag::BlockQuote(_) => {
                self.gap();
                self.frames.push(Frame {
                    first: Some("│ ".into()),
                    rest: "│ ".into(),
                    look: FAINT,
                });
                self.styled(|l| l.ink = Ink::Quiet);
                self.begun = true;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                self.gap();
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l
                        .split(|c: char| c.is_whitespace() || c == ',' || c == '{')
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(number) => {
                self.flush();
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push(Item {
                    number,
                    loose: false,
                });
            }
            Tag::Item => {
                let nested = self.lists.len() > 1;
                let mark = match self.lists.last_mut() {
                    Some(Item { number, loose }) => {
                        if *loose && !nested && self.begun {
                            self.out.push(Line::default());
                        }
                        match number {
                            Some(n) => {
                                *n += 1;
                                format_compact!("{}. ", *n - 1)
                            }
                            None => "• ".into(),
                        }
                    }
                    None => CompactString::default(),
                };
                self.begun = false;
                self.frames.push(Frame {
                    rest: " ".repeat(width_of(&mark)).into(),
                    first: Some(mark),
                    look: QUIET,
                });
            }
            Tag::Emphasis => self.styled(|l| l.italic = true),
            Tag::Strong => self.styled(|l| l.bold = true),
            Tag::Strikethrough => self.styled(|l| l.strike = true),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.link = Some((dest_url, self.spans.len()));
                self.styled(|l| {
                    l.ink = Ink::Accent;
                    l.underline = true;
                });
            }
            Tag::Table(align) => {
                self.gap();
                self.table = Some(Table {
                    align,
                    rows: Vec::new(),
                });
            }
            Tag::TableHead => {
                self.new_row();
                self.styled(|l| l.bold = true);
            }
            Tag::TableRow => self.new_row(),
            _ => {}
        }
    }

    fn end(&mut self, t: TagEnd) {
        match t {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.looks.pop();
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.frames.pop();
                self.looks.pop();
            }
            TagEnd::CodeBlock => self.code_block(),
            TagEnd::List(_) => {
                self.lists.pop();
                self.begun = true;
            }
            TagEnd::Item => {
                self.flush();
                // An item without anything is still one.
                if self.frames.last().is_some_and(|f| f.first.is_some()) {
                    self.put(Line::default());
                }
                self.frames.pop();
                self.begun = true;
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.looks.pop();
            }
            TagEnd::Link | TagEnd::Image => {
                self.looks.pop();
                if let Some((to, from)) = self.link.take() {
                    let said: String = self.spans[from.min(self.spans.len())..]
                        .iter()
                        .map(|s| s.text)
                        .collect();
                    if !said.is_empty() && !to.ends_with(&said) && !to.starts_with('#') {
                        self.text(" (", QUIET);
                        self.text(self.held(to), QUIET);
                        self.text(")", QUIET);
                    } else if said.is_empty() {
                        self.text(self.held(to), QUIET);
                    }
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::TableHead => {
                self.looks.pop();
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.write_table(&t);
                }
            }
            _ => {}
        }
    }

    fn new_row(&mut self) {
        self.spans.clear();
        if let Some(t) = &mut self.table {
            t.rows.push(Vec::new());
        }
    }

    /// The columns that are left inside the blocks around.
    fn room(&self) -> usize {
        let used: usize = self.frames.iter().map(|f| width_of(&f.rest)).sum();
        self.width.saturating_sub(used).max(4)
    }

    /// Leaves an empty line before a block, unless it is the first of what it is in.
    fn gap(&mut self) {
        let first = self.frames.last().is_some_and(|f| f.first.is_some());
        if self.out.is_empty() || first {
            return;
        }
        // In a quote the bar goes on, but not before the quote itself.
        if self.frames.iter().any(|f| f.look == FAINT) {
            self.put(Line::default());
        } else {
            self.out.push(Line::default());
        }
    }

    /// Writes a line inside the blocks around it.
    fn put(&mut self, line: Line) {
        self.begun = true;
        if self.frames.is_empty() {
            return self.out.push(line);
        }
        let mut out = Line {
            join: line.join,
            ground: line.ground,
            ..Line::default()
        };
        // A mark such as `1.` is text, and what stands before it isn't.
        let mut open = true;
        // How far in an item stands belongs to a list; before a block it is only where it is drawn.
        let quote = |f: &Frame| f.look == FAINT;
        let marked = self.frames.iter().any(|f| f.first.is_some() && !quote(f));
        for f in &mut self.frames {
            let first = f.first.take();
            if first.is_some() && !quote(f) {
                open = false;
            } else if open && (!marked || quote(f)) {
                out.margin += width_of(&f.rest);
            }
            out.add(first.unwrap_or_else(|| f.rest.clone()), f.look);
        }
        if open {
            out.margin += line.margin;
        }
        for s in line.spans {
            out.add(s.text, s.look);
        }
        self.out.push(out);
    }

    /// Writes the text that is gathered.
    fn flush(&mut self) {
        if self.table.is_some() || self.spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.spans);
        for l in flow(&spans, self.room()) {
            self.put(l);
        }
    }

    fn code_block(&mut self) {
        let Some((lang, code)) = self.code.take() else {
            return;
        };
        let code = code.trim_end_matches('\n');
        let lang = match lang.as_str() {
            "" => guess(code),
            l => l,
        };
        let room = self.room() - 2;
        let rows = if matches!(lang, "diff" | "patch") {
            let mut out = Vec::new();
            for l in code.split('\n') {
                let (look, ground) = match l.as_bytes().first() {
                    Some(b'+') => (Look::of(Ink::Ok), Ground::Added),
                    Some(b'-') => (Look::of(Ink::Danger), Ground::Removed),
                    Some(b'@') => (Look::of(Ink::Accent), Ground::None),
                    _ => (TEXT, Ground::None),
                };
                out.extend(
                    wrap(l, room, look)
                        .into_iter()
                        .map(|x| Line { ground, ..x }),
                );
            }
            out
        } else {
            wrap_code(code, lang, room, TEXT)
        };
        for l in rows {
            self.put(l.after("  ", TEXT));
        }
    }

    fn write_table(&mut self, t: &Table) {
        let n = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        let wide = |c: &Vec<Piece>| c.iter().map(|s| width_of(s.text)).sum::<usize>();
        let mut widths: Vec<usize> = (0..n)
            .map(|i| {
                let cells = t.rows.iter().filter_map(|r| r.get(i));
                cells.map(wide).max().unwrap_or(0).max(1)
            })
            .collect();
        // The widest give way until all fit, but none becomes narrower than a short word.
        let room = self.room().saturating_sub(3 * (n - 1));
        while widths.iter().sum::<usize>() > room {
            let Some(w) = widths.iter_mut().max().filter(|w| **w > 6) else {
                break;
            };
            *w -= 1;
        }
        for (r, row) in t.rows.iter().enumerate() {
            let cells: Vec<Vec<Line>> = (0..n)
                .map(|i| row.get(i).map_or_else(Vec::new, |c| flow(c, widths[i])))
                .collect();
            let high = cells.iter().map(Vec::len).max().unwrap_or(1).max(1);
            for k in 0..high {
                let mut l = Line::default();
                for (i, c) in cells.iter().enumerate() {
                    if i > 0 {
                        l.add(" │ ", FAINT);
                    }
                    let part = c.get(k);
                    let left = widths[i].saturating_sub(part.map_or(0, Line::width));
                    let before = match t.align.get(i) {
                        Some(Alignment::Right) => left,
                        Some(Alignment::Center) => left / 2,
                        _ => 0,
                    };
                    l.add(" ".repeat(before), TEXT);
                    for s in part.iter().flat_map(|p| &p.spans) {
                        l.add(s.text.as_str(), s.look);
                    }
                    if i + 1 < n {
                        l.add(" ".repeat(left - before), TEXT);
                    }
                }
                l.join = Join::Not;
                self.put(l);
            }
            if r == 0 {
                let rule: Vec<_> = widths.iter().map(|w| "─".repeat(*w)).collect();
                self.put(Line::of(rule.join("─┼─"), FAINT));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, width: usize) -> Vec<String> {
        markdown(text, width).iter().map(Line::text).collect()
    }

    #[test]
    fn styles_and_lists() {
        let ls = markdown("Some **bold** and `code`.\n\n- one\n- two", 40);
        assert_eq!(ls[0].text(), "Some bold and code.");
        assert!(ls[0].spans[1].look.bold && ls[0].spans[1].text == "bold");
        assert_eq!(ls[0].spans[3].look.ink, Ink::Accent);
        assert_eq!(
            rows("- one\n- two\n  1. a\n  2. b\n\nx", 40),
            ["• one", "• two", "  1. a", "  2. b", "", "x"]
        );
        assert_eq!(
            rows("- one\n\n  more\n\n- two", 40),
            ["• one", "", "  more", "", "• two"]
        );
        assert_eq!(
            rows("# A\ntext\n## B\n- [x] a\n- [ ] b", 40),
            ["A", "", "text", "", "B", "", "• [x] a", "• [ ] b"]
        );
        assert_eq!(rows("> a\n>\n> b\n\nc", 40), ["│ a", "│ ", "│ b", "", "c"]);
        assert_eq!(
            rows("[here](http://x.y) http://z", 40),
            ["here (http://x.y) http://z"]
        );
        assert_eq!(rows("-\n- a", 40), ["• ", "• a"]);
    }

    #[test]
    fn a_text_keeps_its_lines() {
        assert_eq!(rows("[A] 1\n[A] 2\n[A] 3", 40), ["[A] 1", "[A] 2", "[A] 3"]);
        assert_eq!(
            rows("- one\n  more\nand more\n- two\n\n> a\n> b", 40),
            ["• one", "  more", "  and more", "• two", "", "│ a", "│ b"]
        );
        // Each is wrapped by itself, and copied as a line of its own.
        let ls = markdown("one two three\nfour five", 8);
        let all: Vec<_> = ls.iter().map(|l| (l.text(), l.join)).collect();
        assert_eq!(
            all,
            [
                ("one two".into(), Join::Not),
                ("three".into(), Join::Spaced(1)),
                ("four".into(), Join::Not),
                ("five".into(), Join::Spaced(1)),
            ]
        );
        // What stands over several lines goes on looking as it does.
        let ls = markdown("**a\nb** `c\nd`", 40);
        assert_eq!(ls[1].text(), "b c d");
        assert!(ls[0].spans[0].look.bold && ls[1].spans[0].look.bold);
    }

    #[test]
    fn what_is_wrapped_can_be_put_together_again() {
        let ls = markdown(
            "one two three four\n\n- five six seven eight\n\n```\nnine ten eleven\n```",
            12,
        );
        let all: Vec<_> = ls.iter().map(|l| (l.text(), l.join, l.margin)).collect();
        assert_eq!(all[0], ("one two".into(), Join::Not, 0));
        assert_eq!(all[1], ("three four".into(), Join::Spaced(1), 0));
        assert_eq!(all[3], ("• five six".into(), Join::Not, 0));
        assert_eq!(all[4], ("  seven".into(), Join::Spaced(1), 2));
        assert_eq!(all[7], ("  nine ten".into(), Join::Not, 2));
        assert_eq!(all[8], ("  eleven".into(), Join::Spaced(1), 2));
    }

    #[test]
    fn code_keeps_its_lines_and_gets_colors() {
        let ls = markdown("Do:\n```sh\nls -l # all\n\nif x\n```", 40);
        let text: Vec<_> = ls.iter().map(Line::text).collect();
        assert_eq!(text, ["Do:", "", "  ls -l # all", "  ", "  if x"]);
        let inks: Vec<_> = ls[2].spans.iter().map(|s| s.look.ink).collect();
        assert!(inks.contains(&Ink::Code(cheaphand_view::Token::Comment)));
    }

    #[test]
    fn tables_fit_the_width() {
        let t = "| Name | What it does |\n|---|--:|\n| a | adds some numbers |\n| b | x |";
        assert_eq!(
            rows(t, 40),
            [
                "Name │      What it does",
                "─────┼──────────────────",
                "a    │ adds some numbers",
                "b    │                 x"
            ]
        );
        assert!(rows(t, 16).iter().all(|r| width_of(r) <= 16));
        assert!(rows("| a |\n|---|", 5).len() == 2);
    }

    #[test]
    fn an_answer_laid_out_in_parts_looks_as_it_does_at_once() {
        let text = "# Title\n\nSome **bold** text.\nIn lines\nof its own.\n\n- one\n- two\n\n  more of two\n\n1. first\n\n2. second\n\n```sh\nls\n\nThe end\n```\n\nLast words\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nBye";
        let at = finished(text);
        assert!(text[at..].starts_with("Bye"));
        for (i, _) in text.char_indices() {
            let head = &text[..i];
            let cut = finished(head);
            if cut == 0 || head[cut..].is_empty() {
                continue;
            }
            let mut parts = markdown(&head[..cut], 40);
            parts.push(Line::default());
            parts.extend(markdown(&head[cut..], 40));
            assert_eq!(parts, markdown(head, 40), "{head:?}");
        }
    }
}
