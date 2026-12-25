//! Keeps commands from writing outside the project, with what the system has for it: bubblewrap on
//! Linux, `sandbox-exec` on macOS. They can still read, and use the network unless that is off.

use std::path::PathBuf;

use tokio::process::Command;

#[derive(Debug, Clone)]
pub(crate) struct Sandbox {
    /// Folders that may be written to, besides the temporary ones.
    pub roots: Vec<PathBuf>,
    pub network: bool,
}

/// The program that a sandbox needs here.
const PROGRAM: &str = if cfg!(target_os = "macos") {
    "sandbox-exec"
} else {
    "bwrap"
};

/// Whether commands can be kept in a sandbox on this machine, or what is missing.
pub(crate) fn available() -> Result<(), String> {
    let mut c = std::process::Command::new(PROGRAM);
    if cfg!(target_os = "macos") {
        c.args(["-p", "(version 1)(allow default)", "true"]);
    } else {
        c.args([
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "true",
        ]);
    }
    match c.output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "{PROGRAM} doesn't work here: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(_) => Err(format!(
            "{PROGRAM} isn't installed{}",
            if cfg!(target_os = "macos") {
                ""
            } else {
                "; it is in the package bubblewrap"
            }
        )),
    }
}

impl Sandbox {
    /// `bash -c COMMAND` inside it.
    pub fn wrap(&self, command: &str) -> Command {
        let mut c = Command::new(PROGRAM);
        if cfg!(target_os = "macos") {
            c.args(["-p", &self.profile()]);
        } else {
            c.args([
                "--ro-bind",
                "/",
                "/",
                "--dev",
                "/dev",
                "--proc",
                "/proc",
                "--bind",
                "/tmp",
                "/tmp",
                "--die-with-parent",
            ]);
            for r in &self.roots {
                c.arg("--bind-try").arg(r).arg(r);
            }
            if !self.network {
                c.arg("--unshare-net");
            }
        }
        c.args(["bash", "-c", command]);
        c
    }

    fn profile(&self) -> String {
        let quoted = |p: &PathBuf| {
            format!(
                "(subpath \"{}\")",
                p.display()
                    .to_string()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            )
        };
        let roots: Vec<_> = self.roots.iter().map(quoted).collect();
        let network = if self.network { "" } else { "(deny network*)" };
        format!(
            "(version 1)(allow default)(deny file-write*)(allow file-write* {} (subpath \"/tmp\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (subpath \"/dev\")){network}",
            roots.join(" ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_command_in_it_writes_only_where_it_may() {
        if let Err(why) = available() {
            eprintln!("not tested here: {why}");
            return;
        }
        // Not in the temporary folder, which is open to it.
        let base = PathBuf::from(std::env::var("HOME").unwrap())
            .join(format!(".cheaphand-test-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let s = Sandbox {
            roots: vec![root.clone()],
            network: false,
        };
        let line = format!(
            "echo in > {0}/in; echo out > {1}/out; cat {0}/in",
            root.display(),
            base.display()
        );
        let o = s.wrap(&line).output().await.unwrap();
        let wrote_outside = base.join("out").exists();
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), "in\n");
        assert!(!wrote_outside);
    }

    #[test]
    fn a_path_cant_change_the_profile() {
        let s = Sandbox {
            roots: vec![PathBuf::from("/a\") (allow file-write* (subpath \"/")],
            network: true,
        };
        assert!(
            s.profile()
                .contains("(subpath \"/a\\\") (allow file-write* (subpath \\\"/\")")
        );
    }
}
