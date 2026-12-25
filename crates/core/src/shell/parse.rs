//! A reader of the part of bash that commands are usually written in.

/// One word as the shell would see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    /// Its text without quotes; what is only known when it runs stands as it was written.
    pub text: String,
    /// It holds a variable, a substitution or braces.
    pub dynamic: bool,
    /// It holds an unquoted `*`, `?` or `[`.
    pub glob: bool,
    quoted: bool,
}

impl Word {
    /// Text that the shell has no part in.
    pub fn literal(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            ..Self::default()
        }
    }

    /// It means what it says.
    pub fn plain(&self) -> bool {
        !self.dynamic && !self.glob
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Redirect {
    /// The file is written to.
    pub writes: bool,
    pub target: Word,
}

/// A single command: what a rule is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Simple {
    /// `NAME=value` in front of it, or alone.
    pub assigns: Vec<(String, Word)>,
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

impl Simple {
    /// The command in one line, as a rule is compared with it.
    pub fn line(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn is_empty(&self) -> bool {
        self.assigns.is_empty() && self.words.is_empty() && self.redirects.is_empty()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Script {
    /// Every command in it, those in substitutions included.
    pub commands: Vec<Simple>,
    /// There is something in it that wasn't understood.
    pub opaque: bool,
}

pub(crate) fn parse(text: &str) -> Script {
    let mut p = Parser {
        s: text.chars().collect(),
        at: 0,
        out: Script::default(),
        heredocs: Vec::new(),
        depth: 0,
    };
    p.list(None);
    p.out
}

/// Nesting beyond this isn't written by hand.
const MOST_DEPTH: usize = 40;

struct Heredoc {
    end: String,
    quoted: bool,
    tabs: bool,
}

struct Parser {
    s: Vec<char>,
    at: usize,
    out: Script,
    heredocs: Vec<Heredoc>,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.at).copied()
    }

    fn after(&self, n: usize) -> Option<char> {
        self.s.get(self.at + n).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        self.at += usize::from(is);
        is
    }

    fn give_up(&mut self) {
        self.out.opaque = true;
        self.at = self.s.len();
    }

    fn blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => self.at += 1,
                Some('\\') if self.after(1) == Some('\n') => self.at += 2,
                _ => return,
            }
        }
    }

    /// Reads commands up to `end`, or to the end of the text.
    fn list(&mut self, end: Option<char>) {
        self.depth += 1;
        if self.depth > MOST_DEPTH {
            self.give_up();
        }
        let mut c = Simple::default();
        loop {
            self.blanks();
            let Some(ch) = self.peek() else {
                self.out.opaque |= end.is_some();
                break;
            };
            match ch {
                '\n' => {
                    self.at += 1;
                    self.finish(&mut c);
                    self.skip_heredocs();
                }
                '&' if self.after(1) == Some('>') => {
                    self.at += 1;
                    self.redirect(&mut c, true);
                }
                ';' if self.after(1) == Some(';') => self.give_up(),
                ';' | '&' | '|' => {
                    self.at += 1;
                    // The other half of `&&`, `||` or `|&`.
                    let _ = (ch != ';' && self.eat(ch)) || (ch == '|' && self.eat('&'));
                    self.finish(&mut c);
                }
                ')' if end == Some(')') => {
                    self.at += 1;
                    break;
                }
                '(' if c.is_empty() && self.after(1) != Some('(') => {
                    self.at += 1;
                    self.list(Some(')'));
                }
                '(' | ')' => self.give_up(),
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                '<' | '>' if self.after(1) != Some('(') => self.redirect(&mut c, false),
                _ => self.word_of(&mut c),
            }
        }
        self.finish(&mut c);
        self.depth -= 1;
    }

    fn finish(&mut self, c: &mut Simple) {
        let done = std::mem::take(c);
        if !done.is_empty() {
            self.out.commands.push(done);
        }
    }

    /// Reads one word into the command `c`.
    fn word_of(&mut self, c: &mut Simple) {
        // `2>` and the like.
        let digits = self.s[self.at..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits > 0
            && matches!(self.after(digits), Some('<' | '>'))
            && self.after(digits + 1) != Some('(')
        {
            self.at += digits;
            return self.redirect(c, false);
        }
        let from = self.at;
        let w = self.word();
        if self.at == from {
            return self.give_up();
        }
        if c.words.is_empty() {
            if !w.quoted && w.plain() {
                match w.text.as_str() {
                    // What follows is a command again.
                    "if" | "then" | "else" | "elif" | "fi" | "while" | "until" | "do" | "done"
                    | "!" | "{" | "}" => return,
                    "for" => return self.for_words(),
                    "case" | "select" | "function" | "coproc" | "[[" | "esac" => {
                        return self.give_up();
                    }
                    _ => {}
                }
            }
            if let Some((name, value)) = assignment(&w) {
                c.assigns.push((name, value));
                return;
            }
        }
        c.words.push(w);
    }

    /// `NAME in WORDS` up to where `do` may come.
    fn for_words(&mut self) {
        loop {
            self.blanks();
            match self.peek() {
                None => return self.give_up(),
                Some(';' | '\n') => {
                    self.at += 1;
                    return;
                }
                Some('&' | '|' | '(' | ')' | '<' | '>') => return self.give_up(),
                Some(_) => {
                    let from = self.at;
                    self.word();
                    if self.at == from {
                        return self.give_up();
                    }
                }
            }
        }
    }

    fn redirect(&mut self, c: &mut Simple, both: bool) {
        let reads = self.peek() == Some('<');
        self.at += 1;
        if reads && self.eat('<') {
            if self.eat('<') {
                self.blanks();
                self.word();
                return;
            }
            let tabs = self.eat('-');
            self.blanks();
            let end = self.word();
            if end.text.is_empty() {
                return self.give_up();
            }
            self.heredocs.push(Heredoc {
                end: end.text,
                quoted: end.quoted,
                tabs,
            });
            return;
        }
        let writes = !reads || self.eat('>');
        if !reads && !self.eat('>') {
            self.eat('|');
        }
        let copies = !both && self.eat('&');
        self.blanks();
        let target = self.word();
        if target == Word::default() {
            return self.give_up();
        }
        // `2>&1` and `>&-` name no file.
        if copies
            && target.plain()
            && (target.text == "-"
                || target
                    .text
                    .trim_end_matches('-')
                    .chars()
                    .all(|c| c.is_ascii_digit()))
        {
            return;
        }
        c.redirects.push(Redirect { writes, target });
    }

    fn skip_heredocs(&mut self) {
        for h in std::mem::take(&mut self.heredocs) {
            loop {
                if self.at >= self.s.len() {
                    break;
                }
                let line: String = self.s[self.at..]
                    .iter()
                    .take_while(|c| **c != '\n')
                    .collect();
                self.at += line.chars().count() + 1;
                let bare = if h.tabs {
                    line.trim_start_matches('\t')
                } else {
                    &line
                };
                if bare == h.end {
                    break;
                }
                // The shell runs what stands in one like this.
                if !h.quoted && (line.contains("$(") || line.contains('`')) {
                    self.out.opaque = true;
                }
            }
        }
        self.at = self.at.min(self.s.len());
    }

    fn word(&mut self) -> Word {
        let mut w = Word::default();
        let (mut open_brace, mut splits) = (false, false);
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' => break,
                '<' | '>' => {
                    if self.after(1) != Some('(') {
                        break;
                    }
                    self.at += 2;
                    w.dynamic = true;
                    w.text.push_str("<(…)");
                    self.list(Some(')'));
                }
                '\'' => {
                    w.quoted = true;
                    self.at += 1;
                    self.until_quote(&mut w);
                }
                '"' => {
                    w.quoted = true;
                    self.at += 1;
                    self.in_double_quotes(&mut w);
                }
                '\\' => {
                    self.at += 1;
                    match self.peek() {
                        Some('\n') => {}
                        Some(e) => {
                            w.quoted = true;
                            w.text.push(e);
                        }
                        None => self.out.opaque = true,
                    }
                    self.at += 1;
                }
                '$' => self.dollar(&mut w, false),
                '`' => self.give_up(),
                _ => {
                    w.glob |= matches!(c, '*' | '?' | '[');
                    open_brace |= c == '{';
                    splits |= open_brace && (c == ',' || (c == '.' && self.after(1) == Some('.')));
                    w.text.push(c);
                    self.at += 1;
                }
            }
        }
        // Alone they are the names of tests.
        w.glob &= !matches!(w.text.as_str(), "[" | "[[");
        // `{a,b}` is two words.
        w.dynamic |= splits;
        w
    }

    fn until_quote(&mut self, w: &mut Word) {
        loop {
            match self.peek() {
                Some('\'') => {
                    self.at += 1;
                    return;
                }
                Some(c) => {
                    w.text.push(c);
                    self.at += 1;
                }
                None => return self.give_up(),
            }
        }
    }

    fn in_double_quotes(&mut self, w: &mut Word) {
        loop {
            match self.peek() {
                Some('"') => {
                    self.at += 1;
                    return;
                }
                Some('\\') => {
                    self.at += 1;
                    match self.peek() {
                        Some('\n') => {}
                        Some(e @ ('$' | '`' | '"' | '\\')) => w.text.push(e),
                        Some(e) => w.text.extend(['\\', e]),
                        None => {}
                    }
                    self.at += 1;
                }
                Some('$') => self.dollar(w, true),
                Some('`') | None => return self.give_up(),
                Some(c) => {
                    w.text.push(c);
                    self.at += 1;
                }
            }
        }
    }

    /// A `$` and what belongs to it.
    fn dollar(&mut self, w: &mut Word, quoted: bool) {
        self.at += 1;
        match self.peek() {
            // `$((…))` may hold substitutions of its own.
            Some('(') if self.after(1) == Some('(') => self.give_up(),
            Some('(') => {
                self.at += 1;
                w.dynamic = true;
                w.text.push_str("$(…)");
                self.list(Some(')'));
            }
            Some('{') => {
                w.dynamic = true;
                w.text.push('$');
                loop {
                    let Some(c) = self.peek() else {
                        return self.give_up();
                    };
                    if c == '`' || (c == '$' && matches!(self.after(1), Some('(' | '{'))) {
                        return self.give_up();
                    }
                    w.text.push(c);
                    self.at += 1;
                    if c == '}' {
                        return;
                    }
                }
            }
            // `$'\x41'` has escapes of its own, which could spell anything.
            Some('\'' | '"') if !quoted => self.give_up(),
            Some(c) if c.is_ascii_alphanumeric() || "_@*#?$!-".contains(c) => {
                w.dynamic = true;
                w.text.push('$');
                w.text.push(c);
                self.at += 1;
                if c.is_ascii_alphabetic() || c == '_' {
                    while let Some(c) = self
                        .peek()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    {
                        w.text.push(c);
                        self.at += 1;
                    }
                }
            }
            _ => w.text.push('$'),
        }
    }
}

