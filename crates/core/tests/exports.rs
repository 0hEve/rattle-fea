use rattle_core::{
    write_elements_csv, write_nodes_csv, write_vtu, write_vtu_binary, Mesh, Solution, Summary,
};
use std::io::{self, Write};

// Two tetrahedra on opposite sides of the XY plane. The different shear values
// make transposing yz and zx (or using engineering shear) visible.
fn fixture() -> (Mesh, Solution) {
    let mesh = Mesh {
        nodes: vec![
            [0., 0., 0.],
            [8., 0., 0.],
            [0., 4., 0.],
            [0., 0., 12.],
            [0., 0., -8.],
        ],
        tets: vec![[0, 1, 2, 3], [0, 2, 1, 4]],
        ..Mesh::default()
    };
    let mut displacement = vec![[0.; 3]; 5];
    displacement[1] = [3., -4., 0.];
    displacement[4][2] = 1.2345678901234567e-120;
    let mut reactions = vec![[0.; 3]; 5];
    reactions[0] = [-10., 2., -3.];
    let solution = Solution {
        displacement,
        reactions,
        stress: vec![[4., -3., 1., 2., -5., 7.], [10., 0., 0., 0., 0., 0.]],
        summary: Summary {
            backend: "fixture".into(),
            iterations: 1,
            relative_residual: 0.,
            solve_seconds: 0.,
            max_displacement_mm: 5.,
            max_displacement_node: 1,
            max_von_mises_mpa: 271f64.sqrt(),
            max_von_mises_element: 0,
            max_von_mises_restrained_vertices: 1,
            yield_ratio: None,
            applied_n: [10., -2., 3.],
            reaction_n: [-10., 2., -3.],
            imbalance_n: [0.; 3],
            moment_origin_mm: mesh.nodes[0],
            applied_moment_n_mm: [0.; 3],
            reaction_moment_n_mm: [0.; 3],
            imbalance_moment_n_mm: [0.; 3],
            strain_energy_n_mm: 0.,
            warnings: vec![],
        },
    };
    (mesh, solution)
}

fn array(section: &str, name: &str, components: usize) -> Vec<f64> {
    let (_, after_name) = section.split_once(&format!("Name=\"{name}\"")).unwrap();
    let (attributes, content) = after_name.split_once('>').unwrap();
    assert!(attributes.contains(&format!("NumberOfComponents=\"{components}\"")));
    assert!(attributes.contains("format=\"ascii\""));
    content
        .split_once("</DataArray>")
        .unwrap()
        .0
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect()
}

