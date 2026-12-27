//! Read-only, orthographic surfaces and plane cuts. The job owns both the coordinates
//! and the field. A later edit to the study cannot change either one.
mod legend;
mod raster;
mod section;

pub use section::render_section;

use glam::{DMat3, DVec3};
use rattle_core::{von_mises, Facet, Solution};
use serde_json::{json, Value};

use crate::{
    jobs::Job,
    protocol::{Call, Output},
    results::magnitude,
    studies::Snapshot,
    Failure, Result,
};

pub enum Source<'a> {
    Study(&'a Snapshot),
    Job(&'a Job),
}

type Color = [u8; 3];
const WIDTH: usize = 800;
const BACKGROUND: Color = [247, 249, 252];
const HIGHLIGHT: Color = [255, 155, 44];

/// Like the desktop, keep the full range (including buried elements) and
/// avoid amplifying numerical noise into stripes on an almost uniform bar.
struct Contour<'a> {
    solution: &'a Solution,
    displacement: bool,
    range: [f64; 2],
    legend: [f64; 2],
}

impl<'a> Contour<'a> {
    fn new(solution: &'a Solution, displacement: bool, call: &Call) -> Result<Self> {
        let mut low = f64::INFINITY;
        let mut high = 0_f64;
        let mut include = |i: usize, value: f64| {
            if i.is_multiple_of(4096) {
                call.check()?;
            }
            if !value.is_finite() {
                return Err(invalid_view());
            }
            low = low.min(value);
            high = high.max(value);
            Ok(())
        };
        if displacement {
            for (i, &u) in solution.displacement.iter().enumerate() {
                include(i, magnitude(u))?;
            }
        } else {
            for (i, &s) in solution.stress.iter().enumerate() {
                include(i, von_mises(s))?;
            }
        }
        let range = [low, high];
        if high != low && high - low < 0.005 * high {
            low = 0.;
        }
        Ok(Self {
            solution,
            displacement,
            range,
            legend: [low, high],
        })
    }

    fn values(&self, facet: &Facet) -> [f64; 3] {
        let [lo, hi] = self.legend;
        let normalize = |v: f64| {
            if lo == hi {
                if hi == 0. {
                    0.
                } else {
                    0.5
                }
            } else {
                (v - lo) / (hi - lo)
            }
        };
        if self.displacement {
            facet
                .nodes
                .map(|n| normalize(magnitude(self.solution.displacement[n as usize])))
        } else {
            // Tet4 stress is constant. Do not mix values from neighboring tets.
            [normalize(von_mises(self.solution.stress[facet.owner as usize])); 3]
        }
    }
}

fn invalid_view() -> Failure {
    Failure::new(
        "invalid_view",
        "The projection is too thin, degenerate or outside the numeric range",
        "Check the geometry and units. Try another plane for a cut or a different direction or deformation_scale for a surface.",
    )
}

fn view_limit() -> Failure {
    Failure::new(
        "view_limit",
        "View exceeds the rendering work limit",
        "Try another plane or a coarser mesh. For a surface, try a principal direction or less deformation.",
    )
}

// Desktop conventions: Z up and X right in both plan views. The screen's Y
// coordinate increases downwards. Larger camera-space Z is closer.
fn camera(direction: &str) -> DMat3 {
    let eye = match direction {
        "x+" => DVec3::X,
        "x-" => -DVec3::X,
        "y+" => DVec3::Y,
        "y-" => -DVec3::Y,
        "z+" => DVec3::Z,
        "z-" => -DVec3::Z,
        _ => DVec3::new(1., -1., 1.).normalize(),
    };
    let right = if eye.z.abs() == 1. {
        DVec3::X
    } else {
        DVec3::Z.cross(eye).normalize()
    };
    DMat3::from_cols(right, right.cross(eye), eye).transpose()
}

pub fn render(source: Source, args: &Value, call: &Call) -> Result<Output> {
    let direction = args["direction"].as_str().unwrap_or("iso");
    let scale = args["deformation_scale"].as_f64().unwrap_or(0.);
    let field = args["field"].as_str().unwrap_or("geometry");
    let mut data = json!({"field":field});
    let (snapshot, solution) = match source {
        Source::Study(study) => {
            study.identify(&mut data);
            (study, None)
        }
        Source::Job(job) => {
            job.identify(&mut data);
            (job.snapshot.as_ref(), Some(job.solution()?))
        }
    };
    let mesh = &snapshot.model.mesh;
    if mesh.facets.len() > 2 * rattle_core::MAX_NODES {
        return Err(view_limit());
    }
    let face = args["face"]
        .as_str()
        .map(|name| {
            mesh.face_index(name)
                .map(|id| id as u32)
                .map_err(|e| Failure::invalid(e.to_string()))
        })
        .transpose()?;
    let contour = solution
        .as_deref()
        .map(|s| Contour::new(s, field == "displacement_mm", call))
        .transpose()?;
    let rotation = camera(direction);
    // Translate before rotation so a small part far from the origin retains detail.
    let origin = DVec3::from_array(mesh.nodes[0]);
    let project = |node: u32| {
        let n = node as usize;
        let mut p = DVec3::from_array(mesh.nodes[n]) - origin;
        if let Some(s) = &solution {
            p += DVec3::from_array(s.displacement[n]) * scale;
        }
        rotation * p
    };
    let mut frame = raster::Frame::fit(&mesh.facets, project, call)?;
    for (i, facet) in mesh.facets.iter().enumerate() {
        if i.is_multiple_of(1024) {
            call.check()?;
        }
        let values = contour.as_ref().map(|c| c.values(facet));
        frame.draw(
            facet.nodes.map(project),
            facet.face,
            face == Some(facet.face),
            values,
        )?;
    }
    data["facets"] = json!(mesh.facets.len());
    let selected = face.map(|id| (id, mesh.faces[id as usize].id.as_str()));
    finish(
        frame,
        data,
        direction,
        scale,
        selected,
        contour.as_ref(),
        call,
    )
}

fn finish(
    frame: raster::Frame,
    mut data: Value,
    direction: &str,
    scale: f64,
    selected: Option<(u32, &str)>,
    contour: Option<&Contour>,
    call: &Call,
) -> Result<Output> {
    let mm_per_pixel = frame.mm_per_pixel();
    let (mut pixels, visible) = frame.resolve(selected.map(|(id, _)| id), call)?;
    let height = pixels.len() / WIDTH;
    if let Some((_, name)) = selected {
        data["face"] = json!(name);
        data["face_visible"] = json!(visible);
    }
    if let Some(c) = contour {
        data["unit"] = json!(if c.displacement { "mm" } else { "MPa" });
        data["range"] = json!(c.range);
        data["legend_range"] = json!(c.legend);
    }
    data["direction"] = json!(direction);
    data["deformation_scale"] = json!(scale);
    data["mm_per_pixel"] = json!(mm_per_pixel);
    data["width_px"] = json!(WIDTH);
    data["height_px"] = json!(height);
    legend::annotate(
        &mut pixels,
        direction,
        mm_per_pixel,
        selected.map(|(_, name)| (name, visible)),
        contour,
        scale,
        data["section"]["at_mm"].as_f64(),
    );
    call.check()?;
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, WIDTH as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_deflate_compression(png::DeflateCompression::Level(3));
    encoder
        .write_header()
        .and_then(|mut writer| {
            writer.write_image_data(pixels.as_flattened())?;
            writer.finish()
        })
        .map_err(|e| Failure::new("view_error", e.to_string(), "Could not encode the PNG."))?;
    call.check()?;
    Ok(Output::Image { data, png })
}
