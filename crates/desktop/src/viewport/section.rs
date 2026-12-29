//! A plane through the undeformed volume. The near side is cut away in the
//! viewport and the panel measures the exposed face.
use super::{
    camera::Camera,
    field::{number, Plot},
    surface::{pack, ray_triangle, Cut, Surface, Vertex},
    Scene,
};
use crate::icons::Icon;
use crate::theme::{self, bold, font, SMALL};
use crate::widgets::{self, detail, heading, note, segments, table, tool, value_field, AXES};
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, Context, CursorIcon, Layout, Painter, Rect, RichText,
    Sense, Stroke, TextureFilter, TextureHandle, TextureOptions, Ui, Vec2,
};
use glam::{DMat3, DVec3};
use rattle_core::{
    prepare,
    section::{cut, cut_solved, Axis, FreeBody, Section, Stress, Triangle},
    von_mises, Mesh, Solution, V3,
};

const EMPTY: u32 = u32::MAX;
const LINING: Color32 = Color32::from_rgb(50, 71, 94);
const BARE: Color32 = Color32::from_rgb(191, 216, 240);
const SCALE: [Color32; 5] = [
    Color32::from_rgb(44, 66, 165),
    Color32::from_rgb(14, 158, 207),
    Color32::from_rgb(89, 202, 128),
    Color32::from_rgb(248, 195, 59),
    Color32::from_rgb(203, 48, 47),
];

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) on: bool,
    state: Option<State>,
}

struct State {
    generation: u64,
    lo: V3,
    hi: V3,
    axis: Axis,
    at: f64,
    /// Keep the positive side instead of the negative one.
    flip: bool,
    /// The plane is moving on a mesh too large to cut again every frame.
    waiting: bool,
    applied: Vec<V3>,
    cached: Option<anyhow::Result<Display>>,
    /// Changes with every new cap, for the viewport's upload.
    serial: u64,
}

struct Display {
    section: Section,
    samples: Samples,
    texture: TextureHandle,
    cap: Cap,
}

impl Inspector {
    pub(super) fn label(&self) -> Option<String> {
        let state = self.state.as_ref().filter(|_| self.on)?;
        Some(format!(
            "{} = {} mm",
            AXES[state.axis.index()],
            number(state.at)
        ))
    }

    /// Keep the plane, its cut and its cap in step with the displayed study.
    pub(super) fn update(&mut self, ctx: &Context, scene: &Scene<'_>, eye: DVec3) {
        if !self.on {
            self.state = None;
            return;
        }
        let state = self.state.get_or_insert_with(|| State::new(scene, eye));
        if state.generation != scene.generation {
            let mut next = State::new(scene, eye);
            if state.lo == next.lo && state.hi == next.hi {
                next.axis = state.axis;
                next.at = state.at;
                next.flip = state.flip;
            }
            next.serial = state.serial;
            *state = next;
        }
        state.release(ctx);
        if !state.waiting {
            state.cut(ctx, scene);
        }
    }

    pub(super) fn cut(&self, surface: &Surface) -> Option<Cut> {
        let state = self.state.as_ref()?;
        let k = state.axis.index();
        let sign = if state.flip { -1.0 } else { 1.0 };
        Some(Cut {
            normal: DVec3::AXES[k] * sign,
            offset: (state.at - surface.origin[k]) * sign,
        })
    }

    /// The current cap and a number that changes whenever it does.
    pub(super) fn cap(&self) -> Option<(&Cap, u64)> {
        let state = self.state.as_ref()?;
        match &state.cached {
            Some(Ok(display)) => Some((&display.cap, state.serial)),
            _ => None,
        }
    }

