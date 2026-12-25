//! Definitions found line by line, for code in languages that nothing here reads as such: a word
//! that starts one, then its name.

use serde::{Deserialize, Serialize};

/// A function, a type or a constant, as review-base's page takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    pub name: String,
    pub qualified: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub end: u32,
}

fn keywords(path: &str) -> &'static [&'static str] {
    let end = path.rsplit_once('.').map_or("", |p| p.1);
    match end {
        "java" | "kt" | "cs" | "swift" | "scala" => &[
            "class",
            "interface",
            "enum",
            "struct",
            "record",
            "protocol",
            "object",
            "fun",
            "func",
            "def",
        ],
        "zig" => &["fn", "const", "var"],
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => {
            &["struct", "class", "enum", "union", "namespace", "#define"]
        }
        "rb" => &["def", "class", "module"],
        "php" => &["function", "class", "interface", "trait", "const"],
        "lua" => &["function"],
        "sh" | "bash" => &["function"],
        "ex" | "exs" => &["def", "defp", "defmodule"],
        "proto" => &["message", "enum", "service", "rpc"],
        "bzl" => &["def"],
        _ => &[],
    }
}

pub fn reads(path: &str) -> bool {
    !keywords(path).is_empty()
}

fn named(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name that a line defines, and by which word.
fn defined<'a>(line: &'a str, words: &[&'static str]) -> Option<(&'static str, &'a str)> {
    let start = line.trim_start();
    if ["//", "*", "--", "/*"].iter().any(|c| start.starts_with(c)) {
        return None;
    }
    let mut rest = start;
    // What may stand before the word: `public static class A`.
    for _ in 0..6 {
        let end = rest.find(char::is_whitespace)?;
        let (word, after) = rest.split_at(end);
        if let Some(w) = words.iter().find(|w| **w == word) {
            let after = after.trim_start();
            // The one of an object, as in Ruby's `def self.make`, and what it belongs to.
            let after = after.strip_prefix("self.").unwrap_or(after);
            let mut name = &after[..after.find(|c| !named(c) && c != '.').unwrap_or(after.len())];
            if let Some((_, last)) = name.rsplit_once('.') {
                name = last;
            }
            return (!name.is_empty()).then_some((*w, name));
        }
        if !word.chars().all(|c| named(c) || "@()<>,\"[]".contains(c)) {
            return None;
        }
        rest = after.trim_start();
    }
    None
}

pub fn scan(path: &str, text: &str) -> Vec<Symbol> {
    let words = keywords(path);
    let lines = text.lines().enumerate();
    let found = lines.filter_map(|(i, line)| {
        let (kind, name) = defined(line, words)?;
        // `class A;` only says that there is one.
        if line.trim_end().ends_with(';') && ["struct", "class", "enum"].contains(&kind) {
            return None;
        }
        let function = ["fn", "fun", "func", "def", "defp", "function", "rpc"].contains(&kind);
        Some(Symbol {
            name: name.to_owned(),
            qualified: name.to_owned(),
            kind: if function { "function" } else { kind }.to_owned(),
            file: path.to_owned(),
            line: i as u32 + 1,
            end: i as u32 + 1,
        })
    });
    found.collect()
}
