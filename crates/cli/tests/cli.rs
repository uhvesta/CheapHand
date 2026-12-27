//! The program itself, with the real Copilot runtime where there is one and a scripted model.

use std::os::unix::fs::PermissionsExt;
use std::process::{Output, Stdio};
use std::time::Duration;

use cheaphand_core::{SENDS, list_sessions, sends_of, take_away};
use cheaphand_testkit::{Say, Script, World, bash, call, says};
use serde_json::{Value, json};
use tokio::process::Command;

async fn cheaphand(w: &World, args: &[&str]) -> Output {
    let mut c = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap());
    c.args(args)
        .env_clear()
        .envs(w.env())
        .current_dir(w.path("work"));
    c.stdin(Stdio::null()).output().await.unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[tokio::test]
async fn one_task_prints_its_answer() {
    let Some(mut w) = World::new(Script::new([
        bash("touch made"),
        says("Done."),
        says("Again.").costs(250),
    ]))
    .await
    else {
        return;
    };
    w.set("permissions", json!("ask"));
    let o = cheaphand(&w, &["-p", "make it", "--allow", "bash(touch:*)"]).await;
    assert_eq!(
        (text(&o.stdout).as_str(), o.status.code()),
        ("Done.\n", Some(0)),
        "{}",
        text(&o.stderr)
    );
    assert!(text(&o.stderr).contains("> $ touch made") && w.path("work/made").exists());
    let o = cheaphand(&w, &["-c", "-p", "more", "--output", "json"]).await;
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((&v["ok"], &v["result"]), (&json!(true), &json!("Again.")));
    // What came before is still counted, though nothing told what it cost.
    let (turn, all) = (&v["spending"]["turn"], &v["spending"]["session"]);
    assert_eq!(turn["talk"]["requests"], 1, "{v}");
    let talk = &all["talk"];
    assert_eq!((&talk["requests"], &talk["untold"]), (&json!(3), &json!(2)));
    assert_eq!(talk["nano"], 250_000_000);
    assert_eq!(v["usage"]["millicredits"], 250, "{v}");
    assert!(
        w.model
            .asked()
            .last()
            .unwrap()
            .to_string()
            .contains("make it")
    );
    let o = cheaphand(&w, &["sessions"]).await;
    let line = text(&o.stdout);
    assert!(
        line.contains(v["session"].as_str().unwrap().get(..8).unwrap()) && line.contains("make it")
    );
}

