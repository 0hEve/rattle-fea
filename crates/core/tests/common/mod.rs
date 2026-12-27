use rattle_core::{kernel, prepare, Mesh, Solution, Study};

/// Assemble free forces from element stresses, bypassing PCG and its sparse matrix.
pub fn element_residual(mesh: &Mesh, study: &Study, solution: &Solution) -> anyhow::Result<f64> {
    let mut internal = vec![[0.; 3]; mesh.nodes.len()];
    for (&tet, &stress) in mesh.tets.iter().zip(&solution.stress) {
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
                assert_eq!(solution.displacement[i][k], 0.);
            } else {
                let load = boundary.forces[i][k];
                residual2 += (load - f).powi(2);
                load2 += load * load;
            }
        }
    }
    Ok((residual2 / load2).sqrt())
}
