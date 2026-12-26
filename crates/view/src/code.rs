//! Colors for code. It knows comments, texts, numbers, the common words of a language and what looks
//! like a type or a call, which is what helps reading, and nothing of its grammar. It is one pass
//! over what shows, so that it costs next to nothing.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Word,
    Text,
    Number,
    Comment,
    Type,
    Call,
}

/// Longest piece of code that gets colors.
pub const MOST_CODE: usize = 400 << 10;

type Words = LazyLock<HashSet<&'static str>>;

#[derive(Clone)]
struct Lang {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    words: &'static Words,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Names are told apart: `Type` and `call(`.
    Code,
    /// The words are the same in capitals.
    Query,
    /// Texts before a colon are names.
    Data,
    /// The rest: scripts for a shell, markup and settings.
    Other,
    /// Lines that begin with `#` are headings.
    Prose,
}

static C_LIKE: Words = LazyLock::new(|| {
    "abstract as async await bool boolean break case catch char class const continue crate default defer delete do double dyn else enum export extends extern false final finally float fn for from func function go if impl implements import in int interface let long loop match mod move mut namespace new nil null number override package private protected pub public readonly ref return self Self short static str string struct super switch this throw throws trait true try type typeof undefined union unsafe unsigned use using var virtual void where while yield".split(' ').collect()
});
static SCRIPT: Words = LazyLock::new(|| {
    "and as assert async await begin break case class continue def del do done elif else elsif end ensure esac except export False fi finally for from function global if import in is lambda local module None nonlocal not or pass raise require rescue return self set shift source then True try unless until while with yield true false null".split(' ').collect()
});
static QUERY: Words = LazyLock::new(|| {
    "add all alter and as asc begin between by case commit constraint create default delete desc distinct drop else end exists foreign from full group having in index inner insert into is join key left like limit not null offset on or order outer primary references returning right select set table then union unique update values view when where with".split(' ').collect()
});
static LUA: Words = LazyLock::new(|| {
    "and break do else elseif end false for function goto if in local nil not or repeat return then true until while".split(' ').collect()
});
static NONE: Words = LazyLock::new(HashSet::new);

fn lang(name: &str) -> Option<Lang> {
    const BLOCK: Option<(&str, &str)> = Some(("/*", "*/"));
    let l = |line, block, quotes, words, kind| {
        Some(Lang {
            line,
            block,
            quotes,
            words,
            kind,
        })
    };
    match name.to_lowercase().as_str() {
        "rs" | "rust" => l(&["//"], BLOCK, &['"'], &C_LIKE, Kind::Code),
        "c" | "h" | "cpp" | "cc" | "c++" | "hpp" | "cs" | "csharp" | "java" | "kotlin" | "kt"
        | "swift" | "scala" | "dart" | "proto" | "zig" | "m" | "mm" => {
            l(&["//"], BLOCK, &['"', '\''], &C_LIKE, Kind::Code)
        }
        "css" | "scss" | "less" => l(&["//"], BLOCK, &['"', '\''], &C_LIKE, Kind::Other),
        "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "javascript" | "typescript" => {
            l(&["//"], BLOCK, &['"', '\'', '`'], &C_LIKE, Kind::Code)
        }
        "json" | "jsonc" | "json5" | "jsonl" => l(&["//"], BLOCK, &['"'], &C_LIKE, Kind::Data),
        "py" | "python" | "rb" | "ruby" | "bzl" | "bazel" | "starlark" | "elixir" | "ex"
        | "exs" | "r" => l(&["#"], None, &['"', '\''], &SCRIPT, Kind::Code),
        "sh" | "bash" | "zsh" | "shell" | "fish" | "yaml" | "yml" | "toml" | "ini"
        | "dockerfile" | "make" | "makefile" | "mk" | "perl" | "pl" => {
            l(&["#"], None, &['"', '\''], &SCRIPT, Kind::Other)
        }
        "sql" => l(&["--"], BLOCK, &['\''], &QUERY, Kind::Query),
        "lua" => l(&["--"], None, &['"', '\''], &LUA, Kind::Code),
        "html" | "xml" | "svg" | "vue" | "plist" => {
            l(&[], Some(("<!--", "-->")), &['"'], &NONE, Kind::Other)
        }
        "md" | "markdown" => l(&[], Some(("<!--", "-->")), &['`'], &NONE, Kind::Prose),
        _ => None,
    }
}