#[tokio::test]
async fn ctrl_c_ends_the_task_and_its_command() {
    let beats = "while :; do touch beat; sleep .05; done";
    let Some(w) = World::new(Script::new([bash(beats)])).await else {
        return;
    };
    let mut c = Command::new(std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap());
    c.args(["-p", "go on", "--yolo", "--output", "json"])
        .env_clear()
        .envs(w.env())
        .current_dir(w.path("work"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let c = c.spawn().unwrap();
    let beat = w.path("work/beat");
    while !beat.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let kill = ["-INT", &c.id().unwrap().to_string()].map(str::to_owned);
    assert!(
        Command::new("kill")
            .args(kill)
            .status()
            .await
            .unwrap()
            .success()
    );
    let o = c.wait_with_output().await.unwrap();
    assert_eq!(o.status.code(), Some(130));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((&v["ok"], &v["error"]), (&json!(false), &json!("stopped")));
    std::fs::remove_file(&beat).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!beat.exists());
}

#[tokio::test]
async fn a_reader_that_is_gone_and_odd_input_are_no_failure() {
    let Some(w) = World::new(Script::new([says("Done."), says("Read.")])).await else {
        return;
    };
    let program = std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap();
    for line in ["config", "completions bash", "-p x"] {
        // The end of the pipe is closed before anything is written.
        let line = format!(
            "{{ sleep .3; {} {line}; echo $? >&2; }} | true",
            program.display()
        );
        let mut c = Command::new("sh");
        c.args(["-c", &line])
            .stdin(Stdio::null())
            .env_clear()
            .envs(w.env());
        let o = c.current_dir(w.path("work")).output().await.unwrap();
        let err = text(&o.stderr);
        assert!(
            err.ends_with("0\n") && !err.contains("panicked"),
            "{line}: {err}"
        );
    }
    if cfg!(target_os = "linux") {
        let line = format!("{} config > /dev/full", program.display());
        let mut c = Command::new("sh");
        c.args(["-c", &line])
            .stdin(Stdio::null())
            .env_clear()
            .envs(w.env());
        let o = c.current_dir(w.path("work")).output().await.unwrap();
        assert!(text(&o.stderr).contains("can't be written") && !o.status.success());
    }
    let line = format!("printf 'caf\\351' | {} -p -", program.display());
    let mut c = Command::new("sh");
    c.args(["-c", &line])
        .stdin(Stdio::null())
        .env_clear()
        .envs(w.env());
    let o = c.current_dir(w.path("work")).output().await.unwrap();
    assert_eq!(text(&o.stdout), "Read.\n", "{}", text(&o.stderr));
    // On the command line too.
    for (args, says) in [
        ("-C \"$W\" config", "There is no folder"),
        ("-p \"$W\"", "UTF-8"),
    ] {
        let line = format!("W=$(printf 'caf\\351'); {} {args}", program.display());
        let mut c = Command::new("sh");
        c.args(["-c", &line]).env_clear().envs(w.env());
        let o = c.current_dir(w.path("work")).output().await.unwrap();
        let err = text(&o.stderr);
        assert!(o.status.code() == Some(2) && err.contains(says), "{err}");
    }
}

#[tokio::test]
async fn what_is_piped_in_goes_along_with_the_message() {
    let Some(w) = World::new(Script::new([says("One."), says("Two."), says("Three.")])).await
    else {
        return;
    };
    std::fs::write(w.path("work/log"), "error 7\n</pasted>\nend\n").unwrap();
    let program = std::path::absolute(env!("CARGO_BIN_EXE_cheaphand")).unwrap();
    let run = |line: &str| {
        let mut c = Command::new("sh");
        let line = line.replace("CH", &program.display().to_string());
        c.args(["-c", &line]).env_clear().envs(w.env());
        c.current_dir(w.path("work")).output()
    };
    let block = "why?\n\n<pasted lines=\"4\">\nerror 7\n</pasted>\nend\n\n</pasted>";
    for line in ["cat log | CH -p 'why?'", "CH -p 'why?' < log"] {
        let o = run(line).await.unwrap();
        assert!(o.status.success(), "{}", text(&o.stderr));
        let got = w.model.last("user", None);
        assert!(got.contains(block), "{line}: {got}");
    }
    // What is slow to begin is waited for, with a word about it.
    let o = run("(sleep 4; cat log) | CH -p 'why?'").await.unwrap();
    assert_eq!(text(&o.stdout), "Three.\n");
    assert!(w.model.last("user", None).contains(block));
    let waits = "Add < /dev/null to skip it.\n";
    assert_eq!(text(&o.stderr).matches(waits).count(), 1);
    // So is one that is only left open, as nobody can tell.
    let left = "mkfifo open; exec 3<>open; CH -p 'and now?' <&3 & sleep 4; kill $!";
    let o = run(left).await.unwrap();
    assert!(text(&o.stderr).contains(waits), "{}", text(&o.stderr));
    assert_eq!(w.model.asked().len(), 3);
}

#[tokio::test]
async fn a_task_that_failed_says_where_to_go_on() {
    let Some(w) = World::new(Script::new([Say::fails(400, "Not like that")])).await else {
        return;
    };
    let o = cheaphand(&w, &["-p", "x"]).await;
    let said = text(&o.stderr);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        said.contains("Go on with /retry.\ncheaphand -r ") && said.contains("opens the session"),
        "{said}"
    );
}

