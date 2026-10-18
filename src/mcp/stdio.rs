//! stdio transport: newline-delimited JSON-RPC. stdout carries only protocol messages.

use super::{headless::Headless, protocol, Backend};
use anyhow::{bail, Result};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::Path;

/// One message per input line, one response per output line.
pub fn serve(b: &mut dyn Backend, input: impl BufRead, mut output: impl Write) -> Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => protocol::handle(b, &msg),
            Err(_) => Some(protocol::error(Value::Null, -32700, "Parse error")),
        };
        if let Some(r) = resp {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// `fvc --mcp <catalog>`: password from the FVC_PASSWORD environment variable.
pub fn run(path: &Path) -> Result<()> {
    let Ok(password) = std::env::var("FVC_PASSWORD") else {
        bail!("Set FVC_PASSWORD to the catalog password");
    };
    let mut h = Headless::open(path, &password)?;
    let served = serve(&mut h, std::io::stdin().lock(), std::io::stdout().lock());
    h.shutdown()?;
    served
}