/// The language of a file, by its name, for [`highlight`].
pub fn lang_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name {
        "Dockerfile" | "Containerfile" => "dockerfile",
        "Makefile" | "makefile" | "GNUmakefile" => "make",
        "BUILD" | "WORKSPACE" => "bzl",
        "Cargo.lock" => "toml",
        ".bashrc" | ".zshrc" | ".profile" | ".bash_profile" => "sh",
        _ => name.rsplit_once('.').map_or("", |x| x.1),
    }
}

/// The language of a text that doesn't say it, where that is plain to see.
pub fn guess(text: &str) -> &'static str {
    let start = &text[..text.floor_char_boundary(4000)];
    let first = start.trim_start();
    if first.starts_with("#!") {
        return if first.lines().next().is_some_and(|l| l.contains("python")) {
            "py"
        } else {
            "sh"
        };
    }
    if first.starts_with(['{', '[']) && first[1..].trim_start().starts_with(['"', '{', '[', ']']) {
        return "json";
    }
    let lines = || start.lines().map(str::trim);
    let has = |all: &[&str]| {
        let n = lines().filter(|l| all.iter().any(|w| l.starts_with(w)));
        n.count()
    };
    let ends = lines().filter(|l| l.ends_with(['{', ';', '}'])).count();
    let colon = lines().filter(|l| l.ends_with(':')).count();
    if ends > 0 && has(&["fn ", "pub ", "impl ", "use ", "let mut ", "#[", "let "]) > 1 {
        "rs"
    } else if ends > 0 && has(&["func ", "package "]) > 0 {
        "go"
    } else if ends > 0
        && has(&[
            "const ",
            "import ",
            "export ",
            "function ",
            "let ",
            "interface ",
        ]) > 1
    {
        "ts"
    } else if ends > 1 && has(&["#include ", "int ", "void ", "public ", "private "]) > 1 {
        "cpp"
    } else if colon > 0 && has(&["def ", "class ", "import ", "from ", "return ", "if "]) > 1 {
        "py"
    } else if first.starts_with("<!DOCTYPE")
        || first.starts_with("<html")
        || first.starts_with("<?xml")
    {
        "html"
    } else {
        ""
    }
}

/// Colors code a part at a time: what one part leaves open goes on in the next.
#[derive(Clone)]
pub struct Painter {
    lang: Option<Lang>,
    /// What closes the comment or text that the last part ended in.
    open: Option<(Token, &'static str)>,
}

impl std::fmt::Debug for Painter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painter")
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

impl Painter {
    pub fn new(language: &str) -> Self {
        Self {
            lang: lang(language),
            open: None,
        }
    }

    /// Whether it does anything.
    pub const fn knows(&self) -> bool {
        self.lang.is_some()
    }

    /// Begins at another place, where nothing is open.
    pub const fn elsewhere(&mut self) {
        self.open = None;
    }

