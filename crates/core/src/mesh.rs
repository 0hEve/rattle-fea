//! Volume meshing and geometry measurements, in millimetres.
use crate::{cad, Cancel, Face, Geometry, Mesh, MeshSettings, MeshStats, MAX_NODES, V3};
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use robust::{orient3d, Coord3D};
use std::collections::HashSet;

mod block;

/// A block count is exact before allocation. CAD preflight can reject a
/// spacing request before the mesher has produced any nodes.
#[derive(Debug)]
pub struct NodeLimit {
    pub stage: &'static str,
    pub max_nodes: usize,
    pub observed_nodes: Option<usize>,
}

impl NodeLimit {
    pub fn message(&self) -> String {
        let reason = match self.observed_nodes {
            Some(n) => format!("The {} mesh needs {n} nodes, exceeding", self.stage),
            None if self.stage == "face_sizes" => "Local face_sizes too fine for".into(),
            None => "Requested CAD spacing is too fine for".into(),
        };
        format!("{reason} max_nodes={}.", self.max_nodes)
    }

    pub fn hint(&self) -> &'static str {
        match self.stage {
            "block" => "Reduce divisions or, if divisions are unset, increase size_mm.",
            "preflight" => "Check the imported units and increase size_mm.",
            "face_sizes" => "Increase the local size_mm or reduce distance_mm.",
            _ => "Increase size_mm or min_size_mm. Check curvature_samples and local face_sizes.",
        }
    }
}

impl std::fmt::Display for NodeLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.message(), self.hint())
    }
}

impl std::error::Error for NodeLimit {}

/// Mesh a block locally or import a STEP/STL solid through the CAD backend.
/// A block uses explicit division counts when supplied. Otherwise each axis
/// gets enough cells to keep its spacing at or below the target size.
pub fn build_mesh(geometry: &Geometry, settings: &MeshSettings) -> Result<Mesh> {
    build_mesh_cancellable(geometry, settings, &Cancel::default())
}

/// Like [`build_mesh`], but check the flag between phases and while Gmsh runs.
/// Set it to true to stop this build. No partial mesh is returned.
pub fn build_mesh_cancellable(
    geometry: &Geometry,
    settings: &MeshSettings,
    cancel: &Cancel,
) -> Result<Mesh> {
    check_cancel(cancel)?;
    ensure!(
        (1..=MAX_NODES).contains(&settings.max_nodes),
        "max_nodes must be between 1 and {MAX_NODES}"
    );
    ensure!(
        settings.size_mm.is_finite() && settings.size_mm > 0.0,
        "mesh size_mm must be positive and finite"
    );
    if let Some(min) = settings.min_size_mm {
        ensure!(
            min > 0.0 && min <= settings.size_mm,
            "min_size_mm must be positive and no greater than size_mm"
        );
    }
    let mesh = match geometry {
        Geometry::Block { size_mm } => block::generate(*size_mm, settings, cancel)?,
        Geometry::Step { .. } | Geometry::Stl { .. } => {
            cad::import_cancellable(geometry, settings, cancel)?
        }
    };
    check_cancel(cancel)?;
    ensure!(
        mesh.nodes.len() <= settings.max_nodes,
        "mesh exceeds the {} node limit",
        settings.max_nodes
    );
    Ok(mesh)
}

pub(crate) fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(
        !cancel.load(std::sync::atomic::Ordering::Relaxed),
        "Meshing cancelled"
    );
    Ok(())
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn include(min: &mut V3, max: &mut V3, point: V3) {
    for i in 0..3 {
        min[i] = min[i].min(point[i]);
        max[i] = max[i].max(point[i]);
    }
}

use crate::Sum;

