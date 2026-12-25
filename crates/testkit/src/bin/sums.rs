//! An MCP server over standard streams with one tool, `add`. It dies of 13, and never answers to 14.

use std::io::{BufRead, Write, stdin, stdout};

use serde_json::{Value, json};

fn answer(m: &Value) -> Value {
    match m["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": m["params"]["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "sums", "version": "1"},
        }),
        "tools/list" => json!({"tools": [{
            "name": "add",
            "description": "Add two numbers",
            "inputSchema": {
                "type": "object",
                "properties": {"a": {"type": "number"}, "b": {"type": "number"}},
                "required": ["a", "b"],
            },
        }]}),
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
