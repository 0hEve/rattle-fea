//! Lifetimes of the study, its mesh, face selections and derived results.
use super::jobs::{CadSource, Job, Meshed, Output, Sample, Work};
use crate::viewport::Pick;
use anyhow::{bail, Context, Result};
use rattle_core::{Constraint, Geometry, Load, Mesh, MeshSettings, Solution, Study};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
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
}

#[derive(Clone)]
pub struct Edit {
    pub entry: Entry,
    pub index: Option<usize>,
    /// The entry as first shown. A new one without input is not worth keeping.
    start: Entry,
}

impl Edit {
    pub fn new(entry: Entry, index: Option<usize>) -> Self {
        Self {
            start: entry.clone(),
            entry,
            index,
        }
    }

    /// Whether closing the editor would lose anything the user entered.
    pub fn touched(&self) -> bool {
        self.entry != self.start
    }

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

pub struct Refinement {
    study: Box<Study>,
    source: Arc<CadSource>,
}

impl Refinement {
    fn checked_study(mut self, doc: &Document, next: &Meshed) -> Result<Study> {
        let current = doc.meshed.as_ref().context("Missing original mesh")?;
        anyhow::ensure!(
            [current, next].iter().all(|data| data
                .source
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(s, &self.source))),
            "The original CAD input is unavailable"
        );
        anyhow::ensure!(
            current
                .mesh
                .faces
                .iter()
                .map(|f| &f.id)
                .eq(next.mesh.faces.iter().map(|f| &f.id)),
            "The set of CAD faces changed"
        );
        // Check the saved measurements as well as the displayed ones. Two
        // individually small changes can exceed the original tolerance.
        doc.study.verify_face_checks(&next.mesh)?;
        self.study.capture_face_checks(&next.mesh)?;
        Ok(*self.study)
    }
}

pub enum OnMesh {
    Inspect,
    Opening(Box<Document>),
    Solve,
    Remesh(Geometry, MeshSettings),
    Refine(Refinement),
}

pub enum Change {
    None,
    Restored,
    Meshed,
    Solved,
}