    /// Outline the plane and offer a handle that slides it along its normal.
    pub(super) fn gizmo(
        &mut self,
        ui: &Ui,
        p: &Painter,
        rect: Rect,
        camera: &Camera,
        surface: &Surface,
        elements: usize,
    ) -> bool {
        let Some(state) = &mut self.state else {
            return false;
        };
        let c = theme::of(ui);
        let k = state.axis.index();
        let [u, v] = state.axis.in_plane();
        let pad = 0.06 * surface.radius;
        let corners = [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(i, j)| {
            let mut point = DVec3::ZERO;
            point[k] = state.at;
            point[u] = [state.lo[u] - pad, state.hi[u] + pad][i];
            point[v] = [state.lo[v] - pad, state.hi[v] + pad][j];
            camera.project(rect, point - surface.origin)
        });
        for i in 0..4 {
            let line = [corners[i], corners[(i + 1) % 4]];
            p.line_segment(line, theme::stroke(3.0, c.canvas[1].gamma_multiply(0.6)));
            p.line_segment(line, theme::stroke(1.3, c.mark));
        }
        let normal = camera.rotation() * DVec3::AXES[k];
        let along = vec2(normal.x as f32, -normal.y as f32);
        if along.length() < 0.15 {
            return false; // Looking straight at the plane. The panel still moves it.
        }
        // The top right corner stays clear of the cap and of the part.
        let handle = corners
            .into_iter()
            .max_by(|a, b| (a.x - a.y).total_cmp(&(b.x - b.y)))
            .unwrap();
        let hit = Rect::from_center_size(handle, Vec2::splat(30.0));
        let response = ui.interact(hit, ui.id().with("section handle"), Sense::drag());
        let hot = response.hovered() || response.dragged();
        let dir = along.normalized();
        let color = if hot { c.accent_hover } else { c.accent };
        p.circle(handle, 11.0, color, theme::stroke(1.5, Color32::WHITE));
        for sign in [-1.0, 1.0] {
            let tip = handle + dir * 7.5 * sign;
            let base = handle + dir * 2.5 * sign;
            let side = dir.rot90() * 3.6;
            p.add(egui::Shape::convex_polygon(
                vec![tip, base + side, base - side],
                Color32::WHITE,
                Stroke::NONE,
            ));
        }
        if hot {
            ui.ctx().set_cursor_icon(if dir.x.abs() > dir.y.abs() {
                CursorIcon::ResizeHorizontal
            } else {
                CursorIcon::ResizeVertical
            });
        }
        if response.dragged() {
            let pixels = response.drag_delta().dot(along) / along.length_sq();
            let step = pixels as f64 / camera.pixels_per_mm();
            state.shift(state.at + step);
        }
        state.waiting |= response.dragged() && elements >= LARGE;
        response.on_hover_text("Drag to move the section");
        hot
    }

    /// Returns false once the section is removed.
    pub(super) fn panel(&mut self, ui: &mut Ui, scene: &Scene<'_>, eye: DVec3) -> bool {
        let Some(state) = &mut self.state else {
            note(ui, "Build a mesh to cut a section.");
            return true;
        };
        if state.generation != scene.generation {
            return true; // The viewport replaces it later in this frame.
        }
        state.release(ui.ctx());
        let mut keep = true;
        ui.horizontal(|ui| {
            let axes = [Axis::X, Axis::Y, Axis::Z].map(|a| (a, AXES[a.index()], ""));
            let mut axis = state.axis;
            if segments(ui, &mut axis, &axes) {
                state.point_along(axis, eye);
            }
            if tool(ui, Icon::Flip, "Show the other side", false).clicked() {
                state.flip = !state.flip;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                keep = !ui
                    .button("Remove")
                    .on_hover_text("Restore the whole part")
                    .clicked();
            });
        });
        let k = state.axis.index();
        let mut at = state.at;
        let slider = ui
            .horizontal(|ui| {
                let field = value_field(&mut at)
                    .suffix(" mm")
                    .range(state.lo[k]..=state.hi[k])
                    .speed((state.hi[k] - state.lo[k]) * 0.002)
                    .min_decimals(2);
                ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(60.0);
                let slider = widgets::slider(ui, &mut state.at, state.lo[k]..=state.hi[k]);
                let field = ui
                    .add_sized([86.0, 26.0], field)
                    .on_hover_text("Click to enter a coordinate in mm");
                if field.changed() {
                    state.at = at;
                }
                if slider.changed() || field.changed() {
                    state.shift(state.at);
                }
                slider
            })
            .inner;
        // Keep the slider responsive on a multi-million-element mesh. Never
        // show an old result under a different coordinate while it moves.
        state.waiting |= slider.dragged() && scene.mesh.tets.len() >= LARGE;
        if state.waiting && state.cached.is_none() {
            note(ui, "Release to inspect this section.");
            return keep;
        }
        state.cut(ui.ctx(), scene);
        let (axis, at) = (state.axis, state.at);
        match state.cached.as_ref().unwrap() {
            Ok(display) => display.show(ui, scene.solution, axis, at),
            Err(error) => {
                let text = format!("{error} Move the plane into the solid.");
                widgets::callout(ui, Icon::Warning, theme::of(ui).warn, &text);
            }
        }
        keep
    }
}

