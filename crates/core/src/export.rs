//! Stream one solution in mesh order. Stresses belong to cells, never averaged nodes.
//! Writers can fail partway through. Callers publishing files should stage them first.
use crate::{von_mises, Mesh, Solution, V3};
use anyhow::{ensure, Result};
use std::io::{BufWriter, Write};

const BUFFER_BYTES: usize = 64 * 1024;

fn validate(mesh: &Mesh, solution: &Solution) -> Result<()> {
    let n = mesh.nodes.len();
    let m = mesh.tets.len();
    ensure!(n > 0 && m > 0, "cannot export an empty mesh");
    for (field, actual, expected) in [
        ("displacement", solution.displacement.len(), n),
        ("reactions", solution.reactions.len(), n),
        ("stress", solution.stress.len(), m),
    ] {
        ensure!(
            actual == expected,
            "{field} has {actual} entries, expected {expected}"
        );
    }
    for (i, tet) in mesh.tets.iter().enumerate() {
        ensure!(
            tet.iter().all(|&id| (id as usize) < n),
            "element {i} references a missing node"
        );
    }
    Ok(())
}

fn finite<const N: usize>(values: [f64; N], field: &str, id: usize) -> Result<[f64; N]> {
    ensure!(
        values.iter().all(|x| x.is_finite()),
        "non-finite {field} at index {id}"
    );
    Ok(values)
}

fn magnitude([x, y, z]: V3) -> f64 {
    x.hypot(y).hypot(z)
}

/// Undeformed centroid of a linear tetrahedron in mm.
pub fn element_centroid_mm(mesh: &Mesh, id: usize) -> Result<V3> {
    let tet = mesh
        .tets
        .get(id)
        .ok_or_else(|| anyhow::anyhow!("unknown element {id}"))?;
    let mut center = [0.0; 3];
    for &node in tet {
        let p = mesh
            .nodes
            .get(node as usize)
            .ok_or_else(|| anyhow::anyhow!("element {id} references a missing node"))?;
        for axis in 0..3 {
            center[axis] += 0.25 * p[axis];
        }
    }
    finite(center, "centroid", id)
}

/// Write reference coordinates, signed displacement and support reaction per node.
pub fn write_nodes_csv(out: impl Write, mesh: &Mesh, solution: &Solution) -> Result<()> {
    validate(mesh, solution)?;
    let mut out = BufWriter::with_capacity(BUFFER_BYTES, out);
    writeln!(out, "node_id,x_mm,y_mm,z_mm,ux_mm,uy_mm,uz_mm,displacement_magnitude_mm,reaction_x_n,reaction_y_n,reaction_z_n")?;
    for (i, &point) in mesh.nodes.iter().enumerate() {
        let [x, y, z] = finite(point, "position", i)?;
        let [ux, uy, uz] = finite(solution.displacement[i], "displacement", i)?;
        let [u] = finite(
            [magnitude(solution.displacement[i])],
            "displacement magnitude",
            i,
        )?;
        let [rx, ry, rz] = finite(solution.reactions[i], "reaction", i)?;
        writeln!(
            out,
            "{i},{x:?},{y:?},{z:?},{ux:?},{uy:?},{uz:?},{u:?},{rx:?},{ry:?},{rz:?}"
        )?;
    }
    out.flush()?;
    Ok(())
}

/// Write the undeformed centroid, connectivity and six independent stress components per cell.
pub fn write_elements_csv(out: impl Write, mesh: &Mesh, solution: &Solution) -> Result<()> {
    validate(mesh, solution)?;
    let mut out = BufWriter::with_capacity(BUFFER_BYTES, out);
    writeln!(out, "element_id,node_0,node_1,node_2,node_3,centroid_x_mm,centroid_y_mm,centroid_z_mm,sxx_mpa,syy_mpa,szz_mpa,sxy_mpa,syz_mpa,szx_mpa,von_mises_mpa")?;
    for (i, &[a, b, c, d]) in mesh.tets.iter().enumerate() {
        let [x, y, z] = element_centroid_mm(mesh, i)?;
        let [xx, yy, zz, xy, yz, zx] = finite(solution.stress[i], "stress", i)?;
        let [vm] = finite([von_mises(solution.stress[i])], "von Mises stress", i)?;
        writeln!(out, "{i},{a},{b},{c},{d},{x:?},{y:?},{z:?},{xx:?},{yy:?},{zz:?},{xy:?},{yz:?},{zx:?},{vm:?}")?;
    }
    out.flush()?;
    Ok(())
}

