//! A session as a document.

use cheaphand_protocol::{Event, Happened};

use crate::text::{change_pastes, cut_bytes, read_summary};

/// Stands behind each message, so that what follows isn't taken for the user's word. Whoever looks at
/// the document doesn't see it.
pub(crate) const AGENT_MARK: &str = "<!-- agent -->";

/// What was said and done, as Markdown.
pub fn markdown_of(title: &str, log: &[Happened]) -> String {
    let title = if title.is_empty() {
        "Conversation"
    } else {
        title
    };
    let text = told_in(log).replace(&format!("\n{AGENT_MARK}\n"), "");
    format!("# {title}\n{text}")
}

/// The same for a part of it, with a mark behind each message.
pub fn told_in(log: &[Happened]) -> String {
    let mut out = String::new();
    for h in log.iter().filter(|h| h.agent.is_none()) {
        match &h.event {
            Event::Told { title, text, .. } => {
                out.push_str(&format!(
                    "\n## From the session \"{title}\"\n\n{}\n\n{AGENT_MARK}\n",
                    text.trim()
                ));
            }
            Event::User { text } => {
                let text = pasted_out(text.trim());
                out.push_str(&format!("\n## You\n\n{text}\n\n{AGENT_MARK}\n"));
            }
            Event::Answer { text } => out.push_str(&format!("\n{}\n", text.trim())),
            Event::ToolStart { tool, args, .. } => {
                let shown = if tool == "bash" || tool == "!" {
                    format!("$ {args}")
                } else {
                    format!("{tool} {args}")
                };
                out.push_str(&format!("\n{}", fenced(&shown, "")));
            }
            Event::ToolEnd { output, .. } if !output.trim().is_empty() => {
                out.push_str(&format!(
                    "\n{}",
                    fenced(&cut_bytes(output.trim_end(), 20_000), "text")
                ));
            }
            Event::Changed { files, .. } => {
                out.push_str("\nFiles changed:\n\n");
                for f in files {
                    let kind = if f.kind == "changed" {
                        String::new()
                    } else {
                        format!("({}) ", f.kind)
                    };
                    out.push_str(&format!("- `{}` {kind}+{} −{}\n", f.path, f.add, f.del));
                }
            }
            Event::Compacted { .. } => {
                out.push_str("\n*The conversation was summarized here to free up context.*\n")
            }
            Event::Pill { label, text, .. } => {
                let text = read_summary(text).1;
                out.push_str(&format!("\n*Put aside here: {label}*\n\n{text}\n"))
            }
            Event::Aside { question, answer } => out.push_str(&format!(
                "\n> On the side: {question}\n>\n> {}\n",
                answer.trim().replace('\n', "\n> ")
            )),
            Event::Error { text, .. } => {
                out.push_str(&format!("\n> Error: {}\n", text.replace('\n', "\n> ")))
            }
            _ => {}
        }
    }
    out
}

/// A code block whose fence is longer than any in `text`.
/// A message with what was pasted into it as blocks of text.
fn pasted_out(message: &str) -> String {
    change_pastes(message, |p| Some(fenced(p.text, "").trim_end().to_owned()))
}

fn fenced(text: &str, kind: &str) -> String {
    let mut fence = "```".to_owned();
    while text.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}{kind}\n{text}\n{fence}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_in_a_conversation_cant_end_its_block() {
        let log = [
            Event::User { text: "hi".into() },
            Event::ToolStart {
                id: "1".into(),
                tool: "bash".into(),
                args: "cat a.md".into(),
            },
            Event::ToolEnd {
                id: "1".into(),
                ok: true,
                output: "```\nx\n```\nexit 0".into(),
                ms: 1,
            },
            Event::Answer {
                text: "Done.".into(),
            },
        ]
        .map(Happened::from);
        assert_eq!(
            markdown_of("T", &log),
            "# T\n\n## You\n\nhi\n\n```\n$ cat a.md\n```\n\n````text\n```\nx\n```\nexit 0\n````\n\nDone.\n"
        );
    }
}