    /// `code` in pieces, each with what it is, that together are all of it. A language it doesn't
    /// know is one plain piece.
    pub fn paint<'a>(&mut self, code: &'a str) -> Vec<(Token, &'a str)> {
        let Some(l) = &self.lang else {
            return vec![(Token::Plain, code)];
        };
        let mut out: Vec<(Token, &str)> = Vec::new();
        let mut plain = 0;
        let mut at = 0;
        let mut before = ' ';
        if let Some((kind, close)) = self.open {
            let Some(end) = code.find(close) else {
                return vec![(kind, code)];
            };
            at = end + close.len();
            plain = at;
            out.push((kind, &code[..at]));
            self.open = None;
        }
        while let Some(c) = code[at..].chars().next() {
            let rest = &code[at..];
            let fresh = at == 0 || code.as_bytes()[at - 1] == b'\n';
            let (kind, len) = if l.kind == Kind::Prose && fresh && c == '#' {
                (Token::Word, rest.find('\n').unwrap_or(rest.len()))
            } else if l.line.iter().any(|m| rest.starts_with(m))
                && (l.line != ["#"] || before.is_whitespace())
            {
                (Token::Comment, rest.find('\n').unwrap_or(rest.len()))
            } else if let Some((begin, close)) = l.block.filter(|(b, _)| rest.starts_with(b)) {
                let end = rest[begin.len()..].find(close);
                let end = end.map(|i| i + begin.len() + close.len());
                if end.is_none() {
                    self.open = Some((Token::Comment, close));
                }
                (Token::Comment, end.unwrap_or(rest.len()))
            } else if l.quotes.contains(&c) {
                let (end, open) = text_end(rest, c, l.kind == Kind::Prose);
                self.open = open.map(|o| (Token::Text, o));
                let name = l.kind == Kind::Data && rest[end..].trim_start().starts_with(':');
                (if name { Token::Type } else { Token::Text }, end)
            } else if l.kind == Kind::Prose {
                (Token::Plain, c.len_utf8())
            } else if c.is_ascii_digit() {
                let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'));
                (Token::Number, end.unwrap_or(rest.len()))
            } else if c.is_alphabetic() || c == '_' {
                let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
                let word = &rest[..end.unwrap_or(rest.len())];
                (l.word(word, &rest[word.len()..]), word.len())
            } else {
                (Token::Plain, c.len_utf8())
            };
            let end = at + len;
            before = code[at..end].chars().next_back().unwrap_or(' ');
            if kind != Token::Plain {
                if plain < at {
                    out.push((Token::Plain, &code[plain..at]));
                }
                out.push((kind, &code[at..end]));
                plain = end;
            }
            at = end;
        }
        if plain < code.len() {
            out.push((Token::Plain, &code[plain..]));
        }
        out
    }
}

impl Lang {
    fn word(&self, word: &str, then: &str) -> Token {
        let known = self.words.contains(word)
            || (self.kind == Kind::Query && self.words.contains(&*word.to_ascii_lowercase()));
        // `new` is a word of some languages and a name in others.
        if known && !(word == "new" && then.starts_with('(')) {
            return Token::Word;
        }
        if self.kind != Kind::Code {
            return Token::Plain;
        }
        // The kinds of numbers and texts that languages come with.
        if matches!(
            word,
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
                | "uint"
                | "int8"
                | "int32"
                | "int64"
                | "uint8"
                | "uint32"
                | "uint64"
                | "float32"
                | "float64"
                | "byte"
                | "rune"
                | "error"
                | "any"
                | "size_t"
        ) && !then.starts_with('(')
        {
            return Token::Type;
        }
        let then = then.strip_prefix('!').unwrap_or(then);
        let large = word.starts_with(|c: char| c.is_uppercase());
        if large && word.contains(|c: char| c.is_lowercase()) {
            Token::Type
        } else if then.starts_with('(') {
            Token::Call
        } else {
            Token::Plain
        }
    }
}

/// `code` in pieces, each with what it is, that together are all of it. What is longer than anybody
/// reads is one plain piece, as is a language it doesn't know.
pub fn highlight<'a>(language: &str, code: &'a str) -> Vec<(Token, &'a str)> {
    if code.len() > MOST_CODE {
        return vec![(Token::Plain, code)];
    }
    Painter::new(language).paint(code)
}

/// The colors of a long text of which only some shows.
#[derive(Debug, Clone, Default)]
pub struct Painted {
    /// Where each piece begins, and what it is.
    pieces: Vec<(usize, Token)>,
}

