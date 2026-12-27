//! Lifetimes of the study, its mesh, face selections and derived results.
use super::jobs::{Job, Meshed, Output, Sample, Work};
use crate::viewport::Pick;
use anyhow::{bail, Result};
use rattle_core::{Constraint, Geometry, Load, Mesh, MeshSettings, Solution, Study};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Entry {
    Support(Constraint),
    Load(Load),
}

impl Entry {
    pub fn face_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Support(Constraint { face, .. })
            | Self::Load(Load::Force { face, .. } | Load::Pressure { face, .. }) => Some(face),
            Self::Load(Load::Gravity { .. }) => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Support(_) => "Support",
            Self::Load(Load::Force { .. }) => "Total force",
            Self::Load(Load::Pressure { .. }) => "Pressure",
            Self::Load(Load::Gravity { .. }) => "Gravity",
        }
    }
}

pub struct Edit {
    pub entry: Entry,
    pub index: Option<usize>,
}

impl Edit {
    pub fn changed(&self, study: &Study) -> bool {
        let Some(i) = self.index else { return true };
        match &self.entry {
            Entry::Support(c) => study.constraints.get(i) != Some(c),
            Entry::Load(l) => study.loads.get(i) != Some(l),
        }
    }

    pub fn commit(self, study: &mut Study, delete: bool) {
        fn set<T>(items: &mut Vec<T>, index: Option<usize>, value: T, delete: bool) {
            match (index, delete) {
                (Some(i), true) => {
                    items.remove(i);
                }
                (Some(i), false) => items[i] = value,
                (None, false) => items.push(value),
                (None, true) => {}
            }
        }
        match self.entry {
            Entry::Support(c) => set(&mut study.constraints, self.index, c, delete),
            Entry::Load(l) => set(&mut study.loads, self.index, l, delete),
        }
        study.discard_unused_face_checks();
    }
}

pub enum OnMesh {
    Inspect,
    Solve,
    Remesh(Geometry, MeshSettings),
}

pub enum Change {
    None,
    Meshed,
    Solved,
}

pub struct Document {
    pub study: Study,
    pub name: String,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub meshed: Option<Meshed>,
    pub solution: Option<Arc<Solution>>,
    pub convergence: Vec<Sample>,
    pub selected: Option<String>,
    pub probe: Option<(usize, usize)>,
    pub generation: u64,
    pub job: Option<Job>,
    pub error: Option<String>,
    pub notice: String,
    warnings: Vec<String>,
    after_mesh: OnMesh,
}

impl Document {
    pub fn new(mut study: Study, name: String, path: Option<PathBuf>, generation: u64) -> Self {
        study.discard_unused_face_checks();
        Self {
            study,
            name,
            path,
            generation,
            dirty: false,
            meshed: None,
            solution: None,
            convergence: Vec::new(),
            selected: None,
            probe: None,
            job: None,
            error: None,
            notice: String::new(),
            warnings: Vec::new(),
            after_mesh: OnMesh::Inspect,
        }
    }

    pub fn mesh(&self) -> Option<&Mesh> {
        self.meshed.as_ref().map(|m| m.mesh.as_ref())
    }

    pub fn face_index(&self) -> Option<usize> {
        self.mesh()?.face_index(self.selected.as_deref()?).ok()
    }

