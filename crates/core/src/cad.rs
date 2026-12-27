//! Host-side CAD import. Only generated commands and fixed basenames reach Gmsh.
mod gmsh;
mod msh;
pub(crate) mod sizing;
mod stl;
mod topology;
mod units;

use crate::{mesh, Cancel, Geometry, Mesh, MeshSettings, Sum, MAX_NODES};
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

/// Mesh one STEP solid or one closed, oriented STL shell in millimetres.
pub fn import(geometry: &Geometry, settings: &MeshSettings) -> Result<Mesh> {
    import_cancellable(geometry, settings, &Cancel::default())
}

pub(crate) fn import_cancellable(
    geometry: &Geometry,
    settings: &MeshSettings,
    cancel: &Cancel,
) -> Result<Mesh> {
    validate(settings)?;
    let (path, kind) = match geometry {
        Geometry::Step { path } => (path, "step"),
        Geometry::Stl { path, scale_to_mm } => {
            ensure!(
                scale_to_mm.is_finite() && *scale_to_mm > 0.,
                "STL requires a finite, positive scale_to_mm (1 for mm, 25.4 for inches)"
            );
            (path, "stl")
        }
        Geometry::Block { .. } => bail!("Use build_mesh for a block, not CAD import"),
    };
    ensure!(
        !settings.split_stl_planes || kind == "stl",
        "split_stl_planes applies only to STL imports"
    );
    let fields = sizing::fields(kind, settings)?;
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    ensure!(
        ext.eq_ignore_ascii_case(kind) || (kind == "step" && ext.eq_ignore_ascii_case("stp")),
        "Expected a {} file",
        if kind == "step" {
            ".step or .stp"
        } else {
            ".stl"
        }
    );
    ensure!(
        path.is_file(),
        "CAD file not found or not a regular file: {}",
        path.display()
    );
    let input = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let mut builder = tempfile::Builder::new();
    builder.prefix("rattle-cad-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir()
        .context("Cannot create private CAD working directory")?;
    let work = dir.path();
    mesh::check_cancel(cancel)?;
    // Never merge a supplied path as Gmsh source, even if it has a CAD suffix.
    let mut unit_warning = None;
    let source = if let Geometry::Stl { scale_to_mm, .. } = geometry {
        let skin = File::create(work.join("skin.msh"))?;
        let (volume, area) = stl::convert(input, *scale_to_mm, skin, settings.split_stl_planes)?;
        gmsh::Source::Stl { volume, area }
    } else {
        unit_warning = units::stage(input, File::create(work.join("part.step"))?)?;
        gmsh::Source::Step
    };
    mesh::check_cancel(cancel)?;
    let (measures, warnings) = gmsh::run(work, source, settings, &fields, cancel)?;
    mesh::check_cancel(cancel)?;
    let file = File::open(work.join("solid.msh")).context("Gmsh did not produce a volume mesh")?;
    let (mut mesh, ids, volume) = msh::read(file, settings.max_nodes, kind)?;
    mesh::check_cancel(cancel)?;
    if let Some(warning) = unit_warning {
        mesh.warnings.insert(0, warning.into());
    }
    mesh::describe_faces(&mut mesh, &ids)?;
    for local in &settings.face_sizes {
        mesh.face_index(&local.face)?;
    }
    let mut area = Sum::default();
    for face in &mesh.faces {
        area.add(face.area_mm2);
    }
    ensure!(area.value.is_finite(), "Mesh surface area is out of range");
    // Keep the actionable diagnostics visible even in bounded summaries.
    warn_resolution(
        &mut mesh.warnings,
        kind,
        measures,
        volume,
        area.value,
        settings.size_mm,
    );
    if kind == "step" {
        let areas = File::open(work.join("step-areas.txt"))
            .context("Gmsh did not report STEP face areas")?;
        warn_step_areas(&mut mesh, BufReader::new(areas))?;
    }
    mesh.warnings.extend(warnings);
    if kind == "stl" {
        let warning = if settings.split_stl_planes {
            "STL is faceted. Sparse or noisy flat regions may remain joined. Verify the unit scale, patch areas and normals before applying loads."
        } else {
            "STL is faceted. Verify the unit scale and inspect the remeshed patches before applying loads."
        };
        mesh.warnings.push(warning.into());
    }
    Ok(mesh)
}

fn warn_step_areas(mesh: &mut Mesh, source: impl BufRead) -> Result<()> {
    // Tags can be sparse. Match each source ID exactly once, independent of
    // record order, and keep only the two worst errors for the warning.
    let mut remaining: HashMap<_, _> = mesh
        .faces
        .iter()
        .map(|f| (f.id.as_str(), f.area_mm2))
        .collect();
    let mut count = 0;
    let mut worst = [("", 0.0_f64); 2];
    for line in source.lines() {
        let line = line?;
        let mut fields = line.split_ascii_whitespace();
        while let Some(id) = fields.next() {
            let (id, area) = remaining
                .remove_entry(id)
                .context("Duplicate or unknown STEP face in Gmsh area measurements")?;
            let reference = fields
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.)
                .context("Invalid or missing Gmsh STEP face area")?;
            let error = (area - reference) / reference * 100.;
            ensure!(error.is_finite(), "STEP face area error is out of range");
            if error.abs() > 2. {
                count += 1;
                let mut candidate = (id, error);
                for slot in &mut worst {
                    if candidate.1.abs() > slot.1.abs() {
                        std::mem::swap(slot, &mut candidate);
                    }
                }
            }
        }
    }
    ensure!(remaining.is_empty(), "Missing Gmsh STEP face areas");
    if count > 0 {
        let noun = if count == 1 { "face" } else { "faces" };
        let sample = worst
            .iter()
            .take(count)
            .map(|(id, error)| {
                if error.abs() < 1e4 {
                    format!("{id} {error:+.1}%")
                } else {
                    format!("{id} {error:+.1e}%")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        mesh.warnings.push(format!(
            "STEP face area error >2% on {count} {noun}. Worst {sample}. Clear min_size_mm, refine and recheck pressure loads."
        ));
    }
    Ok(())
}

fn warn_resolution(
    warnings: &mut Vec<String>,
    kind: &str,
    source: gmsh::SourceMeasures,
    volume: f64,
    area: f64,
    target: f64,
) {
    let display = |n: f64| {
        if (0.1..1.).contains(&n) {
            format!("{n:.3}")
        } else if (1.0..1e6).contains(&n) {
            format!("{n:.2}")
        } else {
            format!("{n:.2e}")
        }
    };
    let dv = (volume - source.volume_mm3) / source.volume_mm3;
    let da = (area - source.area_mm2) / source.area_mm2;
    if dv.abs() > 0.02 || da.abs() > 0.02 {
        let advice = if kind == "stl" {
            "Check the STL facets."
        } else {
            "Raise curvature_samples."
        };
        warnings.push(format!(
            "Mesh vs {} volume {}/{} mm³ ({:+.1}%), surface area {}/{} mm² ({:+.1}%). Lower size_mm, clear min_size_mm. {advice}",
            kind.to_ascii_uppercase(), display(volume), display(source.volume_mm3), dv * 100.,
            display(area), display(source.area_mm2), da * 100.,
        ));
    }
    if source.shortest_span_mm < 3. * target {
        warnings.push(format!(
            "Bending may be too stiff. Shortest span {} mm < 3 × {} mm global target (axis-aligned heuristic). Lower size_mm and recheck deflection.",
            display(source.shortest_span_mm), display(target),
        ));
    }
}

fn validate(s: &MeshSettings) -> Result<()> {
    ensure!(
        s.divisions.is_none(),
        "divisions applies only to blocks. Set size_mm for CAD"
    );
    ensure!(
        s.size_mm.is_finite() && s.size_mm > 0.,
        "size_mm must be positive and finite"
    );
    if let Some(min) = s.min_size_mm {
        ensure!(
            min > 0. && min <= s.size_mm,
            "min_size_mm must be positive and at most size_mm"
        );
    }
    ensure!(
        (4..=MAX_NODES).contains(&s.max_nodes),
        "CAD max_nodes must be between 4 and {MAX_NODES}"
    );
    ensure!(
        s.curvature_samples <= s.max_nodes,
        "curvature_samples must not exceed max_nodes"
    );
    ensure!(
        s.feature_angle_deg > 0. && s.feature_angle_deg <= 180.,
        "feature_angle_deg must be in (0, 180]"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
