//! Orthographic, Z-up solid viewport. The native shell must use the Glow
//! renderer and call destroy on exit.
mod camera;
mod field;
mod gpu;
mod markers;
mod nav;
mod section;
mod surface;
mod target;

use std::sync::{Arc, Mutex};

use eframe::{
    egui::{self, vec2, Align2, CursorIcon, PointerButton, Rect, Sense, Shape, Ui},
    egui_glow, glow,
};
use glam::{DMat3, DVec3};
use rattle_core::{Mesh, Solution, Study};

use crate::theme::{self, font};
use camera::Camera;
use field::{number, Plot};
use gpu::{Draw, Renderer};
use surface::Surface;

pub use field::Field;

#[derive(Clone, Copy, Debug)]
pub struct Pick {
    pub face: usize,
    pub node: usize,
    pub element: usize,
}

pub enum Click {
    Surface(Pick),
    /// Beside the part.
    Background,
}

/// What the user chose to see. The legend and the view bar edit it in place.
pub struct View {
    pub field: Field,
    pub warp: f64,
    pub auto_warp: bool,
    pub edges: bool,
    pub outline: bool,
    pub markers: bool,
    pub extremes: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            field: Field::VonMises,
            warp: 1.0,
            auto_warp: true,
            edges: false,
            outline: true,
            markers: true,
            extremes: true,
        }
    }
}

pub struct Scene<'a> {
    pub mesh: &'a Mesh,
    pub solution: Option<&'a Solution>,
    pub study: &'a Study,
    /// Supports and loads to draw, including one that is still being edited.
    pub marked: &'a Study,
    /// Increment on every mesh or solution replacement.
    pub generation: u64,
    pub selected: Option<usize>,
    /// Deformation scale the automatic setting would use.
    pub auto_warp: f64,
}

struct Cache {
    generation: u64,
    surface: Surface,
    markers: markers::Anchors,
    plots: Vec<Plot>,
    uploaded: Option<Field>,
    /// Serial of the section cap on the GPU and the field on it.
    cap: Option<(u64, Option<Field>)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Framing {
    area: Rect,
    warp: f64,
    outline: bool,
}

#[derive(Default)]
pub struct Viewport {
    renderer: Arc<Mutex<Renderer>>,
    cache: Option<Cache>,
    camera: Camera,
    section: section::Inspector,
    /// Set until the user orbits, pans or zooms away from the fitted view.
    framing: Option<Framing>,
    needle: Option<f64>,
}

impl Viewport {
    /// Frame the displayed geometry without changing orientation.
    pub fn fit(&mut self) {
        self.camera.fit = true;
    }

    /// Restore the initial oblique view and frame the model.
    pub fn reset(&mut self) {
        self.camera = Camera::default();
        self.section = section::Inspector::default();
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        self.renderer.lock().unwrap().destroy(gl);
        self.cache = None;
    }

    pub fn sectioned(&self) -> bool {
        self.section.on
    }

    pub fn set_section(&mut self, on: bool) {
        self.section.on = on;
    }

    /// The active plane, such as `Z = 8 mm`.
    pub fn section_label(&self) -> Option<String> {
        self.section.label()
    }

    pub fn section_panel(&mut self, ui: &mut Ui, scene: &Scene<'_>) {
        self.section.on = self.section.panel(ui, scene, self.camera.eye());
    }