    pub fn pick(&mut self, hit: Pick) -> bool {
        let Some(mesh) = self.mesh() else {
            return false;
        };
        let Some(face) = mesh.faces.get(hit.face) else {
            return false;
        };
        if hit.node >= mesh.nodes.len() || hit.element >= mesh.tets.len() {
            return false;
        }
        self.selected = Some(face.id.clone());
        self.probe = Some((hit.node, hit.element));
        true
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn refresh_warnings(&mut self) {
        self.warnings.clear();
        let Some(data) = &self.meshed else { return };
        self.warnings.clone_from(&data.stats.warnings);
        for id in self.study.assigned_face_ids() {
            if data.mesh.face_index(id).is_err() {
                self.warnings.push(format!(
                    "Missing face {id}. Edit or delete the assignment in the model tree."
                ));
            }
        }
        if let Some(solution) = &self.solution {
            for warning in &solution.summary.warnings {
                if !self.warnings.contains(warning) {
                    self.warnings.push(warning.clone());
                }
            }
        }
    }

    pub fn has_face_assignments(&self) -> bool {
        self.study.assigned_face_ids().next().is_some()
    }

    fn check_assignments(&self) -> Result<()> {
        if let Some(mesh) = self.mesh() {
            if let Err(error) = self.study.verify_face_checks(mesh) {
                bail!("{error} Delete affected entries in Model. For a local size, remove it in Mesh and remesh.");
            }
        }
        Ok(())
    }

    fn clear_solution(&mut self) {
        self.convergence.clear();
        if self.solution.take().is_some() {
            self.generation += 1;
        }
        self.refresh_warnings();
    }

    pub fn inputs_changed(&mut self) {
        self.dirty = true;
        self.error = self.check_assignments().err().map(|e| format!("{e:#}"));
        self.notice = "Inputs changed. Solve to update results.".into();
        self.clear_solution();
        // Suppress even a completion already queued before this edit.
        if let Some(job) = &self.job {
            job.cancel();
        }
    }

    pub fn start(&mut self, work: Work) -> Result<()> {
        anyhow::ensure!(
            self.job.is_none(),
            "Wait for the current operation to finish"
        );
        self.job = Some(Job::spawn(work)?);
        self.error = None;
        self.notice.clear();
        Ok(())
    }

    pub fn start_mesh(&mut self, next: OnMesh) -> Result<()> {
        let (geometry, settings) = match &next {
            OnMesh::Remesh(g, s) => (g, s),
            _ => (&self.study.geometry, &self.study.mesh),
        };
        self.start(Work::Mesh(geometry.clone(), settings.clone()))?;
        self.after_mesh = next;
        Ok(())
    }

    pub fn solve(&mut self) -> Result<()> {
        let Some(data) = &self.meshed else {
            return self.start_mesh(OnMesh::Solve);
        };
        self.check_assignments()?;
        self.start(Work::Solve(data.mesh.clone(), Box::new(self.study.clone())))?;
        self.clear_solution();
        Ok(())
    }

    /// The prior document stays coherent if a replacement mesh fails or is cancelled.
    fn install_mesh(&mut self, meshed: Meshed, next: OnMesh) -> Result<()> {
        let auto_solve = matches!(next, OnMesh::Solve);
        if let OnMesh::Remesh(geometry, settings) = next {
            let mut candidate = self.study.clone();
            candidate.geometry = geometry;
            candidate.mesh = settings;
            // A Gmsh tag can be reused for a different surface, even for the same path.
            if !matches!(candidate.geometry, Geometry::Block { .. }) {
                candidate.constraints.clear();
                candidate
                    .loads
                    .retain(|l| matches!(l, Load::Gravity { .. }));
            }
            // Sizes can survive a remesh. Validate retained IDs and any new
            // picks from the displayed mesh before replacing the document.
            if let Some(previous) = self.mesh() {
                for size in &candidate.mesh.face_sizes {
                    if !candidate.face_checks.iter().any(|c| c.id == size.face) {
                        let index = previous.face_index(&size.face)?;
                        candidate.face_checks.push((&previous.faces[index]).into());
                    }
                }
            }
            let changed = candidate != self.study;
            candidate.capture_face_checks(&meshed.mesh)?;
            self.dirty |= changed;
            self.study = candidate;
        }
        self.selected = None;
        self.probe = None;
        self.solution = None;
        self.convergence.clear();
        self.generation += 1;
        self.meshed = Some(meshed);
        self.refresh_warnings();
        self.notice.clear();
        // Keep the new mesh inspectable even when the saved picks are stale.
        self.check_assignments()?;
        if auto_solve {
            self.solve()?;
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Result<Change> {
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return Ok(Change::None);
        };
        let job = self.job.take().unwrap();
        let next = std::mem::replace(&mut self.after_mesh, OnMesh::Inspect);
        match result? {
            None => self.notice = "Cancelled".into(),
            Some(Output::File(file, path)) => {
                file.persist(&path)?;
                self.notice = format!(
                    "Exported {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
            }
            Some(Output::Mesh(data)) => {
                self.install_mesh(data, next)?;
                return Ok(Change::Meshed);
            }
            Some(Output::Solution(solution)) => {
                self.convergence = job.history();
                self.solution = Some(solution);
                self.refresh_warnings();
                self.generation += 1;
                self.notice.clear();
                return Ok(Change::Solved);
            }
        }
        Ok(Change::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remeshing_checks_local_sizes_before_committing_and_allows_clear_then_reselect() {
        let meshed = |swapped: bool| {
            let block = Study::default();
            let mut mesh = rattle_core::build_mesh(&block.geometry, &block.mesh).unwrap();
            mesh.faces[if swapped { 3 } else { 2 }].id = "step:3".into();
            let stats = rattle_core::mesh_stats(&mesh).unwrap();
            Meshed {
                mesh: Arc::new(mesh),
                stats,
            }
        };
        let geometry = Geometry::Step {
            path: "part.step".into(),
        };
        let study = Study {
            geometry: geometry.clone(),
            ..Study::default()
        };
        let mut sized = study.mesh.clone();
        sized.face_sizes.push(rattle_core::FaceSize {
            face: "step:3".into(),
            size_mm: 1.,
            distance_mm: 4.,
        });
        let remesh = || OnMesh::Remesh(geometry.clone(), sized.clone());
        let mut doc = Document::new(study.clone(), "Part".into(), None, 0);
        doc.install_mesh(meshed(false), OnMesh::Inspect).unwrap();
        // Even a new pick came from the displayed mesh. A failed replacement
        // must not delete existing loads or silently accept a reused tag.
        assert!(doc.install_mesh(meshed(true), remesh()).is_err());
        assert_eq!(doc.study, study);
        assert!(!doc.dirty);
        doc.install_mesh(meshed(false), remesh()).unwrap();
        assert!(!doc.has_face_assignments());
        assert_eq!(doc.study.face_checks.len(), 1);
        let saved = doc.study.clone();

        let mut reopened = Document::new(saved.clone(), "Part".into(), None, 0);
        assert!(reopened
            .install_mesh(meshed(true), OnMesh::Inspect)
            .is_err());
        assert!(reopened.mesh().is_some());
        assert!(reopened.solve().is_err());
        assert!(reopened.install_mesh(meshed(true), remesh()).is_err());
        assert_eq!(reopened.study, saved);
        reopened
            .install_mesh(meshed(true), OnMesh::Remesh(geometry.clone(), study.mesh))
            .unwrap();
        assert!(reopened.study.face_checks.is_empty());
        reopened.install_mesh(meshed(true), remesh()).unwrap();
        assert_ne!(reopened.study.face_checks, saved.face_checks);
        reopened.check_assignments().unwrap();
    }

    #[test]
    fn remeshing_imports_discards_face_tags_but_keeps_gravity() {
        // The returned mesh can contain the very same IDs. Their identity is
        // still ambiguous after an external CAD file has changed.
        let mut study = Study::default();
        let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
        let stats = rattle_core::mesh_stats(&mesh).unwrap();
        let gravity = Load::Gravity {
            acceleration_m_s2: [0., 0., -9.81],
        };
        study.loads.extend([
            gravity.clone(),
            Load::Pressure {
                face: "y+".into(),
                mpa: 2.0,
            },
        ]);
        study.geometry = Geometry::Step {
            path: "part.step".into(),
        };
        study.capture_face_checks(&mesh).unwrap();
        assert_eq!(study.face_checks.len(), 3);
        let next = OnMesh::Remesh(study.geometry.clone(), study.mesh.clone());
        let mut doc = Document::new(study, "Part".into(), None, 42);
        doc.selected = Some("x-".into());
        doc.probe = Some((0, 0));
        doc.install_mesh(
            Meshed {
                mesh: Arc::new(mesh),
                stats,
            },
            next,
        )
        .unwrap();
        assert_eq!(doc.generation, 43);
        assert!(doc.selected.is_none() && doc.probe.is_none());
        assert!(doc.study.constraints.is_empty());
        assert!(doc.study.face_checks.is_empty());
        assert_eq!(doc.study.loads, [gravity]);
        assert!(doc.dirty);
    }
}
