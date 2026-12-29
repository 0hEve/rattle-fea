#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod icons;
mod shell;
mod theme;
mod viewport;
mod widgets;

use anyhow::{Context as _, Result};
use clap::{Parser, ValueEnum};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Clone, Copy, ValueEnum)]
enum ResultField {
    VonMises,
    Displacement,
}

#[derive(Clone, Copy, ValueEnum)]
enum Appearance {
    System,
    Light,
    Dark,
}

/// Open a Rattle static study or the cantilever example.
#[derive(Parser)]
struct Args {
    /// Study JSON, with relative geometry paths resolved beside this file.
    study: Option<PathBuf>,

    /// Solve on open and keep the interactive workbench open.
    #[arg(long)]
    solve: bool,

    /// Solve, save the rendered workbench to a new PNG, then exit. Requires a display.
    #[arg(long, value_name = "NEW.png")]
    snapshot: Option<PathBuf>,

    /// Initial result field.
    #[arg(long, value_enum, default_value = "von-mises")]
    field: ResultField,

    /// Hide the undeformed outline.
    #[arg(long)]
    no_outline: bool,

    /// Colors of the workbench.
    #[arg(long, value_enum, default_value = "system")]
    theme: Appearance,
}

impl Args {
    fn solve_on_open(&self) -> bool {
        self.solve || self.snapshot.is_some()
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let solve = args.solve_on_open();
    let (done, outcome) = mpsc::channel();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 850.0])
            .with_min_inner_size([820.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rattle FEA",
        options,
        Box::new(move |cc| Ok(Box::new(shell::Desktop::launch(&cc.egui_ctx, args, done)?))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    if solve {
        outcome
            .try_recv()
            .context("Workbench closed before the requested operation completed")??;
    }
    Ok(())
}
