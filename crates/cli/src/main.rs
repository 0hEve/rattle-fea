//! Local static studies. stdout is JSON except for deck. Progress and diagnostics go to stderr.
mod output;

use anyhow::{ensure, Context, Result};
use clap::{Parser, Subcommand};
use output::{Format, Outputs};
use rattle_core::{
    build_mesh, materials, mesh_stats, prepare, solve, Cancel, Geometry, Mesh, MeshStats, Study,
};
use serde::Serialize;
use serde_json::json;
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser)]
#[command(
    name = "rattle",
    version,
    about = "Static solid analysis in mm, N and MPa. Prints JSON except for the plain-text deck."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List built-in materials, including Young's modulus in MPa and density in kg/m³.
    Materials,
    /// Print an editable cantilever study, optionally saving a copy.
    Demo {
        /// New study JSON file.
        #[arg(short, long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Mesh the study and show face IDs, areas, bounds and outward normals.
    Inspect {
        study: PathBuf,
        /// Zero-based index of the first face to show.
        #[arg(long, default_value_t = 0)]
        offset: usize,
        /// Number of faces to return (1–100).
        #[arg(long, default_value_t = 25, value_parser = clap::value_parser!(u16).range(1..=100))]
        limit: u16,
    },
    /// Check the mesh, material, supports, loads and solver settings without solving.
    Validate { study: PathBuf },
    /// Print a prepared plain-text mesh for rattle-native --stdin.
    Deck { study: PathBuf },
    /// Solve once and print a bounded summary. Output files must be new.
    Solve {
        study: PathBuf,
        /// Save the same JSON summary printed to stdout.
        #[arg(long, value_name = "FILE")]
        summary: Option<PathBuf>,
        /// Write an ASCII ParaView unstructured grid with raw cell stress tensors.
        #[arg(long, value_name = "FILE")]
        vtu: Option<PathBuf>,
        /// Write the same grid with full-precision binary arrays for faster export.
        #[arg(long, value_name = "FILE")]
        vtu_binary: Option<PathBuf>,
        /// Write node IDs, coordinates, displacements and support reactions.
        #[arg(long, value_name = "FILE")]
        nodes_csv: Option<PathBuf>,
        /// Write tetrahedron IDs, connectivity, centroids and raw stress results.
        #[arg(long, value_name = "FILE")]
        elements_csv: Option<PathBuf>,
    },
}

fn read_study(path: &Path) -> Result<Study> {
    let file = File::open(path).with_context(|| format!("cannot open study {}", path.display()))?;
    let mut study: Study = serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("invalid study {}", path.display()))?;
    if let Geometry::Step { path: source } | Geometry::Stl { path: source, .. } =
        &mut study.geometry
    {
        ensure!(!source.as_os_str().is_empty(), "geometry path is empty");
        if source.is_relative() {
            *source = path.parent().unwrap_or(Path::new(".")).join(&*source);
        }
    }
    Ok(study)
}

// Mesh and solver warning counts may scale with the input. Make truncation explicit.
fn bound_warnings(warnings: &mut Vec<String>) -> bool {
    let mut truncated = warnings.len() > 4;
    warnings.truncate(4);
    for warning in warnings {
        if warning.len() > 192 {
            warning.truncate(warning.floor_char_boundary(192));
            truncated = true;
        }
    }
    truncated
}

#[derive(Serialize)]
struct MeshReport {
    #[serde(flatten)]
    stats: MeshStats,
    warnings_truncated: bool,
    face_count: usize,
    mesh_seconds: f64,
}

fn mesh_study(study: &Study) -> Result<(Mesh, MeshReport)> {
    eprintln!("Meshing geometry");
    let start = Instant::now();
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    let mut stats = mesh_stats(&mesh)?;
    let seconds = start.elapsed().as_secs_f64();
    eprintln!(
        "Meshed {} nodes and {} tetrahedra in {seconds:.6} s",
        stats.nodes, stats.elements
    );
    let report = MeshReport {
        warnings_truncated: bound_warnings(&mut stats.warnings),
        stats,
        face_count: mesh.faces.len(),
        mesh_seconds: seconds,
    };
    Ok((mesh, report))
}

