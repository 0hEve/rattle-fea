//! Streaming reader for the binary, renumbered, first-order MSH 2.2 we request.
//! No text conversion of floating-point coordinates or complete file buffer.
use super::topology::attach;
use crate::{mesh, Facet, Mesh, Sum};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};

fn bytes<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b).context("Truncated Gmsh binary data")?;
    Ok(b)
}

// Gmsh can write one block per tetrahedron. Read a whole header or node
// list at once, with no assumption about alignment or host byte order.
fn words<const N: usize>(r: &mut impl Read) -> Result<[u32; N]> {
    let mut record = [[0; 4]; N];
    r.read_exact(record.as_flattened_mut())
        .context("Truncated Gmsh binary data")?;
    Ok(record.map(u32::from_le_bytes))
}

fn number(r: &mut impl Read) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes(r)?))
}

fn line(r: &mut impl BufRead) -> Result<String> {
    let mut text = String::new();
    r.take(128).read_line(&mut text)?;
    ensure!(
        text.ends_with('\n'),
        "Missing or malformed Gmsh section header"
    );
    Ok(text)
}

fn expect(r: &mut impl BufRead, value: &str) -> Result<()> {
    ensure!(
        line(r)?.trim() == value,
        "Invalid binary Gmsh MSH 2.2 file. Expected {value:?}"
    );
    Ok(())
}

pub(super) fn read(
    input: impl Read,
    max_nodes: usize,
    kind: &str,
) -> Result<(Mesh, Vec<String>, f64)> {
    let r = &mut BufReader::with_capacity(256 * 1024, input);
    expect(r, "$MeshFormat")?;
    expect(r, "2.2 1 8")?;
    ensure!(number(r)? == 1, "Unsupported Gmsh binary byte order");
    expect(r, "")?;
    expect(r, "$EndMeshFormat")?;
    expect(r, "$Nodes")?;
    let count: usize = line(r)?.trim().parse().context("Invalid Gmsh node count")?;
    if count > max_nodes {
        return Err(crate::mesh::NodeLimit {
            stage: "volume",
            max_nodes,
            observed_nodes: Some(count),
        }
        .into());
    }
    ensure!(count >= 4, "Gmsh produced too few nodes for a solid");
    let mut mesh = Mesh {
        nodes: vec![[f64::NAN; 3]; count],
        ..Mesh::default()
    };
    for _ in 0..count {
        let i = node_index(number(r)?, count)? as usize;
        ensure!(mesh.nodes[i][0].is_nan(), "Duplicate Gmsh node {}", i + 1);
        for coord in &mut mesh.nodes[i] {
            *coord = f64::from_le_bytes(bytes(r)?);
            ensure!(coord.is_finite(), "Non-finite Gmsh node coordinate");
        }
    }
    expect(r, "")?;
    expect(r, "$EndNodes")?;
    expect(r, "$Elements")?;
    let mut batch = TetBatch {
        pending: Vec::new(),
        volume: Sum::default(),
        min_quality: 1.,
        worst_element: 0,
    };
    let elements = read_elements(r, &mut mesh, &mut batch);
    // Check the final partial batch before reporting a later parsing error.
    batch.flush(&mut mesh)?;
    let mut tags = elements?;
    drop(batch.pending);
    attach(&mut mesh)?;
    let mut ids = Vec::with_capacity(tags.len());
    for (tag, index) in &mut tags {
        *index = ids.len() as u32;
        ids.push(format!("{kind}:{tag}"));
    }
    for facet in &mut mesh.facets {
        facet.face = tags[&facet.face];
    }
    ensure!(
        batch.volume.value.is_finite(),
        "Mesh volume is out of range"
    );
    mesh::warn_quality(
        &mut mesh.warnings,
        Some(batch.worst_element),
        batch.min_quality,
    );
    Ok((mesh, ids, batch.volume.value))
}

fn node_index(tag: u32, count: usize) -> Result<u32> {
    ensure!(
        tag > 0 && tag as usize <= count,
        "Invalid Gmsh node tag {tag}"
    );
    Ok(tag - 1)
}

// Bound measurement scratch independently of the size of the volume mesh.
const BATCH_SIZE: usize = 64 * 1024;

struct TetMeasure {
    id: u32,
    signed_volume: f64,
    quality: f64,
}

struct TetBatch {
    pending: Vec<TetMeasure>,
    volume: Sum,
    min_quality: f64,
    worst_element: usize,
}

