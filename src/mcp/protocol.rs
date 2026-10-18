//! JSON-RPC 2.0 dispatch of MCP messages (no batches).

use super::{tools, Backend};
use serde_json::{json, Value};

pub const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Response to one JSON-RPC message; None for notifications (no "id").
pub fn handle(b: &mut dyn Backend, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    if !msg.is_object() || msg.get("jsonrpc") != Some(&json!("2.0")) {
        return Some(error(id, -32600, "Invalid Request"));
    }
    let Some(method) = msg.get("method").and_then(Value::as_str) else {
        return Some(error(id, -32600, "Invalid Request"));
    };
    let req_id = msg.get("id").cloned()?;
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    Some(match dispatch(b, method, &params) {
        Ok(result) => json!({"jsonrpc": "2.0", "id": req_id, "result": result}),
        Err((code, message)) => error(req_id, code, &message),
    })
}

fn dispatch(b: &mut dyn Backend, method: &str, params: &Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).copied().unwrap_or(VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "fast-video-cataloger", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Video catalog. Use list_videos to find videos, get_video for details, \
                    catalog_info for totals. Changes are saved automatically."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools::list()})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Err((-32602, "Missing tool name".into()));
            };
            if tools::find(name).is_none() {
                return Err((-32602, format!("Unknown tool: {name}")));
            }
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            // Tool failures are results with isError (MCP spec), not JSON-RPC errors.
            Ok(tools::call(b, name, &args).unwrap_or_else(|e| {
                json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true})
            }))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    }
}