impl Painted {
    pub fn new(language: &str, text: &str) -> Self {
        let mut at = 0;
        let begins = highlight(language, text).into_iter().map(|(t, s)| {
            at += s.len();
            (at - s.len(), t)
        });
        Self {
            pieces: begins.collect(),
        }
    }

    /// The pieces of what is in `at`, by where they are in the text.
    pub fn within(&self, at: Range<usize>) -> impl Iterator<Item = (Token, Range<usize>)> {
        let first = self.pieces.partition_point(|p| p.0 <= at.start).max(1) - 1;
        let ends = self.pieces.iter().skip(first + 1).map(|p| p.0);
        let shown = self.pieces.iter().skip(first);
        shown
            .zip(ends.chain([usize::MAX]))
            .take_while(move |(p, _)| p.0 < at.end)
            .map(move |(&(from, token), to)| (token, from.max(at.start)..to.min(at.end)))
            .filter(|(_, r)| !r.is_empty())
    }
}

/// Colors the lines of a diff, where those that went and those that came go on from each other.
pub struct DiffPainter {
    old: Painter,
    new: Painter,
}

impl DiffPainter {
    pub fn new(language: &str) -> Self {
        Self {
            old: Painter::new(language),
            new: Painter::new(language),
        }
    }

    /// Another part of the file begins.
    pub const fn hunk(&mut self) {
        self.old.elsewhere();
        self.new.elsewhere();
    }

    /// The pieces of a line, of which the first is its mark.
    pub fn line<'a>(&mut self, line: &'a str) -> Vec<(Token, &'a str)> {
        let Some(mark) = line.chars().next() else {
            return Vec::new();
        };
        let (first, rest) = line.split_at(mark.len_utf8());
        let mut out = vec![(Token::Plain, first)];
        out.extend(match mark {
            '-' => self.old.paint(rest),
            '+' => self.new.paint(rest),
            _ => {
                let all = self.new.paint(rest);
                self.old.open = self.new.open;
                all
            }
        });
        out
    }
}

