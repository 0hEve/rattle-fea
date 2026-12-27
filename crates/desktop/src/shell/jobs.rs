//! Workers own snapshots. Only the UI thread can install their output or replace a file.
use anyhow::{Context, Result};
use rattle_core::{Cancel, Geometry, Mesh, MeshSettings, MeshStats, Solution, Study};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{atomic::Ordering, mpsc, Arc, Mutex};
use std::time::Instant;

mod source;
pub(super) use source::CadSource;

#[derive(Clone, Copy)]
pub enum Export {
    Nodes,
    Elements,
    Vtu,
    VtuBinary,
}

impl Export {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Nodes | Self::Elements => "csv",
            Self::Vtu | Self::VtuBinary => "vtu",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nodes => "Nodes",
            Self::Elements => "Elements",
            Self::Vtu => "Volume mesh",
            Self::VtuBinary => "Binary volume mesh",
        }
    }
}

pub enum Work {
    Mesh(Geometry, MeshSettings, Option<Arc<CadSource>>),
    Solve(Arc<Mesh>, Box<Study>),
    Export(Arc<Mesh>, Arc<Solution>, Export, PathBuf),
}

pub struct Meshed {
    pub mesh: Arc<Mesh>,
    pub stats: MeshStats,
    pub source: Option<Arc<CadSource>>,
}

pub enum Output {
    Mesh(Meshed),
    Solution(Arc<Solution>),
    File(tempfile::NamedTempFile, PathBuf),
}

#[derive(Default)]
struct Trace {
    samples: Vec<(usize, f64)>,
    stride: usize,
    latest: Option<(usize, f64)>,
}

impl Trace {
    fn record(&mut self, step: usize, residual: f64) {
        self.latest = Some((step, residual));
        if self.samples.len() >= 512 {
            self.stride = self.stride.max(1) * 2;
            self.samples.retain(|(n, _)| n.is_multiple_of(self.stride));
        }
        if step.is_multiple_of(self.stride.max(1)) {
            self.samples.push((step, residual));
        }
    }

    fn snapshot(&self) -> Vec<(usize, f64)> {
        let mut points = self.samples.clone();
        if let Some(last) = self.latest {
            if points.last() != Some(&last) {
                points.push(last);
            }
        }
        points
    }
}

pub struct Job {
    pub phase: &'static str,
    pub start: Instant,
    progress: Arc<Mutex<Trace>>,
    cancel: Arc<Cancel>,
    receiver: mpsc::Receiver<Result<Output>>,
}

impl Job {
    pub fn spawn(work: Work) -> Result<Self> {
        let phase = match work {
            Work::Mesh(..) => "Meshing",
            Work::Solve(..) => "Solving",
            Work::Export(..) => "Exporting",
        };
        let (sender, receiver) = mpsc::channel();
        let job = Self {
            phase,
            start: Instant::now(),
            progress: Arc::default(),
            cancel: Arc::default(),
            receiver,
        };
        let cancel = job.cancel.clone();
        let progress = job.progress.clone();
        std::thread::Builder::new()
            .name(phase.into())
            .spawn(move || {
                let output = work.run(&cancel, &|iteration, residual| {
                    // Coalesce updates instead of queuing an event on every solver iteration.
                    progress.lock().unwrap().record(iteration, residual);
                });
                let _ = sender.send(output);
            })?;
        Ok(job)
    }

    pub fn progress(&self) -> Option<(usize, f64)> {
        self.progress.lock().unwrap().latest
    }