    fn prepare(&mut self, scene: &Scene<'_>, field: Field) {
        if self
            .cache
            .as_ref()
            .is_none_or(|c| c.generation != scene.generation)
        {
            // Release the previous surface and picking tree before allocating
            // their replacements. Keep a manual camera on a re-solve.
            let previous = self
                .cache
                .take()
                .map(|c| (c.surface.origin, c.surface.radius));
            let displacement = scene
                .solution
                .map_or(&[][..], |s| s.displacement.as_slice());
            let surface = Surface::new(scene.mesh, displacement);
            let same_part = previous == Some((surface.origin, surface.radius));
            if self.framing.is_some() || !same_part {
                self.fit();
                if same_part {
                    self.camera.ease();
                }
            }
            let markers = markers::Anchors::new(scene.mesh);
            let vertices = surface.vertices(scene.mesh);
            let mut renderer = self.renderer.lock().unwrap();
            renderer.surface.vertices = Some(vertices);
            renderer.surface.values = None;
            self.cache = Some(Cache {
                generation: scene.generation,
                surface,
                markers,
                plots: Vec::new(),
                uploaded: None,
                cap: None,
            });
        }
        let cache = self.cache.as_mut().unwrap();
        let solution = scene.solution.filter(|_| field != Field::Solid);
        let mut plot = None;
        if let Some(solution) = solution {
            // The range can require scanning millions of interior tets.
            // Cache it, but only keep the active surface field on the GPU.
            let index = cache
                .plots
                .iter()
                .position(|p| p.field == field)
                .unwrap_or_else(|| {
                    let plot = Plot::new(field, &solution.displacement, &solution.stress);
                    cache.plots.push(plot);
                    cache.plots.len() - 1
                });
            plot = Some(&cache.plots[index]);
            if cache.uploaded != Some(field) {
                let values =
                    cache.plots[index].values(scene.mesh, &solution.displacement, &solution.stress);
                self.renderer.lock().unwrap().surface.values = Some(values);
                cache.uploaded = Some(field);
            }
        }
        if let Some((cap, serial)) = self.section.cap() {
            let current = Some((serial, plot.map(|p| p.field)));
            if cache.cap != current {
                let mut renderer = self.renderer.lock().unwrap();
                if cache.cap.is_none_or(|(uploaded, _)| uploaded != serial) {
                    renderer.cap.vertices = Some(cap.vertices(cache.surface.origin));
                }
                renderer.cap.values = plot.zip(solution).map(|(p, s)| cap.values(p, s));
                cache.cap = current;
            }
        }
    }