/// Complete descriptors for pre-grouped facets using corresponding face identifiers.
/// The fourth vertex of each owner lies inside the solid, so it also resolves
/// arbitrary triangle winding from an importer. Keep edits atomic on error.
pub fn describe_faces(mesh: &mut Mesh, ids: &[String]) -> Result<()> {
    ensure!(!ids.is_empty(), "mesh has no boundary faces");
    let mut seen = HashSet::new();
    let mut faces = Vec::with_capacity(ids.len());
    for id in ids {
        ensure!(!id.trim().is_empty(), "empty face ID");
        ensure!(seen.insert(id), "duplicate face ID {id:?}");
        faces.push(Face {
            id: id.clone(),
            area_mm2: 0.0,
            center_mm: [0.0; 3],
            normal: [0.0; 3],
            min_mm: [f64::INFINITY; 3],
            max_mm: [f64::NEG_INFINITY; 3],
            triangles: 0,
        });
    }
    let mut sums = vec![(Sum::default(), [Sum::default(); 3]); ids.len()];
    let mut flip = Vec::new();
    for (i, facet) in mesh.facets.iter().enumerate() {
        let group = facet.face as usize;
        let face = faces
            .get_mut(group)
            .with_context(|| format!("facet {i} has invalid face index"))?;
        let tet = mesh
            .tets
            .get(facet.owner as usize)
            .with_context(|| format!("facet {i} has no owner element {}", facet.owner))?;
        ensure!(
            tet.iter().all(|&n| (n as usize) < mesh.nodes.len())
                && facet.nodes.iter().all(|n| tet.contains(n)),
            "facet {i} has invalid nodes for owner {}",
            facet.owner
        );
        let other = tet
            .iter()
            .find(|n| !facet.nodes.contains(n))
            .with_context(|| format!("facet {i} has a degenerate owner"))?;
        let [a, b, c] = facet.nodes.map(|n| mesh.nodes[n as usize]);
        let ab = sub(b, a);
        let ac = sub(c, a);
        let normal = cross(ab, ac);
        let side = dot(normal, sub(mesh.nodes[*other as usize], a));
        let area = 0.5 * normal[0].hypot(normal[1]).hypot(normal[2]);
        ensure!(
            side.is_finite() && side != 0.0 && area.is_finite() && area > 0.0,
            "degenerate or non-finite facet {i} or owner {}",
            facet.owner
        );
        if side > 0.0 {
            flip.push(i);
        }
        let (total_area, area_vector) = &mut sums[group];
        total_area.add(area);
        face.area_mm2 = total_area.value;
        face.triangles += 1;
        for p in [a, b, c] {
            include(&mut face.min_mm, &mut face.max_mm, p);
        }
        // Update the centroid as a weighted mean to avoid area * position overflow.
        let weight = area / face.area_mm2;
        for axis in 0..3 {
            let center = a[axis] + (ab[axis] + ac[axis]) / 3.0;
            face.center_mm[axis] += weight * (center - face.center_mm[axis]);
            area_vector[axis].add(-0.5 * side.signum() * normal[axis]);
        }
    }
    for (face, (_, area_vector)) in faces.iter_mut().zip(sums) {
        ensure!(face.triangles > 0, "face {:?} has no triangles", face.id);
        // On a curved face the average of unit normals can have length below one.
        face.normal = area_vector.map(|v| v.value / face.area_mm2);
        ensure!(
            face.area_mm2.is_finite()
                && face
                    .center_mm
                    .iter()
                    .chain(&face.normal)
                    .all(|v| v.is_finite()),
            "face {:?} measurements are out of range",
            face.id
        );
    }
    for i in flip {
        mesh.facets[i].nodes.swap(1, 2);
    }
    mesh.faces = faces;
    Ok(())
}

/// Signed six-volume and squared edge lengths for both import and inspection.
pub(crate) fn tet_geometry([a, b, c, d]: [V3; 4]) -> (f64, [f64; 6]) {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ad = sub(d, a);
    let edges = [ab, ac, ad, sub(c, b), sub(d, b), sub(d, c)];
    (dot(ab, cross(ac, ad)), edges.map(|e| dot(e, e)))
}

/// Barycentric weights in vertex order for a point in a closed Tet4.
/// Test each face independently so a shared face, edge or vertex belongs
/// to every incident element, without a distance tolerance.
#[inline]
pub fn tet_point_weights(vertices: [V3; 4], point: V3) -> Option<[f64; 4]> {
    for k in 0..3 {
        if vertices.iter().all(|v| v[k] < point[k]) || vertices.iter().all(|v| v[k] > point[k]) {
            return None;
        }
    }

    // Replacing each vertex by the point gives four signed sub-volumes.
    // Mixed signs put the point outside, regardless of the tet's winding.
    let coord = |[x, y, z]: V3| Coord3D { x, y, z };
    let [a, b, c, d] = vertices.map(coord);
    let p = coord(point);
    let parts = [
        orient3d(p, b, c, d),
        orient3d(a, p, c, d),
        orient3d(a, b, p, d),
        orient3d(a, b, c, p),
    ];
    if parts.iter().any(|&v| v < 0.) && parts.iter().any(|&v| v > 0.) {
        return None;
    }
    let volumes = parts.map(f64::abs);
    let total = volumes.iter().sum::<f64>();
    (total.is_finite() && total > 0.).then(|| volumes.map(|v| v / total))
}

pub(crate) fn mean_ratio(det: f64, sum_edge2: f64) -> f64 {
    // Mean ratio = 12 (3 V)^(2/3) / sum(edge^2). Take the cube root
    // first so uniformly large and small tetrahedra retain their quality.
    let length = (0.5 * det.abs()).cbrt();
    (12.0 * length * length / sum_edge2).min(1.0)
}