pub const INPUTS_CHANGED: &str = "Inputs changed. Solve to update results.";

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

    /// Only spacing edits on the same import can offer checked transfer. Capture
    /// the faces the user sees, including unsaved edits and new local sizes.
    pub fn refinement(&self, geometry: &Geometry, settings: &MeshSettings) -> Option<Refinement> {
        let current = self.meshed.as_ref()?;
        let source = current.source.as_ref()?;
        if geometry != &self.study.geometry || !self.has_face_assignments() {
            return None;
        }
        let spacing = MeshSettings {
            size_mm: settings.size_mm,
            min_size_mm: settings.min_size_mm,
            curvature_samples: settings.curvature_samples,
            face_sizes: settings.face_sizes.clone(),
            ..self.study.mesh.clone()
        };
        if spacing == self.study.mesh || spacing != *settings {
            return None;
        }
        // Check the whole prior selection before dropping any size from it.
        self.study.verify_face_checks(&current.mesh).ok()?;
        let mut candidate = self.study.clone();
        candidate.mesh = spacing;
        candidate.capture_face_checks(&current.mesh).ok()?;
        Some(Refinement {
            study: Box::new(candidate),
            source: source.clone(),
        })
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
        self.keep_open_study();
        self.dirty = true;
        self.error = self.check_assignments().err().map(|e| format!("{e:#}"));
        self.notice = INPUTS_CHANGED.into();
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
        let (geometry, settings, source) = match &next {
            OnMesh::Remesh(g, s) => (g, s, None),
            OnMesh::Refine(candidate) => (
                &candidate.study.geometry,
                &candidate.study.mesh,
                Some(candidate.source.clone()),
            ),
            _ => (&self.study.geometry, &self.study.mesh, None),
        };
        self.start(Work::Mesh(geometry.clone(), settings.clone(), source))?;
        self.after_mesh = next;
        Ok(())
    }

    pub fn replace(&mut self, mut next: Self, example: bool) -> Result<()> {
        next.start_mesh(if example {
            OnMesh::Solve
        } else {
            OnMesh::Inspect
        })?;
        let mut previous = std::mem::replace(self, next);
        if !matches!(self.study.geometry, Geometry::Block { .. }) {
            // Until the CAD import finishes, retain at most one displayed study.
            // Never bring back a worker or its queued results on cancellation.
            previous.job = None;
            match std::mem::replace(&mut previous.after_mesh, OnMesh::Inspect) {
                OnMesh::Opening(original) => self.after_mesh = OnMesh::Opening(original),
                _ if previous.meshed.is_some() => {
                    self.after_mesh = OnMesh::Opening(Box::new(previous))
                }
                _ => {}
            }
        }
        Ok(())
    }

    // An edit to the opening study must survive even if it cancels the worker.
    pub fn keep_open_study(&mut self) {
        if matches!(self.after_mesh, OnMesh::Opening(_)) {
            self.after_mesh = OnMesh::Inspect;
        }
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
        let refining = matches!(next, OnMesh::Refine(_));
        if let OnMesh::Refine(refinement) = next {
            self.study = refinement.checked_study(self, &meshed)
                .context("Could not keep assignments. The previous mesh is unchanged. Clear assignments and mesh to reselect faces.")?;
            self.dirty = true;
        } else if let OnMesh::Remesh(geometry, settings) = next {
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
        if refining {
            self.notice = "Assignments kept. Review the faces and solve again.".into();
        }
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
            None => {
                if let OnMesh::Opening(previous) = next {
                    *self = *previous;
                    self.notice = "Cancelled".into();
                    return Ok(Change::Restored);
                }
                self.notice = "Cancelled".into();
            }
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
    fn checked_refinement_verifies_saved_and_unsaved_picks_before_replacing_results() {
        // A small synthetic mesh gives us precise control over the returned
        // measurements, including a change on an otherwise untouched face.
        let mut study = Study::default();
        let block = study.geometry.clone();
        study.geometry = Geometry::Step {
            path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/bar.step"),
        };
        let source = CadSource::capture(&study.geometry).unwrap().map(Arc::new);
        let meshed = || {
            let mut mesh = rattle_core::build_mesh(&block, &MeshSettings::default()).unwrap();
            for (i, face) in mesh.faces.iter_mut().enumerate() {
                face.id = format!("step:{}", i + 1);
            }
            Meshed {
                stats: rattle_core::mesh_stats(&mesh).unwrap(),
                mesh: Arc::new(mesh),
                source: source.clone(),
            }
        };
        let current = meshed();
        study.constraints[0].face = "step:1".into();
        study.loads = vec![Load::Force {
            face: "step:2".into(),
            total_n: [1000., 0., 0.],
        }];
        study.capture_face_checks(&current.mesh).unwrap();
        study.face_checks[1].area_mm2 *= 0.98;
        study.loads.push(Load::Pressure {
            face: "step:3".into(),
            mpa: 0.5,
        });
        study.loads.push(Load::Gravity {
            acceleration_m_s2: [0., 0., -9.81],
        });
        let mut settings = study.mesh.clone();
        settings.face_sizes.push(rattle_core::FaceSize {
            face: "step:4".into(),
            size_mm: 1.,
            distance_mm: 4.,
        });
        let mut doc = Document::new(study.clone(), "Part".into(), None, 1);
        doc.install_mesh(current, OnMesh::Inspect).unwrap();
        let mesh = doc.meshed.as_ref().unwrap().mesh.clone();
        let solution = Arc::new(
            rattle_core::solve(&mesh, &study, &rattle_core::Cancel::new(false), &|_, _| {})
                .unwrap(),
        );
        doc.solution = Some(solution.clone());
        doc.selected = Some("step:3".into());
        let refine =
            |doc: &Document| OnMesh::Refine(doc.refinement(&study.geometry, &settings).unwrap());
        for edit in [
            |m: &mut Mesh| m.faces[0].normal[0] *= -1.,
            // Close to the displayed face but outside the saved tolerance.
            |m: &mut Mesh| m.faces[1].area_mm2 *= 1.02,
            |m: &mut Mesh| m.faces[2].area_mm2 *= 0.5,
            |m: &mut Mesh| m.faces[3].center_mm[0] += 10.,
            |m: &mut Mesh| m.faces[4].id = "step:8".into(),
        ] {
            let mut next = meshed();
            edit(Arc::get_mut(&mut next.mesh).unwrap());
            assert!(doc.install_mesh(next, refine(&doc)).is_err());
            assert_eq!(doc.study, study);
            assert!(!doc.dirty);
            assert_eq!(doc.selected.as_deref(), Some("step:3"));
            assert!(Arc::ptr_eq(&mesh, &doc.meshed.as_ref().unwrap().mesh));
            assert!(Arc::ptr_eq(&solution, doc.solution.as_ref().unwrap()));
        }
        doc.install_mesh(meshed(), refine(&doc)).unwrap();
        assert_eq!(doc.study.constraints, study.constraints);
        assert_eq!(doc.study.loads, study.loads);
        assert_eq!(doc.study.face_checks.len(), 4);
        assert!(doc.selected.is_none() && doc.solution.is_none());
    }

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
                source: None,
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
                source: None,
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
