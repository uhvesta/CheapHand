//! A line of the user's own at the bottom: what their command says of the session.

use std::process::Stdio;
use std::time::Duration;

use cheaphand_text::{cut, one_line};
use cheaphand_view::{Chat, clean};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::timeout;

/// How long the command may take.
const PATIENCE: Duration = Duration::from_secs(5);
/// Most of its line that is kept.
const MOST: usize = 300;

#[derive(Debug, Default)]
pub(crate) struct Status {
    /// The command and what it was told last.
    last: (String, Value),
    running: bool,
}

/// What the command is told.
fn state(c: &Chat) -> Value {
    let u = c.usage;
    json!({
        "session": c.session,
        "title": c.title,
        "cwd": c.cwd,
        "host": c.host,
        "model": c.model,
        "effort": c.effort,
        "mode": c.mode,
        "permissions": c.permissions,
        "goal": c.goal.as_ref().map(|g| &g.text),
        "context": u.context,
        "limit": u.limit,
        "compact_at": u.compact_at,
        "input": u.input,
        "output": u.output,
        "cached": u.cached,
        "millicredits": u.millicredits,
    })
}

impl Status {
    /// Runs the command if there is one and the state has changed. Its line comes by `to`.
    pub fn look(&mut self, c: &Chat, to: &UnboundedSender<Option<String>>) {
        let command = c.setting("status_command");
        // While the model works, another line is shown.
        if self.running || c.busy || !c.ready && !command.is_empty() {
            return;
        }
        let now = (command.to_owned(), state(c));
        if now == self.last || (command.is_empty() && self.last.0.is_empty()) {
            return;
        }
        self.last = now;
        if command.is_empty() {
            let _ = to.send(None);
            return;
        }
        self.running = true;
        let (command, told, to) = (command.to_owned(), self.last.1.to_string(), to.clone());
        // It runs here, also when the session's folder is on another machine.
        let cwd = if c.host.is_empty() {
            c.cwd.clone()
        } else {
            ".".to_owned()
        };
        tokio::spawn(async move {
            let line = timeout(PATIENCE, run(&command, &cwd, &told)).await;
            let _ = to.send(line.ok().flatten());
        });
    }

    pub fn done(&mut self, line: Option<String>) -> Option<String> {
        self.running = false;
        line
    }
}

/// The first line that the command writes.
async fn run(command: &str, cwd: &str, told: &str) -> Option<String> {
    let mut child = Command::new("bash")
        .args(["-c", command])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    // It needn't read what it is told.
    let _ = child.stdin.take()?.write_all(told.as_bytes()).await;
    let out = child.wait_with_output().await.ok()?;
    let text = clean(&String::from_utf8_lossy(&out.stdout)).into_owned();
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    Some(cut(&one_line(line), MOST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_first_line_is_taken_without_its_colors() {
        let line = |c: &'static str| async move { run(c, "/", r#"{"model": "m"}"#).await };
        assert_eq!(
            line("echo; printf '\\033[31mred\\033[0m %s\\nmore\\n' \"$(cat)\"")
                .await
                .as_deref(),
            Some(r#"red {"model": "m"}"#)
        );
        assert_eq!(line("exit 1").await, None);
        assert_eq!(line("echo x").await.as_deref(), Some("x"));
    }
}
