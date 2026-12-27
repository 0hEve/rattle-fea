//! A plane through the undeformed volume, independent of the surface view and warp.
use super::{field::number, Scene};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Context, CursorIcon, FontId, Rect, Sense, TextureHandle,
    TextureOptions, Ui,
};
use rattle_core::{
    prepare,
    section::{cut, cut_solved, Axis, FreeBody, Section, Stress, Triangle},
    von_mises, Solution, V3,
};

const AXES: [&str; 3] = ["X", "Y", "Z"];
const EMPTY: u32 = u32::MAX;
const INK: Color32 = Color32::from_rgb(50, 71, 94);
const SCALE: [Color32; 5] = [
    Color32::from_rgb(44, 66, 165),
    Color32::from_rgb(14, 158, 207),
    Color32::from_rgb(89, 202, 128),
    Color32::from_rgb(248, 195, 59),
    Color32::from_rgb(203, 48, 47),
];

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) open: bool,
    state: Option<State>,
}

struct State {
    generation: u64,
    lo: V3,
    hi: V3,
    axis: Axis,
    at: f64,
    applied: Vec<V3>,
    cached: Option<anyhow::Result<Display>>,
}

struct Display {
    section: Section,
    samples: Samples,
    texture: TextureHandle,
}

impl Inspector {
    pub(super) fn show(&mut self, ctx: &Context, scene: &Scene<'_>) {
        if !self.open {
            self.state = None;
            return;
        }
        let state = self.state.get_or_insert_with(|| State::new(scene));
        if state.generation != scene.generation {
            let mut next = State::new(scene);
            if state.lo == next.lo && state.hi == next.hi {
                next.axis = state.axis;
                next.at = state.at;
            }
            *state = next;
        }
        egui::Window::new("Section inspector")
            .open(&mut self.open)
            .collapsible(false)
            .resizable(true)
            .default_size([560., 420.])
            .min_size([405., 295.])
            .default_pos(ctx.content_rect().center() - vec2(295., 240.))
            .show(ctx, |ui| state.show(ui, scene));
    }
}

// A nominally symmetric CAD part can have bounds differing by a few ulps.
// Prefer its exact symmetry plane on open. Never round a user-entered plane.
fn middle(lo: f64, hi: f64) -> f64 {
    let mid = lo.midpoint(hi);
    if mid.abs() < (hi - lo) * 8. * f64::EPSILON {
        0.
    } else {
        mid
    }
}

fn point_label(id: usize, xyz: V3) -> String {
    let [x, y, z] = xyz.map(number);
    format!("Element {id}\nX {x}   Y {y}   Z {z} mm")
}

impl State {
    fn new(scene: &Scene<'_>) -> Self {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for face in &scene.mesh.faces {
            for i in 0..3 {
                lo[i] = lo[i].min(face.min_mm[i]);
                hi[i] = hi[i].max(face.max_mm[i]);
            }
        }
        Self {
            generation: scene.generation,
            lo,
            hi,
            axis: Axis::Z,
            at: middle(lo[2], hi[2]),
            applied: Vec::new(),
            cached: None,
        }
    }

    fn show(&mut self, ui: &mut Ui, scene: &Scene<'_>) {
        let before = (self.axis, self.at);
        let slider = ui.horizontal(|ui| {
            ui.label("Plane");
            for axis in [Axis::X, Axis::Y, Axis::Z] {
                ui.selectable_value(&mut self.axis, axis, AXES[axis.index()]);
            }
            let k = self.axis.index();
            if before.0 != self.axis {
                self.at = middle(self.lo[k], self.hi[k]);
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 115.).max(60.);
            ui.add(
                egui::Slider::new(&mut self.at, self.lo[k]..=self.hi[k])
                    .suffix(" mm")
                    .trailing_fill(true)
                    .min_decimals(2)
                    .custom_parser(|text| {
                        text.trim()
                            .replace('−', "-")
                            .parse::<f64>()
                            .ok()
                            .filter(|x| x.is_finite())
                    }),
            )
            .on_hover_text("Drag to move the plane or click the value to enter a coordinate in mm.")
        });
        if before != (self.axis, self.at) {
            self.cached = None;
        }
        // Keep the slider responsive on a multi-million-element mesh. Never
        // show an old result under a different coordinate while it moves.
        if self.cached.is_none() && scene.mesh.tets.len() >= 1_000_000 && slider.inner.dragged() {
            ui.centered_and_justified(|ui| ui.label("Release to inspect this section."));
            return;
        }
        let axis = self.axis;
        let at = self.at;
        let result = self.cached.get_or_insert_with(|| {
            // The desktop solution doesn't retain applied loads. Assemble them
            // once per solved generation, only while the inspector is open.
            if scene.solution.is_some() && self.applied.is_empty() {
                self.applied = prepare(scene.mesh, scene.study)?.forces;
            }
            Display::new(ui.ctx(), scene, &self.applied, axis, at)
        });
        match result {
            Ok(display) => display.show(ui, scene.solution, axis, at),
            Err(error) => {
                ui.colored_label(ui.visuals().warn_fg_color, error.to_string());
                ui.weak("Move the plane into the solid.");
            }
        }
    }
}

