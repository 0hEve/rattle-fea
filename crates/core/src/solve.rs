//! Compose the mesh-specific stiffness application with the shared Rattle iteration.
//! Loads on restrained axes are kept for reaction recovery, never iterated on.
use crate::*;
use anyhow::{bail, ensure, Result};
use rayon::prelude::*;
use std::sync::{atomic::Ordering, Arc};
use std::time::Instant;

mod retained;
pub use retained::PreparedOperator;

struct Driver<'a> {
    system: &'a dyn System,
    cancel: &'a Cancel,
    notify: &'a Progress<'a>,
}

impl pcg::Operator for Driver<'_> {
    fn apply(&self, x: &[V3], y: &mut [V3]) {
        self.system.apply(x, y, true);
    }

    fn precondition(&self, r: &[V3], z: &mut [V3]) {
        self.system.precondition(r, z);
    }

    fn refine(&self, x: &mut [V3], r: &mut [V3]) -> pcg::Refinement {
        self.system.refine(x, r, self.cancel)
    }

    fn progress(&self, iteration: usize, relative: f64) -> bool {
        (self.notify)(iteration, relative);
        !self.cancel.load(Ordering::Relaxed)
    }

    fn dot(&self, x: &[V3], y: &[V3]) -> f64 {
        parallel_dot(x, y)
    }

    fn direction(&self, p: &mut [V3], z: &[V3], beta: f64) {
        if p.len() < 2 * TASK {
            return pcg::direction(p, z, beta);
        }
        p.par_chunks_mut(TASK)
            .zip(z.par_chunks(TASK))
            .for_each(|(p, z)| pcg::direction(p, z, beta));
    }

    fn step(&self, x: &mut [V3], r: &mut [V3], p: &[V3], ap: &[V3], alpha: f64) -> f64 {
        parallel_step(x, r, p, ap, alpha)
    }
}

// Split the same way as the pairwise sums in pcg.rt. With a fixed reduction
// tree, scheduling cannot change the result of a scalar product.
const TASK: usize = 16384;
fn parallel_dot(a: &[V3], b: &[V3]) -> f64 {
    if a.len() <= TASK {
        return pcg::dot(a, b);
    }
    let mid = a.len() / 2;
    let (a0, a1) = a.split_at(mid);
    let (b0, b1) = b.split_at(mid);
    let (l, r) = rayon::join(|| parallel_dot(a0, b0), || parallel_dot(a1, b1));
    l + r
}

fn parallel_step(x: &mut [V3], r: &mut [V3], p: &[V3], ap: &[V3], alpha: f64) -> f64 {
    if x.len() <= TASK {
        return pcg::step(x, r, p, ap, alpha);
    }
    let mid = x.len() / 2;
    let (x0, x1) = x.split_at_mut(mid);
    let (r0, r1) = r.split_at_mut(mid);
    let (p0, p1) = p.split_at(mid);
    let (ap0, ap1) = ap.split_at(mid);
    let (a, b) = rayon::join(
        || parallel_step(x0, r0, p0, ap0, alpha),
        || parallel_step(x1, r1, p1, ap1, alpha),
    );
    a + b
}

fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "solve cancelled");
    Ok(())
}

fn add_moment(total: &mut [Sum; 3], arm: V3, force: V3) {
    for (sum, component) in total.iter_mut().zip(kernel::cross(arm, force)) {
        sum.add(component);
    }
}

/// Solve a constrained, homogeneous small-strain elastic solid. The input mesh
/// must have been built from this study's geometry and mesh settings.
pub fn solve(
    mesh: &Mesh,
    study: &Study,
    cancel: &Cancel,
    progress: &Progress<'_>,
) -> Result<Solution> {
    let start = Instant::now();
    check_cancel(cancel)?;
    let boundary = prepare(mesh, study)?;
    solve_validated(mesh, study, &boundary, cancel, progress, start, None)
}

