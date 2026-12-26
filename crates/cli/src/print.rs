//! `cheaphand -p`: one task from start to end, with the answer on standard output and everything
//! else on standard error.

use std::fs::File;
use std::future::pending;
use std::io::{Read, Write, stdin, stdout};
use std::os::fd::AsFd as _;
use std::os::unix::fs::FileTypeExt as _;
use std::process::ExitCode;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use cheaphand_core::text::{count, first_line, paste_block};
use cheaphand_core::{Agent, Start, start};
use cheaphand_protocol::{Command, Decision, Event, GoalState, Happened, Keep};
use serde_json::{Value, json};
use tokio::signal::unix::{SignalKind, signal};

use crate::args::{Output, Task};
use crate::{Here, Stop, fit, pick_session, say};

/// How long the end may take once somebody wants it.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long nothing may come from standard input before its user hears that this waits for it.
const SILENCE: Duration = Duration::from_secs(3);
/// More than this can be piped in by mistake, and helps no model.
const MOST: usize = 64 << 20;
const NOBODY: &str = "Nobody is here to approve this.";

/// What came of the task.
#[derive(Default)]
struct Outcome {
    ready: bool,
    answer: String,
    ok: bool,
    why: String,
    /// It worked toward a goal, and this is how that stands.
    goal: Option<GoalState>,
    usage: Value,
    spending: Value,
    turns: u64,
    refused: Vec<String>,
}

/// Waits until somebody wants the task to end, and gives the number of the signal that said so.
async fn ended() -> u8 {
    let on = |kind: SignalKind| async move {
        let Ok(mut s) = signal(kind) else {
            return pending().await;
        };
        s.recv().await;
        kind.as_raw_value() as u8
    };
    tokio::select! {
        n = on(SignalKind::interrupt()) => n,
        n = on(SignalKind::terminate()) => n,
        n = on(SignalKind::hangup()) => n,
    }
}

