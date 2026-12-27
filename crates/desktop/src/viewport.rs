//! Orthographic, Z-up solid viewport. The native shell must request a depth
//! buffer (e.g. NativeOptions::depth_buffer = 24) and call destroy on exit.
mod camera;
mod controls;
mod field;
mod gpu;
mod markers;
mod section;
mod surface;

use std::sync::{Arc, Mutex};

use eframe::{
    egui::{self, Align2, Color32, CursorIcon, FontId, PointerButton, Sense, Shape, Ui, Vec2},
    egui_glow, glow,
};
use glam::DMat3;
use rattle_core::{Mesh, Solution, Study};

use camera::Camera;
use field::Plot;
use gpu::{Draw, Renderer};
use surface::Surface;

pub use field::Field;

#[derive(Clone, Copy, Debug)]
pub struct Pick {
    pub face: usize,
    pub node: usize,
    pub element: usize,
}

pub struct Scene<'a> {
    pub mesh: &'a Mesh,
    pub solution: Option<&'a Solution>,
    pub study: &'a Study,
    /// Increment on every mesh or solution replacement.
    pub generation: u64,
    pub selected: Option<usize>,
    pub field: Field,
    pub warp: f64,
    pub wireframe: bool,
    pub outline: bool,
    pub markers: bool,
}

struct Cache {
    generation: u64,
    surface: Surface,
    markers: markers::Anchors,
    plots: Vec<Plot>,
    uploaded: Option<Field>,
}

#[derive(Default)]
pub struct Viewport {
    renderer: Arc<Mutex<Renderer>>,
    cache: Option<Cache>,
    camera: Camera,
    section: section::Inspector,
    framing: Option<(Vec2, f64, bool, bool)>,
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

