//! A reader of the part of bash that commands are usually written in.

use std::ops::Range;

/// One word as the shell would see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    /// Its text without quotes; what is only known when it runs stands as it was written.
    pub text: String,
    /// It holds a variable, a substitution or braces.
    pub dynamic: bool,
    /// It holds an unquoted `*`, `?` or `[`.
    pub glob: bool,
    /// The variables in it, `$NAME` or `${NAME}`.
    pub vars: Vec<Var>,
    /// Some of it is only known when it runs, and is not one of `vars`: `$(…)`, `<(…)` or `$1`.
    pub runs: bool,
    /// It holds `{a,b}` or `{1..3}`.
    pub braces: bool,
    /// Some of it is in quotes.
    pub quoted: bool,
    /// It says what a search leaves out, so what it names isn't read.
    pub spares: bool,
    /// The commands whose output stands in it, by where they are in the script: `$(…)`.
    pub from: Vec<Range<usize>>,
}

/// A variable in the text of a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Var {
    pub name: String,
    /// Where it stands in the word's text.
    pub at: Range<usize>,
    /// It is in double quotes, so that it stays one word.
    pub quoted: bool,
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
    /// The commands whose output it is given by a pipe, by where they are in the script.
    pub input: Option<Range<usize>>,
    /// It is given a text that stands in the script, or something else in place of a file or a pipe.
    pub given: bool,
    /// What it says went wrong goes where its output goes.
    pub errors: bool,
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

#[derive(Clone, Debug, Default)]
pub(crate) struct Script {
    /// Every command in it, those in substitutions included.
    pub commands: Vec<Simple>,
    /// The variables that `for` sets, and to what.
    pub loops: Vec<(String, Vec<Word>)>,
    /// There is something in it that wasn't understood.
    pub opaque: bool,
    /// It may go on without an end, or in the background, or prints what isn't looked at here.
    pub loose: bool,
    /// It begins with `cd` and `&&`, so all that comes after runs there.
    pub goes_first: bool,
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
    p.out.goes_first &= text.trim_start().starts_with("cd ");
    for c in &mut p.out.commands {
        spare(&mut c.words);
    }
    p.out
}

/// Marks what tells a search to leave something out. Only words that can't be taken for the name of
/// a file with that text count: `--exclude .env` with a blank isn't one of them.
fn spare(words: &mut [Word]) {
    let name = words.first().map(|w| w.text.clone()).unwrap_or_default();
    let mut before = String::new();
    for w in &mut words[..] {
        let t = w.text.as_str();
        let begins = |all: &[&str]| all.iter().any(|o| t.starts_with(o));
        w.spares = !w.dynamic
            && match name.as_str() {
                "grep" | "egrep" | "fgrep" | "diff" => begins(&["--exclude=", "--exclude-dir="]),
                "rg" => {
                    let glob = matches!(before.as_str(), "-g" | "--glob" | "--iglob");
                    (glob && t.starts_with('!')) || begins(&["-g!", "--glob=!", "--iglob=!"])
                }
                "git" => begins(&[":!", ":^", ":(exclude)", ":(top,exclude)"]),
                "find" => matches!(before.as_str(), "-name" | "-iname" | "-path"),
                "fd" => matches!(before.as_str(), "-E" | "--exclude") || begins(&["--exclude="]),
                "ls" => before == "-I" || begins(&["--ignore="]),
                _ => false,
            };
        before = w.text.clone();
    }
}