/// What a pipe or a file gives on standard input, beside the message. What writes to a pipe may take
/// as long as it likes to begin, and nobody can tell that from one that was only left open, as `ssh`
/// and some programs do. So this waits for the end, and says so.
fn piped() -> Result<Option<String>, Stop> {
    let from = File::from(stdin().as_fd().try_clone_to_owned()?);
    let kind = from.metadata()?.file_type();
    if !(kind.is_file() || kind.is_fifo() || kind.is_socket()) {
        return Ok(None);
    }
    let (give, take) = channel();
    std::thread::spawn(move || {
        let mut some = vec![0; 1 << 16];
        loop {
            let read = stdin().read(&mut some).map(|n| some[..n].to_vec());
            let last = read.as_ref().is_ok_and(Vec::is_empty) || read.is_err();
            if give.send(read).is_err() || last {
                break;
            }
        }
    });
    let (mut all, mut waits) = (Vec::new(), false);
    loop {
        match take.recv_timeout(SILENCE) {
            Ok(read) => match read? {
                some if some.is_empty() => break,
                some => all.extend(some),
            },
            Err(RecvTimeoutError::Timeout) => {
                if !waits {
                    say(
                        "Waiting for the end of the piped input, which goes along with the message. Add < /dev/null to skip it.",
                    );
                }
                waits = true;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if all.len() > MOST {
            return Err(Stop::usage(
                "Standard input is larger than 64 MB. Put it in a file and name that in the message",
            ));
        }
    }
    let text = String::from_utf8_lossy(&all).into_owned();
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

pub(crate) async fn run(h: &Here, t: &Task) -> Result<ExitCode, Stop> {
    let mut prompt = t.print.clone().unwrap_or_default();
    if prompt == "-" {
        // What a log or a diff holds may be written in anything.
        let mut all = Vec::new();
        stdin().read_to_end(&mut all)?;
        prompt = String::from_utf8_lossy(&all).into_owned();
    } else if !prompt.trim().is_empty()
        && let Some(text) = piped()?
    {
        prompt = format!("{prompt}\n\n{}", paste_block(&text));
    }
    if prompt.trim().is_empty() {
        return Err(Stop::usage("The message is empty"));
    }
    if t.lists() {
        return Err(Stop::usage(
            "-p has no list to pick from: name the session, as cheaphand -r ID; cheaphand sessions --all has them",
        ));
    }
    let (resume, cwd) = pick_session(h, t)?;
    let s = Start {
        env: h.env.clone(),
        cwd: cwd.clone(),
        resume,
        model: t.model.clone(),
        effort: t.effort.clone(),
        mode: t.agent_mode(),
        permissions: t.permission_mode(),
        allow: t.allow.clone(),
        ask: t.ask.clone(),
        deny: t.deny.clone(),
        dirs: t.dirs.iter().map(|d| cwd.join(d)).collect(),
        agent: t.agent.clone(),
        profile: t.profile.clone(),
        most_turns: t.max_turns,
        most_credits: t.max_credits,
        unattended: true,
        copilot: false,
        ..Start::default()
    };
    let Agent {
        id,
        commands,
        mut events,
        ..
    } = start(s)?;
    let format = t.format();
    // "/goal X" works toward a goal, as it does in a session.
    let first = match prompt.trim().strip_prefix("/goal ") {
        Some(goal) => Command::Goal {
            text: goal.trim().to_owned(),
        },
        None => Command::Prompt {
            text: prompt,
            queue: false,
        },
    };
    let mut first = Some(first);
    let mut o = Outcome {
        usage: Value::Null,
        ..Outcome::default()
    };
    let end = ended();
    tokio::pin!(end);
    let mut cut = None;
    loop {
        let e = tokio::select! {
            e = events.recv() => e,
            n = &mut end => {
                cut = Some(n);
                break;
            }
        };
        let Some(e) = e else { break };
        if e.agent.is_some() && !e.event.shows_above() {
            continue;
        }
        if format == Output::Stream {
            // Without a reader the task goes on all the same.
            let _ = writeln!(stdout(), "{}", Value::Object(e.to_params()));
        } else {
            narrate(&e);
        }
        if let Event::Permission { id, tool, .. } = &e.event {
            o.refused.push(tool.clone());
            let no = Command::Answer {
                id: id.clone(),
                decision: Decision::Deny,
                feedback: NOBODY.to_owned(),
                rule: String::new(),
                keep: Keep::Session,
            };
            let _ = commands.send(no);
        }
        let over = e.agent.is_none() && o.take(&e.event);
        if o.ready
            && let Some(c) = first.take()
        {
            let _ = commands.send(c);
        }
        if over && o.ready && format == Output::Json {
            let _ = commands.send(Command::Usage);
        } else if over || matches!(e.event, Event::Spending { .. }) {
            break;
        }
    }
    // What was said is written down before the program ends.
    drop(commands);
    let rest = async { while events.recv().await.is_some() {} };
    if let Some(n) = cut {
        // The commands run in groups of their own, so none of them hears of it but from here.
        let again = ended();
        tokio::select! {
            () = rest => {}
            _ = again => {}
            () = tokio::time::sleep(PATIENCE) => {}
        }
        if format == Output::Text {
            return Ok(ExitCode::from(128 + n));
        }
        o.why = "stopped".to_owned();
        o.ok = false;
    } else {
        rest.await;
    }
    if o.why.contains("/retry") {
        // The advice is for the window.
        let short: String = id.chars().take(8).collect();
        say(format!("cheaphand -r {short} opens the session for that."));
    }
    match format {
        Output::Text if !o.answer.is_empty() => put!("{}", fit(&o.answer, &stdout())),
        Output::Json => put!(
            "{}",
            json!({
                "ok": o.ok, "result": o.answer, "error": o.why, "session": id,
                "goal": o.goal, "turns": o.turns, "usage": o.usage, "spending": o.spending, "refused": o.refused,
            })
        ),
        _ => {}
    }
    Ok(match cut {
        Some(n) => ExitCode::from(128 + n),
        None if o.ok => ExitCode::SUCCESS,
        None => ExitCode::FAILURE,
    })
}

impl Outcome {
    /// Takes in what happened, and says whether that was the end.
    fn take(&mut self, e: &Event) -> bool {
        match e {
            Event::Ready { .. } => self.ready = true,
            // What was wrong before is over.
            Event::Busy => self.why.clear(),
            Event::Answer { text } if self.ready => {
                self.answer.clone_from(text);
                self.turns += 1;
            }
            Event::Goal { state, .. } => self.goal = Some(*state).filter(|s| *s != GoalState::Off),
            Event::Landed { how, why } if how != "done" => {
                self.why = if why.is_empty() {
                    how.clone()
                } else {
                    format!("{how}: {why}")
                };
            }
            Event::Usage {
                context,
                limit,
                input,
                output,
                cached,
                millicredits,
                requests,
                untold,
                ..
            } => {
                // Where no cost was told, there is none to give.
                let cost = (requests > untold).then_some(millicredits);
                self.usage = json!({"context": context, "limit": limit, "input": input, "output": output, "cached": cached, "millicredits": cost, "requests": requests, "untold": untold});
            }
            Event::Spending { spending } => self.spending = json!(spending),
            Event::Error { text, .. } => {
                self.why.clone_from(text);
                return !self.ready;
            }
            Event::Idle { aborted } => {
                let met = self.goal.is_none_or(|g| g == GoalState::Met);
                self.ok = !aborted && !self.answer.is_empty() && self.why.is_empty() && met;
                return true;
            }
            _ => {}
        }
        false
    }
}

/// What happens, for a person watching standard error.
fn narrate(e: &Happened) {
    let lead = if e.agent.is_some() { "  @ " } else { "" };
    match &e.event {
        Event::ToolStart { tool, args, .. } => {
            let tool = match tool.as_str() {
                "bash" => "$",
                "agent" => "@",
                t => t,
            };
            say(format!("{lead}> {tool} {}", first_line(args, 160)));
        }
        Event::ToolEnd {
            ok: false, output, ..
        } => {
            let last = output.trim().lines().next_back().unwrap_or_default();
            say(format!("{lead}  failed: {}", first_line(last, 160)));
        }
        Event::Permission { tool, .. } => {
            let how = "let it with --allow, --permissions auto or --yolo";
            say(format!("{lead}  {tool} was not approved: {how}"));
        }
        Event::Goal { state, why, .. } if !why.is_empty() => {
            let how = serde_json::to_value(state).unwrap_or_default();
            say(format!("goal {}: {why}", how.as_str().unwrap_or_default()));
        }
        Event::Landed { how, why } if !why.is_empty() => say(format!("{how}: {why}")),
        Event::Note { text } => say(format!("{lead}note: {text}")),
        Event::Error { text, .. } => say(format!("{lead}error: {text}")),
        Event::ContextEdited { before, after } => say(format!(
            "  the model edited its context: about {} to {} tokens",
            count(*before),
            count(*after)
        )),
        Event::Compacted { before, after, .. }
        | Event::Pill {
            before,
            after,
            place: Some(_),
            ..
        } => say(format!(
            "  the conversation was summarized: {} to {} tokens",
            count(*before),
            count(*after)
        )),
        _ => {}
    }
}