// One owner per display sample, with a bounded footprint even on very thin,
// heavily subdivided meshes. Measurements always come from the full core cut.
struct Samples {
    size: [usize; 2],
    axes: [usize; 2],
    origin: [f64; 2],
    step: [f64; 2],
    owners: Vec<u32>,
}

impl Samples {
    fn new(lo: V3, hi: V3, axis: Axis) -> Self {
        // Match the workbench's Right, Front and Top orientations.
        let [u, v] = match axis {
            Axis::X => [1, 2],
            Axis::Y => [0, 2],
            Axis::Z => [0, 1],
        };
        let extent = [hi[u] - lo[u], hi[v] - lo[v]];
        let span = extent[0].max(extent[1]);
        let size = extent.map(|s| ((1024. * (s / span)).round() as usize).max(1));
        Self {
            size,
            axes: [u, v],
            origin: [lo[u], hi[v]],
            step: [extent[0] / size[0] as f64, -extent[1] / size[1] as f64],
            owners: vec![EMPTY; size[0] * size[1]],
        }
    }

    fn paint(&mut self, triangle: Triangle) {
        let [w, h] = self.size;
        let [u, v] = self.axes;
        let mut p = triangle.vertices_mm.map(|xyz| {
            [
                (xyz[u] - self.origin[0]) / self.step[0],
                (xyz[v] - self.origin[1]) / self.step[1],
            ]
        });
        p.sort_unstable_by(|a, b| a[1].total_cmp(&b[1]));
        let [a, b, c] = p;
        // Half-open spans at pixel centers. Walk each shared edge in the same
        // direction in both triangles to avoid cracks or conflicting picks.
        let start = |x: f64| (x - 0.5).ceil() as usize;
        for row in start(a[1])..start(c[1]).min(h) {
            let y = row as f64 + 0.5;
            let x = |l: [f64; 2], r: [f64; 2]| {
                start(l[0] + (y - l[1]) / (r[1] - l[1]) * (r[0] - l[0])).min(w)
            };
            let left = x(a, c);
            let right = if y < b[1] { x(a, b) } else { x(b, c) };
            let range = row * w + left.min(right)..row * w + left.max(right);
            self.owners[range].fill(triangle.element_id as u32);
        }
    }