fn solve_study(path: &Path, mut outputs: Outputs) -> Result<()> {
    let study = read_study(path)?;
    let (mesh, stats) = mesh_study(&study)?;
    eprintln!(
        "Solving with relative tolerance {:.3e}",
        study.solver.relative_tolerance
    );
    let start = Instant::now();
    let mut solution = solve(
        &mesh,
        &study,
        &Cancel::new(false),
        &|iteration, residual| {
            if iteration <= 1 || iteration % 25 == 0 {
                eprintln!("Iteration {iteration}, relative residual {residual:.3e}");
            }
        },
    )?;
    let solve_wall_seconds = start.elapsed().as_secs_f64();
    let summary = &mut solution.summary;
    eprintln!(
        "Solved in {solve_wall_seconds:.6} s after {} iterations, relative residual {:.3e}",
        summary.iterations, summary.relative_residual
    );
    let truncated = bound_warnings(&mut summary.warnings);
    let position = mesh
        .nodes
        .get(summary.max_displacement_node)
        .context("invalid peak displacement node")?;
    let displacement = solution
        .displacement
        .get(summary.max_displacement_node)
        .context("missing peak displacement vector")?;
    let centroid = rattle_core::export::element_centroid_mm(&mesh, summary.max_von_mises_element)?;
    let [xx, yy, zz, xy, yz, zx] = solution
        .stress
        .get(summary.max_von_mises_element)
        .context("missing peak stress tensor")?;
    let mut report = serde_json::to_value(summary)?;
    report["warnings_truncated"] = json!(truncated);
    report["max_displacement_position_mm"] = json!(position);
    report["max_displacement_vector_mm"] = json!(displacement);
    report["max_von_mises_centroid_mm"] = json!(centroid);
    report["stress_at_max_von_mises_mpa"] = json!({
        "xx": xx, "yy": yy, "zz": zz, "xy": xy, "yz": yz, "zx": zx
    });
    let export = outputs.write_fields(&mesh, &solution)?;
    let result = json!({
        "mesh": stats,
        "solver": study.solver,
        "summary": report,
        "solve_wall_seconds": solve_wall_seconds,
        "field_export_seconds": export.as_secs_f64()
    });
    print_json(&result, Some(outputs))
}

fn print_json(value: &impl Serialize, outputs: Option<Outputs>) -> Result<()> {
    let mut json = serde_json::to_vec_pretty(value)?;
    json.push(b'\n');
    if let Some(outputs) = outputs {
        outputs.publish(&json)?;
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&json)?;
    stdout.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Materials => print_json(&materials(), None),
        Command::Demo { out } => print_json(
            &Study::default(),
            Some(Outputs::stage([(Format::Json, out)])?),
        ),
        Command::Inspect {
            study,
            offset,
            limit,
        } => {
            let (mesh, stats) = mesh_study(&read_study(&study)?)?;
            let count = mesh.faces.len();
            ensure!(
                offset <= count,
                "offset {offset} exceeds the face count {count}"
            );
            let end = (offset + usize::from(limit)).min(count);
            print_json(
                &json!({
                    "mesh": stats,
                    "offset": offset,
                    "next_offset": (end < count).then_some(end),
                    "faces": &mesh.faces[offset..end]
                }),
                None,
            )
        }
        Command::Validate { study } => {
            let study = read_study(&study)?;
            let (mesh, stats) = mesh_study(&study)?;
            let mut boundary = prepare(&mesh, &study)?;
            let truncated = bound_warnings(&mut boundary.warnings);
            print_json(
                &json!({
                    "valid": true,
                    "mesh": stats,
                    "locked_dofs": boundary.fixed.iter().flatten().filter(|&&v| v).count(),
                    "loaded_nodes": boundary.forces.iter().filter(|&&f| f != [0.0; 3]).count(),
                    "warnings": boundary.warnings,
                    "warnings_truncated": truncated
                }),
                None,
            )
        }
        Command::Deck { study } => {
            let study = read_study(&study)?;
            let (mesh, report) = mesh_study(&study)?;
            let boundary = prepare(&mesh, &study)?;
            for warning in report.stats.warnings.iter().chain(&boundary.warnings) {
                eprintln!("Warning: {warning}");
            }
            if report.warnings_truncated {
                eprintln!("Mesh warnings were truncated");
            }
            output::write_deck(io::stdout().lock(), &study, &mesh, &boundary)
        }
        Command::Solve {
            study,
            summary,
            vtu,
            vtu_binary,
            nodes_csv,
            elements_csv,
        } => {
            let outputs = Outputs::stage([
                (Format::Vtu, vtu),
                (Format::VtuBinary, vtu_binary),
                (Format::Nodes, nodes_csv),
                (Format::Elements, elements_csv),
                (Format::Json, summary),
            ])?;
            solve_study(&study, outputs)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn step_and_stl_sources_resolve_against_the_study_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.json");
        let mut study = Study::default();
        for geometry in [
            Geometry::Step {
                path: "cad/bar.step".into(),
            },
            Geometry::Stl {
                path: "cad/bar.stl".into(),
                scale_to_mm: 25.4,
            },
            Geometry::Step {
                path: dir.path().join("absolute.step"),
            },
        ] {
            study.geometry = geometry;
            fs::write(&path, serde_json::to_vec(&study).unwrap()).unwrap();
            let reloaded = read_study(&path).unwrap();
            match &mut study.geometry {
                Geometry::Step { path } | Geometry::Stl { path, .. } => {
                    *path = dir.path().join(&*path)
                }
                _ => unreachable!(),
            }
            assert_eq!(reloaded, study);
        }
    }

    #[test]
    fn warning_limits_are_visible_and_preserve_utf8() {
        let mut warnings = vec!["ok".to_owned()];
        assert!(!bound_warnings(&mut warnings));
        warnings.extend(vec![format!("x{}", "é".repeat(128)); 5]);
        assert!(bound_warnings(&mut warnings));
        assert_eq!(warnings.len(), 4);
        assert_eq!(warnings[1].len(), 191);
    }
}
