//! Streaming reader for the binary, renumbered, first-order MSH 2.2 we request.
//! No text conversion of floating-point coordinates or complete file buffer.
use super::topology::attach;
use crate::{mesh, Facet, Mesh, Sum};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};

fn bytes<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b).context("Truncated Gmsh binary data")?;
    Ok(b)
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
    let index = |tag: u32| -> Result<u32> {
        ensure!(
            tag > 0 && tag as usize <= count,
            "Invalid Gmsh node tag {tag}"
        );
        Ok(tag - 1)
    };
    for _ in 0..count {
        let i = index(number(r)?)? as usize;
        ensure!(mesh.nodes[i][0].is_nan(), "Duplicate Gmsh node {}", i + 1);
        for coord in &mut mesh.nodes[i] {
            *coord = f64::from_le_bytes(bytes(r)?);
            ensure!(coord.is_finite(), "Non-finite Gmsh node coordinate");
        }
    }
    expect(r, "")?;
    expect(r, "$EndNodes")?;
    expect(r, "$Elements")?;
    let mut left: usize = line(r)?
        .trim()
        .parse()
        .context("Invalid Gmsh element count")?;
    mesh.tets.reserve(left.min(6 * count));
    let mut tags = BTreeMap::new();
    let mut volume_tag = None;
    let mut volume = Sum::default();
    let mut min_quality = 1.;
    let mut worst_element = 0;
    let mut used = vec![false; count];
    while left != 0 {
        let element = number(r)?;
        let block = number(r)? as usize;
        ensure!(
            block > 0 && block <= left,
            "Invalid Gmsh element block size"
        );
        ensure!(
            number(r)? == 2,
            "Expected physical and elementary Gmsh tags"
        );
        left -= block;
        let width = match element {
            15 => 1, // point
            1 => 2,  // line
            2 => 3,  // triangle
            4 => 4,  // tetrahedron
            _ => bail!("Unsupported Gmsh element type {element}. Expected first-order tetrahedra"),
        };
        for _ in 0..block {
            let id = number(r)?;
            let _physical = number(r)?;
            let entity = number(r)?;
            ensure!(
                entity > 0,
                "Gmsh element {id} is missing its geometric entity"
            );
            let mut nodes = [0; 4];
            for node in &mut nodes[..width] {
                *node = index(number(r)?)?;
            }
            if width == 3 {
                let [a, b, c, _] = nodes;
                ensure!(
                    a != b && b != c && c != a,
                    "Degenerate Gmsh surface triangle {id}"
                );
                tags.insert(entity, 0);
                mesh.facets.push(Facet {
                    nodes: [a, b, c],
                    face: entity,
                    owner: u32::MAX,
                });
            } else if width == 4 {
                ensure!(
                    *volume_tag.get_or_insert(entity) == entity,
                    "Gmsh returned multiple volumes. Export one solid"
                );
                let (det, edges2) = mesh::tet_geometry(mesh.vertices(nodes));
                let signed = det / 6.;
                ensure!(
                    signed.is_finite() && signed != 0.,
                    "Degenerate Gmsh tetrahedron {id}. Inspect small features and mesh sizing"
                );
                if signed < 0. {
                    nodes.swap(2, 3);
                }
                // Reuse the orientation check instead of a second statistics pass.
                volume.add(signed.abs());
                let quality = mesh::mean_ratio(det, edges2.iter().sum());
                if quality < min_quality {
                    min_quality = quality;
                    worst_element = mesh.tets.len();
                }
                for n in nodes {
                    used[n as usize] = true;
                }
                mesh.tets.push(nodes);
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
    attach(&mut mesh)?;
    let mut ids = Vec::with_capacity(tags.len());
    for (tag, index) in &mut tags {
        *index = ids.len() as u32;
        ids.push(format!("{kind}:{tag}"));
    }
    for facet in &mut mesh.facets {
        facet.face = tags[&facet.face];
    }
    ensure!(volume.value.is_finite(), "Mesh volume is out of range");
    mesh::warn_quality(&mut mesh.warnings, Some(worst_element), min_quality);
    Ok((mesh, ids, volume.value))
}