    fn prepare(&mut self, scene: &Scene<'_>) {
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
            if self.framing.is_some() || previous != Some((surface.origin, surface.radius)) {
                self.fit();
            }
            let markers = markers::Anchors::new(scene.mesh);
            let vertices = surface.vertices(scene.mesh);
            let mut renderer = self.renderer.lock().unwrap();
            renderer.vertices = Some(vertices);
            renderer.values = None;
            self.cache = Some(Cache {
                generation: scene.generation,
                surface,
                markers,
                plots: Vec::new(),
                uploaded: None,
            });
        }
        let cache = self.cache.as_mut().unwrap();
        if let Some(solution) = scene.solution.filter(|_| scene.field != Field::Solid) {
            if cache.uploaded != Some(scene.field) {
                // The range can require scanning millions of interior tets.
                // Cache it, but only keep the active surface field on the GPU.
                let plot = match cache.plots.iter().position(|p| p.field == scene.field) {
                    Some(i) => &cache.plots[i],
                    None => {
                        cache.plots.push(Plot::new(
                            scene.field,
                            &solution.displacement,
                            &solution.stress,
                        ));
                        cache.plots.last().unwrap()
                    }
                };
                let values = plot.values(scene.mesh, &solution.displacement, &solution.stress);
                self.renderer.lock().unwrap().values = Some(values);
                cache.uploaded = Some(scene.field);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, scene: Scene<'_>) -> Option<Pick> {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if !rect.is_positive() || !ui.is_rect_visible(rect) {
            return None;
        }
        let painter = ui.painter_at(rect);
        controls::background(&painter, rect);
        if scene.mesh.facets.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No surface mesh",
                FontId::proportional(14.),
                Color32::DARK_GRAY,
            );
            return None;
        }
        self.prepare(&scene);
        let cache = self.cache.as_mut().unwrap();
        let surface = &cache.surface;
        let plot = cache
            .plots
            .iter()
            .find(|p| scene.solution.is_some() && p.field == scene.field);
        let warp = if scene.solution.is_some() && scene.warp.is_finite() {
            scene.warp
        } else {
            0.0
        };
        let draw_slot = painter.add(Shape::Noop);
        let camera = &mut self.camera;
        let mut over_controls =
            controls::navigation(ui, &painter, rect, camera, &mut self.section.open);
        self.section.show(ui.ctx(), &scene);
        if let Some(plot) = plot {
            let legend = plot.bounds(rect, warp, scene.outline);
            ui.interact(legend, response.id.with("legend"), Sense::click_and_drag());
            over_controls |= ui.rect_contains_pointer(legend);
        }
        let framing = (rect.size(), warp, scene.outline, plot.is_some());
        if camera.fit || (self.framing.is_some() && self.framing != Some(framing)) {
            let mut area = rect;
            if let Some(plot) = plot {
                let legend = plot.bounds(rect, warp, scene.outline);
                if Plot::compact(rect) {
                    area.min.y += (legend.height() - 15.).min(rect.height() * 0.36);
                } else {
                    area.min.x += 126.;
                }
            }
            camera.fit_model(surface, area, warp, scene.outline);
            camera.pan(area.center() - rect.center());
            self.framing = Some(framing);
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
        let hit = pointer.and_then(|point| {
            let (origin, dir) = camera.ray(rect, point, depth);
            surface.pick(scene.mesh, origin, dir, warp)
        });
        if let Some(pick) = hit {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let mut label = format!("Face {}", scene.mesh.faces[pick.face].id);
            if let (Some(plot), Some(solution)) = (plot, scene.solution) {
                label.push('\n');
                label.push_str(&plot.field.probe(solution, pick));
            }
            response.clone().on_hover_text_at_pointer(label);
        }

        let renderer = self.renderer.clone();
        let draw = Draw {
            clip: camera.clip(rect, depth),
            rotation: DMat3::from_quat(camera.rotation).as_mat3().to_cols_array(),
            warp: warp as f32,
            radius: surface.radius as f32,
            selected: scene.selected,
            hovered: hit.map(|p| p.face),
            wireframe: scene.wireframe,
            outline: scene.outline,
            palette: plot.map(|p| p.palette),
        };
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            renderer
                .lock()
                .unwrap()
                .paint(painter.gl(), &draw, info.pixels_per_point);
        });
        painter.set(
            draw_slot,
            egui::PaintCallback {
                rect,
                callback: Arc::new(callback),
            },
        );

        if scene.markers {
            cache
                .markers
                .paint(&painter, rect, camera, surface, &scene, warp);
        }
        if let Some(plot) = plot {
            plot.legend(&painter, rect, warp, scene.outline);
        }
        controls::annotations(&painter, rect, camera, &scene, warp);
        if let Some(message) = &self.renderer.lock().unwrap().error {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                message,
                FontId::proportional(14.),
                Color32::DARK_RED,
            );
            return None;
        }
        if response.clicked_by(PointerButton::Primary) {
            hit
        } else {
            None
        }
    }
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
            solution: Some(&solution),
            generation: 1,
            selected: None,
            field: Field::VonMises,
            warp: 1.0,
            wireframe: false,
            outline: false,
            markers: true,
        };
        let mut viewport = Viewport::default();
        viewport.prepare(&scene);
        {
            let mut uploads = viewport.renderer.lock().unwrap();
            let count = mesh.facets.len() * 3;
            assert_eq!(uploads.vertices.take().unwrap().len(), count);
            assert_eq!(uploads.values.take().unwrap().len(), count);
        }
        scene.warp = 100.0;
        scene.selected = Some(2);
        scene.wireframe = true;
        scene.outline = true;
        viewport.camera.orbit(egui::vec2(20., 10.));
        viewport.prepare(&scene);
        assert!(viewport.renderer.lock().unwrap().vertices.is_none());
        assert!(viewport.renderer.lock().unwrap().values.is_none());
        scene.field = Field::Uy;
        viewport.prepare(&scene);
        assert!(viewport.renderer.lock().unwrap().vertices.is_none());
        assert!(viewport.renderer.lock().unwrap().values.is_some());
        scene.generation += 1;
        scene.solution = None;
        viewport.prepare(&scene);
        assert!(viewport.renderer.lock().unwrap().vertices.is_some());
        assert!(viewport.renderer.lock().unwrap().values.is_none());
        let cache = viewport.cache.unwrap();
        assert!(cache.plots.is_empty());
        assert_eq!(cache.surface.max_motion, 0.);
    }
}
