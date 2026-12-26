//! `cheaphand setup` and `cheaphand login`.

use std::io::{BufRead, Write, stdin, stdout};
use std::process::ExitCode;

use cheaphand_core::{
    RUNTIME_VERSION, SignIn, Start, download_runtime, find_runtime, find_sign_in,
    installed_runtime, make_home, platform, start,
};
use cheaphand_protocol::{Command, Decision, Event, Keep};

use crate::{Here, Stop, say};

/// Asks something at the terminal and waits for a line. Ctrl-D, or nobody there, is a no.
pub(crate) fn ask(question: &str) -> String {
    let _ = write!(stdout(), "{question} ");
    let _ = stdout().flush();
    let mut line = String::new();
    match stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => "n".to_owned(),
        Ok(_) => line.trim().to_lowercase(),
    }
}

/// Installs the official runtime package of the Copilot SDK under cheaphand's own folder.
pub(crate) async fn install(h: &Here) -> Result<(), Stop> {
    let c = &h.config;
    let name = format!("@microsoft/copilot-sdk-{}@{RUNTIME_VERSION}", platform());
    let dir = c.home.join("runtime");
    make_home(&c.home);
    say(format!(
        "Installing {name} in {} (about 250 MB).",
        h.short(&dir)
    ));
    std::fs::create_dir_all(&dir)?;
    let done = tokio::process::Command::new("npm")
        .args([
            "install",
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--prefix",
        ])
        .arg(&dir)
        .arg(&name)
        .status()
        .await;
    let at = installed_runtime(&c.home);
    let done = match done {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => download_runtime(&dir).await,
        Ok(s) if s.success() => Ok(()),
        _ => Err(
            "npm didn't install the runtime, for the reason above. Run cheaphand setup to try again"
                .to_owned(),
        ),
    };
    if let Err(why) = done {
        return Err(Stop { code: 1, why });
    }
    if !at.exists() {
        let why = format!("The package holds no {}", h.short(&at));
        return Err(Stop { code: 1, why });
    }
    if !c.provider.is_null() {
        say("Done.");
        return Ok(());
    }
    match find_sign_in(&at, &h.env).await {
        SignIn::In { who, .. } => say(format!(
            "Done. You're signed in to GitHub as {who}, so there is nothing more to do."
        )),
        SignIn::Unknown { why } => {
            say(format!(
                "Done. Your GitHub sign-in couldn't be checked: {why}"
            ));
        }
        SignIn::Broken { why } => return Err(Stop { code: 1, why }),
        SignIn::Nobody { .. } => say(
            "Done. No GitHub sign-in that Copilot takes was found: sign in with cheaphand login or gh auth login.",
        ),
    }
    Ok(())
}

/// Signs in to GitHub Copilot with a code typed at github.com. The runtime keeps the sign-in.
pub(crate) async fn login(h: &Here) -> Result<ExitCode, Stop> {
    if let Some(program) = find_runtime(&h.config, &h.env)
        && let SignIn::In { who, .. } = find_sign_in(&program, &h.env).await
    {
        let question = format!(
            "You're signed in as {who}, and cheaphand uses that. Sign in with a code instead? [y/N]"
        );
        if !matches!(ask(&question).as_str(), "y" | "yes") {
            return Ok(ExitCode::SUCCESS);
        }
    }
    let s = Start {
        env: h.env.clone(),
        cwd: h.cwd.clone(),
        copilot: true,
        ..Start::default()
    };
    let mut a = start(s)?;
    a.command(Command::Login);
    while let Some(e) = a.events.recv().await {
        match e.event {
            Event::Device { url, code } if code.is_empty() => {
                say(format!("Open {url} to sign in."))
            }
            Event::Device { url, code } => say(format!("Open {url} and enter the code {code}.")),
            Event::Permission { id, detail, .. } => {
                let yes = ask(&format!("{detail} [y/N]")).starts_with('y');
                a.command(Command::Answer {
                    id,
                    decision: if yes { Decision::Once } else { Decision::Deny },
                    feedback: String::new(),
                    rule: String::new(),
                    keep: Keep::Session,
                });
            }
            Event::SignedIn { login } => {
                say(format!("Signed in as {login}."));
                return Ok(ExitCode::SUCCESS);
            }
            Event::Error { text, .. } => return Err(Stop { code: 1, why: text }),
            _ => {}
        }
    }
    Ok(ExitCode::FAILURE)
}
