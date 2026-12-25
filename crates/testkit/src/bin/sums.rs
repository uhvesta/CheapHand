//! An MCP server over standard streams with one tool, `add`, and with as many more as its first
//! argument says. It dies of 13, and never answers to 14.

use std::env::args;
use std::io::{BufRead, Write, stdin, stdout};

use serde_json::{Value, json};

fn tools() -> Vec<Value> {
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
    let more = (1..=more).map(|n| tool(format!("more_{n}"), format!("Add in the way number {n}")));
    [tool("add".into(), "Add two numbers".into())]
        .into_iter()
        .chain(more)
        .collect()
}

fn answer(m: &Value) -> Value {
    match m["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": m["params"]["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "sums", "version": "1"},
        }),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let n = |k: &str| m["params"]["arguments"][k].as_i64().unwrap_or_default();
            json!({"content": [{"type": "text", "text": format!("sum={}", n("a") + n("b"))}]})
        }
        _ => json!({}),
    }
}

fn main() {
    for line in stdin().lock().lines().map_while(Result::ok) {
        let m: Value = serde_json::from_str(&line).unwrap_or_default();
        match m["params"]["arguments"]["a"].as_i64() {
            Some(13) => return,
            Some(14) => continue,
            _ => {}
        }
        if !m["id"].is_null() {
            println!(
                "{}",
                json!({"jsonrpc": "2.0", "id": m["id"], "result": answer(&m)})
            );
            let _ = stdout().flush();
        }
    }
}