fn begin_array(out: &mut impl Write, name: &str, kind: &str, components: usize) -> Result<()> {
    writeln!(
        out,
        r#"<DataArray type="{kind}" Name="{name}" NumberOfComponents="{components}" format="ascii">"#
    )?;
    Ok(())
}

fn integers(
    out: &mut impl Write,
    name: &str,
    kind: &str,
    values: impl Iterator<Item = usize>,
) -> Result<()> {
    begin_array(out, name, kind, 1)?;
    for v in values {
        writeln!(out, "{v}")?;
    }
    writeln!(out, "</DataArray>")?;
    Ok(())
}

// The shortest round-tripping decimal representation also handles very small strains.
fn floats<const N: usize>(
    out: &mut impl Write,
    name: &str,
    rows: impl Iterator<Item = [f64; N]>,
) -> Result<()> {
    begin_array(out, name, "Float64", N)?;
    for (i, row) in rows.enumerate() {
        let values = finite(row, name, i)?;
        write!(out, "{:?}", values[0])?;
        for value in &values[1..] {
            write!(out, " {value:?}")?;
        }
        writeln!(out)?;
    }
    writeln!(out, "</DataArray>")?;
    Ok(())
}

/// Write a VTK XML unstructured grid, with active displacement vectors and cell stress tensors.
/// Stream ASCII arrays directly from existing slices, using constant extra space.
pub fn write_vtu(out: impl Write, mesh: &Mesh, solution: &Solution) -> Result<()> {
    validate(mesh, solution)?;
    let n = mesh.nodes.len();
    let m = mesh.tets.len();
    let mut out = BufWriter::with_capacity(BUFFER_BYTES, out);
    writeln!(
        out,
        r#"<?xml version="1.0"?>
<VTKFile type="UnstructuredGrid" version="0.1" byte_order="LittleEndian">
<UnstructuredGrid>
<Piece NumberOfPoints="{n}" NumberOfCells="{m}">
<PointData Scalars="displacement_magnitude_mm" Vectors="displacement_mm">"#
    )?;
    integers(&mut out, "node_id", "Int64", 0..n)?;
    floats(
        &mut out,
        "displacement_mm",
        solution.displacement.iter().copied(),
    )?;
    floats(
        &mut out,
        "displacement_magnitude_mm",
        solution.displacement.iter().map(|&u| [magnitude(u)]),
    )?;
    floats(&mut out, "reaction_n", solution.reactions.iter().copied())?;
    writeln!(
        out,
        r#"</PointData>
<CellData Scalars="von_mises_mpa" Tensors="stress_mpa">"#
    )?;
    integers(&mut out, "element_id", "Int64", 0..m)?;
    floats(
        &mut out,
        "von_mises_mpa",
        solution.stress.iter().map(|&s| [von_mises(s)]),
    )?;
    // VTK tensors are full row-major 3x3 matrices. The core stores xx yy zz xy yz zx.
    floats(
        &mut out,
        "stress_mpa",
        solution
            .stress
            .iter()
            .map(|&[xx, yy, zz, xy, yz, zx]| [xx, xy, zx, xy, yy, yz, zx, yz, zz]),
    )?;
    writeln!(out, "</CellData>\n<Points>")?;
    floats(&mut out, "position_mm", mesh.nodes.iter().copied())?;
    writeln!(out, "</Points>\n<Cells>")?;
    begin_array(&mut out, "connectivity", "Int64", 1)?;
    for [a, b, c, d] in &mesh.tets {
        writeln!(out, "{a} {b} {c} {d}")?;
    }
    writeln!(out, "</DataArray>")?;
    integers(&mut out, "offsets", "Int64", (1..=m).map(|i| 4 * i))?;
    // VTK_TETRA = 10
    integers(&mut out, "types", "UInt8", (0..m).map(|_| 10))?;
    writeln!(out, "</Cells>\n</Piece>\n</UnstructuredGrid>\n</VTKFile>")?;
    out.flush()?;
    Ok(())
}