const LARGE: usize = 1_000_000;

// A nominally symmetric CAD part can have bounds that differ by round-off in
// the file. Prefer its symmetry plane on open. Never round a user-entered one.
fn middle(lo: f64, hi: f64) -> f64 {
    let mid = lo.midpoint(hi);
    if mid.abs() < (hi - lo) * 1e-9 {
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
    fn new(scene: &Scene<'_>, eye: DVec3) -> Self {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for face in &scene.mesh.faces {
            for i in 0..3 {
                lo[i] = lo[i].min(face.min_mm[i]);
                hi[i] = hi[i].max(face.max_mm[i]);
            }
        }
        let mut state = Self {
            generation: scene.generation,
            lo,
            hi,
            axis: Axis::Z,
            at: middle(lo[2], hi[2]),
            flip: false,
            waiting: false,
            applied: Vec::new(),
            cached: None,
            serial: 0,
        };
        state.point_along(Axis::Z, eye);
        state
    }

    /// Start in the middle and remove the side nearer the viewer.
    fn point_along(&mut self, axis: Axis, eye: DVec3) {
        let k = axis.index();
        self.axis = axis;
        self.flip = eye[k] < 0.0;
        self.shift(middle(self.lo[k], self.hi[k]));
    }

    /// Letting go of the slider or the handle ends the wait, wherever it began.
    fn release(&mut self, ctx: &Context) {
        self.waiting &= ctx.input(|i| i.pointer.any_down());
    }

    fn shift(&mut self, at: f64) {
        let k = self.axis.index();
        self.at = at.clamp(self.lo[k], self.hi[k]);
        self.cached = None;
    }

    fn cut(&mut self, ctx: &Context, scene: &Scene<'_>) {
        if self.cached.is_some() {
            return;
        }
        // The desktop solution doesn't retain applied loads. Assemble them
        // once per solved generation, only while a section is active.
        if scene.solution.is_some() && self.applied.is_empty() {
            match prepare(scene.mesh, scene.study) {
                Ok(boundary) => self.applied = boundary.forces,
                Err(error) => {
                    self.cached = Some(Err(error));
                    return;
                }
            }
        }
        self.serial += 1;
        self.cached = Some(Display::new(ctx, scene, &self.applied, self.axis, self.at));
    }
}

/// The exposed face in the viewport, moving with the elements it cuts.
#[derive(Default)]
pub(super) struct Cap {
    triangles: Vec<Exposed>,
}

struct Exposed {
    /// Undeformed position and displacement of each corner in mm.
    corners: [[DVec3; 2]; 3],
    owner: usize,
    /// The second half of a quadrilateral, sharing an edge with the first.
    joined: bool,
}

impl Cap {
    fn push(&mut self, mesh: &Mesh, solution: Option<&Solution>, triangle: Triangle) {
        let owner = triangle.element_id;
        let tet = mesh.tets[owner];
        let [a, b, c, d] = mesh.vertices(tet).map(DVec3::from_array);
        let inverse = DMat3::from_cols(b - a, c - a, d - a).inverse();
        let corners = triangle.vertices_mm.map(|corner| {
            let point = DVec3::from_array(corner);
            let motion = solution.map_or(DVec3::ZERO, |s| {
                let [ua, ub, uc, ud] = tet.map(|n| DVec3::from_array(s.displacement[n as usize]));
                let w = inverse * (point - a);
                let motion = ua + (ub - ua) * w.x + (uc - ua) * w.y + (ud - ua) * w.z;
                if motion.is_finite() {
                    motion
                } else {
                    ua
                }
            });
            [point, motion]
        });
        self.triangles.push(Exposed {
            corners,
            owner,
            joined: self.triangles.last().is_some_and(|t| t.owner == owner),
        });
    }

