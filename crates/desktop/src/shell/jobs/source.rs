//! Keep the exact CAD input behind the displayed mesh for checked refinement.
//! Neither a path nor matching measurements on a few faces identify the part.
use anyhow::{ensure, Context, Result};
use rattle_core::Geometry;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use tempfile::NamedTempFile;

pub struct CadSource {
    original: Geometry,
    copy: NamedTempFile,
}

fn open(path: &Path) -> Result<File> {
    ensure!(
        path.is_file(),
        "Expected a regular CAD file at {}",
        path.display()
    );
    File::open(path).with_context(|| format!("Cannot open {}", path.display()))
}

impl CadSource {
    pub fn capture(geometry: &Geometry) -> Result<Option<Self>> {
        let path = match geometry {
            Geometry::Block { .. } => return Ok(None),
            Geometry::Step { path } | Geometry::Stl { path, .. } => path,
        };
        // Let the core reject other extensions without staging an arbitrary file.
        let suffix = path.extension().and_then(|s| s.to_str()).unwrap_or("");
        if !["step", "stp", "stl"]
            .iter()
            .any(|ext| suffix.eq_ignore_ascii_case(ext))
        {
            return Ok(None);
        }
        let input = open(path)?;
        let size = input.metadata()?.len();
        let mut copy = tempfile::Builder::new()
            .prefix("rattle-source-")
            .suffix(&format!(".{suffix}"))
            .tempfile()?;
        ensure!(
            io::copy(&mut input.take(size.saturating_add(1)), &mut copy)? == size,
            "The CAD file changed during import. Reopen it and inspect the faces."
        );
        Ok(Some(Self {
            original: geometry.clone(),
            copy,
        }))
    }

    pub fn geometry(&self) -> Geometry {
        let mut staged = self.original.clone();
        match &mut staged {
            Geometry::Step { path } | Geometry::Stl { path, .. } => *path = self.copy.path().into(),
            Geometry::Block { .. } => unreachable!(),
        }
        staged
    }

    pub fn check(&self, geometry: &Geometry) -> Result<()> {
        ensure!(geometry == &self.original, "CAD path or units changed");
        let path = match geometry {
            Geometry::Step { path } | Geometry::Stl { path, .. } => path,
            Geometry::Block { .. } => unreachable!(),
        };
        let mut original = open(path)?;
        let mut copy = self.copy.reopen()?;
        let mut expected = [0; 16 * 1024];
        let mut actual = [0; 16 * 1024];
        loop {
            let n = copy.read(&mut expected)?;
            if n == 0 {
                ensure!(original.read(&mut actual)? == 0, "CAD file grew");
                return Ok(());
            }
            original.read_exact(&mut actual[..n])?;
            ensure!(actual[..n] == expected[..n], "CAD file contents changed");
        }
    }
}