    pub fn history(&self) -> Vec<(usize, f64)> {
        self.progress.lock().unwrap().snapshot()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The caller drops this job after receiving its one terminal event. Check
    /// cancellation *after* receiving, even if the worker has already finished.
    pub fn poll(&self) -> Option<Result<Option<Output>>> {
        let result = match self.receiver.try_recv() {
            Ok(output) => output,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Worker stopped unexpectedly"))
            }
        };
        Some(if self.cancelling() {
            Ok(None)
        } else {
            result.map(Some)
        })
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Work {
    fn run(self, cancel: &Cancel, progress: &rattle_core::Progress<'_>) -> Result<Output> {
        match self {
            Work::Mesh(geometry, settings, previous) => {
                let check_source = || -> Result<()> {
                    if let Some(source) = &previous {
                        source.check(&geometry).context(
                            "Cannot confirm the original CAD file. Reopen it or clear assignments and inspect the new faces.",
                        )?;
                    }
                    Ok(())
                };
                check_source()?;
                let source = match &previous {
                    Some(source) => Some(source.clone()),
                    None => CadSource::capture(&geometry)?.map(Arc::new),
                };
                let staged = source.as_ref().map(|s| s.geometry());
                let mesh =
                    rattle_core::build_mesh(staged.as_ref().unwrap_or(&geometry), &settings)?;
                anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Meshing cancelled");
                let stats = rattle_core::mesh_stats(&mesh)?;
                check_source()?;
                Ok(Output::Mesh(Meshed {
                    mesh: Arc::new(mesh),
                    stats,
                    source,
                }))
            }
            Work::Solve(mesh, study) => {
                let solution = rattle_core::solve(&mesh, &study, cancel, progress)?;
                Ok(Output::Solution(Arc::new(solution)))
            }
            Work::Export(mesh, solution, kind, path) => {
                let mut file = temporary_file(&path)?;
                let mut out = Cancellable(file.as_file_mut(), cancel);
                match kind {
                    Export::Nodes => rattle_core::write_nodes_csv(&mut out, &mesh, &solution)?,
                    Export::Elements => {
                        rattle_core::write_elements_csv(&mut out, &mesh, &solution)?
                    }
                    Export::Vtu => rattle_core::write_vtu(&mut out, &mesh, &solution)?,
                    Export::VtuBinary => rattle_core::write_vtu_binary(&mut out, &mesh, &solution)?,
                }
                out.flush()?;
                Ok(Output::File(file, path))
            }
        }
    }
}

struct Cancellable<'a>(&'a mut std::fs::File, &'a Cancel);

impl Write for Cancellable<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Export cancelled"));
        }
        self.0.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn temporary_file(path: &Path) -> Result<tempfile::NamedTempFile> {
    let path = std::path::absolute(path)?;
    tempfile::NamedTempFile::new_in(path.parent().context("Select a file name")?)
        .with_context(|| format!("Cannot write beside {}", path.display()))
}

pub fn read_study(path: &Path) -> Result<Study> {
    let mut study: Study = serde_json::from_slice(&std::fs::read(path)?)
        .with_context(|| format!("Invalid study in {}", path.display()))?;
    if let Geometry::Step { path: cad } | Geometry::Stl { path: cad, .. } = &mut study.geometry {
        anyhow::ensure!(!cad.as_os_str().is_empty(), "Geometry path is empty");
        if cad.is_relative() {
            *cad = std::path::absolute(path)?
                .parent()
                .context("Missing study directory")?
                .join(&*cad);
        }
    }
    Ok(study)
}

pub fn save_study(study: &Study, path: &Path) -> Result<()> {
    let mut file = temporary_file(path)?;
    let mut saved = study.clone();
    if let Geometry::Step { path: cad } | Geometry::Stl { path: cad, .. } = &mut saved.geometry {
        if let Some(parent) = std::path::absolute(path)?.parent() {
            if let Ok(local) = cad.strip_prefix(parent) {
                *cad = local.to_owned();
            }
        }
    }
    serde_json::to_writer_pretty(&mut file, &saved)?;
    writeln!(file)?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convergence_keeps_first_and_last_samples_without_an_unbounded_queue() {
        let mut trace = Trace::default();
        for i in 0..50_000 {
            trace.record(i, 1.0 / (i + 1) as f64);
        }
        let trace = trace.snapshot();
        assert!(trace.len() <= 513);
        assert!(trace.windows(2).all(|p| p[0].0 < p[1].0));
        assert_eq!(trace.first(), Some(&(0, 1.0)));
        assert_eq!(trace.last(), Some(&(49_999, 1.0 / 50_000.0)));
    }

    #[test]
    fn cancelling_queued_output_leaves_existing_file_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nodes.csv");
        std::fs::write(&path, "previous results").unwrap();
        let (sender, receiver) = mpsc::channel();
        let job = Job {
            phase: "Exporting",
            start: Instant::now(),
            progress: Arc::default(),
            cancel: Arc::default(),
            receiver,
        };
        let file = temporary_file(&path).unwrap();
        let temp_path = file.path().to_owned();
        sender.send(Ok(Output::File(file, path.clone()))).unwrap();
        job.cancel();
        assert!(job.poll().unwrap().unwrap().is_none());
        assert!(!temp_path.exists());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "previous results");
    }
}