    pub(super) fn vertices(&self, origin: DVec3) -> Vec<Vertex> {
        let mut vertices = Vec::with_capacity(3 * self.triangles.len());
        for (i, triangle) in self.triangles.iter().enumerate() {
            let other = if triangle.joined {
                self.triangles.get(i.wrapping_sub(1))
            } else {
                self.triangles.get(i + 1).filter(|next| next.joined)
            };
            let corners = &triangle.corners;
            for (k, [base, motion]) in corners.iter().enumerate() {
                // Leave out the diagonal the two halves have in common.
                let edge = [corners[(k + 1) % 3][0], corners[(k + 2) % 3][0]];
                let inner = other.is_some_and(|other| {
                    edge.iter()
                        .all(|p| other.corners.iter().any(|[q, _]| p == q))
                });
                vertices.push(Vertex {
                    position: (base - origin).as_vec3().to_array(),
                    motion: motion.as_vec3().to_array(),
                    normal: [0; 4],
                    neighbor: pack(DVec3::ZERO, if inner { 0 } else { 127 }),
                    face: u32::MAX,
                });
            }
        }
        vertices
    }

    pub(super) fn values(&self, plot: &Plot, solution: &Solution) -> Vec<f32> {
        let field = plot.field;
        let mut values = Vec::with_capacity(3 * self.triangles.len());
        for triangle in &self.triangles {
            if field.nodal() {
                let at = |[_, motion]: [DVec3; 2]| field.displacement(motion.to_array());
                values.extend(triangle.corners.map(|corner| plot.normalize(at(corner))));
            } else {
                let value = field.stress(solution.stress[triangle.owner]);
                values.extend([plot.normalize(value); 3]);
            }
        }
        values
    }

    /// The element under the ray, its distance and the displacement there.
    pub(super) fn pick(
        &self,
        origin: DVec3,
        dir: DVec3,
        center: DVec3,
        warp: f64,
    ) -> Option<(usize, f64, DVec3)> {
        let mut best: Option<(usize, f64, DVec3)> = None;
        for triangle in &self.triangles {
            let shown = triangle
                .corners
                .map(|[p, motion]| p - center + motion * warp);
            let hit = ray_triangle(origin, dir, shown);
            if let Some((t, [u, v])) = hit.filter(|(t, _)| best.is_none_or(|b| *t < b.1)) {
                let [a, b, c] = triangle.corners.map(|[_, motion]| motion);
                best = Some((triangle.owner, t, a + (b - a) * u + (c - a) * v));
            }
        }
        best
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
                LINING // No artificial line along a quadrilateral's triangulation diagonal.
            } else {
                BARE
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
        let mut cap = Cap::default();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let collect = |t: Triangle| {
            for p in t.vertices_mm {
                for d in 0..3 {
                    lo[d] = lo[d].min(p[d]);
                    hi[d] = hi[d].max(p[d]);
                }
            }
            cap.push(scene.mesh, scene.solution, t);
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
        // Keep element edges crisp when enlarged, without shimmer when reduced.
        let options = TextureOptions {
            magnification: TextureFilter::Nearest,
            minification: TextureFilter::Linear,
            mipmap_mode: Some(TextureFilter::Linear),
            ..Default::default()
        };
        let texture = ctx.load_texture("volume section", image, options);
        Ok(Display {
            section,
            samples,
            texture,
            cap,
        })
    }

    fn show(&self, ui: &mut Ui, solution: Option<&Solution>, axis: Axis, at: f64) {
        let c = theme::of(ui);
        let extent = self.samples.step.map(f64::abs);
        let shape = vec2(1., (extent[1] / extent[0]) as f32) * self.texture.size_vec2();
        let room = ui.available_width() - 44.0;
        let height = (room * shape.y / shape.x + 20.0).clamp(96.0, 230.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 5., c.canvas[if c.dark { 1 } else { 0 }]);
        let available = Rect::from_min_max(rect.min + vec2(34., 10.), rect.max - vec2(10., 10.));
        let scale = (available.width() / shape.x).min(available.height() / shape.y);
        let image = Rect::from_center_size(available.center(), shape * scale);
        p.image(
            self.texture.id(),
            image,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let origin = rect.left_bottom() + vec2(10., -10.);
        for (i, dir) in self
            .samples
            .axes
            .into_iter()
            .zip([vec2(16., 0.), vec2(0., -16.)])
        {
            p.arrow(origin, dir, theme::stroke(1.3, c.axes[i]));
            let at = origin + dir * 1.5;
            p.text(at, Align2::CENTER_CENTER, AXES[i], bold(11.), c.axes[i]);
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
        let summary = &self.section;
        if let (Some(stress), Some(free_body)) = (&summary.stress, &summary.free_body) {
            legend(ui, stress);
            measures(ui, summary, Some(stress));
            forces(ui, stress, free_body, axis);
        } else {
            measures(ui, summary, None);
            note(
                ui,
                "Lines show element boundaries. Solve to see raw von Mises stress.",
            );
        }
    }
}

fn measures(ui: &mut Ui, summary: &Section, stress: Option<&Stress>) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(stress) = stress {
            for (label, extreme) in [("Max", stress.max), ("Min", stress.min)] {
                let value = format!("{} MPa", number(extreme.von_mises_mpa));
                ui.scope(|ui| detail(ui, label, value))
                    .response
                    .on_hover_text(point_label(extreme.element_id, extreme.xyz_mm));
            }
            detail(
                ui,
                "Area mean",
                format!("{} MPa", number(stress.mean_von_mises_mpa)),
            );
        }
        detail(ui, "Area", format!("{} mm²", number(summary.area_mm2)));
        detail(ui, "Elements cut", widgets::count(summary.element_count));
    });
}

