//! A Gmsh surface tag can be reused for a different patch after a CAD edit.
use crate::{Face, Geometry, Load, Mesh, Study, V3};
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Measurements of one selected face, independent of the triangulation count.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FaceCheck {
    pub id: String,
    pub area_mm2: f64,
    pub center_mm: V3,
    pub min_mm: V3,
    pub max_mm: V3,
    pub normal: V3,
}

impl From<&Face> for FaceCheck {
    fn from(face: &Face) -> Self {
        Self {
            id: face.id.clone(),
            area_mm2: face.area_mm2,
            center_mm: face.center_mm,
            min_mm: face.min_mm,
            max_mm: face.max_mm,
            normal: face.normal,
        }
    }
}

impl FaceCheck {
    fn verify(&self, face: &Face) -> Result<()> {
        // Curved patches change slightly as surface triangles are refined.
        // Scale each axis separately so nearby parallel planes stay distinct.
        let area_matches = self.area_mm2.is_finite()
            && self.area_mm2 > 0.
            && (face.area_mm2 - self.area_mm2).abs() <= 0.03 * self.area_mm2;
        let position_matches = (0..3).all(|k| {
            let span = self.max_mm[k] - self.min_mm[k];
            let tol = (0.01 * span).max(1e-6);
            span.is_finite()
                && span >= 0.
                && (face.center_mm[k] - self.center_mm[k]).abs() <= tol
                && (face.min_mm[k] - self.min_mm[k]).abs() <= tol
                && (face.max_mm[k] - self.max_mm[k]).abs() <= tol
        });
        let changed = if !area_matches {
            "area"
        } else if !position_matches {
            "center or bounds"
        } else if !(0..3).all(|k| (face.normal[k] - self.normal[k]).abs() <= 0.02) {
            "mean normal"
        } else {
            return Ok(());
        };
        bail!(
            "Saved face {:?} changed ({changed}). Inspect the current mesh and reselect affected supports, loads or local sizes.",
            self.id
        )
    }
}

impl Study {
    /// Face IDs used by supports and surface loads, including repeated assignments.
    pub fn assigned_face_ids(&self) -> impl Iterator<Item = &str> {
        let loads = self.loads.iter().filter_map(|load| match load {
            Load::Force { face, .. } | Load::Pressure { face, .. } => Some(face.as_str()),
            Load::Gravity { .. } => None,
        });
        self.constraints
            .iter()
            .map(|c| c.face.as_str())
            .chain(loads)
    }

    // Local sizes need the same identity checks, but they are not boundary
    // conditions and can be retained when a remesh clears supports and loads.
    fn faces_to_check(&self) -> impl Iterator<Item = &str> {
        self.assigned_face_ids()
            .chain(self.mesh.face_sizes.iter().map(|size| size.face.as_str()))
    }

    /// Once the last reference to an ID is removed, a later pick is fresh.
    pub fn discard_unused_face_checks(&mut self) {
        if !self.face_checks.is_empty() {
            let mut checks = std::mem::take(&mut self.face_checks);
            let active: HashSet<_> = self.faces_to_check().collect();
            checks.retain(|c| active.contains(c.id.as_str()));
            self.face_checks = checks;
        }
    }

    /// Check saved measurements only for IDs still in use. A new pick or a
    /// legacy study has no measurements yet and still gets normal ID validation.
    pub fn verify_face_checks(&self, mesh: &Mesh) -> Result<()> {
        if !self.face_checks.is_empty() {
            self.checked_faces(mesh)?;
        }
        Ok(())
    }

    /// Record each selected CAD face once, dropping removed selections. Never
    /// overwrite a mismatch with the measurements of the wrong surface.
    pub fn capture_face_checks(&mut self, mesh: &Mesh) -> Result<()> {
        self.face_checks = match self.geometry {
            Geometry::Block { .. } => Vec::new(),
            _ => self
                .checked_faces(mesh)?
                .into_iter()
                .map(FaceCheck::from)
                .collect(),
        };
        Ok(())
    }

    fn checked_faces<'a>(&self, mesh: &'a Mesh) -> Result<Vec<&'a Face>> {
        let mut selected: HashMap<_, Option<&FaceCheck>> =
            self.faces_to_check().map(|id| (id, None)).collect();
        for check in &self.face_checks {
            if let Some(slot) = selected.get_mut(check.id.as_str()) {
                ensure!(
                    slot.replace(check).is_none(),
                    "Duplicate face check for {:?}",
                    check.id
                );
            }
        }
        let mut faces = Vec::with_capacity(selected.len());
        for face in &mesh.faces {
            if selected.is_empty() {
                break;
            }
            if let Some(check) = selected.remove(face.id.as_str()) {
                if let Some(check) = check {
                    check.verify(face)?;
                }
                faces.push(face);
            }
        }
        if let Some(id) = selected.keys().next() {
            bail!("Unknown face {id:?}. Inspect the current mesh and reselect affected supports, loads or local sizes.");
        }
        Ok(faces)
    }
}