    fn image(&self, solution: Option<&Solution>, peak: Option<f64>) -> egui::ColorImage {
        let mut image = egui::ColorImage::filled(self.size, Color32::TRANSPARENT);
        let [w, h] = self.size;
        let mut previous = EMPTY;
        let mut color = Color32::TRANSPARENT;
        for (i, &id) in self.owners.iter().enumerate() {
            if id == EMPTY {
                continue;
            }
            image.pixels[i] = if let (Some(s), Some(peak)) = (solution, peak) {
                if previous != id {
                    let vm = von_mises(s.stress[id as usize]);
                    let t = if peak == 0. { 0. } else { (vm / peak) as f32 };
                    let pos = t * (SCALE.len() - 1) as f32;
                    let j = (pos as usize).min(SCALE.len() - 2);
                    color = SCALE[j].lerp_to_gamma(SCALE[j + 1], pos - j as f32);
                    previous = id;
                }
                color
            } else if i % w == 0
                || i % w == w - 1
                || i < w
                || i >= w * (h - 1)
                || [i - 1, i + 1, i - w, i + w]
                    .iter()
                    .any(|&j| self.owners[j] != id)
            {
                INK // No artificial line along a quadrilateral's triangulation diagonal.
            } else {
                Color32::from_rgb(191, 216, 240)
            };
        }
        image
    }

    fn sample(&self, point: egui::Pos2, image: Rect, at: f64) -> Option<(usize, V3)> {
        if !image.contains(point) {
            return None;
        }
        let [w, h] = self.size;
        let uv = (point - image.min) / image.size();
        let x = ((uv.x * w as f32) as usize).min(w - 1);
        let y = ((uv.y * h as f32) as usize).min(h - 1);
        let id = self.owners[y * w + x];
        let mut xyz = [at; 3];
        for (i, pixel) in [x, y].into_iter().enumerate() {
            xyz[self.axes[i]] = self.origin[i] + (pixel as f64 + 0.5) * self.step[i];
        }
        (id != EMPTY).then_some((id as usize, xyz))
    }
}

impl Display {
    fn new(
        ctx: &Context,
        scene: &Scene<'_>,
        applied: &[V3],
        axis: Axis,
        at: f64,
    ) -> anyhow::Result<Self> {
        // Fit to the cut itself. Stage only actual intersections up to a fixed
        // budget. For exceptionally large cuts replay geometry once instead
        // of retaining millions of triangles, then cache the image and picks.
        const LIMIT: usize = 1 << 17;
        let mut triangles = Vec::new();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let collect = |t: Triangle| {
            for p in t.vertices_mm {
                for d in 0..3 {
                    lo[d] = lo[d].min(p[d]);
                    hi[d] = hi[d].max(p[d]);
                }
            }
            if triangles.len() < LIMIT {
                triangles.push(t);
            }
        };
        let section = match scene.solution {
            Some(solution) => cut_solved(scene.mesh, solution, applied, axis, at, collect)?,
            None => cut(scene.mesh, None, axis, at, collect)?,
        };
        let mut samples = Samples::new(lo, hi, axis);
        if triangles.len() == section.triangle_count {
            for t in triangles {
                samples.paint(t);
            }
        } else {
            drop(triangles);
            cut(scene.mesh, None, axis, at, |t| samples.paint(t))?;
        }
        let peak = section.stress.as_ref().map(|s| s.max.von_mises_mpa);
        let image = samples.image(scene.solution, peak);
        let texture = ctx.load_texture("volume section", image, TextureOptions::NEAREST);
        Ok(Display {
            section,
            samples,
            texture,
        })
    }

