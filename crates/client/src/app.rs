//! Opens a link in the GitHub Copilot app, which is a program of its own that may not be there.

use std::env;
use std::process::{Command, Stdio};

/// Where the app is to be had.
const PAGE: &str = "https://github.com/features/ai/github-app";

/// Gives a link of the app's to the desktop. An error says why it can't be opened and what to do.
pub fn open_app(link: &str) -> Result<(), String> {
    let mac = cfg!(target_os = "macos");
    let has = |k: &str| env::var_os(k).is_some_and(|v| !v.is_empty());
    if has("SSH_CONNECTION") || !mac && !has("DISPLAY") && !has("WAYLAND_DISPLAY") {
        return Err(format!(
            "cheaphand has no desktop here to open the GitHub Copilot app on. The link for the app on this computer is {link}"
        ));
    }
    let quiet = |name: &str| {
        let mut c = Command::new(name);
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    };
    let missing = || {
        Err(format!(
            "The GitHub Copilot app isn't on this computer. You can get it at {PAGE}"
        ))
    };
    if mac {
        // It fails where no program takes such links.
        return match quiet("open").arg(link).status() {
            Ok(s) if s.success() => Ok(()),
            _ => missing(),
        };
    }
    // Without a program for them, a browser would get them and make nothing of it.
    let scheme = link.split(':').next().unwrap_or_default();
    let asked = Command::new("xdg-mime")
        .args(["query", "default", &format!("x-scheme-handler/{scheme}")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if !asked.is_ok_and(|o| !o.stdout.trim_ascii().is_empty()) {
        return missing();
    }
    let Ok(mut child) = quiet("xdg-open").arg(link).spawn() else {
        return missing();
    };
    // It may stay for as long as the app does.
    std::thread::spawn(move || child.wait());
    Ok(())
}
