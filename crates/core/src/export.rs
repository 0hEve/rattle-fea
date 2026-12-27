//! Stream one solution in mesh order. Stresses belong to cells, never averaged nodes.
//! Writers can fail partway through. Callers publishing files should stage them first.
use crate::{von_mises, Mesh, Solution, V3};
use anyhow::{ensure, Context, Result};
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

// Measure and Header only inspect iterator lengths. Values are computed once,
// when the corresponding ASCII array or binary block is streamed.
enum Pass {
    Ascii,
    Measure { total: u64 },
    Header { offset: u64 },
    Payload,
}

struct Arrays<'a, W> {
    out: &'a mut W,
    pass: Pass,
}

type Entry<'a, W> = &'a dyn Fn(&mut Arrays<'_, W>) -> Result<()>;

impl<W: Write> Arrays<'_, W> {
    fn write_xml(&mut self, entries: &[Entry<'_, W>]) -> Result<()> {
        // ASCII writes inline. Binary first measures the complete payload so
        // the XML can declare offsets in descending order without seeking.
        for entry in entries {
            entry(self)?;
        }
        if let Pass::Measure { total } = self.pass {
            self.pass = Pass::Header { offset: total };
            for entry in entries {
                entry(self)?;
            }
        }
        Ok(())
    }

    fn tag(&mut self, xml: &str) -> Result<()> {
        if matches!(self.pass, Pass::Ascii | Pass::Header { .. }) {
            writeln!(self.out, "{xml}")?;
        }
        Ok(())
    }

    // Connectivity has four indices per written row but is a scalar VTK array.
    fn array<T: std::fmt::Debug, const N: usize, const WIDTH: usize>(
        &mut self,
        name: &str,
        kind: &str,
        components: usize,
        rows: impl ExactSizeIterator<Item = Result<[T; N]>>,
        little_endian: impl Fn(T) -> [u8; WIDTH] + Copy,
    ) -> Result<()> {
        let bytes = (rows.len() as u64)
            .checked_mul((N * WIDTH) as u64)
            .context("VTU array too large")?;
        match &mut self.pass {
            Pass::Ascii => {
                writeln!(
                    self.out,
                    r#"<DataArray type="{kind}" Name="{name}" NumberOfComponents="{components}" format="ascii">"#
                )?;
                for row in rows {
                    let values = row?;
                    write!(self.out, "{:?}", values[0])?;
                    for value in &values[1..] {
                        write!(self.out, " {value:?}")?;
                    }
                    writeln!(self.out)?;
                }
                writeln!(self.out, "</DataArray>")?;
            }
            Pass::Measure { total } => {
                *total = total
                    .checked_add(8)
                    .and_then(|v| v.checked_add(bytes))
                    .context("VTU offset overflow")?;
            }
            Pass::Header { offset } => {
                // Count backwards from the end of the appended data to this
                // block's UInt64 length prefix. Offset zero follows the '_'.
                *offset = offset
                    .checked_sub(8)
                    .and_then(|v| v.checked_sub(bytes))
                    .context("VTU offset underflow")?;
                writeln!(
                    self.out,
                    r#"<DataArray type="{kind}" Name="{name}" NumberOfComponents="{components}" format="appended" offset="{offset}"/>"#
                )?;
            }
            Pass::Payload => {
                self.out.write_all(&bytes.to_le_bytes())?;
                for row in rows {
                    self.out.write_all(row?.map(little_endian).as_flattened())?;
                }
            }
        }
        Ok(())
    }

    fn integers(&mut self, name: &str, values: impl ExactSizeIterator<Item = usize>) -> Result<()> {
        self.array(
            name,
            "Int64",
            1,
            values.map(|i| Ok([i as i64])),
            i64::to_le_bytes,
        )
    }

    fn floats<const N: usize>(
        &mut self,
        name: &str,
        rows: impl ExactSizeIterator<Item = [f64; N]>,
    ) -> Result<()> {
        self.array(
            name,
            "Float64",
            N,
            rows.enumerate().map(|(i, row)| finite(row, name, i)),
            f64::to_le_bytes,
        )
    }
}

/// Write a VTK XML unstructured grid, with active displacement vectors and cell stress tensors.
/// Stream ASCII arrays directly from existing slices, using constant extra space.
pub fn write_vtu(out: impl Write, mesh: &Mesh, solution: &Solution) -> Result<()> {
    write_grid(out, mesh, solution, false)
}

/// Write the same grid with uncompressed, little-endian appended data.
/// Uses a fixed-size buffer and requires no seeking, including for large arrays.
pub fn write_vtu_binary(out: impl Write, mesh: &Mesh, solution: &Solution) -> Result<()> {
    write_grid(out, mesh, solution, true)
}

fn write_grid(out: impl Write, mesh: &Mesh, solution: &Solution, binary: bool) -> Result<()> {
    validate(mesh, solution)?;
    let n = mesh.nodes.len();
    let m = mesh.tets.len();
    let mut out = BufWriter::with_capacity(BUFFER_BYTES, out);
    let (version, pass) = if binary {
        (
            r#"version="1.0" header_type="UInt64""#,
            Pass::Measure { total: 0 },
        )
    } else {
        (r#"version="0.1""#, Pass::Ascii)
    };
    writeln!(
        out,
        r#"<?xml version="1.0"?>
<VTKFile type="UnstructuredGrid" {version} byte_order="LittleEndian">
<UnstructuredGrid>
<Piece NumberOfPoints="{n}" NumberOfCells="{m}">"#
    )?;

    // Keep each array in its own entry so reversing this list reverses the
    // blocks without changing the order of the tuples inside each block.
    let entries: &[Entry<'_, _>] = &[
        &|a| a.tag(r#"<PointData Scalars="displacement_magnitude_mm" Vectors="displacement_mm">"#),
        &|a| a.integers("node_id", 0..n),
        &|a| a.floats("displacement_mm", solution.displacement.iter().copied()),
        &|a| {
            a.floats(
                "displacement_magnitude_mm",
                solution.displacement.iter().map(|&u| [magnitude(u)]),
            )
        },
        &|a| a.floats("reaction_n", solution.reactions.iter().copied()),
        &|a| {
            a.tag(
                r#"</PointData>
<CellData Scalars="von_mises_mpa" Tensors="stress_mpa">"#,
            )
        },
        &|a| a.integers("element_id", 0..m),
        &|a| {
            a.floats(
                "von_mises_mpa",
                solution.stress.iter().map(|&s| [von_mises(s)]),
            )
        },
        // VTK tensors are full row-major 3x3 matrices. The core stores xx yy zz xy yz zx.
        &|a| {
            a.floats(
                "stress_mpa",
                solution
                    .stress
                    .iter()
                    .map(|&[xx, yy, zz, xy, yz, zx]| [xx, xy, zx, xy, yy, yz, zx, yz, zz]),
            )
        },
        &|a| a.tag("</CellData>\n<Points>"),
        &|a| a.floats("position_mm", mesh.nodes.iter().copied()),
        &|a| a.tag("</Points>\n<Cells>"),
        &|a| {
            a.array(
                "connectivity",
                "Int64",
                1,
                mesh.tets.iter().map(|tet| Ok(tet.map(i64::from))),
                i64::to_le_bytes,
            )
        },
        &|a| a.integers("offsets", (0..m).map(|i| 4 * (i + 1))),
        // VTK_TETRA = 10
        &|a| {
            a.array(
                "types",
                "UInt8",
                1,
                (0..m).map(|_| Ok([10])),
                u8::to_le_bytes,
            )
        },
        &|a| a.tag("</Cells>"),
    ];
    let mut arrays = Arrays {
        out: &mut out,
        pass,
    };
    arrays.write_xml(entries)?;
    writeln!(arrays.out, "</Piece>\n</UnstructuredGrid>")?;
    if binary {
        write!(arrays.out, "<AppendedData encoding=\"raw\">\n_")?;
        // meshio 5.3.5 rewrites offsets in place while converting raw blocks
        // to base64. Reverse block order keeps each unread declaration before
        // any already rewritten declaration with the same offset.
        arrays.pass = Pass::Payload;
        for entry in entries.iter().rev() {
            entry(&mut arrays)?;
        }
        writeln!(out, "\n</AppendedData>")?;
    }
    writeln!(out, "</VTKFile>")?;
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_header_counts_past_four_gib_without_evaluating_rows() {
        let mut xml = Vec::new();
        let mut arrays = Arrays {
            out: &mut xml,
            pass: Pass::Measure { total: 0 },
        };
        let entries: &[Entry<'_, _>] = &[&|a| a.integers("first", 0..1), &|a| {
            let rows = (0..60_000_000).map(|_| panic!("header must only use the row count"));
            a.floats::<9>("stress_mpa", rows)
        }];
        arrays.write_xml(entries).unwrap();
        assert!(matches!(arrays.pass, Pass::Header { offset: 0 }));
        // 60 million tensors × 9 doubles × 8 bytes plus the block length.
        assert!(String::from_utf8(xml)
            .unwrap()
            .contains(r#"offset="4320000008""#));
    }

    #[test]
    fn appended_size_includes_the_length_prefix_when_checking_overflow() {
        let mut xml = Vec::new();
        let mut arrays = Arrays {
            out: &mut xml,
            pass: Pass::Measure {
                total: u64::MAX - 8,
            },
        };
        let error = arrays.integers("last", 0..1).unwrap_err();
        assert_eq!(error.to_string(), "VTU offset overflow");
        assert!(xml.is_empty());
    }
}