impl TetBatch {
    fn flush(&mut self, mesh: &mut Mesh) -> Result<()> {
        // The pending records correspond to the most recently read tets.
        let start = mesh.tets.len() - self.pending.len();
        let measure = |(i, check): (usize, &mut TetMeasure)| {
            let vertices = mesh.vertices(mesh.tets[start + i]);
            let (det, edges2) = mesh::tet_geometry(vertices);
            check.signed_volume = det / 6.;
            check.quality = mesh::mean_ratio(det, edges2.iter().sum());
        };
        if self.pending.len() <= 4096 {
            self.pending.iter_mut().enumerate().for_each(measure);
        } else {
            self.pending
                .par_iter_mut()
                .enumerate()
                .with_min_len(1024)
                .for_each(measure);
        }

        // Preserve the original element order for diagnostics, compensated
        // summation and ties in minimum quality. Measure before reorientation.
        for (i, check) in (start..).zip(self.pending.drain(..)) {
            ensure!(
                check.signed_volume.is_finite() && check.signed_volume != 0.,
                "Degenerate Gmsh tetrahedron {}. Inspect small features and mesh sizing",
                check.id
            );
            if check.signed_volume < 0. {
                mesh.tets[i].swap(2, 3);
            }
            self.volume.add(check.signed_volume.abs());
            if check.quality < self.min_quality {
                self.min_quality = check.quality;
                self.worst_element = i;
            }
        }
        Ok(())
    }
}

fn read_elements(
    r: &mut impl BufRead,
    mesh: &mut Mesh,
    batch: &mut TetBatch,
) -> Result<BTreeMap<u32, u32>> {
    let count = mesh.nodes.len();
    let index = |tag| node_index(tag, count);
    let mut left: usize = line(r)?
        .trim()
        .parse()
        .context("Invalid Gmsh element count")?;
    mesh.tets.reserve(left.min(6 * count));
    let mut tags = BTreeMap::new();
    let mut volume_tag = None;
    let mut used = vec![false; count];
    while left != 0 {
        let [element, block, tag_count] = words(r)?;
        let block = block as usize;
        ensure!(
            block > 0 && block <= left,
            "Invalid Gmsh element block size"
        );
        ensure!(tag_count == 2, "Expected physical and elementary Gmsh tags");
        left -= block;
        let width = match element {
            15 => 1, // point
            1 => 2,  // line
            2 => 3,  // triangle
            4 => 4,  // tetrahedron
            _ => bail!("Unsupported Gmsh element type {element}. Expected first-order tetrahedra"),
        };
        for _ in 0..block {
            let [id, _physical, entity] = words(r)?;
            ensure!(
                entity > 0,
                "Gmsh element {id} is missing its geometric entity"
            );
            if width == 4 {
                let [a, b, c, d] = words(r)?;
                let nodes = [index(a)?, index(b)?, index(c)?, index(d)?];
                ensure!(
                    *volume_tag.get_or_insert(entity) == entity,
                    "Gmsh returned multiple volumes. Export one solid"
                );
                for n in nodes {
                    used[n as usize] = true;
                }
                mesh.tets.push(nodes);
                batch.pending.push(TetMeasure {
                    id,
                    signed_volume: 0.,
                    quality: 0.,
                });
                if batch.pending.len() == BATCH_SIZE {
                    batch.flush(mesh)?;
                }
                continue;
            }

            let mut nodes = [0; 3];
            for node in &mut nodes[..width] {
                *node = index(number(r)?)?;
            }
            if width == 3 {
                let [a, b, c] = nodes;
                ensure!(
                    a != b && b != c && c != a,
                    "Degenerate Gmsh surface triangle {id}"
                );
                tags.insert(entity, 0);
                mesh.facets.push(Facet {
                    nodes,
                    face: entity,
                    owner: u32::MAX,
                });
            }
        }
    }
    expect(r, "")?;
    expect(r, "$EndElements")?;
    ensure!(
        !mesh.tets.is_empty(),
        "Gmsh produced no tetrahedra. Check for a watertight solid"
    );
    ensure!(
        !mesh.facets.is_empty(),
        "Gmsh produced no surface triangles"
    );
    ensure!(
        used.iter().all(|&b| b),
        "Gmsh produced nodes outside the solid. Remove separate sheets or curves"
    );
    Ok(tags)
}

#[cfg(test)]
mod tests;