fn legend(ui: &mut Ui, stress: &Stress) {
    let c = theme::of(ui);
    let peak = stress.max.von_mises_mpa;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let small = |text: String| RichText::new(text).font(font(SMALL)).color(c.dim);
        ui.label(small("0".into()));
        let end = format!("{} MPa", number(peak));
        let width = ui
            .painter()
            .layout_no_wrap(end.clone(), font(SMALL), c.dim)
            .size()
            .x;
        let bar_width = (ui.available_width() - width - 8.0).max(40.0);
        let (bar, response) = ui.allocate_exact_size(vec2(bar_width, 8.0), Sense::hover());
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
        response.on_hover_text(
            "Raw von Mises stress on this cut, from zero to its own peak. The model keeps the scale at the top of the view.",
        );
        ui.label(small(end));
    });
}

fn forces(ui: &mut Ui, stress: &Stress, free_body: &FreeBody, axis: Axis) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| heading(ui, "Force through the cut, N"));
    })
    .response
    .on_hover_ui(|ui| {
        ui.set_max_width(320.0);
        for (name, text) in [
            (
                "Cut",
                format!("Integrated raw traction on the +{axis:?} normal. Check mesh refinement before interpreting this estimate."),
            ),
            (
                "Nodal",
                format!("Applied forces plus support reactions at nodes on the +{axis:?} side. Nodes on the plane count only at the mesh maximum."),
            ),
            (
                "Cut − nodal",
                "The difference before rounding. Crossing loads and supports split by node. Coarse meshes can split face loads and gravity unevenly.".into(),
            ),
        ] {
            ui.label(RichText::new(name).font(bold(SMALL)));
            note(ui, text);
        }
    });
    table(
        ui,
        AXES,
        &[
            ("Cut", stress.resultant_n),
            ("Nodal", free_body.positive_side_nodal_n),
            ("Cut − nodal", free_body.resultant_minus_nodal_n),
        ],
        "N",
    );
}

/// A readout for the point of the cut under the cursor.
pub(super) fn cap_label(
    plot: Option<&Plot>,
    solution: Option<&Solution>,
    element: usize,
    motion: DVec3,
) -> (String, Option<f64>) {
    let mut label = format!("Element {element} on the section");
    let value = plot.zip(solution).map(|(plot, solution)| {
        if plot.field.nodal() {
            plot.field.displacement(motion.to_array())
        } else {
            plot.field.stress(solution.stress[element])
        }
    });
    if let (Some(value), Some(plot)) = (value, plot) {
        label = format!("{} {}\n{label}", number(value), plot.field.unit());
    }
    (label, value)
}

#[cfg(test)]
mod tests;
