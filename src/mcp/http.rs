//! Streamable HTTP transport inside the GUI: POST /mcp on 127.0.0.1. Requests are handed to the UI
//! thread through a channel, so the catalog is only ever touched by the GUI.

use super::protocol;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::io::Read;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;
use tiny_http::{Header, Method, Response, Server};

const MAX_BODY: u64 = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(120);

/// A JSON-RPC message for the UI thread; `reply` gets the response (None = notification).
pub struct Request {
    pub msg: Value,
    pub reply: Sender<Option<Value>>,
}

pub struct HttpServer {
    pub port: u16,
    server: Arc<Server>,
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

/// Listens on 127.0.0.1:port (0 = any free port). `wake` is called for every request (repaints the GUI).
pub fn start(port: u16, token: Option<String>, tx: Sender<Request>, wake: impl Fn() + Send + 'static) -> Result<HttpServer> {
    let server = Arc::new(
        Server::http(("127.0.0.1", port)).map_err(|e| anyhow!("MCP server cannot listen on 127.0.0.1:{port}: {e}"))?,
    );
    let actual = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(port);
    let worker = server.clone();
    std::thread::spawn(move || {
        for rq in worker.incoming_requests() {
            handle(rq, token.as_deref(), &tx, &wake);
        }
    });
    Ok(HttpServer { port: actual, server })
}

fn handle(mut rq: tiny_http::Request, token: Option<&str>, tx: &Sender<Request>, wake: &dyn Fn()) {
    let path = rq.url().split('?').next().unwrap_or("").to_string();
    if path != "/mcp" {
        return respond(rq, 404, "");
    }
    if !matches!(rq.method(), Method::Post) {
        return respond(rq, 405, "");
    }
    if header(&rq, "Origin").is_some_and(|o| !local_origin(&o)) {
        return respond(rq, 403, "");
    }
    if let Some(t) = token {
        if header(&rq, "Authorization").as_deref() != Some(&format!("Bearer {t}")) {
            return respond(rq, 401, "");
        }
    }
    let mut body = Vec::new();
    if rq.as_reader().take(MAX_BODY + 1).read_to_end(&mut body).is_err() {
        return respond(rq, 400, "");
    }
    if body.len() as u64 > MAX_BODY {
        return respond(rq, 413, "");
    }
    let msg = match serde_json::from_slice::<Value>(&body) {
        Ok(m) => m,
        Err(_) => return respond(rq, 200, &protocol::error(Value::Null, -32700, "Parse error").to_string()),
    };
    let (reply_tx, reply_rx) = channel();
    if tx.send(Request { msg, reply: reply_tx }).is_err() {
        return respond(rq, 503, "");
    }
    wake();
    match reply_rx.recv_timeout(TIMEOUT) {
        Ok(Some(v)) => respond(rq, 200, &v.to_string()),
        Ok(None) => respond(rq, 202, ""),
        Err(_) => respond(rq, 503, ""),
    }
}

fn respond(rq: tiny_http::Request, code: u16, body: &str) {
    let mut resp = Response::from_string(body).with_status_code(code);
    if let Ok(h) = Header::from_bytes("Content-Type", "application/json") {
        resp = resp.with_header(h);
    }
    let _ = rq.respond(resp);
}

fn header(rq: &tiny_http::Request, name: &'static str) -> Option<String> {
    rq.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// Browsers send Origin; only local pages may talk to the server (DNS rebinding protection).
fn local_origin(origin: &str) -> bool {
    ["http://127.0.0.1", "http://localhost"].iter().any(|p| origin == *p || origin.starts_with(&format!("{p}:")))
}
