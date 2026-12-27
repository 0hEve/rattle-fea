use rattle_core::{kernel, prepare, Mesh, Solution, Study, Tensor, V3};

/// Assemble free forces from element stresses, bypassing PCG and its sparse matrix.
pub fn element_residual(mesh: &Mesh, study: &Study, solution: &Solution) -> anyhow::Result<f64> {
    field_residual(mesh, study, &solution.displacement, &solution.stress)
}

pub fn field_residual(
    mesh: &Mesh,
    study: &Study,
    displacement: &[V3],
    stress: &[Tensor],
) -> anyhow::Result<f64> {
    assert_eq!(displacement.len(), mesh.nodes.len());
    assert_eq!(stress.len(), mesh.tets.len());
    let mut internal = vec![[0.; 3]; mesh.nodes.len()];
    for (&tet, &stress) in mesh.tets.iter().zip(stress) {
        let (volume, g) = kernel::gradients(mesh.vertices(tet));
        for (node, force) in tet
            .into_iter()
            .zip(kernel::internal_forces(g, stress, volume))
        {
            for (sum, f) in internal[node as usize].iter_mut().zip(force) {
                *sum += f;
            }
        }
    }
    let boundary = prepare(mesh, study)?;
    let mut residual2 = 0.;
    let mut load2 = 0.;
    for (i, force) in internal.iter().enumerate() {
        for (k, &f) in force.iter().enumerate() {
            if boundary.fixed[i][k] {
                assert_eq!(displacement[i][k], 0.);
            } else {
                let load = boundary.forces[i][k];
                residual2 += (load - f).powi(2);
                load2 += load * load;
            }
        }
    }
    Ok((residual2 / load2).sqrt())
}
