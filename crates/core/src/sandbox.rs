//! Keeps commands from writing outside the project, with what the system has for it: bubblewrap on
//! Linux, `sandbox-exec` on macOS. They can still read, and use the network unless that is off.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::socket_path;
use tokio::process::Command;

#[derive(Debug, Clone)]
pub(crate) struct Sandbox {
    /// Cheaphand's own folder. A server listens there that does anything for whoever reaches it,
    /// outside of any sandbox, so its socket and the token for its port are out of reach.
    pub home: PathBuf,
    /// Folders that may be written to, besides the temporary ones.
    pub roots: Vec<PathBuf>,
    pub network: bool,
}

/// The file in the home with the token for the server's port.
pub const TOKEN: &str = "token";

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

/// Sockets by which a program outside does anything for whoever reaches it: it starts containers and
/// services with the user's folders in them, or types into the user's terminals. Those that aren't
/// there are left out.
fn helpers(network: bool) -> Vec<PathBuf> {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let user = rustix::process::getuid().as_raw();
    let own = var("XDG_RUNTIME_DIR").unwrap_or_else(|| format!("/run/user/{user}"));
    let home = var("HOME").unwrap_or_default();
    let tmp = var("TMUX_TMPDIR").unwrap_or_else(|| "/tmp".to_owned());
    let names = |dir: &str, all: &[&str]| -> Vec<PathBuf> {
        all.iter().map(|n| Path::new(dir).join(n)).collect()
    };
    let mut out = [
        names(
            &own,
            &[
                "bus",
                "containerd",
                "dbus-1",
                "docker.sock",
                "podman",
                "systemd",
            ],
        ),
        names(
            &home,
            &[
                ".colima",
                ".docker/desktop",
                ".docker/run",
                ".lima",
                ".orbstack/run",
                ".screen",
            ],
        ),
        names(
            "/run",
            &[
                "containerd",
                "crio",
                "dbus",
                "docker.sock",
                "libvirt",
                "podman",
                "screen",
                "snapd.socket",
                "systemd/private",
            ],
        ),
        names(
            "/var",
            &[
                "lib/incus/unix.socket",
                "lib/lxd/unix.socket",
                "run/docker.sock",
                "snap/lxd/common/lxd/unix.socket",
            ],
        ),
        names(&tmp, &[&format!("tmux-{user}")]),
    ]
    .concat();
    // PATH,PROCESS,SESSION
    out.extend(var("TMUX").and_then(|t| Some(t.split(',').next()?.into())));
    let docker = var("DOCKER_HOST");
    out.extend(docker.and_then(|d| Some(d.strip_prefix("unix://")?.into())));
    // With the network a command may sign in elsewhere, as `git push` does.
    out.extend(var("SSH_AUTH_SOCK").filter(|_| !network).map(PathBuf::from));
    out.retain(|p| p.is_absolute() && fs::metadata(p).is_ok_and(|m| !m.is_file()));
    let mut out: Vec<_> = out.iter().map(|p| real(p)).collect();
    out.sort();
    out.dedup();
    out
}

/// The path without links in it, which is how both kinds of sandbox see one.
fn real(at: &Path) -> PathBuf {
    fs::canonicalize(at).unwrap_or_else(|_| at.to_owned())
}

impl Sandbox {
    /// Cheaphand's folder, the roots around it or beside it, and those in it, which come after what
    /// holds for the folder.
    fn places(&self) -> (PathBuf, Vec<PathBuf>, Vec<PathBuf>) {
        let home = real(&self.home);
        let all = self.roots.iter().map(|r| real(r.as_path()));
        let (within, around) = all.partition(|r| r.starts_with(&home));
        (home, around, within)
    }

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
            // Without what it shares with other processes, theirs would lead around all this.
            c.arg("--unshare-user-try");
            let (home, around, within) = self.places();
            for r in around {
                c.arg("--bind-try").arg(&r).arg(&r);
            }
            // An empty folder in its place, so that a socket that comes later isn't there either.
            if home.is_dir() {
                c.arg("--tmpfs").arg(&home);
                for at in fs::read_dir(&home).into_iter().flatten().flatten() {
                    if at.file_name() != TOKEN && is_plain(&at.path()) {
                        c.arg("--ro-bind-try").arg(at.path()).arg(at.path());
                    }
                }
            }
            for r in within {
                c.arg("--bind-try").arg(&r).arg(&r);
            }
            for h in helpers(self.network) {
                if h.is_dir() {
                    c.arg("--tmpfs").arg(&h);
                } else {
                    c.args(["--ro-bind-try", "/dev/null"]).arg(&h);
                }
            }
            if !self.network {
                c.arg("--unshare-net");
            }
        }
        c.args(["bash", "-c", command]);
        c
    }

    fn profile(&self) -> String {
        let named = |what: &str, p: &Path| {
            format!(
                "({what} \"{}\")",
                p.display()
                    .to_string()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            )
        };
        let (home, around, within) = self.places();
        let [around, within] = [around, within].map(|r| {
            let all = r.iter().map(|p| named("subpath", p));
            all.collect::<Vec<_>>().join(" ")
        });
        // The last rule that fits holds.
        let hidden = [socket_path(&home), home.join(TOKEN)].map(|p| named("literal", &p));
        let helpers = helpers(self.network);
        let helpers = helpers.iter().map(|p| {
            let what = if p.is_dir() { "subpath" } else { "literal" };
            named(what, p)
        });
        let hidden = helpers.chain(hidden).collect::<Vec<_>>().join(" ");
        let home = named("subpath", &home);
        let network = if self.network { "" } else { "(deny network*)" };
        let within = if within.is_empty() {
            within
        } else {
            format!("(allow file-write* {within})")
        };
        format!(
            "(version 1)(allow default)(deny file-write*)(allow file-write* {around} (subpath \"/tmp\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\") (subpath \"/dev\")){network}(deny file-write* {home}){within}(deny file* network-outbound {hidden})"
        )
    }
}