pub(crate) fn warn_quality(warnings: &mut Vec<String>, element: Option<usize>, quality: f64) {
    const PREFIX: &str = "Low tetrahedron quality ";
    // Inspection can follow edits to a generated mesh. Refresh the original
    // warning in place, including when a previously poor mesh was repaired.
    let previous = warnings.iter().position(|w| w.starts_with(PREFIX));
    if quality < 0.1 {
        let warning = match element {
            Some(i) => format!(
                "{PREFIX}at element {i} (mean ratio {quality:.3e}). Inspect thin or distorted cells and refine the mesh."
            ),
            None => format!(
                "{PREFIX}on the block grid (mean ratio {quality:.3e}). Increase divisions along the axis with the largest cell spacing."
            ),
        };
        if let Some(i) = previous {
            warnings[i] = warning;
        } else {
            warnings.push(warning);
        }
    } else if let Some(i) = previous {
        warnings.remove(i);
    }
}

struct Measures {
    volume: Sum,
    quality: Sum,
    min_quality: f64,
    worst_element: usize,
    min_edge2: f64,
    max_edge2: f64,
}

impl Measures {
    fn empty() -> Self {
        Self {
            volume: Sum::default(),
            quality: Sum::default(),
            min_quality: 1.0,
            worst_element: 0,
            min_edge2: f64::INFINITY,
            max_edge2: 0.0,
        }
    }

    fn check_minimum(&mut self, index: usize, quality: f64) {
        if quality < self.min_quality {
            self.min_quality = quality;
            self.worst_element = index;
        }
    }

    fn merge(&mut self, other: Self) {
        self.volume.add(other.volume.value);
        self.quality.add(other.quality.value);
        self.check_minimum(other.worst_element, other.min_quality);
        self.min_edge2 = self.min_edge2.min(other.min_edge2);
        self.max_edge2 = self.max_edge2.max(other.max_edge2);
    }
}

fn measure(nodes: &[V3], tets: &[[u32; 4]], start: usize) -> Result<Measures> {
    let mut result = Measures::empty();
    for (index, tet) in (start..).zip(tets) {
        ensure!(
            tet.iter().all(|&n| (n as usize) < nodes.len()),
            "element {index} references a missing node"
        );
        let (det, edges2) = tet_geometry(tet.map(|n| nodes[n as usize]));
        let volume = det / 6.0;
        ensure!(
            volume.is_finite() && volume > 0.0,
            "element {index} is inverted, degenerate or has non-finite volume"
        );
        let mut min = f64::INFINITY;
        let mut max = 0.0_f64;
        let mut sum = 0.0;
        for squared in edges2 {
            min = min.min(squared);
            max = max.max(squared);
            sum += squared;
        }
        let quality = mean_ratio(det, sum);
        ensure!(
            min > 0.0 && sum.is_finite() && quality > 0.0,
            "element {index} edge lengths or quality are out of range"
        );
        result.volume.add(volume);
        result.quality.add(quality);
        result.check_minimum(index, quality);
        result.min_edge2 = result.min_edge2.min(min);
        result.max_edge2 = result.max_edge2.max(max);
    }
    Ok(result)
}

/// Inspect the actual connectivity, including on editable Cartesian meshes.
/// Quality is dimensionless, with 1 for a regular tetrahedron and 0 in the flat limit.
pub fn mesh_stats(mesh: &Mesh) -> Result<MeshStats> {
    ensure!(!mesh.nodes.is_empty(), "mesh has no nodes");
    ensure!(!mesh.tets.is_empty(), "mesh has no tetrahedra");
    let mut min_mm = [f64::INFINITY; 3];
    let mut max_mm = [f64::NEG_INFINITY; 3];
    for (i, &p) in mesh.nodes.iter().enumerate() {
        ensure!(
            p.iter().all(|v| v.is_finite()),
            "node {i} has non-finite coordinates"
        );
        include(&mut min_mm, &mut max_mm, p);
    }
    // Merge fixed-size chunks in index order for repeatable totals and errors
    // regardless of the Rayon worker count. Avoid starting workers on small meshes.
    const CHUNK: usize = 4096;
    let total = if mesh.tets.len() <= CHUNK {
        measure(&mesh.nodes, &mesh.tets, 0)?
    } else {
        let parts: Vec<_> = mesh
            .tets
            .par_chunks(CHUNK)
            .enumerate()
            .map(|(i, tets)| measure(&mesh.nodes, tets, i * CHUNK))
            .collect();
        let mut total = Measures::empty();
        for part in parts {
            total.merge(part?);
        }
        total
    };
    ensure!(
        total.volume.value.is_finite(),
        "mesh volume is out of range"
    );
    let mut warnings = mesh.warnings.clone();
    let element = mesh.grid.is_none().then_some(total.worst_element);
    warn_quality(&mut warnings, element, total.min_quality);
    Ok(MeshStats {
        nodes: mesh.nodes.len(),
        elements: mesh.tets.len(),
        triangles: mesh.facets.len(),
        min_mm,
        max_mm,
        volume_mm3: total.volume.value,
        min_edge_mm: total.min_edge2.sqrt(),
        max_edge_mm: total.max_edge2.sqrt(),
        min_quality: total.min_quality,
        mean_quality: total.quality.value / mesh.tets.len() as f64,
        warnings,
    })
}
