#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod shell;
mod viewport;

use clap::Parser;
use eframe::egui;
use std::path::PathBuf;

/// Open a Rattle static study or the cantilever example.
#[derive(Parser)]
struct Args {
    /// Study JSON, with relative geometry paths resolved beside this file.
    study: Option<PathBuf>,
}

fn main() -> eframe::Result {
    let args = Args::parse();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        depth_buffer: 24,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([820.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rattle FEA",
        options,
        Box::new(move |cc| Ok(Box::new(shell::Desktop::new(&cc.egui_ctx, args.study)))),
    )
}