#[test]
fn vtu_preserves_point_and_cell_data_and_tetrahedral_topology() {
    let (mesh, solution) = fixture();
    let mut bytes = vec![];
    write_vtu(&mut bytes, &mesh, &solution).unwrap();
    let xml = String::from_utf8(bytes).unwrap();
    assert!(xml.contains(r#"<Piece NumberOfPoints="5" NumberOfCells="2">"#));
    assert!(xml.contains(r#"Vectors="displacement_mm""#));
    assert!(xml.contains(r#"Scalars="von_mises_mpa" Tensors="stress_mpa""#));
    assert!(xml.ends_with("</Piece>\n</UnstructuredGrid>\n</VTKFile>\n"));
    let (points, rest) = xml.split_once("</PointData>").unwrap();
    let (cells, rest) = rest.split_once("</CellData>").unwrap();
    let (positions, topology) = rest.split_once("</Points>").unwrap();
    assert_eq!(array(points, "node_id", 1), [0., 1., 2., 3., 4.]);
    assert_eq!(
        array(points, "displacement_mm", 3),
        solution.displacement.as_flattened()
    );
    assert_eq!(
        array(points, "displacement_magnitude_mm", 1),
        [0., 5., 0., 0., solution.displacement[4][2]]
    );
    assert_eq!(
        array(points, "reaction_n", 3),
        solution.reactions.as_flattened()
    );
    assert_eq!(array(cells, "element_id", 1), [0., 1.]);
    assert_eq!(
        array(cells, "stress_mpa", 9),
        [4., 2., 7., 2., -3., -5., 7., -5., 1., 10., 0., 0., 0., 0., 0., 0., 0., 0.]
    );
    let vm = array(cells, "von_mises_mpa", 1);
    assert_eq!(vm.len(), 2);
    assert!((vm[0] - 271f64.sqrt()).abs() < 1e-13);
    assert_eq!(vm[1], 10.);
    assert_eq!(
        array(positions, "position_mm", 3),
        mesh.nodes.as_flattened()
    );
    assert_eq!(
        array(topology, "connectivity", 1),
        [0., 1., 2., 3., 0., 2., 1., 4.]
    );
    assert_eq!(array(topology, "offsets", 1), [4., 8.]);
    assert_eq!(array(topology, "types", 1), [10., 10.]);
}

#[test]
fn binary_vtu_has_exact_offsets_lengths_types_and_values_for_every_array() {
    let (mesh, mut solution) = fixture();
    solution.reactions[1][2] = -0.0;
    let mut ascii = Vec::new();
    write_vtu(&mut ascii, &mesh, &solution).unwrap();
    let ascii = String::from_utf8(ascii).unwrap();
    let mut binary = Vec::new();
    write_vtu_binary(&mut binary, &mesh, &solution).unwrap();
    let marker = b"<AppendedData encoding=\"raw\">\n_";
    let start = binary
        .windows(marker.len())
        .position(|w| w == marker)
        .unwrap();
    let header = std::str::from_utf8(&binary[..start]).unwrap();
    assert!(header.contains(r#"header_type="UInt64" byte_order="LittleEndian""#));
    assert!(header.contains(r#"<Piece NumberOfPoints="5" NumberOfCells="2">"#));
    assert!(header.contains(r#"Scalars="displacement_magnitude_mm" Vectors="displacement_mm""#));
    assert!(header.contains(r#"Scalars="von_mises_mpa" Tensors="stress_mpa""#));
    // Blocks are contiguous in reverse declaration order, so an offset
    // rewritten by a reader cannot shadow an unread array earlier in the XML.
    let mut declarations = header
        .lines()
        .filter(|line| line.starts_with("<DataArray "))
        .rev();
    let data = &binary[start + marker.len()..];
    let mut offset = 0;
    for (name, kind, components) in [
        ("node_id", "Int64", 1),
        ("displacement_mm", "Float64", 3),
        ("displacement_magnitude_mm", "Float64", 1),
        ("reaction_n", "Float64", 3),
        ("element_id", "Int64", 1),
        ("von_mises_mpa", "Float64", 1),
        ("stress_mpa", "Float64", 9),
        ("position_mm", "Float64", 3),
        ("connectivity", "Int64", 1),
        ("offsets", "Int64", 1),
        ("types", "UInt8", 1),
    ]
    .into_iter()
    .rev()
    {
        assert_eq!(
            declarations.next().unwrap(),
            format!(
                r#"<DataArray type="{kind}" Name="{name}" NumberOfComponents="{components}" format="appended" offset="{offset}"/>"#
            ),
            "{name}"
        );
        let values = array(&ascii, name, components);
        let bytes = values.len() * if kind == "UInt8" { 1 } else { 8 };
        assert_eq!(
            &data[offset..offset + 8],
            &(bytes as u64).to_le_bytes(),
            "{name}"
        );
        offset += 8;
        for value in values {
            let expected = match kind {
                "UInt8" => vec![value as u8],
                "Int64" => (value as i64).to_le_bytes().to_vec(),
                _ => value.to_le_bytes().to_vec(),
            };
            assert_eq!(&data[offset..offset + expected.len()], expected, "{name}");
            offset += expected.len();
        }
    }
    assert_eq!(declarations.next(), None);
    assert_eq!(&data[offset..], b"\n</AppendedData>\n</VTKFile>\n");
}

fn csv(bytes: &[u8], header: &str) -> Vec<Vec<f64>> {
    let mut lines = std::str::from_utf8(bytes).unwrap().lines();
    assert_eq!(lines.next(), Some(header));
    lines
        .map(|line| {
            let row: Vec<f64> = line.split(',').map(|v| v.parse().unwrap()).collect();
            assert_eq!(row.len(), header.split(',').count());
            assert!(row.iter().all(|v| v.is_finite()));
            row
        })
        .collect()
}

#[test]
fn csv_is_numeric_with_full_precision_locations_connectivity_and_raw_results() {
    let (mesh, solution) = fixture();
    let mut bytes = vec![];
    write_nodes_csv(&mut bytes, &mesh, &solution).unwrap();
    let nodes = csv(&bytes, "node_id,x_mm,y_mm,z_mm,ux_mm,uy_mm,uz_mm,displacement_magnitude_mm,reaction_x_n,reaction_y_n,reaction_z_n");
    assert_eq!(nodes.len(), 5);
    for (i, row) in nodes.iter().enumerate() {
        assert_eq!(row[0], i as f64);
        assert_eq!(row[1..4], mesh.nodes[i]);
        assert_eq!(row[4..7], solution.displacement[i]);
        assert_eq!(row[8..11], solution.reactions[i]);
    }
    assert_eq!(nodes[1][7], 5.);
    bytes.clear();
    write_elements_csv(&mut bytes, &mesh, &solution).unwrap();
    let elements = csv(&bytes, "element_id,node_0,node_1,node_2,node_3,centroid_x_mm,centroid_y_mm,centroid_z_mm,sxx_mpa,syy_mpa,szz_mpa,sxy_mpa,syz_mpa,szx_mpa,von_mises_mpa");
    assert_eq!(elements.len(), 2);
    assert_eq!(elements[0][..8], [0., 0., 1., 2., 3., 2., 1., 3.]);
    assert_eq!(elements[1][..8], [1., 0., 2., 1., 4., 2., 1., -2.]);
    assert_eq!(elements[0][8..14], solution.stress[0]);
    assert_eq!(elements[1][8..14], solution.stress[1]);
    assert!((elements[0][14] - 271f64.sqrt()).abs() < 1e-13);
    assert_eq!(elements[1][14], 10.);
}

fn rejected(mesh: &Mesh, solution: &Solution, expected: &str) {
    for result in [
        write_vtu(io::sink(), mesh, solution),
        write_vtu_binary(io::sink(), mesh, solution),
        write_nodes_csv(io::sink(), mesh, solution),
        write_elements_csv(io::sink(), mesh, solution),
    ] {
        assert!(result.unwrap_err().to_string().contains(expected));
    }
}

#[test]
fn mismatches_never_truncate_or_panic() {
    let (mut mesh, mut solution) = fixture();
    solution.displacement.pop();
    rejected(&mesh, &solution, "displacement");
    solution.displacement.push([0.; 3]);
    solution.reactions.push([0.; 3]);
    rejected(&mesh, &solution, "reactions");
    solution.reactions.pop();
    solution.stress.pop();
    rejected(&mesh, &solution, "stress");
    solution.stress.push([0.; 6]);
    mesh.tets[1][0] = 5;
    rejected(&mesh, &solution, "element 1");
}

#[test]
fn nonfinite_data_returns_errors() {
    let (mesh, mut solution) = fixture();
    solution.reactions[1][1] = f64::NAN;
    assert!(write_vtu(io::sink(), &mesh, &solution).is_err());
    assert!(write_vtu_binary(io::sink(), &mesh, &solution).is_err());
    assert!(write_nodes_csv(io::sink(), &mesh, &solution).is_err());
    solution.reactions[1][1] = 0.;
    solution.stress[0][5] = f64::INFINITY;
    assert!(write_elements_csv(io::sink(), &mesh, &solution).is_err());
    assert!(write_vtu(io::sink(), &mesh, &solution).is_err());
    assert!(write_vtu_binary(io::sink(), &mesh, &solution).is_err());
}

#[derive(Default)]
struct Probe {
    writes: usize,
    max_chunk: usize,
    fail_flush: bool,
}
impl Write for Probe {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        self.max_chunk = self.max_chunk.max(data.len());
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.fail_flush {
            return Err(io::Error::other("flush failed"));
        }
        Ok(())
    }
}

#[test]
fn streams_in_chunks_and_propagates_final_flush_errors() {
    let (mut mesh, mut solution) = fixture();
    let mut probe = Probe {
        fail_flush: true,
        ..Probe::default()
    };
    assert!(write_vtu(&mut probe, &mesh, &solution).is_err());
    assert!(write_vtu_binary(&mut probe, &mesh, &solution).is_err());
    assert!(write_nodes_csv(&mut probe, &mesh, &solution).is_err());
    assert!(write_elements_csv(&mut probe, &mesh, &solution).is_err());
    mesh.tets.resize(10_000, mesh.tets[0]);
    solution.stress.resize(10_000, solution.stress[0]);
    let mut probe = Probe::default();
    write_vtu(&mut probe, &mesh, &solution).unwrap();
    assert!(probe.writes > 5);
    assert!(probe.max_chunk <= 64 * 1024);
    let mut probe = Probe::default();
    write_vtu_binary(&mut probe, &mesh, &solution).unwrap();
    assert!(probe.writes > 5);
    assert!(probe.max_chunk <= 64 * 1024);
    let mut limited = vec![0; 96 * 1024];
    assert!(write_vtu_binary(limited.as_mut_slice(), &mesh, &solution).is_err());
}