/// Where the text that begins `s` with `quote` ends, and what closes it if that isn't in `s`. One
/// that isn't closed ends with its line, unless it may go on.
fn text_end(s: &str, quote: char, prose: bool) -> (usize, Option<&'static str>) {
    let long = match quote {
        '"' => "\"\"\"",
        '\'' => "'''",
        _ => "```",
    };
    if s.starts_with(long) {
        let end = s[3..].find(long).map(|i| i + 6);
        return end.map_or((s.len(), Some(long)), |e| (e, None));
    }
    let goes_on = quote == '`' && !prose;
    let mut skip = false;
    for (i, c) in s.char_indices().skip(1) {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            // An apostrophe alone is no begin of a text.
            '\n' if !goes_on => return if prose { (1, None) } else { (i, None) },
            c if c == quote => return (i + 1, None),
            _ => {}
        }
    }
    (s.len(), goes_on.then_some("`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(lang: &str, code: &str) -> Vec<(Token, String)> {
        let all = highlight(lang, code);
        let whole: String = all.iter().map(|p| p.1).collect();
        assert_eq!(whole, code);
        all.into_iter()
            .filter(|p| p.0 != Token::Plain)
            .map(|(t, s)| (t, s.to_owned()))
            .collect()
    }

    #[test]
    fn words_texts_numbers_and_comments_are_told_apart() {
        use Token::{Call, Comment, Number, Text, Type, Word};
        assert_eq!(
            seen("rust", "let x = \"a\\\"b\"; // 1\nfn f() -> u8 { 0x1f }"),
            [
                (Word, "let".into()),
                (Text, "\"a\\\"b\"".into()),
                (Comment, "// 1".into()),
                (Word, "fn".into()),
                (Call, "f".into()),
                (Type, "u8".into()),
                (Number, "0x1f".into())
            ]
        );
        assert_eq!(
            seen("rs", "Vec::<Row>::new(MAX, println!(x))"),
            [
                (Type, "Vec".into()),
                (Type, "Row".into()),
                (Call, "new".into()),
                (Call, "println".into())
            ]
        );
        assert_eq!(
            seen("json", "{\"a\": \"b\", \"c\" : null}"),
            [
                (Type, "\"a\"".into()),
                (Text, "\"b\"".into()),
                (Type, "\"c\"".into()),
                (Word, "null".into())
            ]
        );
        assert_eq!(
            seen("md", "# It's\nThat's `so`, isn't it\n"),
            [(Word, "# It's".into()), (Text, "`so`".into())]
        );
        assert_eq!(
            seen("sh", "echo a#b $# # say it's\nif x"),
            [(Comment, "# say it's".into()), (Word, "if".into())]
        );
        assert_eq!(
            seen("sql", "SELECT 'x' -- y"),
            [
                (Word, "SELECT".into()),
                (Text, "'x'".into()),
                (Comment, "-- y".into())
            ]
        );
        assert_eq!(seen("what", "let x = 1"), []);
    }

    #[test]
    fn what_never_ends_goes_to_the_end() {
        for (lang, s) in [
            ("rs", "/* a"),
            ("py", "\"\"\"a\nb"),
            ("js", "`a\nb"),
            ("rs", "\"é"),
        ] {
            assert_eq!(seen(lang, s).len(), 1, "{s}");
        }
    }

    #[test]
    fn a_line_goes_on_where_the_last_one_ended() {
        let mut p = Painter::new("rs");
        assert_eq!(
            p.paint("a /* b"),
            [(Token::Plain, "a "), (Token::Comment, "/* b")]
        );
        assert_eq!(p.paint("c"), [(Token::Comment, "c")]);
        assert_eq!(
            p.paint("d */ 1"),
            [
                (Token::Comment, "d */"),
                (Token::Plain, " "),
                (Token::Number, "1")
            ]
        );
        // What went and what came each go on by themselves.
        let mut d = DiffPainter::new("rs");
        assert_eq!(d.line("-/* a")[1].0, Token::Comment);
        assert_eq!(d.line("+1")[1].0, Token::Number);
        assert_eq!(d.line("-1")[1].0, Token::Comment);
        d.hunk();
        assert_eq!(d.line("-1")[1].0, Token::Number);
        assert_eq!(d.line(""), []);
    }

    #[test]
    fn a_part_has_the_colors_of_the_whole() {
        let text = "a /* b\nc */ 1";
        let p = Painted::new("rs", text);
        let of = |r| p.within(r).map(|(t, r)| (t, &text[r])).collect::<Vec<_>>();
        assert_eq!(of(7..9), [(Token::Comment, "c ")]);
        assert_eq!(
            of(9..13),
            [
                (Token::Comment, "*/"),
                (Token::Plain, " "),
                (Token::Number, "1")
            ]
        );
        assert_eq!(of(0..1), [(Token::Plain, "a")]);
        assert_eq!(of(4..4), []);
    }

    #[test]
    fn files_and_texts_say_their_language() {
        for (name, lang) in [
            ("a/b.rs", "rs"),
            ("Makefile", "make"),
            ("x/BUILD", "bzl"),
            ("a", ""),
        ] {
            assert_eq!(lang_of(name), lang);
        }
        for (text, lang) in [
            ("{\"a\": 1}", "json"),
            ("#!/usr/bin/env python3\n", "py"),
            ("use std::fmt;\n\nfn main() {\n}\n", "rs"),
            ("import os\n\ndef f():\n    return 1\n", "py"),
            ("import a from 'b';\nconst c = 1;\n", "ts"),
            (
                "Let me know: what if it fails?\nfrom here on, use it.\n",
                "",
            ),
            ("[2026-12-25] started; done\nlet it be;\n", ""),
        ] {
            assert_eq!(guess(text), lang, "{text}");
        }
    }
}
