//! What another program's setup says, told without the keys that stand in it.

pub(super) const COVER: &str = "•••";

/// A line in which nothing that looks like a key can be read. It covers too much rather than too
/// little, for it is only there to be looked at.
pub(crate) fn covered(text: &str) -> String {
    let mut out = String::new();
    // What comes next is the value of something that is to be covered.
    let mut next = Next::Plain;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '"' || c == '\'' {
            // One in a word is only in the way: `it's`.
            let end = rest[1..].find(c).map(|at| at + 1);
            let inner = end.map(|e| &rest[1..e]);
            match (inner, next) {
                (Some(inner), Next::Key | Next::Who) => {
                    out.push(c);
                    out.push_str(&value(inner, next));
                    out.push(c);
                    rest = &rest[inner.len() + 2..];
                    next = Next::Plain;
                }
                _ => {
                    out.push(c);
                    rest = &rest[1..];
                }
            }
            continue;
        }
        if c.is_whitespace() || APART.contains(c) {
            // `KEY= x` has no value, and in JSON a blank comes before it.
            if "=,;|&{[(".contains(c) || (c == '\n' && !out.trim_end().ends_with(':')) {
                next = if c == '=' { next } else { Next::Plain };
            }
            if c == '=' && rest[1..].starts_with(char::is_whitespace) {
                next = Next::Plain;
            }
            out.push(if c.is_whitespace() { ' ' } else { c });
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let whole = rest.find(|c: char| c.is_whitespace() || "\"'<>|`".contains(c));
        let whole = &rest[..whole.unwrap_or(rest.len())];
        if let Some(said) = address(whole).filter(|_| next == Next::Plain) {
            out.push_str(&said);
            rest = &rest[whole.len()..];
            continue;
        }
        let end = whole.find(|c| APART.contains(c)).unwrap_or(whole.len());
        // A value may have these in it, too.
        let word = match next {
            Next::Plain => &whole[..end],
            _ if whole.starts_with("${") => whole,
            _ => whole.trim_end_matches([',', ';', ')', ']', '}']),
        };
        if word.is_empty() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        rest = &rest[word.len()..];
        let low = word.to_lowercase();
        let kind = ["basic", "bearer", "token"].contains(&low.as_str());
        if kind && rest.starts_with(' ') {
            next = Next::Key;
            out.push_str(word);
            continue;
        }
        match next {
            Next::Plain => out.push_str(&plain(word)),
            _ => out.push_str(&value(word, next)),
        }
        next = Next::Plain;
        let then = rest.chars().next().unwrap_or(' ');
        let option = word.starts_with('-');
        if ["-u", "--user", "--proxy-user", "-U"].contains(&word) {
            next = Next::Who;
        } else if word == "-p" && is_said(rest.trim_start()) {
            next = Next::Key;
        } else if hides(&low) && (option || "=:\"'".contains(then)) {
            next = Next::Key;
            // The end of a name in quotes, as in JSON.
            if let Some(q) = rest.chars().next().filter(|c| "\"'".contains(*c)) {
                if rest[1..].trim_start().starts_with([':', '=']) {
                    out.push(q);
                    rest = &rest[1..];
                } else if !option {
                    next = Next::Plain;
                }
            }
        }
    }
    out
}

const APART: &str = "=:,;{}[]()<>|&`";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Plain,
    Key,
    /// `NAME:PASSWORD`, or only a name.
    Who,
}

/// Whether what comes after `-p` may be a password. It is a port, a folder or another option as well.
fn is_said(rest: &str) -> bool {
    let word = rest.split_whitespace().next().unwrap_or_default();
    let bare = word.trim_matches(['"', '\'']);
    !(bare.is_empty()
        || bare.starts_with('-')
        || bare.contains('/')
        || bare.chars().all(|c| c.is_ascii_digit() || ":.".contains(c)))
}

/// Whether what goes by this name isn't for everybody to read.
fn hides(name: &str) -> bool {
    const PARTS: [&str; 11] = [
        "auth",
        "cookie",
        "cred",
        "dsn",
        "jwt",
        "key",
        "pass",
        "pwd",
        "secret",
        "signature",
        "token",
    ];
    let bare = name.trim_start_matches('-');
    PARTS.iter().any(|p| bare.contains(p)) || ["pat", "sig"].iter().any(|e| bare.ends_with(e))
}

fn value(text: &str, next: Next) -> String {
    let named = |t: &str| {
        let t = t
            .strip_prefix("${")
            .map_or(t.strip_prefix('$'), |t| t.strip_suffix('}'));
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        t.is_some_and(|t| !t.is_empty() && t.chars().all(part))
    };
    let (kind, rest) = text.split_once(' ').unwrap_or(("", text));
    let kind_is = ["basic", "bearer", "token"].contains(&kind.to_lowercase().as_str());
    match next {
        _ if text.is_empty() || text.starts_with('*') || named(text) => text.to_owned(),
        Next::Key if kind_is && named(rest) => text.to_owned(),
        Next::Key if kind_is => format!("{kind} {COVER}"),
        Next::Who => match text.split_once(':') {
            Some((who, _)) => format!("{who}:{COVER}"),
            None => plain(text),
        },
        _ => COVER.to_owned(),
    }
}

