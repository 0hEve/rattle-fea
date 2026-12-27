use super::{check_cancel, describe_faces};
use crate::{Cancel, Facet, Mesh, MeshSettings, MAX_NODES, V3};
use anyhow::{ensure, Context, Result};

// Each cell contributes six tets. There are fewer cells than nodes, so after
// the node limit check both node and owner indices fit in the public u32 fields.
const _: () = assert!(MAX_NODES <= u32::MAX as usize / 6);

/// Freudenthal paths from 000 to 111, in lexicographic axis order.
const PATHS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

pub(super) fn generate(size: V3, settings: &MeshSettings, cancel: &Cancel) -> Result<Mesh> {
    ensure!(
        !settings.split_stl_planes,
        "split_stl_planes applies only to STL imports"
    );
    ensure!(
        settings.face_sizes.is_empty(),
        "face_sizes applies only to STEP and STL imports"
    );
    ensure!(
        size.iter().all(|&s| s.is_finite() && s > 0.0),
        "block dimensions must be positive and finite"
    );
    let divisions = settings
        .divisions
        .unwrap_or_else(|| size.map(|s| (s / settings.size_mm).ceil().max(1.0) as usize));
    ensure!(
        !divisions.contains(&0),
        "block divisions must all be positive"
    );
    let count = divisions
        .iter()
        .try_fold(1usize, |n, d| n.checked_mul(d.checked_add(1)?))
        .context("block node count overflow. Use fewer divisions or a larger mesh size")?;
    if count > settings.max_nodes {
        return Err(super::NodeLimit {
            stage: "block",
            max_nodes: settings.max_nodes,
            observed_nodes: Some(count),
        }
        .into());
    }
    let [nx, ny, nz] = divisions;
    let step: V3 = std::array::from_fn(|i| size[i] / divisions[i] as f64);
    let volume: f64 = size.iter().product();
    let cell_volume = step.iter().product::<f64>();
    let tet_volume = cell_volume / 6.0;
    // In a diagonal path each squared step appears in three edge lengths,
    // except the middle step, which appears in four. Check the largest sum
    // used by the mean ratio before reserving any mesh storage.
    let squared = step.map(|h| h * h);
    let max_sum = 3.0 * squared.iter().sum::<f64>() + squared.into_iter().fold(0.0, f64::max);
    ensure!(
        volume.is_finite()
            && volume > 0.0
            && tet_volume.is_finite()
            && tet_volume > 0.0
            && !squared.contains(&0.0)
            && max_sum.is_finite(),
        "block dimensions or cell sizes are outside the supported numeric range"
    );
    // The pair products in the surface count are terms in the checked node
    // count (nx + 1)(ny + 1)(nz + 1), as is the triple product.
    let mut mesh = Mesh {
        grid: Some(divisions),
        nodes: Vec::with_capacity(count),
        tets: Vec::with_capacity(6 * nx * ny * nz),
        facets: Vec::with_capacity(4 * (nx * ny + ny * nz + nz * nx)),
        ..Mesh::default()
    };
    if divisions.iter().any(|&n| n <= 3) {
        mesh.warnings.push(format!(
            "Block has three or fewer cells along at least one axis ({nx} × {ny} × {nz}). For bending, refine through the thickness and compare deflection."
        ));
    }
    // Each tet has determinant equal to the cell volume. The largest edge
    // sum gives the worst of the six repeated shapes without a mesh scan.
    let quality = super::mean_ratio(cell_volume, max_sum);
    super::warn_quality(&mut mesh.warnings, None, quality);

    // Pin endpoints to the requested dimensions, even for non-binary spacing.
    let coordinate = |axis: usize, n: usize| {
        if n == divisions[axis] {
            size[axis]
        } else {
            n as f64 * step[axis]
        }
    };
    for k in 0..=nz {
        let z = coordinate(2, k);
        for j in 0..=ny {
            check_cancel(cancel)?;
            let y = coordinate(1, j);
            for i in 0..=nx {
                mesh.nodes.push([coordinate(0, i), y, z]);
            }
        }
    }

    let stride = [1, (nx + 1) as u32, ((nx + 1) * (ny + 1)) as u32];
    let diagonal: u32 = stride.iter().sum();
    let paths = PATHS.map(|[first, second, last]| {
        let b = stride[first];
        let c = b + stride[second];
        // Odd permutations have negative determinant. Exchange the two
        // interior vertices of the path to give every tet positive volume.
        let (b, c) = if second == (first + 1) % 3 {
            (b, c)
        } else {
            (c, b)
        };
        (first, last, b, c)
    });
    for k in 0..nz {
        for j in 0..ny {
            check_cancel(cancel)?;
            for i in 0..nx {
                let cell = [i, j, k];
                let a = (i + (nx + 1) * (j + (ny + 1) * k)) as u32;
                let d = a + diagonal;
                for (first, last, db, dc) in paths {
                    let (b, c) = (a + db, a + dc);
                    let owner = mesh.tets.len() as u32;
                    mesh.tets.push([a, b, c, d]);
                    // Opposite d is the low plane of the last axis. Opposite
                    // a is the high plane of the first. The other two faces
                    // contain the body diagonal and are always internal.
                    if cell[last] == 0 {
                        mesh.facets.push(Facet {
                            nodes: [a, c, b],
                            face: (2 * last) as u32,
                            owner,
                        });
                    }
                    if cell[first] + 1 == divisions[first] {
                        mesh.facets.push(Facet {
                            nodes: [b, c, d],
                            face: (2 * first + 1) as u32,
                            owner,
                        });
                    }
                }
            }
        }
    }
    check_cancel(cancel)?;
    describe_faces(
        &mut mesh,
        &["x-", "x+", "y-", "y+", "z-", "z+"].map(String::from),
    )?;
    Ok(mesh)
}