/// Nesting beyond this isn't written by hand.
pub(super) const MOST_DEPTH: usize = 40;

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

    /// Whether the line goes on right here, which joins what is on both sides of it. It is only
    /// understood between words.
    fn joined(&self) -> bool {
        self.peek() == Some('\\') && self.after(1) == Some('\n')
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
        // Where the pipeline that is being read begins.
        let mut start = self.out.commands.len();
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
                    start = self.out.commands.len();
                }
                '&' if self.after(1) == Some('>') => {
                    self.at += 1;
                    self.redirect(&mut c, true);
                }
                ';' if self.after(1) == Some(';') => self.give_up(),
                ';' | '&' | '|' => {
                    self.at += 1;
                    // The other half of `&&`, `||` or `|&`.
                    let twice = ch != ';' && self.eat(ch);
                    let pipe = ch == '|' && !twice;
                    c.errors |= pipe && self.eat('&');
                    self.out.loose |= ch == '&' && !twice;
                    self.out.goes_first |= ch == '&'
                        && twice
                        && self.depth == 1
                        && self.out.commands.is_empty()
                        && c.redirects.is_empty();
                    // After `done` or `}` it could be any of what came before.
                    if c.words.is_empty() {
                        start = 0;
                    }
                    self.finish(&mut c);
                    let now = self.out.commands.len();
                    if pipe {
                        c.input = Some(start..now);
                    } else {
                        start = now;
                    }
                }
                ')' if end == Some(')') => {
                    self.at += 1;
                    // The text of a heredoc would come after what it belongs to.
                    if !self.heredocs.is_empty() {
                        self.give_up();
                    }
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

    /// The commands of a substitution. A heredoc that waits for the end of the line goes on after
    /// it, however many lines there are within.
    fn within(&mut self) {
        if !self.heredocs.is_empty() {
            self.give_up();
        }
        self.list(Some(')'));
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
                    "if" | "then" | "else" | "elif" | "fi" | "do" | "done" | "!" | "{" | "}" => {
                        return;
                    }
                    "while" | "until" => {
                        self.out.loose = true;
                        return;
                    }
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
        let mut words = Vec::new();
        loop {
            self.blanks();
            match self.peek() {
                None => return self.give_up(),
                // What a heredoc holds would come here.
                Some('\n') if !self.heredocs.is_empty() => return self.give_up(),
                Some(';' | '\n') => {
                    self.at += 1;
                    break;
                }
                Some('&' | '|' | '(' | ')' | '<' | '>' | '#') => return self.give_up(),
                Some(_) => {
                    let from = self.at;
                    let w = self.word();
                    if self.at == from {
                        return self.give_up();
                    }
                    words.push(w);
                }
            }
        }
        if words.len() < 2 || !words[0].plain() || !words[1].plain() || words[1].text != "in" {
            return self.give_up();
        }
        let name = words.remove(0).text;
        words.remove(0);
        self.out.loops.push((name, words));
    }

    fn redirect(&mut self, c: &mut Simple, both: bool) {
        let reads = self.peek() == Some('<');
        self.at += 1;
        let operator = self.s[self.at..]
            .iter()
            .take_while(|c| "<>&|-".contains(**c))
            .count();
        self.out.opaque |=
            self.after(operator) == Some('\\') && self.after(operator + 1) == Some('\n');
        if reads && self.eat('<') {
            c.given = true;
            if self.eat('<') {
                self.blanks();
                self.out.loose |= self.word().dynamic;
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
            c.errors |= target.text != "-";
            // It is given nothing, or what nobody looks for here.
            c.given |= reads;
            return;
        }
        c.redirects.push(Redirect { writes, target });
    }

    fn skip_heredocs(&mut self) {
        for h in std::mem::take(&mut self.heredocs) {
            loop {
                if self.at >= self.s.len() {
                    self.out.opaque = true;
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
                if h.quoted {
                    continue;
                }
                // The shell runs or works out what stands in one like this, and joins its lines.
                if ["$(", "${", "$[", "`"].iter().any(|s| line.contains(s)) || line.ends_with('\\')
                {
                    self.out.opaque = true;
                }
                self.out.loose |= line.contains('$');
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
                        // `{NAME}>FILE` sets a variable.
                        self.out.opaque |= w.text.starts_with('{') && w.text.ends_with('}');
                        break;
                    }
                    self.at += 2;
                    w.dynamic = true;
                    w.runs = true;
                    w.text.push_str("<(…)");
                    self.within();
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
                        Some('\n') => self.out.opaque = true,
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
        w.braces = splits;
        w
    }

    fn until_quote(&mut self, w: &mut Word) {
        loop {
            match self.peek() {
                // Whether a heredoc begins here isn't worth knowing.
                Some('\n') if !self.heredocs.is_empty() => return self.give_up(),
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
                Some('\n') if !self.heredocs.is_empty() => return self.give_up(),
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
        self.out.opaque |= self.joined();
        match self.peek() {
            // `$((…))` may hold substitutions of its own.
            Some('(') if self.after(1) == Some('(') => self.give_up(),
            Some('(') => {
                self.at += 1;
                w.dynamic = true;
                w.runs = true;
                w.text.push_str("$(…)");
                let from = self.out.commands.len();
                self.within();
                w.from.push(from..self.out.commands.len());
            }
            // Anything but `${NAME}` may work something out, and that can run commands.
            Some('{') => {
                let name = self.name(1);
                if name.is_empty() || self.after(1 + name.len()) != Some('}') {
                    return self.give_up();
                }
                self.at += name.len() + 2;
                self.variable(w, name, quoted, true);
            }
            // An older way to write `$((…))`.
            Some('[') => self.give_up(),
            // `$'\x41'` has escapes of its own, which could spell anything.
            Some('\'' | '"') if !quoted => self.give_up(),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let name = self.name(0);
                self.at += name.len();
                self.variable(w, name, quoted, false);
            }
            Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(c) => {
                w.dynamic = true;
                w.runs = true;
                w.text.extend(['$', c]);
                self.at += 1;
            }
            _ => w.text.push('$'),
        }
    }

    /// The name of a variable that begins `skip` characters from here.
    fn name(&self, skip: usize) -> String {
        let rest = self.s.get(self.at + skip..).unwrap_or_default();
        if rest.first().is_some_and(char::is_ascii_digit) {
            return String::new();
        }
        rest.iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
            .collect()
    }

    fn variable(&mut self, w: &mut Word, name: String, quoted: bool, braced: bool) {
        self.out.opaque |= self.joined();
        w.dynamic = true;
        let from = w.text.len();
        if braced {
            w.text.push_str(&format!("${{{name}}}"));
        } else {
            w.text.push_str(&format!("${name}"));
        }
        w.vars.push(Var {
            name,
            at: from..w.text.len(),
            quoted,
        });
    }
}

/// `NAME=value` as its parts.
fn assignment(w: &Word) -> Option<(String, Word)> {
    let (left, value) = w.text.split_once('=')?;
    let name = left.strip_suffix('+').unwrap_or(left);
    let good = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !good {
        return None;
    }
    let before = left.len() + 1;
    let mut v = Word {
        text: value.to_owned(),
        ..w.clone()
    };
    for x in &mut v.vars {
        x.at = x.at.start - before..x.at.end - before;
    }
    // What it is added to isn't known here.
    v.runs |= name != left;
    v.dynamic |= name != left;
    Some((name.to_owned(), v))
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
        let w = &parse("cat \"a/$b\"${c}d").commands[0].words[1];
        let vars: Vec<_> = w.vars.iter().map(|v| &w.text[v.at.clone()]).collect();
        assert_eq!((w.text.as_str(), vars), ("a/$b${c}d", vec!["$b", "${c}"]));
        assert!(w.vars[0].quoted && !w.vars[1].quoted && !w.runs);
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
            "echo ${a@P}",
            "echo ${a[b]}",
            "echo ${!a}",
            "echo ${a:b}",
            "echo $[a]",
            "echo \"$[a]\"",
            "echo \"$\\\n(rm x)\"",
            "echo $\\\n(rm x)",
            "cat <<EOF\n$\\\n(rm x)\nEOF",
            "cat <<EOF\nE\\\nOF\nrm x\nEOF",
            "cat <<EOF\na \\\nEOF\ncat <<'X'\nEOF\nrm x\nX",
            "cat <<EOF\n${a[b]}\nEOF",
            "cat <<EOF\n$[a]\nEOF",
            "cat <<EOF\nnever ends",
            "cat <<EOF 'a\nEOF\nrm x'\nEOF",
            "echo $(cat <<EOF)\nrm x\nEOF",
            "for a in b # '\ndo rm x; done #'",
            "for a do rm x; done",
            "cat {PATH}>/dev/null",
            "cat <<\\\n-E\n\tE\nE",
            "echo \"$HO\\\nME\"",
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
