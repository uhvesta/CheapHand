//! Colors for code. It knows comments, texts, numbers and the common words of a language, which is
//! what helps reading, and nothing of its grammar.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Word,
    Text,
    Number,
    Comment,
}

struct Lang {
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    words: &'static str,
}

const C_LIKE: &str = "abstract as async await bool boolean break case catch char class const continue crate default defer delete do double dyn else enum export extends extern false final finally float fn for from func function go if impl implements import in int interface let long loop match mod move mut namespace new nil null number override package private protected pub public readonly ref return self Self short static str string struct super switch this throw throws trait true try type typeof undefined union unsafe unsigned use using var virtual void where while yield";
const SCRIPT: &str = "and as assert async await begin break case class continue def del do done elif else elsif end ensure esac except export False fi finally for from function global if import in is lambda local module None nonlocal not or pass raise require rescue return self set shift source then True try unless until while with yield true false null";
const QUERY: &str = "add all alter and as asc begin between by case commit constraint create default delete desc distinct drop else end exists foreign from full group having in index inner insert into is join key left like limit not null offset on or order outer primary references returning right select set table then union unique update values view when where with";
const LUA: &str = "and break do else elseif end false for function goto if in local nil not or repeat return then true until while";

fn lang(name: &str) -> Option<Lang> {
    let l = |line, block, quotes, words| {
        Some(Lang {
            line,
            block,
            quotes,
            words,
        })
    };
    match name.to_lowercase().as_str() {
        "rs" | "rust" => l(&["//"], Some(("/*", "*/")), &['"'], C_LIKE),
        "c" | "h" | "cpp" | "cc" | "c++" | "cs" | "csharp" | "java" | "kotlin" | "kt" | "swift"
        | "scala" | "dart" | "proto" | "zig" | "css" | "scss" => {
            l(&["//"], Some(("/*", "*/")), &['"', '\''], C_LIKE)
        }
        "go" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "javascript" | "typescript" | "json"
        | "jsonc" | "json5" => l(&["//"], Some(("/*", "*/")), &['"', '\'', '`'], C_LIKE),
        "py" | "python" | "rb" | "ruby" | "sh" | "bash" | "zsh" | "shell" | "fish" | "yaml"
        | "yml" | "toml" | "ini" | "dockerfile" | "make" | "makefile" | "bzl" | "bazel"
        | "starlark" | "perl" | "r" | "elixir" | "ex" => l(&["#"], None, &['"', '\''], SCRIPT),
        "sql" => l(&["--"], Some(("/*", "*/")), &['\''], QUERY),
        "lua" => l(&["--"], None, &['"', '\''], LUA),
        "html" | "xml" | "svg" | "vue" => l(&[], Some(("<!--", "-->")), &['"'], ""),
        _ => None,
    }
}

/// `code` in pieces, each with what it is, that together are all of it. A language it doesn't know
/// is one plain piece.
pub fn highlight<'a>(language: &str, code: &'a str) -> Vec<(Token, &'a str)> {
    let Some(l) = lang(language) else {
        return vec![(Token::Plain, code)];
    };
    let any_case = l.words == QUERY;
    let mut out: Vec<(Token, &str)> = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    let mut before = ' ';
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let (kind, len) = if l.line.iter().any(|m| rest.starts_with(m))
            && (l.line != ["#"] || before.is_whitespace())
        {
            (Token::Comment, rest.find('\n').unwrap_or(rest.len()))
        } else if let Some((_, close)) = l.block.filter(|(open, _)| rest.starts_with(open)) {
            let end = rest[2..].find(close).map(|i| i + 2 + close.len());
            (Token::Comment, end.unwrap_or(rest.len()))
        } else if l.quotes.contains(&c) {
            (Token::Text, text_end(rest, c))
        } else if c.is_ascii_digit() {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'));
            (Token::Number, end.unwrap_or(rest.len()))
        } else if c.is_alphabetic() || c == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'));
            let word = &rest[..end.unwrap_or(rest.len())];
            let known = l
                .words
                .split(' ')
                .any(|w| w == word || (any_case && w.eq_ignore_ascii_case(word)));
            let kind = if known { Token::Word } else { Token::Plain };
            (kind, word.len())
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

/// Where the text that begins `s` with `quote` ends. One that isn't closed ends with its line.
fn text_end(s: &str, quote: char) -> usize {
    let long = [quote; 3].iter().collect::<String>();
    if s.starts_with(&long) {
        return s[3..].find(&long).map_or(s.len(), |i| i + 6);
    }
    let mut skip = false;
    for (i, c) in s.char_indices().skip(1) {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            '\n' if quote != '`' => return i,
            c if c == quote => return i + 1,
            _ => {}
        }
    }
    s.len()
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
        use Token::{Comment, Number, Text, Word};
        assert_eq!(
            seen("rust", "let x = \"a\\\"b\"; // 1\nfn f() -> u8 { 0x1f }"),
            [
                (Word, "let".into()),
                (Text, "\"a\\\"b\"".into()),
                (Comment, "// 1".into()),
                (Word, "fn".into()),
                (Number, "0x1f".into())
            ]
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
}
