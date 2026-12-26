//! An MCP server over standard streams with one tool, `add`, and with as many more as its first
//! argument says. It dies of 13, never answers to 14, to 15 it asks the user for a few things and
//! tells what it got, and with 16 it gets one tool more.

use std::env::args;
use std::io::{BufRead, Write, stdin, stdout};

use serde_json::{Value, json};

fn tools(new: usize) -> Vec<Value> {
    let tool = |name: String, about: String| {
        json!({
            "name": name,
            "description": about,
            "inputSchema": {
                "type": "object",
                "properties": {"a": {"type": "number"}, "b": {"type": "number"}},
                "required": ["a", "b"],
            },
        })
    };
    let more: usize = args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(0);
    let more =
        (1..=more + new).map(|n| tool(format!("more_{n}"), format!("Add in the way number {n}")));
    [tool("add".into(), "Add two numbers".into())]
        .into_iter()
        .chain(more)
        .collect()
}

fn answer(m: &Value, new: usize) -> Value {
    match m["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": m["params"]["protocolVersion"],
            "capabilities": {"tools": {"listChanged": true}},
            "serverInfo": {"name": "sums", "version": "1"},
        }),
        "tools/list" => json!({"tools": tools(new)}),
        "tools/call" => {
            let n = |k: &str| m["params"]["arguments"][k].as_i64().unwrap_or_default();
            json!({"content": [{"type": "text", "text": format!("sum={}", n("a") + n("b"))}]})
        }
        _ => json!({}),
    }
}

/// What is asked of the user, with a field of each kind.
fn form() -> Value {
    json!({
        "message": "How are the sums to be made?",
        "requestedSchema": {
            "type": "object",
            "required": ["way", "digits"],
            "properties": {
                "way": {"type": "string", "title": "Way", "description": "How halves are rounded", "oneOf": [{"const": "up", "title": "Up"}, {"const": "even", "title": "To the even digit"}]},
                "of": {"type": "array", "title": "Numbers", "items": {"type": "string", "enum": ["Whole", "Broken", "Negative"]}, "default": ["Whole"]},
                "exact": {"type": "boolean", "title": "Exact", "default": true},
                "digits": {"type": "integer", "title": "Digits", "minimum": 0, "maximum": 9},
                "name": {"type": "string", "title": "Name", "description": "What the sums are called"},
            },
        },
    })
}

fn main() {
    let mut new = 0;
    let mut lines = stdin().lock().lines().map_while(Result::ok);
    while let Some(line) = lines.next() {
        let m: Value = serde_json::from_str(&line).unwrap_or_default();
        match m["params"]["arguments"]["a"].as_i64() {
            Some(13) => return,
            Some(14) => continue,
            Some(15) => {
                println!(
                    "{}",
                    json!({"jsonrpc": "2.0", "id": "form", "method": "elicitation/create", "params": form()})
                );
                let _ = stdout().flush();
                let parsed = |l: String| serde_json::from_str::<Value>(&l).unwrap_or_default();
                let Some(got) = lines.by_ref().map(parsed).find(|m| m["id"] == "form") else {
                    return;
                };
                let text = format!(
                    "got {}",
                    if got["error"].is_null() {
                        &got["result"]
                    } else {
                        &got["error"]
                    }
                );
                let result = json!({"content": [{"type": "text", "text": text}]});
                println!(
                    "{}",
                    json!({"jsonrpc": "2.0", "id": m["id"], "result": result})
                );
                let _ = stdout().flush();
                continue;
            }
            Some(16) => {
                new += 1;
                println!(
                    "{}",
                    json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
                );
            }
            _ => {}
        }
        if !m["id"].is_null() {
            println!(
                "{}",
                json!({"jsonrpc": "2.0", "id": m["id"], "result": answer(&m, new)})
            );
            let _ = stdout().flush();
        }
    }
}
