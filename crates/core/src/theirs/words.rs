//! The files with instructions that a program reads and cheaphand doesn't by itself.

use std::path::{Path, PathBuf};

use super::{Theirs, Tool};
use crate::place::Place;
use crate::skills::Front;

/// A folder of instructions, some of which are for some files only.
pub(crate) struct Folder {
    pub at: PathBuf,
    /// How the names of its files end.
    pub end: &'static str,
    pub kind: Kind,
}

/// How a file says what it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A list of patterns under this key.
    Paths(&'static str),
    /// With a `trigger`, as Antigravity's rules have it.
    Trigger,
}

/// What a file is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scope {
    All,
    Some(String),
    /// Nobody reads it by itself.
    Never,
}

impl Kind {
    pub fn scope(self, front: &Front) -> Scope {
        let patterns = |key: &str| {
            let all = front.words(key).join(", ");
            if all.is_empty() || ["**", "**/*", "*"].contains(&all.as_str()) {
                Scope::All
            } else {
                Scope::Some(all)
            }
        };
        match self {
            Self::Paths(key) => patterns(key),
            Self::Trigger => match front.get("trigger").as_str() {
                "glob" => match patterns("globs") {
                    Scope::All => patterns("glob"),
                    some => some,
                },
                "manual" => Scope::Never,
                "model_decision" => Scope::Some(front.get("description")),
                _ => Scope::All,
            },
        }
    }
}

#[derive(Default)]
pub(crate) struct Words {
    pub files: Vec<PathBuf>,
    pub folders: Vec<Folder>,
}

impl Words {
    fn folder(&mut self, at: PathBuf, end: &'static str, kind: Kind) {
        self.folders.push(Folder { at, end, kind });
    }
}

impl Theirs {
    /// The user's own for all projects.
    pub fn words(&self, tool: Tool) -> Words {
        let mut out = Words::default();
        match tool {
            Tool::Copilot => {
                out.files.push(self.copilot.join("copilot-instructions.md"));
                let at = self.copilot.join("instructions");
                out.folder(at, ".instructions.md", Kind::Paths("applyTo"));
            }
            Tool::Claude => {
                out.files.push(self.claude.join("CLAUDE.md"));
                out.folder(self.claude.join("rules"), ".md", Kind::Paths("paths"));
            }
            Tool::Agy => {
                let config = self.gemini.join("config");
                for d in [&self.gemini, &config] {
                    out.files
                        .extend(["AGENTS.md", "GEMINI.md"].map(|f| d.join(f)));
                }
                out.folder(config.join("rules"), ".md", Kind::Trigger);
            }
        }
        out
    }
}

/// What a project has for `tool` alone. The rest is read there in any case.
pub(crate) fn words_of_project(tool: Tool, p: &Place) -> Words {
    let mut out = Words::default();
    if tool == Tool::Agy {
        out.files = p.folders().map(|d: &Path| d.join("GEMINI.md")).collect();
        let own = p.root().join(".agents");
        out.files
            .extend(["AGENTS.md", "GEMINI.md"].map(|f| own.join(f)));
        out.folder(own.join("rules"), ".md", Kind::Trigger);
    }
    out
}
