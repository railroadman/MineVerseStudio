#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod crypt;
mod db;
mod export;
mod indexer;
mod lock;
mod maintenance;
mod mcp;
mod moments;
mod theme;
mod vlc;

use std::path::PathBuf;

/// `fvc [catalog.fvc] [--mcp-port <N>]` opens the GUI (+ HTTP MCP server);
/// `fvc --mcp <catalog.fvc>` serves MCP over stdio without a window (password in FVC_PASSWORD).
fn main() -> eframe::Result<()> {
    let mut catalog = None;
    let mut mcp_stdio = None;
    let mut mcp_port = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--mcp" => match args.next() {
                Some(p) => mcp_stdio = Some(PathBuf::from(p)),
                None => {
                    eprintln!("--mcp needs a catalog path");
                    std::process::exit(2);
                }
            },
            "--mcp-port" => match args.next().and_then(|p| p.parse::<u16>().ok()) {
                Some(p) => mcp_port = Some(p),
                None => {
                    eprintln!("--mcp-port needs a port number");
                    std::process::exit(2);
                }
            },
            _ => catalog = Some(PathBuf::from(a)),
        }
    }
    if let Some(path) = mcp_stdio {
        if let Err(e) = mcp::stdio::run(&path) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 860.0])
            .with_min_inner_size([900.0, 500.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "MineVerse Studio",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, catalog, mcp_port)))),
    )
}