    /// Fill the available space. `free` is the part of it that no panel covers.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        scene: Scene<'_>,
        view: &mut View,
        free: Rect,
    ) -> Option<Click> {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if !rect.is_positive() || !ui.is_rect_visible(rect) {
            return None;
        }
        let c = theme::of(ui);
        let painter = ui.painter_at(rect);
        nav::background(&painter, rect);
        if scene.mesh.facets.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "This mesh has no surface",
                font(14.),
                c.ink,
            );
            return None;
        }
        nav::keys(ui, &mut self.camera);
        let solved = scene.solution.is_some();
        self.section.update(ui.ctx(), &scene, self.camera.eye());
        let field = if solved { view.field } else { Field::Solid };
        self.prepare(&scene, field);

        let cache = self.cache.as_mut().unwrap();
        let surface = &cache.surface;
        let plot = cache
            .plots
            .iter()
            .find(|p| scene.solution.is_some() && p.field == field);
        let draw_slot = painter.add(Shape::Noop);
        let camera = &mut self.camera;
        // Everything over the model shares its edges with the side panels.
        let free = free.shrink(8.0);
        let mut area = free;
        if solved {
            let scale = field::scale(ui, free, view, plot, scene.auto_warp, self.needle);
            area.min.y = scale.bottom().min(free.center().y);
        }
        if free.width() >= 250.0 {
            let bar = nav::bar(ui, free, camera, view, solved);
            area.max.y = bar.top().max(area.min.y + 40.0);
        }
        let wide = free.width() >= 520.0;
        let cube = if free.height() < 220.0 {
            None
        } else if wide {
            Some(free.right_top() + vec2(-60., 50.))
        } else {
            Some(egui::pos2(free.right() - 58., area.min.y + 56.))
        };
        let mut over_controls = false;
        let gravity = cube.unwrap_or(area.right_top()) + vec2(34., 66.);

        let warp = if solved && view.warp.is_finite() {
            view.warp
        } else {
            0.0
        };
        let outline = view.outline && solved;
        let framing = Framing {
            area,
            warp,
            outline,
        };
        if camera.fit || self.framing.is_some_and(|f| f != framing) {
            // Follow a resized panel directly. Glide when the part itself changes.
            if self
                .framing
                .is_some_and(|f| (f.warp, f.outline) != (warp, outline))
            {
                camera.ease();
            }
            camera.fit_model(surface, rect, area, warp, outline);
            self.framing = Some(framing);
        }
        if camera.step(ui.input(|i| i.time), theme::duration(ui.ctx())) {
            ui.ctx().request_repaint();
        }
        if let Some(center) = cube {
            over_controls |= nav::cube(ui, &painter, center, camera);
        }
        if self.section.on {
            let elements = scene.mesh.tets.len();
            over_controls |= self
                .section
                .gizmo(ui, &painter, rect, camera, surface, elements);
        }
        if response.dragged() {
            let pan = response.dragged_by(PointerButton::Middle)
                || response.dragged_by(PointerButton::Secondary)
                || ui.input(|i| i.modifiers.shift);
            if pan {
                camera.pan(response.drag_delta());
            } else {
                camera.orbit(response.drag_delta());
            }
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            self.framing = None;
        }
        let pointer = response
            .hover_pos()
            .filter(|_| !over_controls && !response.dragged());
        if let Some(position) = pointer {
            let zoom = ui
                .input(|i| (i.smooth_scroll_delta.y as f64 * 0.004).exp() * i.zoom_delta() as f64);
            if zoom != 1.0 {
                camera.zoom(position - rect.center(), zoom);
                self.framing = None;
            }
        }

        let depth = camera.depth(surface, warp);
        let cut = self.section.cut(surface);
        let cap = self.section.cap().map(|(cap, _)| cap);
        let mut hit = None;
        let mut needle = None;
        let mut on_cap = false;
        if let Some(point) = pointer {
            let (origin, dir) = camera.ray(rect, point, depth);
            let near = surface.pick(scene.mesh, origin, dir, warp, cut);
            let exposed = cap
                .and_then(|cap| cap.pick(origin, dir, surface.origin, warp))
                .filter(|(_, t, _)| near.is_none_or(|(_, near)| *t < near));
            if let Some((element, _, motion)) = exposed {
                let (label, value) = section::cap_label(plot, scene.solution, element, motion);
                needle = value;
                on_cap = true;
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                response.clone().on_hover_text_at_pointer(label);
            } else if let Some((pick, _)) = near {
                hit = Some(pick);
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                let mut label = format!("Face {}", scene.mesh.faces[pick.face].id);
                if let (Some(plot), Some(solution)) = (plot, scene.solution) {
                    let value = plot.field.sample(solution, pick);
                    needle = Some(value);
                    let place = if plot.field.nodal() {
                        format!("Node {}", pick.node)
                    } else {
                        format!("Element {}", pick.element)
                    };
                    let unit = plot.field.unit();
                    label = format!("{} {unit}\n{place}, face {}", number(value), &label[5..]);
                }
                response.clone().on_hover_text_at_pointer(label);
            }
        }
        if needle != self.needle {
            self.needle = needle;
            ui.ctx().request_repaint(); // The scale above is already painted.
        }

        let renderer = self.renderer.clone();
        let [r, g, b, _] = c.dim.to_normalized_gamma_f32();
        let draw = Draw {
            clip: camera.clip(rect, depth),
            rotation: DMat3::from_quat(camera.rotation())
                .as_mat3()
                .to_cols_array(),
            warp: warp as f32,
            radius: surface.radius as f32,
            selected: scene.selected,
            hovered: hit.map(|p| p.face),
            wireframe: view.edges,
            outline,
            palette: plot.map(|p| p.palette),
            ghost: [r, g, b],
            cut: cut.map(|cut| cut.normal.extend(cut.offset).as_vec4().to_array()),
            cap: cap.is_some(),
        };
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            renderer.lock().unwrap().paint(painter.gl(), &draw, &info);
        });
        painter.set(
            draw_slot,
            egui::PaintCallback {
                rect,
                callback: Arc::new(callback),
            },
        );

        if view.markers {
            let place = markers::Placement {
                rect,
                free,
                gravity,
                warp,
                cut,
            };
            cache
                .markers
                .paint(&painter, &place, camera, surface, &scene);
        }
        if let (Some(plot), Some(solution), true) = (plot, scene.solution, view.extremes) {
            let mark = |name: &str, (value, id): field::Extreme| {
                let (base, motion, depth_slack) = locate(plot.field, scene.mesh, solution, id);
                let depth_slack = depth_slack.max(1e-3 * surface.radius);
                let base = base - surface.origin;
                let at = camera.project(rect, base + motion * warp);
                let (origin, dir) = camera.ray(rect, at, depth);
                let distance = (base + motion * warp - origin).dot(dir);
                let hidden = cut.is_some_and(|cut| cut.removes(base))
                    || surface
                        .pick(scene.mesh, origin, dir, warp, cut)
                        .is_some_and(|(_, near)| near < distance - depth_slack)
                    || cap
                        .and_then(|cap| cap.pick(origin, dir, surface.origin, warp))
                        .is_some_and(|(_, near, _)| near < distance - depth_slack);
                if rect.contains(at) {
                    let label = format!("{name} {} {}", number(value), plot.field.unit());
                    field::callout(&painter, area, at, name == "Max", hidden, &label);
                }
            };
            if plot.varies() {
                mark("Max", plot.max);
                if plot.min.0 < 0.0 {
                    mark("Min", plot.min);
                }
            }
        }
        if free.width() >= 520. {
            nav::ruler(&painter, free.right_bottom() - vec2(8., 8.), camera);
        }
        if let Some(message) = &self.renderer.lock().unwrap().error {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                message,
                font(14.),
                c.bad,
            );
            return None;
        }
        if !response.clicked_by(PointerButton::Primary) || over_controls || on_cap {
            None
        } else {
            Some(hit.map_or(Click::Background, Click::Surface))
        }
    }
}

