//! Check every requested destination before meshing. Publish only complete files.
use anyhow::{bail, ensure, Context, Result};
use rattle_core::{
    write_elements_csv, write_nodes_csv, write_vtu, write_vtu_binary, Boundary, Mesh, Solution,
    Study,
};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;

/// One whitespace-delimited record per line for the standalone Rattle reader.
/// Keep applied forces on locked axes so it can recover support reactions.
pub fn write_deck(out: impl Write, study: &Study, mesh: &Mesh, boundary: &Boundary) -> Result<()> {
    let n = mesh.nodes.len();
    ensure!(
        boundary.fixed.len() == n && boundary.forces.len() == n,
        "prepared boundary must have one mask and force per node"
    );
    let mut out = BufWriter::with_capacity(64 * 1024, out);
    writeln!(
        out,
        "{n} {} {:?} {:?} {:?} {}",
        mesh.tets.len(),
        study.material.young_mpa,
        study.material.poisson,
        study.solver.relative_tolerance,
        study.solver.max_iterations
    )?;
    for (i, [x, y, z]) in mesh.nodes.iter().enumerate() {
        let [lx, ly, lz] = boundary.fixed[i].map(u8::from);
        let [fx, fy, fz] = boundary.forces[i];
        writeln!(out, "{x:?} {y:?} {z:?} {lx} {ly} {lz} {fx:?} {fy:?} {fz:?}")?;
    }
    for [a, b, c, d] in &mesh.tets {
        writeln!(out, "{a} {b} {c} {d}")?;
    }
    out.flush()?;
    Ok(())
}

pub enum Format {
    Json,
    Vtu,
    VtuBinary,
    Nodes,
    Elements,
}

struct Pending {
    format: Format,
    path: PathBuf,
    file: NamedTempFile,
}

pub struct Outputs(Vec<Pending>);

impl Outputs {
    pub fn stage(paths: impl IntoIterator<Item = (Format, Option<PathBuf>)>) -> Result<Self> {
        let mut files: Vec<Pending> = Vec::new();
        for (format, requested) in paths {
            let Some(requested) = requested else { continue };
            let name = requested.file_name().context("output needs a file name")?;
            ensure!(
                name != "-"
                    && requested
                        .as_os_str()
                        .as_encoded_bytes()
                        .ends_with(name.as_encoded_bytes()),
                "expected an output file path, got {}",
                requested.display()
            );
            let parent = requested
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let parent = parent
                .canonicalize()
                .with_context(|| format!("cannot open output directory {}", parent.display()))?;
            let path = parent.join(name);
            ensure!(
                !files.iter().any(|f| f.path == path),
                "duplicate output path {}",
                requested.display()
            );
            match path.symlink_metadata() {
                Ok(_) => bail!("refusing to overwrite {}", requested.display()),
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("cannot inspect {}", requested.display()))
                }
            }
            let file = NamedTempFile::new_in(&parent)
                .with_context(|| format!("cannot stage {}", requested.display()))?;
            files.push(Pending { format, path, file });
        }
        Ok(Self(files))
    }

    pub fn write_fields(&mut self, mesh: &Mesh, solution: &Solution) -> Result<Duration> {
        let mut elapsed = Duration::ZERO;
        for pending in &mut self.0 {
            let file = pending.file.as_file_mut();
            let start = Instant::now();
            match pending.format {
                Format::Vtu => write_vtu(file, mesh, solution),
                Format::VtuBinary => write_vtu_binary(file, mesh, solution),
                Format::Nodes => write_nodes_csv(file, mesh, solution),
                Format::Elements => write_elements_csv(file, mesh, solution),
                Format::Json => continue,
            }
            .with_context(|| format!("cannot write {}", pending.path.display()))?;
            let duration = start.elapsed();
            elapsed += duration;
            eprintln!(
                "Staged {} in {:.6} s",
                pending.path.display(),
                duration.as_secs_f64()
            );
        }
        Ok(elapsed)
    }

    pub fn publish(mut self, json: &[u8]) -> Result<()> {
        for pending in &mut self.0 {
            if matches!(pending.format, Format::Json) {
                pending
                    .file
                    .write_all(json)
                    .with_context(|| format!("cannot write {}", pending.path.display()))?;
            }
            pending
                .file
                .flush()
                .with_context(|| format!("cannot flush {}", pending.path.display()))?;
        }
        for pending in self.0 {
            // Another process may have created the destination during the solve.
            pending
                .file
                .persist_noclobber(&pending.path)
                .with_context(|| {
                    format!(
                        "cannot publish {} without overwriting",
                        pending.path.display()
                    )
                })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn deck_keeps_partial_locks_and_applied_forces_at_supports() {
        let study = Study::default();
        let mesh = Mesh {
            nodes: vec![[0.; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            tets: vec![[0, 1, 2, 3]],
            ..Mesh::default()
        };
        let mut boundary = Boundary {
            fixed: vec![
                [true; 3],
                [false, true, true],
                [false, false, true],
                [false; 3],
            ],
            forces: vec![
                [1.2345678901234567, -2., 3.],
                [0.; 3],
                [0.; 3],
                [4., 0., 0.],
            ],
            warnings: vec![],
        };
        let mut bytes = vec![];
        write_deck(&mut bytes, &study, &mesh, &boundary).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(
            lines[0],
            format!(
                "4 1 {:?} {:?} {:?} {}",
                study.material.young_mpa,
                study.material.poisson,
                study.solver.relative_tolerance,
                study.solver.max_iterations
            )
        );
        assert_eq!(lines[1], "0.0 0.0 0.0 1 1 1 1.2345678901234567 -2.0 3.0");
        assert_eq!(lines[2], "1.0 0.0 0.0 0 1 1 0.0 0.0 0.0");
        assert_eq!(lines[3], "0.0 1.0 0.0 0 0 1 0.0 0.0 0.0");
        assert_eq!(lines[4], "0.0 0.0 1.0 0 0 0 4.0 0.0 0.0");
        assert_eq!(lines[5], "0 1 2 3");
        boundary.forces.pop();
        assert!(write_deck(std::io::sink(), &study, &mesh, &boundary).is_err());
    }

    #[test]
    fn concurrent_creation_does_not_replace_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("result.json");
        let files = Outputs::stage([(Format::Json, Some(path.clone()))]).unwrap();
        fs::write(&path, "other run").unwrap();
        assert!(files.publish(b"new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "other run");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
