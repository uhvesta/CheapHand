//! Where a session runs, and the instructions that are kept there.

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::shell::{Here, Look, brings_keys};
use crate::theirs::Tool;
use crate::worktree::main_repository;

#[derive(Debug, Clone, Default)]
pub struct Place {
    pub cwd: PathBuf,
    /// The root of the Git repository around `cwd`, if there is one.
    pub repository: Option<PathBuf>,
    /// The repository that this one is a worktree of, or else the same as [`Place::root`]. Trust and
    /// the project's rules go by it.
    pub main: PathBuf,
    pub trusted: bool,
}

/// What a project may hold that trust would load, besides instructions.
const OF_PROJECTS: [&str; 14] = [
    ".github/instructions",
    ".claude/rules",
    ".mcp.json",
    ".github/mcp.json",
    ".vscode/mcp.json",
    ".agents/skills",
    ".github/skills",
    ".claude/skills",
    ".cheaphand",
    ".github/agents",
    ".claude/agents",
    ".github/prompts",
    ".claude/commands",
    ".github/hooks",
];

impl Place {
    pub fn find(c: &Config, cwd: &Path) -> Self {
        let repository = cwd
            .ancestors()
            .find(|d| d.join(".git").exists())
            .map(Path::to_owned);
        let root = repository.as_deref().unwrap_or(cwd);
        let main = main_repository(root);
        // Not `cwd` alone: whoever may write above it can make that the root of a repository.
        let trusted = c.trusts(root) || c.trusts(&main);
        Self {
            cwd: cwd.to_owned(),
            repository,
            main,
            trusted,
        }
    }

    /// The repository, or the folder itself without one.
    pub fn root(&self) -> &Path {
        self.repository.as_deref().unwrap_or(&self.cwd)
    }

    /// Whether `file`, one of the project's with words for the model, is or leads to one that keys
    /// are kept in, or into cheaphand's own folder. A `git pull` can bring such a link, and words are
    /// read unasked.
    pub(crate) fn leaks(&self, c: &Config, file: &Path) -> bool {
        let look = Look::default();
        let here = Here {
            cwd: self.root(),
            about: self.root(),
            home: &c.user_home,
            own: &c.home,
            path: "",
            ripgreprc: "",
            look: &look,
            trusted: self.trusted,
        };
        file.exists() && brings_keys(file, here)
    }

    /// Whether this folder holds anything that trust would load, also for the programs whose setup
    /// is used.
    pub fn has_project_files(&self, uses: &[Tool]) -> bool {
        let theirs = uses.iter().flat_map(|t| t.of_projects());
        !self.instruction_files().is_empty() || { OF_PROJECTS.iter().chain(theirs) }
            .any(|f| self.root().join(f).exists() || self.cwd.join(f).exists())
    }

    /// The folders from the repository's root down to where the session is.
    pub(crate) fn folders(&self) -> impl Iterator<Item = &Path> {
        let up = self.cwd.ancestors();
        let mut dirs: Vec<_> = up.take_while(|d| d.starts_with(self.root())).collect();
        dirs.reverse();
        dirs.into_iter()
    }

    /// The instruction files that apply here, outermost first: `AGENTS.md` in each folder from the
    /// repository's root down, or `CLAUDE.md` where a folder has none.
    pub fn instruction_files(&self) -> Vec<PathBuf> {
        let copilot =
            Some(self.root().join(".github/copilot-instructions.md")).filter(|f| f.exists());
        let own = self.folders().filter_map(|d| {
            ["AGENTS.md", "CLAUDE.md"]
                .iter()
                .map(|n| d.join(n))
                .find(|f| f.exists())
        });
        copilot.into_iter().chain(own).collect()
    }
}