/// Undeformed position and motion of a node or an element's centroid, with the
/// distance it can lie beneath the surface and still count as visible.
fn locate(field: Field, mesh: &Mesh, solution: &Solution, id: usize) -> (DVec3, DVec3, f64) {
    let node = |n: usize| {
        (
            DVec3::from_array(mesh.nodes[n]),
            DVec3::from_array(solution.displacement[n]),
        )
    };
    if field.nodal() {
        let (base, motion) = node(id);
        return (base, motion, 0.0);
    }
    let corners = mesh.tets[id].map(|n| node(n as usize));
    let mean = |pick: fn(&(DVec3, DVec3)) -> DVec3| corners.iter().map(pick).sum::<DVec3>() / 4.0;
    let (base, motion) = (mean(|c| c.0), mean(|c| c.1));
    let reach = corners
        .iter()
        .map(|c| c.0.distance(base))
        .fold(0.0, f64::max);
    (base, motion, 1.5 * reach)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattle_core::{build_mesh, solve, Cancel};

    #[test]
    fn navigation_reuses_buffers_and_new_generations_drop_old_fields() {
        let study = Study::default();
        let mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
        let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {}).unwrap();
        let mut scene = Scene {
            mesh: &mesh,
            study: &study,
            marked: &study,
            solution: Some(&solution),
            generation: 1,
            selected: None,
            auto_warp: 1.0,
        };
        let mut viewport = Viewport::default();
        viewport.prepare(&scene, Field::VonMises);
        {
            let mut uploads = viewport.renderer.lock().unwrap();
            let count = mesh.facets.len() * 3;
            assert_eq!(uploads.surface.vertices.take().unwrap().len(), count);
            assert_eq!(uploads.surface.values.take().unwrap().len(), count);
        }
        scene.selected = Some(2);
        viewport.camera.orbit(egui::vec2(20., 10.));
        viewport.prepare(&scene, Field::VonMises);
        assert!(viewport.renderer.lock().unwrap().surface.vertices.is_none());
        assert!(viewport.renderer.lock().unwrap().surface.values.is_none());
        viewport.prepare(&scene, Field::Uy);
        assert!(viewport.renderer.lock().unwrap().surface.vertices.is_none());
        assert!(viewport.renderer.lock().unwrap().surface.values.is_some());
        scene.generation += 1;
        scene.solution = None;
        viewport.prepare(&scene, Field::Solid);
        assert!(viewport.renderer.lock().unwrap().surface.vertices.is_some());
        assert!(viewport.renderer.lock().unwrap().surface.values.is_none());
        let cache = viewport.cache.unwrap();
        assert!(cache.plots.is_empty());
        assert_eq!(cache.surface.max_motion, 0.);
    }
}
