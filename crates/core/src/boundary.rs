//! Validate a static study and integrate its loads on a linear tetrahedral mesh.
use crate::{Boundary, Load, Material, Mesh, Study, Sum, MAX_NODES, V3};
use anyhow::{anyhow, ensure, Result};
use std::{collections::HashMap, ops::Deref, sync::Arc};

#[path = "boundary/integration.rt"]
pub(crate) mod integration;
mod supports;

use integration::{area_vector, body_force, difference, dot, surface_force, volume_mm3};
use supports::Components;

/// Illustrative isotropic properties. See docs/materials.md for grades and sources.
pub fn materials() -> Vec<Material> {
    [
        ("Structural steel", 200_000., 0.30, 7850., 250.),
        ("Aluminium 6061-T6", 68_900., 0.33, 2700., 276.),
        ("Titanium Ti-6Al-4V", 113_800., 0.342, 4430., 880.),
        ("Brass C26000 OS050", 110_000., 0.375, 8530., 105.),
        ("Mild steel AISI 1018", 205_000., 0.29, 7870., 370.),
        ("Stainless steel AISI 304", 193_000., 0.29, 8000., 215.),
    ]
    .into_iter()
    .map(
        |(name, young_mpa, poisson, density_kg_m3, yield_mpa)| Material {
            name: name.into(),
            young_mpa,
            poisson,
            density_kg_m3,
            yield_mpa: Some(yield_mpa),
        },
    )
    .collect()
}