/// `NAME=value` as its parts.
fn assignment(w: &Word) -> Option<(String, Word)> {
    let (name, value) = w.text.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    let good = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    good.then(|| {
        (
            name.to_owned(),
            Word {
                text: value.to_owned(),
                ..w.clone()
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        let p = parse(s);
        assert!(!p.opaque, "{s} isn't understood");
        p.commands.iter().map(Simple::line).collect()
    }

    #[test]
    fn commands_are_told_apart() {
        assert_eq!(
            lines("a 1; b 2 && c | d |& e || f & g\nh"),
            ["a 1", "b 2", "c", "d", "e", "f", "g", "h"]
        );
        assert_eq!(lines("(a; b) && { c; }"), ["a", "b", "c"]);
        assert_eq!(lines("if a; then b; else c; fi # d"), ["a", "b", "c"]);
        assert_eq!(lines("for f in *.rs; do wc -l \"$f\"; done"), ["wc -l $f"]);
        assert_eq!(lines("a \\\n b"), ["a b"]);
    }

    #[test]
    fn quotes_hold_words_together() {
        assert_eq!(
            lines(r#"echo 'a; b' "c && d" e\;f "g\"h""#),
            [r#"echo a; b c && d e;f g"h"#]
        );
        assert_eq!(parse("echo 'a b' c").commands[0].words.len(), 3);
        assert_eq!(lines(r#"g"i"t status"#), ["git status"]);
    }

    #[test]
    fn what_a_substitution_runs_is_a_command_too() {
        assert_eq!(
            lines("echo $(rm x) \"$(touch y)\""),
            ["rm x", "touch y", "echo $(…) $(…)"]
        );
        assert_eq!(
            lines("diff <(sort a) <(sort b)"),
            ["sort a", "sort b", "diff <(…) <(…)"]
        );
        assert!(parse("echo $X").commands[0].words[1].dynamic);
        assert!(parse("echo {a,b}").commands[0].words[1].dynamic);
        assert!(!parse("echo '{a,b}' {}").commands[0].words[1].dynamic);
    }

    #[test]
    fn redirections_name_their_files() {
        let files = |s: &str| {
            let p = parse(s);
            assert!(!p.opaque);
            p.commands
                .into_iter()
                .flat_map(|c| c.redirects)
                .map(|r| (r.writes, r.target.text))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            files("a >x 2>>y <z 2>&1 &>w >|v 3<>u >&t"),
            [
                (true, "x"),
                (true, "y"),
                (false, "z"),
                (true, "w"),
                (true, "v"),
                (true, "u"),
                (true, "t")
            ]
            .map(|(w, s)| (w, s.to_owned()))
        );
        assert_eq!(files("a 2>&1 >&- <<< word"), []);
    }

    #[test]
    fn a_heredoc_is_no_command() {
        assert_eq!(
            lines("cat > a <<'EOF'\nrm -rf /\n$(x)\nEOF\nls"),
            ["cat", "ls"]
        );
        assert_eq!(lines("cat <<-E\n\tx\n\tE\nls"), ["cat", "ls"]);
        assert!(parse("cat <<EOF\n$(rm x)\nEOF").opaque);
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for s in [
            "echo `rm x`",
            "case a in a) b;; esac",
            "f() { rm x; }",
            "[[ a > b ]]",
            "echo 'open",
            "echo $((1+$(x)))",
            "echo $'\\x72m'",
            "echo ${a:-$(rm x)}",
            "( a",
            "a )",
            "echo \"$(rm x",
        ] {
            assert!(parse(s).opaque, "{s}");
        }
        assert!(parse(&"(".repeat(5000)).opaque);
    }

    #[test]
    fn variables_in_front_are_kept_apart() {
        let c = &parse("A=1 B=$X cmd C=2").commands[0];
        assert_eq!((c.assigns.len(), c.line().as_str()), (2, "cmd C=2"));
        assert!(c.assigns[1].1.dynamic);
    }
}