/// Whether it is a file or a folder, and no socket.
fn is_plain(at: &Path) -> bool {
    fs::metadata(at).is_ok_and(|m| m.is_file() || m.is_dir())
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
            home: base.join("home"),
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

    #[tokio::test]
    async fn the_server_is_out_of_reach() {
        if let Err(why) = available() {
            eprintln!("not tested here: {why}");
            return;
        }
        let base = PathBuf::from(std::env::var("HOME").unwrap())
            .join(format!(".cheaphand-test-server-{}", std::process::id()));
        let home = base.join("home");
        let mine = home.join("sessions/1");
        fs::create_dir_all(&mine).unwrap();
        fs::write(home.join(TOKEN), "t0ken").unwrap();
        fs::write(home.join("config.json"), "{}").unwrap();
        // The path of a socket can't be long, and that of a test's home may be. The token is hidden
        // the same way.
        let listener = std::os::unix::net::UnixListener::bind(socket_path(&home)).ok();
        // Also where the project is a folder around it.
        for roots in [vec![mine.clone()], vec![base.clone(), mine.clone()]] {
            let s = Sandbox {
                home: home.clone(),
                roots,
                network: true,
            };
            let line = format!(
                "cd {0}; cat config.json; echo x > config.json; cat token; echo mine > sessions/1/a; cat sessions/1/a; test -S server.sock && echo socket; ls /proc/{1}/root{0}/token && echo around",
                home.display(),
                std::process::id()
            );
            let o = s.wrap(&line).output().await.unwrap();
            let said = String::from_utf8_lossy(&o.stdout);
            assert_eq!(said.trim(), "{}mine", "{o:?}");
            assert_eq!(fs::read_to_string(home.join("config.json")).unwrap(), "{}");
        }
        drop(listener);
        fs::remove_dir_all(&base).unwrap();
    }

    /// tmux would type into another window what the sandbox doesn't let a command do.
    #[tokio::test]
    async fn other_programs_that_run_commands_are_out_of_reach() {
        if let Err(why) = available() {
            eprintln!("not tested here: {why}");
            return;
        }
        let dir = PathBuf::from(format!("/tmp/tmux-{}", rustix::process::getuid().as_raw()));
        let made = fs::create_dir(&dir).is_ok();
        let at = dir.join(format!("test-{}", std::process::id()));
        let listener = std::os::unix::net::UnixListener::bind(&at).unwrap();
        let s = Sandbox {
            home: "/no/h".into(),
            roots: vec![],
            network: true,
        };
        let o = s.wrap(&format!("test -S {} && echo there; echo end", at.display()));
        let o = { o }.output().await.unwrap();
        drop(listener);
        let _ = fs::remove_file(&at);
        if made {
            let _ = fs::remove_dir(&dir);
        }
        assert_eq!(String::from_utf8_lossy(&o.stdout), "end\n", "{o:?}");
    }

    #[test]
    fn the_profile_hides_the_server_last() {
        let s = Sandbox {
            home: "/no/h".into(),
            roots: vec!["/no".into(), "/no/h/sessions/1".into()],
            network: true,
        };
        let all = s.profile();
        let (before, hidden) = all.split_once("(deny file* network-outbound ").unwrap();
        assert!(
            before.ends_with("(deny file-write* (subpath \"/no/h\"))(allow file-write* (subpath \"/no/h/sessions/1\"))"),
            "{all}"
        );
        assert!(
            hidden.ends_with("(literal \"/no/h/server.sock\") (literal \"/no/h/token\"))"),
            "{all}"
        );
    }

    #[test]
    fn a_path_cant_change_the_profile() {
        let s = Sandbox {
            home: "/h".into(),
            roots: vec![PathBuf::from("/a\") (allow file-write* (subpath \"/")],
            network: true,
        };
        assert!(
            s.profile()
                .contains("(subpath \"/a\\\") (allow file-write* (subpath \\\"/\")")
        );
    }
}
