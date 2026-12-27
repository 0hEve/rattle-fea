//! Integrate the linear displacement and constant raw stress fields of a Tet4 mesh.
use crate::boundary::integration::{area_vector, volume_mm3};
use crate::{von_mises, Mesh, Sum, Tensor, V3};
use anyhow::{ensure, Result};

#[derive(Debug)]
pub struct FieldMeans {
    /// Undeformed area in mm² for one face, or volume in mm³ for the whole mesh.
    pub measure: f64,
    /// Signed global components, in X, Y, Z order.
    pub mean_displacement_mm: V3,
    /// Signed raw stress in xx, yy, zz, xy, yz, zx order.
    pub mean_stress_mpa: Tensor,
    /// Weighted mean of the per-element von Mises stresses.
    pub mean_von_mises_mpa: f64,
}

/// Use the displacement and stress from the same validated mesh. A face index
/// selects boundary triangles, including every triangle of a shared owner.
/// With no face, integrate each tetrahedron once over its volume.
pub fn field_means(
    mesh: &Mesh,
    displacement: &[V3],
    stress: &[Tensor],
    face: Option<usize>,
) -> Result<FieldMeans> {
    ensure!(
        displacement.len() == mesh.nodes.len() && stress.len() == mesh.tets.len(),
        "means need one displacement per node and one stress per element"
    );
    let mut measure = Sum::default();
    let mut u = [Sum::default(); 3];
    let mut sigma = [Sum::default(); 6];
    let mut vm = Sum::default();
    let mut add = |nodes: &[u32], owner: usize, weight: f64| -> Result<()> {
        ensure!(
            weight.is_finite() && weight > 0.,
            "invalid integration measure"
        );
        measure.add(weight);
        // Each linear shape function integrates to A/3 or V/4.
        let share = weight / nodes.len() as f64;
        for &node in nodes {
            for (sum, component) in u.iter_mut().zip(displacement[node as usize]) {
                sum.add(share * component);
            }
        }
        // Raw stress is constant throughout the owner tetrahedron.
        let raw = stress[owner];
        for (sum, component) in sigma.iter_mut().zip(raw) {
            sum.add(weight * component);
        }
        vm.add(weight * von_mises(raw));
        Ok(())
    };
    let node_exists = |&n: &u32| (n as usize) < mesh.nodes.len();
    if let Some(face) = face {
        ensure!(face < mesh.faces.len(), "invalid face index");
        for facet in mesh.facets.iter().filter(|f| f.face as usize == face) {
            ensure!(
                facet.nodes.iter().all(node_exists) && (facet.owner as usize) < stress.len(),
                "face {face} references a missing node or element"
            );
            let [x, y, z] = area_vector(facet.nodes.map(|n| mesh.nodes[n as usize]));
            add(&facet.nodes, facet.owner as usize, x.hypot(y).hypot(z))?;
        }
    } else {
        for (id, &tet) in mesh.tets.iter().enumerate() {
            ensure!(
                tet.iter().all(node_exists),
                "element {id} references a missing node"
            );
            add(&tet, id, volume_mm3(mesh.vertices(tet)))?;
        }
    }
    let measure = measure.value;
    ensure!(measure.is_finite() && measure > 0., "invalid total measure");
    let mean_displacement_mm = u.map(|sum| sum.value / measure);
    let mean_stress_mpa = sigma.map(|sum| sum.value / measure);
    let mean_von_mises_mpa = vm.value / measure;
    ensure!(
        mean_displacement_mm.iter().all(|v| v.is_finite())
            && mean_stress_mpa.iter().all(|v| v.is_finite())
            && mean_von_mises_mpa.is_finite(),
        "field means are out of range"
    );
    Ok(FieldMeans {
        measure,
        mean_displacement_mm,
        mean_stress_mpa,
        mean_von_mises_mpa,
    })
}