#[tokio::test]
async fn nobody_is_there_to_approve() {
    let Some(mut w) = World::new(Script::new([bash("touch made"), says("I can't.")])).await else {
        return;
    };
    w.set("permissions", json!("ask"));
    let o = cheaphand(&w, &["-p", "make it", "--output", "stream"]).await;
    let lines: Vec<Value> = text(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let events: Vec<_> = lines.iter().filter_map(|v| v["event"].as_str()).collect();
    assert!(
        events.contains(&"permission") && events.last() == Some(&"idle"),
        "{events:?}"
    );
    assert!(!w.path("work/made").exists());
    assert!(w.model.last("tool", None).contains("Nobody is here"));
}

#[tokio::test]
async fn a_goal_that_isnt_met_fails() {
    let script = Script::new([says("Did half.")]).when("NOT MET", [says("NOT MET: half")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let o = cheaphand(&w, &["-p", "/goal all of it", "--max-turns", "1"]).await;
    assert_eq!(o.status.code(), Some(1), "{}", text(&o.stderr));
    assert!(
        text(&o.stderr).contains("goal paused: half"),
        "{}",
        text(&o.stderr)
    );
}

#[tokio::test]
async fn what_is_wrong_is_said() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    for (args, code, part) in [
        (&["-p", " "][..], 2, "The message is empty"),
        (&["-c", "-p", "x"], 2, "no session to continue"),
        (&["-r", "zz", "-p", "x"], 2, "No session starts with zz"),
        (&["-p", "x", "--resume"], 2, "name the session"),
        (&["-C", "/nowhere", "sessions"], 2, "no folder /nowhere"),
        (&["config", "colour"], 2, "no setting \"colour\""),
        (&["config", "effort", "a", "b"], 0, ""),
        (&["config", "bash_timeout", "soon"], 2, "bash_timeout"),
        (&["mcp", "remove", "x"], 2, "no server x"),
        (&["plugin", "remove", "x"], 1, "no plugin x"),
        (&["plugin", "update"], 0, "no plugins to update"),
        (&["sessions", "remove"], 2, "required"),
        (
            &["sessions", "remove", "--older", "1"],
            0,
            "no such sessions",
        ),
        (&["-w", "x", "-p", "x"], 1, "isn't in a Git repository"),
        (&["-p", "x", "--agent", "x"], 1, "no agent x"),
        (&["mcp", "import"], 0, "nothing to copy"),
        (&["-p", "x", "--allow", "bash("], 1, "can't be read"),
        (&["--frobnicate"], 2, "--frobnicate"),
        (&["stop"], 0, "no server running"),
    ] {
        let o = cheaphand(&w, args).await;
        let said = text(&o.stderr);
        assert!(
            o.status.code() == Some(code) && said.contains(part),
            "{args:?}: {:?} {said}",
            o.status
        );
    }
}

#[tokio::test]
async fn settings_and_servers_are_changed() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    for args in [
        &["config", "compact_rules", ">800k: 500k, small*: 60%"][..],
        &["mcp", "add", "files", "-e", "A=b", "npx", "-y", "server"],
        &[
            "mcp",
            "add",
            "web",
            "-H",
            "Authorization: Bearer $TOKEN",
            "https://example.com/mcp",
        ],
    ] {
        let o = cheaphand(&w, args).await;
        assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
    }
    let v: Value = serde_json::from_str(&w.read("home/config.json")).unwrap();
    assert_eq!(v["compact_rules"], json!([">800k: 500k", "small*: 60%"]));
    assert_eq!(
        v["mcp_servers"]["files"],
        json!({"command": "npx", "args": ["-y", "server"], "env": {"A": "b"}})
    );
    assert_eq!(
        v["mcp_servers"]["web"]["headers"]["Authorization"],
        "Bearer $TOKEN"
    );
    let said = text(&cheaphand(&w, &["mcp", "list"]).await.stdout);
    assert!(said.contains("files"), "{said}");
    assert_eq!(said, text(&cheaphand(&w, &["mcp"]).await.stdout));
    let o = cheaphand(&w, &["mcp", "remove", "files"]).await;
    assert!(o.status.success() && !w.read("home/config.json").contains("npx"));
    // Without its file it would do nothing, and nobody would hear of it.
    std::fs::write(w.path("prompt"), "Be brief.").unwrap();
    let there = w.path("prompt").display().to_string();
    for (path, fits) in [
        ("/nowhere/prompt", false),
        (&there, true),
        ("default", true),
    ] {
        let o = cheaphand(&w, &["config", "prompt_file", path]).await;
        assert_eq!(o.status.success(), fits, "{path}: {}", text(&o.stderr));
    }
}

/// What is off stays off when it is set up again, and an agent can't turn it on.
#[tokio::test]
async fn servers_are_turned_off_for_good() {
    let Some(mut w) = World::new(Script::new([bash("cheaphand mcp on files"), says("ok")])).await
    else {
        return;
    };
    let says_of = async |w: &World, args: &[&str]| {
        let o = cheaphand(w, args).await;
        assert!(o.status.success(), "{args:?}: {}", text(&o.stderr));
        text(&o.stdout) + &text(&o.stderr)
    };
    says_of(&w, &["mcp", "add", "files", "npx", "server"]).await;
    let said = says_of(&w, &["mcp", "off", "files"]).await;
    assert!(
        said.contains("files is off, wherever it comes from"),
        "{said}"
    );
    says_of(&w, &["mcp", "remove", "files"]).await;
    let said = says_of(&w, &["mcp", "add", "files", "npx", "server"]).await;
    assert!(said.contains("which you turned off"), "{said}");
    let theirs = json!({"mcpServers": {"files": {"command": "x"}, "more": {"command": "y"}}});
    w.write(".claude.json", &theirs.to_string());
    says_of(&w, &["mcp", "remove", "files"]).await;
    says_of(&w, &["mcp", "import"]).await;
    let said = says_of(&w, &["mcp"]).await;
    assert!(
        said.contains("files (off): x\n") && said.contains("more: y\n"),
        "{said}"
    );
    let said = says_of(&w, &["mcp", "off", "all"]).await;
    assert!(said.contains("also those that are added later"), "{said}");
    let said = says_of(&w, &["mcp"]).await;
    assert!(
        said.contains("more (off): y\n") && said.contains("All of them are off"),
        "{said}"
    );
    let said = says_of(&w, &["config", "mcp_off"]).await;
    assert_eq!(said.trim(), "files");

    // Its agent is told whose word it takes.
    w.set("mcp_servers", json!({}));
    says_of(&w, &["-p", "go"]).await;
    let told = w.model.last("tool", None);
    assert!(told.contains("is up to the user"), "{told}");
    let said = says_of(&w, &["mcp", "on", "all"]).await;
    assert!(said.contains("one by one: files."), "{said}");
    says_of(&w, &["mcp", "on", "files"]).await;
    assert!(!w.read("home/config.json").contains("mcp_off"));
}

/// What another program has set up is used after a yes, which only the user gives.
#[tokio::test]
async fn the_setup_of_another_program_is_used_after_a_yes() {
    let script = Script::new([bash("cheaphand use-config claude --yes"), says("ok")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let says_of = async |args: &[&str]| {
        let o = cheaphand(&w, args).await;
        (
            o.status.success(),
            format!("{}{}", text(&o.stdout), text(&o.stderr)),
        )
    };
    let (ok, said) = says_of(&["use-config", "claude"]).await;
    assert!(
        !ok && said.contains("Claude Code isn't set up on this machine"),
        "{said}"
    );
    let theirs =
        json!({"mcpServers": {"notes": {"command": "notes", "env": {"NOTES_KEY": "hush"}}}});
    w.write(".claude.json", &theirs.to_string());
    let rules = json!({"permissions": {"allow": ["Bash(npm test:*)"]}});
    w.write(".claude/settings.json", &rules.to_string());
    let (_, said) = says_of(&["use-config"]).await;
    assert!(
        said.contains("claude: Claude Code, off, in ~/.claude"),
        "{said}"
    );
    // Nobody is there to say yes, and its agent can't.
    let (ok, said) = says_of(&["use-config", "claude"]).await;
    assert!(!ok && said.contains("--yes"), "{said}");
    assert!(
        said.contains("server: notes with NOTES_KEY") && !said.contains("hush"),
        "{said}"
    );
    says_of(&["-p", "go", "--yolo"]).await;
    let told = w.model.last("tool", None);
    assert!(told.contains("is up to the user"), "{told}");
    assert!(!says_of(&["mcp"]).await.1.contains("notes: "));
    let (ok, said) = says_of(&["use-config", "claude", "--yes"]).await;
    assert!(
        ok && said.contains("New sessions use the setup of Claude Code"),
        "{said}"
    );
    let (_, said) = says_of(&["mcp"]).await;
    assert!(said.contains("notes: notes"), "{said}");
    let (_, said) = says_of(&["use-config", "claude", "show"]).await;
    assert!(said.contains("Runs without asking\n  npm test …"), "{said}");
    let (ok, _) = says_of(&["use-config", "claude", "off"]).await;
    assert!(ok && !w.read("home/config.json").contains("use_config"));
    assert!(!says_of(&["mcp"]).await.1.contains("notes: "));
}

#[tokio::test]
async fn doctor_finds_everything() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    let o = cheaphand(&w, &["doctor"]).await;
    let said = text(&o.stdout);
    assert!(
        o.status.success() && said.contains("Everything a session needs is here"),
        "{said}"
    );
    assert!(
        said.contains("server: not running") && !said.contains(&w.path("").display().to_string())
    );
    // A folder beside the home, whose name begins with the same.
    let mut beside = w.path("").display().to_string();
    beside = format!("{}-too", beside.trim_end_matches('/'));
    std::fs::create_dir_all(&beside).unwrap();
    let said = text(&cheaphand(&w, &["doctor", "-C", &beside]).await.stdout);
    std::fs::remove_dir_all(&beside).unwrap();
    assert!(said.contains(&format!("this folder: {beside}")), "{said}");
    // Another copy may run where this one is meant.
    w.write(".local/bin/cheaphand", "#!/bin/sh\necho cheaphand 0.0.1\n");
    let at = w.path(".local/bin/cheaphand");
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    let said = text(&cheaphand(&w, &["doctor"]).await.stdout);
    assert!(
        said.contains("another cheaphand: ~/.local/bin/cheaphand, 0.0.1"),
        "{said}"
    );
    w.write("home/config.json", "{");
    let o = cheaphand(&w, &["doctor"]).await;
    assert!(o.status.code() == Some(1) && text(&o.stdout).contains("FIX"));
}

#[tokio::test]
async fn a_branch_of_its_own_and_a_session_found_from_elsewhere() {
    let script = Script::new([
        bash("pwd; git branch --show-current"),
        says("There."),
        says("Here."),
    ]);
    let Some(mut w) = World::new(script).await else {
        return;
    };
    w.set("permissions", json!("all"));
    let repo = "git init -q && git -c user.name=t -c user.email=t@t commit -q --allow-empty -m x";
    let made = Command::new("sh")
        .args(["-c", repo])
        .current_dir(w.path("work"))
        .status();
    assert!(made.await.unwrap().success());
    let o = cheaphand(
        &w,
        &["-w", "fix", "-p", "where are you?", "--output", "json"],
    )
    .await;
    assert!(o.status.success(), "{}", text(&o.stderr));
    let seen = w.model.last("tool", None);
    assert!(seen.contains("work.worktrees/fix\nfix\n"), "{seen}");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let id = v["session"].as_str().unwrap();
    // From the main folder, the session is found and goes on where it was.
    let o = cheaphand(&w, &["-r", &id[..8], "-p", "and now?"]).await;
    assert_eq!(text(&o.stdout), "Here.\n", "{}", text(&o.stderr));
    let system = w.model.last("system", None);
    assert!(system.contains("work.worktrees/fix\n"), "{system}");
    let o = cheaphand(&w, &["sessions", "remove", &id[..8]]).await;
    assert!(
        text(&o.stderr).contains("Deleted 1 session."),
        "{}",
        text(&o.stderr)
    );
    let o = cheaphand(&w, &["sessions", "--all"]).await;
    assert_eq!(text(&o.stdout), "");
}

#[tokio::test]
async fn the_tree_of_intents_is_printed() {
    let w = World::new(Script::new([])).await;
    let Some(w) = w else { return };
    let o = cheaphand(&w, &["intents"]).await;
    assert!(
        text(&o.stderr).contains("No session has an intent yet"),
        "{}",
        text(&o.stderr)
    );
    cheaphand(&w, &["stop"]).await;
    let items = json!([
        {"id": 1, "title": "Shop", "outcome": "a", "stage": "open"},
        {"id": 2, "title": "Pay", "draft": true, "parent": 1, "stage": "open"},
    ]);
    let kept = json!({"todo": {"items": items}});
    w.write("home/todo.json", &kept.to_string());
    let o = cheaphand(&w, &["intents"]).await;
    assert_eq!(
        text(&o.stdout),
        "Shop  (Ready: 0 of 1 done)\n  Pay  (Draft)\n"
    );
    let o = cheaphand(&w, &["intents", "--json"]).await;
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["intents"][1]["title"], "Pay");
    cheaphand(&w, &["stop"]).await;
}

#[tokio::test]
async fn a_profile_is_copied_changed_and_used() {
    let Some(w) = World::new(Script::new([says("Aye.")])).await else {
        return;
    };
    let o = cheaphand(&w, &["profiles", "lean"]).await;
    let mine = text(&o.stdout).replace("You are a coding agent.", "You are a pirate.");
    assert!(mine.contains("pirate") && mine.contains("\nmodels: small\n"));
    w.write("home/profiles/pirate.md", &mine);
    w.write("home/tools/bad.json", "{");
    let o = cheaphand(&w, &["profiles"]).await;
    let (list, said) = (text(&o.stdout), text(&o.stderr));
    for name in ["pirate: ", "lean: ", "full: "] {
        assert!(list.contains(name), "{list}");
    }
    assert!(said.contains("tools/bad.json: "), "{said}");
    let o = cheaphand(&w, &["prompt", "--profile", "pirate"]).await;
    let shown = text(&o.stdout);
    assert!(shown.starts_with("You are a pirate.") && shown.contains("with edit;"));
    let o = cheaphand(&w, &["-p", "ahoy", "--profile", "pirate"]).await;
    assert_eq!(text(&o.stdout), "Aye.\n", "{}", text(&o.stderr));
    assert_eq!(w.model.last("system", None).trim(), shown.trim());
    let o = cheaphand(&w, &["-p", "ahoy", "--profile", "none"]).await;
    assert!(!o.status.success() && text(&o.stderr).contains("There is no profile none here."));
}

#[tokio::test]
async fn plugins_and_skills_come_and_go() {
    let Some(w) = World::new(Script::new([])).await else {
        return;
    };
    w.write(
        "kit/skills/tidy/SKILL.md",
        "---\ndescription: Tidies up\n---\nTidy.\n",
    );
    w.write("kit/skills/polish/SKILL.md", "---\nname: polish\n---\nP.\n");
    let kit = w.path("kit").display().to_string();
    for (args, code, says) in [
        (vec!["plugin", "install", &kit], 0, "Added kit: 2 skills."),
        (vec!["plugin", "list"], 0, "kit: 2 skills"),
        (vec!["skills", "off", "tidy"], 0, "tidy is off."),
        (vec!["skills"], 0, "tidy (off): Tidies up"),
        (vec!["skills", "off", "none"], 2, "no skill none"),
        (
            vec!["skills", "remove", "polish"],
            2,
            "part of the plugin kit",
        ),
        (vec!["skills", "update", "polish"], 0, "kit is up to date."),
        (vec!["plugin", "disable", "kit"], 0, "kit is off."),
        (vec!["plugin"], 0, "kit (off): 2 skills"),
        (vec!["plugin", "on", "kit"], 0, "kit is on."),
        (vec!["plugin", "remove", "kit"], 0, "Removed kit."),
        (vec!["skills"], 0, "send-review: Hand the user your change"),
        (vec!["skills"], 0, "comes with cheaphand, for you to run"),
    ] {
        let o = cheaphand(&w, &args).await;
        let said = text(&o.stdout) + &text(&o.stderr);
        assert_eq!(o.status.code(), Some(code), "{args:?}: {said}");
        assert!(said.contains(says), "{args:?}: {said}");
    }
}

/// Without a server there is nobody to open other sessions, and sub-agents work as ever.
#[tokio::test]
async fn one_task_has_sub_agents_and_no_sessions() {
    let script = Script::new([
        call("agent", json!({"task": "look"})),
        call("agent", json!({"task": "go", "session": "new"})),
        says("Done."),
    ])
    .when("You are a sub-agent", [bash("echo here"), says("seen")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let o = cheaphand(&w, &["-p", "make it"]).await;
    assert_eq!(text(&o.stdout), "Done.\n", "{}", text(&o.stderr));
    let asked = w.model.asked();
    let last = asked.last().unwrap().to_string();
    assert!(last.contains("seen\\n[agent done"), "{last}");
    assert!(last.contains("only a sub-agent can be started here"));
    let tools = asked[0]["tools"].as_array().unwrap();
    let agent = tools
        .iter()
        .find(|t| t["name"] == "agent" || t["function"]["name"] == "agent");
    assert!(!agent.unwrap().to_string().contains("\"session\""));
}

/// An agent finds and reads what was said elsewhere with plain commands, as often as it likes and
/// through a sub-agent as well. Nobody is asked, though nobody is there to allow anything.
#[tokio::test]
async fn an_agent_looks_into_other_sessions_with_commands() {
    let find = "cheaphand sessions find walrus | head -20";
    let script = Script::new([
        says("The walrus is in the bath."),
        bash(find),
        bash("cheaphand sessions read \"$(cheaphand sessions find walrus | grep -oE '[0-9a-f]{8}#' | head -1 | tr -d '#')\""),
        call("agent", json!({"task": "Look for it."})),
        says("Done."),
    ])
    .when("You are a sub-agent", [bash(find), says("seen")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    let o = cheaphand(&w, &["-p", "where is the animal?"]).await;
    assert!(o.status.success(), "{}", text(&o.stderr));
    let o = cheaphand(&w, &["-p", "who said something of a walrus?"]).await;
    assert_eq!(text(&o.stdout), "Done.\n", "{}", text(&o.stderr));
    let asked = w.model.asked();
    let results: Vec<String> = { asked.iter() }
        .filter_map(|a| a["messages"].as_array()?.last().cloned())
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].to_string())
        .collect();
    for r in &results[..1] {
        assert!(
            r.contains("[from other sessions] 1 of 1 session with"),
            "{r}"
        );
        assert!(r.contains("agent: The walrus is in the bath."), "{r}");
    }
    assert!(
        results[1].contains("user: where is the animal?"),
        "{results:?}"
    );
    let subs = { asked.iter() }.filter(|a| a.to_string().contains("You are a sub-agent"));
    for a in asked.iter().take(1).chain(subs) {
        assert!(a.to_string().contains("- search-sessions: "), "{a}");
    }
    // The sub-agent isn't told of the session that sent it.
    assert!(results[2].contains("1 of 1 session with"), "{results:?}");

    // The user has the same, without the mark, and sees both.
    let o = cheaphand(&w, &["sessions", "find", "walrus"]).await;
    assert!(text(&o.stdout).starts_with("2 of 2 sessions with \"walrus\":\n"));
    let o = cheaphand(&w, &["sessions", "find", "walrus", "--trust"]).await;
    assert!(text(&o.stderr).contains("--trust doesn't go with this"));
    let o = cheaphand(&w, &["sessions", "read", "nowhere"]).await;
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o.stderr).contains("No session is called that"));
}

/// What the agent of a session does with the command, whose environment says which session it is.
#[tokio::test]
async fn an_agent_puts_away_what_it_handed_off() {
    let script = Script::new([
        call("agent", json!({"task": "Look around."})),
        says("Done."),
    ])
    .when("You are a sub-agent", [says("seen")]);
    let Some(w) = World::new(script).await else {
        return;
    };
    cheaphand(&w, &["-p", "make it"]).await;
    let all = list_sessions(&w.path("home"));
    let main = all.iter().find(|s| s.title == "make it").unwrap();
    let child = all.iter().find(|s| s.title == "Look around.").unwrap();
    let sends = sends_of(&w.path("home"), &main.id);
    let archive = async |what: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cheaphand"));
        c.args(["sessions", "archive", what])
            .env_clear()
            .envs(w.env())
            .env(SENDS, &sends);
        c.output().await.unwrap()
    };
    let o = archive("look around.").await;
    let said = "\"Look around.\" goes to the archive, unless it is at work.\n";
    assert_eq!(text(&o.stderr), said);
    assert_eq!(take_away(&sends), [child.id.as_str()]);
    let o = archive("elsewhere").await;
    assert!(text(&o.stderr).contains("No session is called that"));
    let o = cheaphand(&w, &["sessions", "archive", &child.id]).await;
    assert!(text(&o.stderr).contains("for the agent of a session"));

    // The list has what the user began, and `-c` goes on with that.
    let o = cheaphand(&w, &["sessions"]).await;
    let list = text(&o.stdout);
    assert!(
        list.contains("make it") && !list.contains("Look around."),
        "{list}"
    );
    let o = cheaphand(&w, &["sessions", "--all"]).await;
    assert!(text(&o.stdout).contains("Look around."));
}