    fn show(&self, ui: &mut Ui, solution: Option<&Solution>, axis: Axis, at: f64) {
        let summary = &self.section;
        ui.horizontal(|ui| {
            ui.strong(format!("Area  {} mm²", number(summary.area_mm2)));
            ui.label(format!("·  {} elements", summary.element_count));
            ui.weak("·  Undeformed");
        });
        let reserve = if summary.stress.is_some() { 144. } else { 32. };
        let size = vec2(
            ui.available_width(),
            (ui.available_height() - reserve).max(115.),
        );
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 5., Color32::from_rgb(240, 244, 249));
        let available = rect.shrink2(vec2(48., 14.));
        let extent = self.samples.step.map(f64::abs);
        let shape = vec2(1., (extent[1] / extent[0]) as f32) * self.texture.size_vec2();
        let scale = (available.width() / shape.x).min(available.height() / shape.y);
        let image = Rect::from_center_size(rect.center(), shape * scale);
        p.image(
            self.texture.id(),
            image,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let origin = rect.left_bottom() + vec2(13., -15.);
        for (i, dir) in self
            .samples
            .axes
            .into_iter()
            .zip([vec2(20., 0.), vec2(0., -20.)])
        {
            p.arrow(origin, dir, (1.3, INK));
            p.text(
                origin + dir * 1.45,
                Align2::CENTER_CENTER,
                AXES[i],
                FontId::proportional(11.),
                INK,
            );
        }
        if let Some((id, xyz)) = response
            .hover_pos()
            .and_then(|pos| self.samples.sample(pos, image, at))
        {
            let mut label = point_label(id, xyz);
            if let Some(s) = solution {
                label.push_str(&format!(
                    "\nRaw von Mises  {} MPa",
                    number(von_mises(s.stress[id]))
                ));
            }
            response
                .on_hover_cursor(CursorIcon::Crosshair)
                .on_hover_text_at_pointer(label);
        }
        if let (Some(stress), Some(free_body)) = (&summary.stress, &summary.free_body) {
            legend(ui, stress, free_body, axis);
        } else {
            ui.weak("Element boundaries  ·  Solve to see raw von Mises stress.");
        }
    }
}

fn legend(ui: &mut Ui, stress: &Stress, free_body: &FreeBody, axis: Axis) {
    ui.horizontal(|ui| {
        ui.strong("Raw von Mises (MPa)");
        let peak = stress.max.von_mises_mpa;
        if peak > 0. {
            ui.label("0");
            let (bar, _) = ui.allocate_exact_size(
                vec2((ui.available_width() - 84.).max(55.), 10.),
                Sense::hover(),
            );
            let mut mesh = egui::Mesh::default();
            for (i, &color) in SCALE.iter().enumerate() {
                let x = bar.left() + bar.width() * i as f32 / (SCALE.len() - 1) as f32;
                mesh.colored_vertex(pos2(x, bar.top()), color);
                mesh.colored_vertex(pos2(x, bar.bottom()), color);
                let k = 2 * i as u32;
                if k > 0 {
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k, k - 1, k + 1);
                }
            }
            ui.painter().add(mesh);
        } else {
            ui.colored_label(SCALE[0], "■");
        }
        ui.label(number(peak));
    });
    ui.horizontal(|ui| {
        ui.label(format!("Min  {}", number(stress.min.von_mises_mpa)))
            .on_hover_text(point_label(stress.min.element_id, stress.min.xyz_mm));
        ui.label(format!(
            "·  Area mean  {}",
            number(stress.mean_von_mises_mpa)
        ));
        ui.label(format!("·  Max  {}", number(stress.max.von_mises_mpa)))
            .on_hover_text(point_label(stress.max.element_id, stress.max.xyz_mm));
    });
    egui::Grid::new("section_forces")
        .min_col_width(((ui.available_width() - 36.) / 4.).min(120.))
        .min_row_height(16.)
        .spacing(vec2(10., 2.))
        .show(ui, |ui| {
            ui.strong("Force (N)");
            for name in AXES {
                ui.weak(name);
            }
            ui.end_row();
            let mut row = |label: &str, values: V3, help: &str| {
                ui.label(label).on_hover_text(help);
                for (component, value) in AXES.into_iter().zip(values) {
                    ui.monospace(number(value)).on_hover_ui(|ui| {
                        ui.label(format!("{label} {component}   {value} N"));
                    });
                }
                ui.end_row();
            };
            row(
                &format!("Cut (+{axis:?} normal)"),
                stress.resultant_n,
                "Integrated raw traction on the positive normal. Check mesh refinement before interpreting this estimate.",
            );
            row(
                &format!("Nodal (+{axis:?} side)"),
                free_body.positive_side_nodal_n,
                "Applied forces plus support reactions at nodes on the positive side. Nodes on the plane count only at the mesh maximum.",
            );
            row(
                "Cut − nodal",
                free_body.resultant_minus_nodal_n,
                "Cut force minus the nodal sum, before rounding. Crossing loads and supports split by node. Coarse meshes can split face loads and gravity unevenly.",
            );
        });
}

#[cfg(test)]
mod tests;
