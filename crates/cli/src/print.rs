//! `cheaphand -p`: one task from start to end, with the answer on standard output and everything
//! else on standard error.

use std::io::{Read, Write, stdin, stdout};
use std::process::ExitCode;

use cheaphand_core::text::{count, first_line};
use cheaphand_core::{Agent, Start, start};
use cheaphand_protocol::{Command, Decision, Event, GoalState, Happened, Keep};
use serde_json::{Value, json};

use crate::args::{Output, Task};
use crate::{Here, Stop, fit, pick_session, say};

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

pub(crate) async fn run(h: &Here, t: &Task) -> Result<ExitCode, Stop> {
    let mut prompt = t.print.clone().unwrap_or_default();
    if prompt == "-" {
        prompt.clear();
        stdin().read_to_string(&mut prompt)?;
    }
    if prompt.trim().is_empty() {
        return Err(Stop::usage("The message is empty"));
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
    while let Some(e) = events.recv().await {
        if format == Output::Stream {
            line(&Value::Object(e.to_params()));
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
    while events.recv().await.is_some() {}
    match format {
        Output::Text if !o.answer.is_empty() => println!("{}", fit(&o.answer, &stdout())),
        Output::Json => line(&json!({
            "ok": o.ok, "result": o.answer, "error": o.why, "session": id,
            "goal": o.goal, "turns": o.turns, "usage": o.usage, "spending": o.spending, "refused": o.refused,
        })),
        _ => {}
    }
    Ok(if o.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn line(v: &Value) {
    // A reader that has seen enough may be gone.
    let _ = writeln!(stdout(), "{v}");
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
