//! Cutting and counting.

use crate::pastes::without_pastes;

/// `s` cut to at most `max` characters, with `…` in place of what went.
pub fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_owned(),
    }
}

/// The first line of `s`, cut to `max` characters; `…` also marks further lines. For what was
/// pasted a word stands in it.
pub fn first_line(s: &str, max: usize) -> String {
    let s = without_pastes(s);
    let t = s.trim();
    let Some((head, _)) = t.split_once('\n') else {
        return cut(t, max);
    };
    let head = cut(head.trim_end(), max);
    if head.ends_with('…') {
        head
    } else {
        format!("{head} …")
    }
}

/// `950`, `12.3k`, `1.2M`.
pub fn count(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let (unit, mark) = if n < 1_000_000 {
        (1000, "k")
    } else {
        (1_000_000, "M")
    };
    let (whole, tenth) = (n / unit, n % unit * 10 / unit);
    if whole >= 100 || tenth == 0 {
        format!("{whole}{mark}")
    } else {
        format!("{whole}.{tenth}{mark}")
    }
}

/// Thousandths of a credit as credits: `0.04`, `1.5` or `120`.
pub fn credits(milli: u64) -> String {
    let c = milli as f64 / 1000.0;
    match milli {
        0..10_000 => format!("{c:.2}"),
        10_000..100_000 => format!("{c:.1}"),
        _ => format!("{c:.0}"),
    }
}

/// `0.3s`, `42s`, `3m 05s`, `1h 02m`.
pub fn duration(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..10 => format!("{s}.{}s", ms % 1000 / 100),
        10..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

/// How long ago that was, as people say it.
pub fn ago(ms: u64) -> String {
    let (n, of) = match ms / 60_000 {
        0 => return "just now".to_owned(),
        m @ 1..60 => (m, "minute"),
        m @ 60..2880 => (m / 60, "hour"),
        m => (m / 1440, "day"),
    };
    format!("{} ago", plural(n as usize, of))
}

/// `45s`, `10m`, `1h 30m`: a time that was picked, and so is mostly a whole number of something.
pub fn span(seconds: u64) -> String {
    let parts = [
        (seconds / 86_400, "d"),
        (seconds % 86_400 / 3600, "h"),
        (seconds % 3600 / 60, "m"),
        (seconds % 60, "s"),
    ];
    let said = parts.iter().filter(|p| p.0 > 0);
    said.map(|(n, unit)| format!("{n}{unit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `one file`, `2 files`: `n` with its noun.
pub fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// An amount of data, such as `640 kB` or `1.2 GB`.
pub fn bytes(n: u64) -> String {
    let (unit, name) = match n {
        0..1000 => return plural(n as usize, "byte"),
        1000..1_000_000 => (1000, "kB"),
        1_000_000..1_000_000_000 => (1_000_000, "MB"),
        _ => (1_000_000_000, "GB"),
    };
    let (whole, tenth) = (n / unit, n % unit * 10 / unit);
    if whole >= 10 || tenth == 0 {
        format!("{whole} {name}")
    } else {
        format!("{whole}.{tenth} {name}")
    }
}

/// `path` with the home directory written `~`.
pub fn tilde(path: &str, home: &str) -> String {
    if home.len() < 2 {
        return path.to_owned();
    }
    match path.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// At most the first `max` bytes of `s`, up to the end of a line, saying so when more follows.
pub fn cut_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let head = &s[..s.floor_char_boundary(max)];
    let end = head.rfind('\n').unwrap_or(head.len());
    format!(
        "{}\n… {} more bytes",
        &head[..end],
        count((s.len() - end) as u64)
    )
}

/// Runs of white space as one space.
pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a rule lets through, as people write it.
pub fn plain_rule(rule: &str) -> String {
    if let Some((tool, of)) = rule.split_once('(').filter(|r| r.1.ends_with(')')) {
        let of = &of[..of.len() - 1];
        let of = match of.strip_suffix(":*") {
            Some(begins) => format!("{begins} \u{2026}"),
            None => first_line(of, 200),
        };
        return if tool == "bash" {
            of
        } else {
            format!("{tool} {of}")
        };
    }
    match rule.split_once('/') {
        Some(("*", "*")) => "every tool of every server".to_owned(),
        Some((server, "*")) => format!("the tools of {server}"),
        Some((server, tool)) => format!("{tool} of {server}"),
        None => rule.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_times_are_short() {
        assert_eq!(
            [count(950), count(12_340), count(1_200_000), count(400_000)],
            ["950", "12.3k", "1.2M", "400k"]
        );
        assert_eq!(
            [
                duration(340),
                duration(42_000),
                duration(185_000),
                duration(3_720_000)
            ],
            ["0.3s", "42s", "3m 05s", "1h 02m"]
        );
        assert_eq!(
            [
                ago(9_000),
                ago(60_000),
                ago(7_300_000),
                ago(626 * 3_600_000)
            ],
            ["just now", "1 minute ago", "2 hours ago", "26 days ago"]
        );
        assert_eq!(
            [span(90), span(600), span(5400), span(86_400)],
            ["1m 30s", "10m", "1h 30m", "1d"]
        );
    }

    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!(cut("häuser", 2), "hä…");
        assert_eq!(first_line("one\ntwo", 9), "one …");
        assert_eq!(cut_bytes("aé\nbb", 3), "aé\n… 3 more bytes");
        assert_eq!(tilde("/home/me/x", "/home/me"), "~/x");
        assert_eq!(tilde("/home/me2", "/home/me"), "/home/me2");
    }
}