fn solve_validated(
    mesh: &Mesh,
    study: &Study,
    boundary: &Boundary,
    cancel: &Cancel,
    progress: &Progress<'_>,
    start: Instant,
    matrix: Option<Arc<sparse::Matrix>>,
) -> Result<Solution> {
    check_cancel(cancel)?;
    let opts = &study.solver;
    let Boundary {
        fixed,
        forces,
        warnings,
    } = boundary;
    let mut warnings = warnings.clone();
    let mut rhs = forces.clone();
    for (f, mask) in rhs.iter_mut().zip(fixed) {
        for a in 0..3 {
            if mask[a] {
                f[a] = 0.0;
            }
        }
    }
    let rhs2 = parallel_dot(&rhs, &rhs);
    let system = if let Some(matrix) = matrix {
        matrix.bind(fixed)
    } else if mesh.grid.is_some() {
        grid::build(mesh, &study.material, fixed, cancel)?
    } else {
        sparse::build(mesh, &study.material, fixed, cancel)?
    };
    check_cancel(cancel)?;
    let backend = system.name().to_owned();
    let mut displacement = vec![[0.0; 3]; mesh.nodes.len()];
    let op = Driver {
        system: &*system,
        cancel,
        notify: progress,
    };
    let (iterations, relative, status) = pcg::pcg(
        &op,
        &rhs,
        &mut displacement,
        opts.relative_tolerance,
        opts.max_iterations,
    );
    match status {
        0 => (),
        1 => bail!("solver did not converge in {iterations} iterations (relative residual {relative:.3e}). Check element quality and supports, then increase max_iterations"),
        3 => bail!("solve cancelled"),
        _ => bail!("loss of positive definiteness or numerical breakdown at iteration {iterations}. Check the material, mesh quality and supports"),
    }
    check_cancel(cancel)?;
    // Reuse the RHS allocation for K u. This time we need every row, including
    // support reactions. Check the free equations again before publishing data.
    let mut reactions = rhs;
    system.apply(&displacement, &mut reactions, false);
    drop(system);

    let mut applied_n = [Sum::default(); 3];
    let mut reaction_n = [Sum::default(); 3];
    let mut applied_moment = [Sum::default(); 3];
    let mut reaction_moment = [Sum::default(); 3];
    let mut imbalance_moment = [Sum::default(); 3];
    let mut force_scale = Sum::default();
    let mut min = mesh.nodes[0];
    let mut max = mesh.nodes[0];
    let mut free_residual2 = 0.0;
    let mut work = Sum::default();
    let mut max_displacement_node = 0;
    let mut max_norm2 = 0.0;
    let moment_origin_mm = mesh.nodes[0];
    for (i, u) in displacement.iter().enumerate() {
        let f = forces[i];
        let mut net = [0.0; 3];
        let mut norm2 = 0.0;
        for a in 0..3 {
            let imbalance = reactions[i][a] - f[a];
            applied_n[a].add(f[a]);
            norm2 += u[a] * u[a];
            work.add(f[a] * u[a]);
            if fixed[i][a] {
                ensure!(u[a] == 0.0, "nonzero displacement at support node {i}");
                reactions[i][a] = imbalance;
                reaction_n[a].add(imbalance);
            } else {
                free_residual2 += imbalance * imbalance;
                reactions[i][a] = 0.0;
            }
            net[a] = f[a] + reactions[i][a];
            min[a] = min[a].min(mesh.nodes[i][a]);
            max[a] = max[a].max(mesh.nodes[i][a]);
        }
        // A diagonal force counts once, independent of the chosen axes.
        force_scale.add((f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt());
        let arm = std::array::from_fn(|a| mesh.nodes[i][a] - moment_origin_mm[a]);
        add_moment(&mut applied_moment, arm, f);
        add_moment(&mut reaction_moment, arm, reactions[i]);
        // Keep the balance check independent of rounding the two large totals.
        add_moment(&mut imbalance_moment, arm, net);
        if norm2 > max_norm2 {
            max_norm2 = norm2;
            max_displacement_node = i;
        }
    }

    let relative_residual = (free_residual2 / rhs2).sqrt();
    ensure!(
        relative_residual.is_finite() && relative_residual <= opts.relative_tolerance,
        "free equilibrium residual {relative_residual:.3e} exceeds requested tolerance {:.3e}",
        opts.relative_tolerance
    );
    let applied_n = applied_n.map(|s| s.value);
    let reaction_n = reaction_n.map(|s| s.value);
    let applied_moment_n_mm = applied_moment.map(|s| s.value);
    let reaction_moment_n_mm = reaction_moment.map(|s| s.value);
    let imbalance_moment_n_mm = imbalance_moment.map(|s| s.value);
    let work = work.value;
    let imbalance_n: V3 = std::array::from_fn(|a| applied_n[a] + reaction_n[a]);
    ensure!(
        work.is_finite()
            && work > 0.0
            && max_norm2.is_finite()
            && imbalance_n
                .iter()
                .chain(&applied_moment_n_mm)
                .chain(&reaction_moment_n_mm)
                .chain(&imbalance_moment_n_mm)
                .all(|x| x.is_finite()),
        "nonphysical work or non-finite equilibrium data"
    );
    let spread = (0..3).map(|a| max[a] - min[a]).fold(0., f64::max);
    let norm = |v: V3| v[0].hypot(v[1]).hypot(v[2]);
    let tolerance_n = force_scale.value * 1e-5;
    if norm(imbalance_n) > tolerance_n || norm(imbalance_moment_n_mm) > tolerance_n * spread {
        warnings.push(
            "Force or moment balance exceeds 1e-5 of the load scale. Tighten the solver tolerance."
                .into(),
        );
    }
    let max_displacement_mm = max_norm2.sqrt();
    if max_displacement_mm > 0.05 * spread {
        warnings.push(
            "Displacement exceeds 5% of the part span. Check the small-displacement assumption."
                .into(),
        );
    }
    check_cancel(cancel)?;
    let (stress, (max_von_mises_element, max_von_mises_mpa), (strain_element, strain_norm2)) =
        recover(mesh, &displacement, &study.material, cancel)?;
    if strain_norm2 > 0.05 * 0.05 {
        warnings.push(format!(
            "Peak strain norm {:.3}% at element {strain_element} exceeds 5%. Check the small-strain assumption.",
            100.0 * strain_norm2.sqrt()
        ));
    }
    let yield_ratio = study.material.yield_mpa.and_then(|yield_mpa| {
        if max_von_mises_mpa > yield_mpa {
            warnings.push(format!(
                "Peak von Mises stress exceeds reference yield strength \
                 ({max_von_mises_mpa:?} MPa > {yield_mpa:?} MPa). Linear analysis cannot model permanent deformation."
            ));
        }
        let ratio = max_von_mises_mpa / yield_mpa;
        if !ratio.is_finite() {
            warnings.push("Yield ratio exceeds the numeric range. Check the reference yield strength in MPa.".into());
            return None;
        }
        Some(ratio)
    });
    for warning in &mesh.warnings {
        if !warnings.contains(warning) {
            warnings.push(warning.clone());
        }
    }
    let summary = Summary {
        backend,
        iterations,
        relative_residual,
        solve_seconds: start.elapsed().as_secs_f64(),
        max_displacement_mm,
        max_displacement_node,
        max_von_mises_mpa,
        max_von_mises_element,
        max_von_mises_restrained_vertices: mesh.tets[max_von_mises_element]
            .into_iter()
            .filter(|&node| fixed[node as usize].contains(&true))
            .count(),
        yield_ratio,
        applied_n,
        reaction_n,
        imbalance_n,
        moment_origin_mm,
        applied_moment_n_mm,
        reaction_moment_n_mm,
        imbalance_moment_n_mm,
        strain_energy_n_mm: 0.5 * work,
        warnings,
    };
    Ok(Solution {
        displacement,
        reactions,
        stress,
        summary,
    })
}

type Peak = (usize, f64);

// Equal peaks on different workers must select the same first element.
fn larger_peak(a: Peak, b: Peak) -> Peak {
    if b.1 > a.1 || (a.1 == b.1 && b.0 < a.0) {
        b
    } else {
        a
    }
}

fn recover(
    mesh: &Mesh,
    u: &[V3],
    material: &Material,
    cancel: &Cancel,
) -> Result<(Vec<Tensor>, Peak, Peak)> {
    let (lambda, mu) = kernel::lame(material.young_mpa, material.poisson);
    let mut stress = vec![[0.0; 6]; mesh.tets.len()];
    const CHUNK: usize = 4096;
    let (peak_vm, peak_strain2) = stress
        .par_chunks_mut(CHUNK)
        .enumerate()
        .map(|(chunk, out)| -> Result<(Peak, Peak)> {
            check_cancel(cancel)?;
            let mut max_vm = (chunk * CHUNK, -1.0);
            let mut max_strain2 = (chunk * CHUNK, -1.0);
            for (offset, tensor) in out.iter_mut().enumerate() {
                let idx = chunk * CHUNK + offset;
                let tet = mesh.tets[idx];
                let (volume, g) = kernel::gradients(mesh.vertices(tet));
                ensure!(
                    volume.is_finite() && volume > 0.0,
                    "invalid volume at element {idx}"
                );
                let strain = kernel::strain(g, tet.map(|n| u[n as usize]));
                let norm2 = kernel::strain_norm_squared(strain);
                ensure!(norm2.is_finite(), "non-finite strain norm at element {idx}");
                if norm2 > max_strain2.1 {
                    max_strain2 = (idx, norm2);
                }
                *tensor = kernel::stress(strain, lambda, mu);
                let vm = von_mises(*tensor);
                ensure!(vm.is_finite(), "non-finite stress at element {idx}");
                if vm > max_vm.1 {
                    max_vm = (idx, vm);
                }
            }
            Ok((max_vm, max_strain2))
        })
        .try_reduce(
            || ((0, -1.0), (0, -1.0)),
            |(va, ea), (vb, eb)| Ok((larger_peak(va, vb), larger_peak(ea, eb))),
        )?;
    check_cancel(cancel)?;
    Ok((stress, peak_vm, peak_strain2))
}
