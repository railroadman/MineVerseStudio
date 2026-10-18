//! MCP (Model Context Protocol) server: the catalog's functions as MCP tools.
//! Transports: stdio (`fvc --mcp <catalog>`, no window) and HTTP inside the GUI (`--mcp-port`).
//! Keep in sync with the UI: every user-facing function needs a tool (see docs/mcp.md).

pub mod headless;
pub mod http;
pub mod protocol;
pub mod stdio;
pub mod tools;
#[cfg(test)]
mod tests;

use crate::db::Db;
use crate::indexer::Job;
use anyhow::{anyhow, Result};
use std::path::PathBuf;

/// Indexing progress reported by `index_status`.
#[derive(Default)]
pub struct IndexStatus {
    pub running: bool,
    /// "2/5  c:\videos\a.mp4"
    pub current: String,
    /// 0..1 over files.
    pub progress: f32,
    /// Last lines of the indexing log (max 50).
    pub log: Vec<String>,
}

/// What a tool may use. GUI (`App`) and headless (`Headless`) implement it.
pub trait Backend {
    /// Err("No catalog open") when there is none.
    fn db(&self) -> Result<&Db>;
    fn catalog_path(&self) -> Option<PathBuf>;
    /// Called after every tool that changed the catalog. GUI: reload lists/caches. Headless: save the file.
    fn after_mutation(&mut self) -> Result<()>;
    fn save(&mut self) -> Result<()>;
    fn index_start(&mut self, job: Job) -> Result<()>;
    fn index_status(&mut self) -> IndexStatus;
    /// true = a running job was told to stop.
    fn index_cancel(&mut self) -> bool;
    fn select_video(&mut self, _id: i64) -> Result<()> {
        Err(gui_only())
    }
    fn play_video(&mut self, _id: i64, _time: f64) -> Result<()> {
        Err(gui_only())
    }
    fn stop_player(&mut self) -> Result<()> {
        Err(gui_only())
    }
}

pub fn gui_only() -> anyhow::Error {
    anyhow!("This tool needs the running GUI (start fvc with --mcp-port)")
}