fn validate_material(m: &Material) -> Result<()> {
    let positive = |value: f64| value.is_finite() && value > 0.;
    ensure!(!m.name.trim().is_empty(), "material name is empty");
    ensure!(
        positive(m.young_mpa),
        "Young's modulus must be finite and positive in MPa"
    );
    ensure!(
        m.poisson > -1. && m.poisson < 0.5,
        "Poisson's ratio must be between -1 and 0.5 (exclusive)"
    );
    ensure!(
        positive(m.density_kg_m3),
        "density must be finite and positive in kg/m³"
    );
    ensure!(
        m.yield_mpa.is_none_or(positive),
        "yield strength must be finite and positive in MPa when supplied"
    );
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct Surface {
    lock: [bool; 3],
    total_n: V3,
    pressure_mpa: f64,
    area_mm2: Sum,
    triangles: usize,
}

fn add(target: &mut V3, load: V3) {
    for k in 0..3 {
        target[k] += load[k];
    }
}

fn lock_axes(target: &mut [bool; 3], lock: [bool; 3]) {
    for k in 0..3 {
        target[k] |= lock[k];
    }
}

// Resolve selections once, even for many loads on a highly segmented CAD mesh.
fn selections(mesh: &Mesh, study: &Study) -> Result<(Vec<Surface>, V3)> {
    let mut ids = HashMap::with_capacity(mesh.faces.len());
    for (i, face) in mesh.faces.iter().enumerate() {
        let id = face.id.as_str();
        ensure!(!id.trim().is_empty(), "face {i} has an empty ID");
        ensure!(ids.insert(id, i).is_none(), "duplicate face ID {id:?}");
        ensure!(
            face.area_mm2.is_finite()
                && face.area_mm2 > 0.
                && [face.center_mm, face.normal, face.min_mm, face.max_mm]
                    .into_iter()
                    .flatten()
                    .all(f64::is_finite),
            "invalid area or geometry for face {id:?}"
        );
    }
    let index = |id: &str| {
        ids.get(id)
            .copied()
            .ok_or_else(|| anyhow!("unknown face {id:?}. Inspect faces on the current mesh."))
    };
    let mut surfaces = vec![Surface::default(); mesh.faces.len()];
    for c in &study.constraints {
        let surface = &mut surfaces[index(&c.face)?];
        ensure!(
            c.lock != [false; 3],
            "constraint on {:?} must lock at least one axis",
            c.face
        );
        lock_axes(&mut surface.lock, c.lock);
    }
    let mut gravity = [0.; 3];
    for load in &study.loads {
        match load {
            Load::Force { face, total_n } => {
                let surface = &mut surfaces[index(face)?];
                add(&mut surface.total_n, *total_n);
                ensure!(
                    surface.total_n.into_iter().all(f64::is_finite),
                    "force on face {face:?} must be finite in N"
                );
            }
            Load::Pressure { face, mpa } => {
                let surface = &mut surfaces[index(face)?];
                surface.pressure_mpa += mpa;
                ensure!(
                    surface.pressure_mpa.is_finite(),
                    "pressure on face {face:?} must be finite in MPa"
                );
            }
            Load::Gravity { acceleration_m_s2 } => {
                add(&mut gravity, *acceleration_m_s2);
                ensure!(
                    gravity.into_iter().all(f64::is_finite),
                    "gravity must be finite in m/s²"
                );
            }
        }
    }
    Ok((surfaces, gravity))
}

fn assemble_volume(
    mesh: &Mesh,
    density: f64,
    gravity: V3,
    forces: &mut [V3],
) -> Result<Components> {
    let mut components = Components::new(mesh.nodes.len());
    for (i, &tet) in mesh.tets.iter().enumerate() {
        ensure!(
            tet.iter().all(|&n| (n as usize) < mesh.nodes.len()),
            "tetrahedron {i} has an invalid node index"
        );
        let volume = volume_mm3(mesh.vertices(tet));
        ensure!(
            volume.is_finite() && volume > 0.,
            "degenerate, inverted or non-finite tetrahedron {i}"
        );
        components.connect(tet);
        if gravity != [0.; 3] {
            let force = body_force(volume, density, gravity);
            for n in tet {
                add(&mut forces[n as usize], force);
            }
        }
    }
    Ok(components)
}

fn check_surface(mesh: &Mesh, surfaces: &mut [Surface]) -> Result<()> {
    let mut owners = HashMap::with_capacity(mesh.facets.len());
    let mut boundary_node = vec![false; mesh.nodes.len()];
    for (i, facet) in mesh.facets.iter().enumerate() {
        let surface = surfaces
            .get_mut(facet.face as usize)
            .ok_or_else(|| anyhow!("triangle {i} has an invalid face index"))?;
        let owner = mesh
            .tets
            .get(facet.owner as usize)
            .ok_or_else(|| anyhow!("triangle {i} has an invalid owner index"))?;
        let mut key = facet.nodes;
        key.sort_unstable();
        ensure!(
            key[0] != key[1] && key[1] != key[2],
            "degenerate triangle {i}"
        );
        ensure!(
            owners.insert(key, facet.owner).is_none(),
            "duplicate boundary triangle {i}"
        );
        ensure!(
            key.iter().all(|n| owner.contains(n)),
            "triangle {i} does not belong to its owner"
        );
        // The validated owner has four distinct, in-range nodes.
        let opposite = owner
            .iter()
            .find(|n| !key.contains(n))
            .ok_or_else(|| anyhow!("degenerate owner of triangle {i}"))?;
        for n in key {
            boundary_node[n as usize] = true;
        }
        let p = facet.nodes.map(|n| mesh.nodes[n as usize]);
        let area = area_vector(p);
        let magnitude = area[0].hypot(area[1]).hypot(area[2]);
        ensure!(
            magnitude.is_finite() && magnitude > 0.,
            "degenerate triangle {i}"
        );
        ensure!(
            dot(area, difference(mesh.nodes[*opposite as usize], p[0])) < 0.,
            "triangle {i} must have outward winding"
        );
        surface.area_mm2.add(magnitude);
        surface.triangles += 1;
    }

    // Check only triangles that could be declared boundary facets. Indexing
    // all four faces of every tetrahedron would require a much larger table.
    for (i, &tet) in mesh.tets.iter().enumerate() {
        let marked = tet.map(|n| u8::from(boundary_node[n as usize]));
        let count = marked.iter().sum::<u8>();
        if count < 3 {
            continue;
        }
        for (k, mark) in marked.into_iter().enumerate() {
            if count - mark == 3 {
                let mut key = [tet[(k + 1) % 4], tet[(k + 2) % 4], tet[(k + 3) % 4]];
                key.sort_unstable();
                if let Some(&owner) = owners.get(&key) {
                    ensure!(
                        owner as usize == i,
                        "boundary triangle {key:?} belongs to multiple tetrahedra"
                    );
                }
            }
        }
    }
    for (face, s) in mesh.faces.iter().zip(surfaces.iter()) {
        ensure!(
            s.triangles > 0,
            "face {:?} has no boundary triangles",
            face.id
        );
        ensure!(
            s.triangles == face.triangles
                && s.area_mm2.value.is_finite()
                && (s.area_mm2.value - face.area_mm2).abs() <= 1e-8 * s.area_mm2.value,
            "face {:?} does not match the current boundary triangles",
            face.id
        );
    }

    Ok(())
}

fn assemble_surface(mesh: &Mesh, surfaces: &[Surface], bc: &mut Boundary) {
    for facet in &mesh.facets {
        let s = &surfaces[facet.face as usize];
        let area = area_vector(facet.nodes.map(|n| mesh.nodes[n as usize]));
        let fraction = area[0].hypot(area[1]).hypot(area[2]) / s.area_mm2.value;
        let force = surface_force(area, fraction, s.total_n, s.pressure_mpa);
        for n in facet.nodes {
            lock_axes(&mut bc.fixed[n as usize], s.lock);
            add(&mut bc.forces[n as usize], force);
        }
    }
}

/// Boundary values pinned to the exact inputs that passed `prepare`.
/// Only shared access is exposed, including through the Boundary view.
pub struct PreparedBoundary {
    pub(crate) mesh: Arc<Mesh>,
    pub(crate) study: Arc<Study>,
    boundary: Boundary,
}

impl Deref for PreparedBoundary {
    type Target = Boundary;

    fn deref(&self) -> &Boundary {
        &self.boundary
    }
}

impl PreparedBoundary {
    /// As with `solve`, use the mesh built for this study's geometry and settings.
    /// An earlier validated revision can certify unchanged geometry and supports.
    pub fn new(mesh: Arc<Mesh>, study: Arc<Study>, previous: Option<&Self>) -> Result<Self> {
        let same_supports = previous.is_some_and(|old| {
            Arc::ptr_eq(&mesh, &old.mesh) && study.constraints == old.study.constraints
        });
        let boundary = prepare_inner(&mesh, &study, same_supports)?;
        Ok(Self {
            mesh,
            study,
            boundary,
        })
    }
}

/// Keep the full applied vector, including forces at supports, for reaction
/// recovery. Only the solver's right-hand side should zero the locked entries.
pub fn prepare(mesh: &Mesh, study: &Study) -> Result<Boundary> {
    prepare_inner(mesh, study, false)
}

fn prepare_inner(mesh: &Mesh, study: &Study, same_supports: bool) -> Result<Boundary> {
    validate_material(&study.material)?;
    ensure!(
        (1e-14..=1e-2).contains(&study.solver.relative_tolerance),
        "relative_tolerance must be finite and in 1e-14..=1e-2"
    );
    ensure!(
        study.solver.max_iterations > 0,
        "max_iterations must be positive"
    );
    ensure!(
        !mesh.nodes.is_empty() && !mesh.tets.is_empty(),
        "a nonempty tetrahedral mesh is required"
    );
    ensure!(
        mesh.nodes.len() <= MAX_NODES,
        "mesh exceeds the {MAX_NODES} node limit"
    );
    ensure!(
        !study.constraints.is_empty(),
        "underconstrained study. Add a support to each solid."
    );
    ensure!(!study.loads.is_empty(), "apply at least one load");
    study.verify_face_checks(mesh)?;
    let (mut surfaces, gravity) = selections(mesh, study)?;
    let mut bc = Boundary {
        fixed: vec![[false; 3]; mesh.nodes.len()],
        forces: vec![[0.; 3]; mesh.nodes.len()],
        warnings: vec![],
    };
    let components = if same_supports && gravity == [0.; 3] {
        // The immutable mesh and these exact supports already passed the
        // topology, winding and rigid mode checks. Sum the actual triangles
        // in the original order, even if a face descriptor differs by roundoff.
        for facet in &mesh.facets {
            let area = area_vector(facet.nodes.map(|n| mesh.nodes[n as usize]));
            surfaces[facet.face as usize]
                .area_mm2
                .add(area[0].hypot(area[1]).hypot(area[2]));
        }
        None
    } else {
        let components =
            assemble_volume(mesh, study.material.density_kg_m3, gravity, &mut bc.forces)?;
        check_surface(mesh, &mut surfaces)?;
        Some(components)
    };
    assemble_surface(mesh, &surfaces, &mut bc);
    if let Some(components) = components {
        components.check(&mesh.nodes, &bc.fixed)?;
    }
    check_forces(&mut bc)?;
    if surfaces
        .iter()
        .any(|s| s.lock != [false; 3] && s.lock != [true; 3])
    {
        bc.warnings.push("Partial restraints act along the selected global axes. Check the intended support directions.".into());
    }
    if study.material.poisson > 0.49 {
        bc.warnings.push(
            "Nearly incompressible material. Linear tetrahedra can be artificially stiff.".into(),
        );
    }
    Ok(bc)
}

fn check_forces(bc: &mut Boundary) -> Result<()> {
    let mut free = false;
    let mut loaded = false;
    let mut restrained = false;
    let mut norm_squared = 0.;
    // A closed surface under uniform pressure can have zero resultant and
    // moment while still loading many independent free displacement components.
    for (i, (force, fixed)) in bc.forces.iter().zip(&bc.fixed).enumerate() {
        for k in 0..3 {
            ensure!(
                force[k].is_finite(),
                "non-finite nodal force at node {i}. Check load units and mesh scale."
            );
            if fixed[k] {
                restrained |= force[k] != 0.;
            } else {
                free = true;
                loaded |= force[k] != 0.;
                norm_squared += force[k] * force[k];
            }
        }
    }
    ensure!(
        free,
        "all displacement components are fixed. Release a direction or refine the mesh."
    );
    ensure!(
        loaded || restrained,
        "loads are zero or cancel at every node"
    );
    ensure!(
        loaded,
        "all nonzero loads act on restrained directions. Apply a load to a free direction."
    );
    ensure!(
        norm_squared.is_finite() && norm_squared > 0.,
        "squared norm of free nodal loads must be finite and positive. Check load units and scale."
    );
    if restrained {
        bc.warnings.push("Part of the load acts on restrained directions and contributes directly to support reactions.".into());
    }
    Ok(())
}