/// A word by itself, unless it looks like a key.
fn plain(word: &str) -> String {
    const BEGIN: [&str; 14] = [
        "AIza",
        "AKIA",
        "eyJ",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "rk_",
        "sk-",
        "sk_",
        "xox",
    ];
    let parts = word.split('/').map(|p| {
        if BEGIN.iter().any(|b| p.starts_with(b)) || is_random(p) {
            COVER
        } else {
            p
        }
    });
    parts.collect::<Vec<_>>().join("/")
}

/// Whether somebody rolled dice for it.
fn is_random(word: &str) -> bool {
    let runs = || word.split(|c: char| !c.is_ascii_alphanumeric());
    let longest = runs().max_by_key(|r| r.len()).unwrap_or_default();
    let digit = longest.contains(|c: char| c.is_ascii_digit());
    let letter = longest.contains(|c: char| c.is_ascii_alphabetic());
    let hex = |r: &str| r.chars().all(|c| c.is_ascii_hexdigit());
    let uuid = runs().map(str::len).eq([8, 4, 4, 4, 12]) && runs().all(hex);
    uuid || longest.len() >= 32 || (longest.len() >= 16 && digit && letter)
}

/// An address with its host and the way there, if the word is or holds one: a key may stand before the
/// host, behind it, or be a part of either.
fn address(word: &str) -> Option<String> {
    let (scheme, rest) = match word.split_once("://") {
        Some((s, r))
            if s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) =>
        {
            (format!("{s}://"), r)
        }
        Some(_) => return None,
        // `me:pass@host`
        None => {
            let (who, rest) = word.split_once('@')?;
            let fine = who.contains(':') && !who.contains(['=', '{', '(']);
            return fine.then(|| format!("{COVER}@{}", all_plain(rest)));
        }
    };
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (at, more) = rest.split_at(end);
    let host = at.split('/').next().unwrap_or_default();
    let (who, bare) = match host.rsplit_once('@') {
        Some((_, h)) => (format!("{COVER}@"), h),
        None => (String::new(), host),
    };
    let host = bare
        .split('.')
        .map(|l| if is_random(l) { COVER } else { l });
    let host = host.collect::<Vec<_>>().join(".");
    let path = all_plain(&at[at.find('/').unwrap_or(at.len())..]);
    let more = if more.len() > 1 { COVER } else { "" };
    Some(format!("{scheme}{who}{host}{path}{more}"))
}

fn all_plain(path: &str) -> String {
    let mut hidden = false;
    let one = |p: &str| {
        let out = if hidden && !p.is_empty() {
            COVER.to_owned()
        } else {
            plain(p)
        };
        hidden = ["key", "token", "secret", "bot"].contains(&p.to_lowercase().as_str());
        out
    };
    path.split('/').map(one).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_can_be_read() {
        for line in [
            "x --config '{\"apiKey\": \"HUSH\", \"a\": 1}'",
            "x --config '{\"apiKey\":\"HUSH HUSH\"}'",
            "x --config={\"token\":\"HUSH\"}",
            "x --url=https://me:HUSH@h.example/a?b=HUSH&c=HUSH",
            "x --url=https://h.example/mcp?key=HUSH",
            "https://h.example/mcp#HUSH",
            "https://hooks.example/services/T000/HUSHb0c1d2e3f4a5b6c7d8/x",
            "https://h.example/token/HUSH/x",
            "https://api.example/bot/HUSH",
            "curl -s x\nAPI_KEY=HUSH node s.js",
            "cd x;API_KEY=HUSH node s.js",
            "x --pass HUSH --other",
            "x --pass \"HUSH HUSH\" y",
            "x --password='HUSH HUSH' y",
            "x -u me:HUSH y",
            "x --user 'me:HUSH HUSH' y",
            "x --credentials HUSH",
            "x --header 'Authorization: Bearer HUSH' y",
            "x -H \"X-Api-Key: HUSH\" y",
            "x -H Authorization:HUSH y",
            "x --api-key=HUSH,HUSH y",
            "x --api-key HUSH=HUSH:HUSH y",
            "psql me:HUSH@db.example/x",
            "x sk-HUSH ghp_HUSH eyJHUSH",
            "x HUSH0123456789abcdef",
            "DB_PWD=\"HUSH\" x",
            "export SECRET=HUSH && x",
            "x --token ${T:-HUSH}",
            "x --cookie \"a=HUSH; b=HUSH\"",
        ] {
            let got = covered(line);
            assert!(
                !got.contains("HUSH") && got.contains(COVER),
                "{line}: {got}"
            );
            assert_eq!(covered(&got), got, "{line}");
        }
    }

    #[test]
    fn the_rest_can() {
        for line in [
            "npx -y @modelcontextprotocol/server-filesystem /home/me/projects",
            "node ${KB_DIR}/s.js --port 8080 --verbose",
            "docker run -i --rm ghcr.io/github/github-mcp-server:0.4.1",
            "https://api.githubcopilot.com/mcp/",
            "bash -c 'cd a && ./b.sh | tee c'",
            "x --token $TOKEN --other y",
            "x --token ${TOKEN}",
            "x -H \"Authorization: Bearer ${T}\"",
            "git push:*",
            "it's a server isn't it",
            "git@github.com:me/x.git",
        ] {
            assert_eq!(covered(line), line);
        }
        let shown = covered("https://h.example/a/b?key=x --url https://u:p@h.example/x");
        assert_eq!(
            shown,
            "https://h.example/a/b••• --url https://•••@h.example/x"
        );
    }
}
