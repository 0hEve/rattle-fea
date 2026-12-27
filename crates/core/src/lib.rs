//! Shared static solid mechanics API. All lengths are mm, forces N, stresses MPa.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Compensated summation keeps small contributions on strongly graded meshes.
#[derive(Clone, Copy, Default)]
pub(crate) struct Sum {
    pub(crate) value: f64,
    correction: f64,
}

impl Sum {
    pub(crate) fn add(&mut self, x: f64) {
        let y = x - self.correction;
        let next = self.value + y;
        self.correction = (next - self.value) - y;
        self.value = next;
    }
}

pub const MAX_NODES: usize = 1_000_000;
pub const MAX_FACE_SIZES: usize = 32;
pub type Progress<'a> = dyn Fn(usize, f64) + Send + Sync + 'a;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    pub young_mpa: f64,
    pub poisson: f64,
    pub density_kg_m3: f64,
    pub yield_mpa: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Geometry {
    Block { size_mm: V3 },
    Step { path: PathBuf },
    Stl { path: PathBuf, scale_to_mm: f64 },
}

/// Target spacing on a CAD face, recovering to the global spacing at distance_mm.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FaceSize {
    pub face: String,
    pub size_mm: f64,
    pub distance_mm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct MeshSettings {
    pub size_mm: f64,
    pub min_size_mm: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "cad::sizing::deserialize"
    )]
    pub face_sizes: Vec<FaceSize>,
    pub divisions: Option<[usize; 3]>,
    pub curvature_samples: usize,
    pub feature_angle_deg: f64,
    /// Preserve the outlines of connected, exactly planar regions of an STL.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub split_stl_planes: bool,
    pub optimize: bool,
    pub max_nodes: usize,
}
impl Default for MeshSettings {
    fn default() -> Self {
        Self {
            size_mm: 4.0,
            min_size_mm: None,
            face_sizes: Vec::new(),
            divisions: None,
            curvature_samples: 20,
            feature_angle_deg: 40.0,
            split_stl_planes: false,
            optimize: true,
            max_nodes: MAX_NODES,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Constraint {
    pub face: String,
    pub lock: [bool; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Load {
    Force { face: String, total_n: V3 },
    Pressure { face: String, mpa: f64 },
    Gravity { acceleration_m_s2: V3 },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct SolveOptions {
    pub relative_tolerance: f64,
    pub max_iterations: usize,
}
impl Default for SolveOptions {
    fn default() -> Self {
        Self {
            relative_tolerance: 1e-8,
            max_iterations: 5000,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub geometry: Geometry,
    #[serde(default)]
    pub mesh: MeshSettings,
    pub material: Material,
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    #[serde(default)]
    pub loads: Vec<Load>,
    /// Geometry of assigned CAD faces when last confirmed. Older studies have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_checks: Vec<FaceCheck>,
    #[serde(default)]
    pub solver: SolveOptions,
}
impl Default for Study {
    fn default() -> Self {
        Self {
            geometry: Geometry::Block {
                size_mm: [120., 24., 16.],
            },
            mesh: MeshSettings::default(),
            material: materials()[0].clone(),
            constraints: vec![Constraint {
                face: "x-".into(),
                lock: [true; 3],
            }],
            loads: vec![Load::Force {
                face: "x+".into(),
                total_n: [0., 0., -500.],
            }],
            face_checks: Vec::new(),
            solver: SolveOptions::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Face {
    pub id: String,
    pub area_mm2: f64,
    pub center_mm: V3,
    /// Area-weighted average of unit outward normals. Can be zero for closed surfaces.
    pub normal: V3,
    pub min_mm: V3,
    pub max_mm: V3,
    pub triangles: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Facet {
    /// Outward winding.
    pub nodes: [u32; 3],
    /// Index into Mesh::faces.
    pub face: u32,
    /// Index of the unique incident tetrahedron.
    pub owner: u32,
}
#[derive(Debug, Default)]
pub struct Mesh {
    pub nodes: Vec<V3>,
    pub tets: Vec<[u32; 4]>,
    pub facets: Vec<Facet>,
    pub faces: Vec<Face>,
    /// Cartesian cell counts, x-fast nodes, six Freudenthal tets per cell. None for CAD.
    pub grid: Option<[usize; 3]>,
    pub warnings: Vec<String>,
}
impl Mesh {
    pub fn face_index(&self, id: &str) -> anyhow::Result<usize> {
        self.faces.iter().position(|f| f.id == id).ok_or_else(|| {
            anyhow::anyhow!("unknown face {id:?}. Inspect faces on the current mesh.")
        })
    }
    pub fn vertices(&self, tet: [u32; 4]) -> [V3; 4] {
        tet.map(|n| self.nodes[n as usize])
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct MeshStats {
    pub nodes: usize,
    pub elements: usize,
    pub triangles: usize,
    pub min_mm: V3,
    pub max_mm: V3,
    pub volume_mm3: f64,
    pub min_edge_mm: f64,
    pub max_edge_mm: f64,
    pub min_quality: f64,
    pub mean_quality: f64,
    pub warnings: Vec<String>,
}
#[derive(Debug)]
pub struct Boundary {
    pub fixed: Vec<[bool; 3]>,
    pub forces: Vec<V3>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub backend: String,
    pub iterations: usize,
    pub relative_residual: f64,
    pub solve_seconds: f64,
    pub max_displacement_mm: f64,
    pub max_displacement_node: usize,
    pub max_von_mises_mpa: f64,
    pub max_von_mises_element: usize,
    /// Vertices of the peak element with at least one restrained axis (0–4).
    pub max_von_mises_restrained_vertices: usize,
    /// Peak raw von Mises stress divided by the optional reference yield strength.
    pub yield_ratio: Option<f64>,
    pub applied_n: V3,
    pub reaction_n: V3,
    pub imbalance_n: V3,
    /// Undeformed position of node 0. All moments use (position - origin) × force.
    pub moment_origin_mm: V3,
    pub applied_moment_n_mm: V3,
    pub reaction_moment_n_mm: V3,
    pub imbalance_moment_n_mm: V3,
    pub strain_energy_n_mm: f64,
    pub warnings: Vec<String>,
}
#[derive(Debug)]
pub struct Solution {
    pub displacement: Vec<V3>,
    pub reactions: Vec<V3>,
    /// Raw constant stress at each tetrahedron, in MPa.
    pub stress: Vec<Tensor>,
    pub summary: Summary,
}

pub mod boundary;
pub mod cad;
pub mod export;
mod face_checks;
pub mod grid;
#[path = "kernel.rt"]
pub mod kernel;
mod means;
pub mod mesh;
#[path = "pcg.rt"]
pub mod pcg;
pub mod section;
#[path = "serial.rt"]
pub mod serial;
// Share the small kernels with the standalone crate. Its coarse basis
// uses tetrahedral interpolation, so the trilinear weights are unused here.
#[path = "sparse/blocks.rt"]
mod serial_blocks;
#[path = "serial_edges.rt"]
mod serial_edges;
#[allow(dead_code)]
#[path = "sparse/transfer.rt"]
mod serial_transfer;
pub mod solve;
pub mod sparse;
pub use boundary::{materials, prepare};
pub use export::{write_elements_csv, write_nodes_csv, write_vtu, write_vtu_binary};
pub use face_checks::FaceCheck;
pub use kernel::{elastic_strain, principal_stresses, von_mises, Tensor, V3};
pub use means::{field_means, FieldMeans};
pub use mesh::{build_mesh, mesh_stats};
pub use solve::solve;

pub trait System: Sync {
    /// Apply K. With constrained=true, inputs vanish on locked DOFs and outputs must vanish there.
    /// With constrained=false, compute full forces (including support reactions) for admissible x.
    fn apply(&self, x: &[V3], y: &mut [V3], constrained: bool);
    /// SPD approximation of K^-1. Zero the locked components of the output.
    fn precondition(&self, r: &[V3], z: &mut [V3]);
    /// Optional correction of a stalled iterate on the free equations.
    fn refine(&self, _x: &mut [V3], _r: &mut [V3], _cancel: &Cancel) -> pcg::Refinement {
        pcg::Refinement::Unsupported
    }
    fn name(&self) -> &'static str;
}
pub type Cancel = AtomicBool;
