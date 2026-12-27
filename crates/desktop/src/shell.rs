mod commands;
mod files;
mod inspector;
mod jobs;
mod launch;
mod model;
mod results;
mod style;
#[cfg(test)]
mod tests;

use crate::viewport::{Field, Scene, Viewport};
use anyhow::Result;
use eframe::egui::*;
use files::{Dialog, FileAction};
use model::{Change, Document, Edit, Entry, OnMesh};
use rattle_core::{Constraint, Geometry, Load, MeshSettings, Study};
use std::path::PathBuf;
use std::time::Duration;
use style::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Tab {
    Study,
    Geometry,
    Material,
    Mesh,
    Faces,
    Edit,
    Results,
    Diagnostics,
}

struct Display {
    field: Field,
    convergence_axis: results::Axis,
    warp: f64,
    auto_warp: bool,
    wireframe: bool,
    outline: bool,
    markers: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            field: Field::VonMises,
            convergence_axis: results::Axis::Iteration,
            warp: 1.0,
            auto_warp: true,
            wireframe: false,
            outline: true,
            markers: true,
        }
    }
}

pub struct Desktop {
    doc: Document,
    viewport: Viewport,
    display: Display,
    tab: Tab,
    edit: Option<Edit>,
    geometry: Geometry,
    settings: MeshSettings,
    filter: String,
    dialog: Option<Dialog>,
    closing: bool,
    title: String,
    launch: Option<launch::Launch>,
}

impl Desktop {
    pub fn new(ctx: &Context, path: Option<PathBuf>) -> Self {
        style::install(ctx);
        let study = Study::default();
        let mut app = Self {
            geometry: study.geometry.clone(),
            settings: study.mesh.clone(),
            doc: Document::new(study, "Cantilever".into(), None, 0),
            viewport: Viewport::default(),
            display: Display::default(),
            tab: Tab::Results,
            edit: None,
            filter: String::new(),
            dialog: None,
            closing: false,
            title: String::new(),
            launch: None,
        };
        let result = if let Some(path) = path {
            app.open(path)
        } else {
            app.doc.start_mesh(OnMesh::Solve)
        };
        app.report(result);
        app
    }

    fn report<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                self.doc.error = Some(format!("{err:#}"));
                if !self.has_draft() {
                    self.go(Tab::Diagnostics);
                }
                None
            }
        }
    }

    fn go(&mut self, tab: Tab) {
        if self.tab != tab {
            self.geometry = self.doc.study.geometry.clone();
            self.settings = self.doc.study.mesh.clone();
            self.tab = tab;
        }
        if tab != Tab::Edit {
            self.edit = None;
        }
    }

    fn has_draft(&self) -> bool {
        self.geometry != self.doc.study.geometry
            || self.settings != self.doc.study.mesh
            || self
                .edit
                .as_ref()
                .is_some_and(|edit| edit.changed(&self.doc.study))
    }

    fn select_face(&mut self, id: String) {
        self.doc.selected = Some(id);
        self.doc.probe = None;
        self.face_selected();
    }

    fn face_selected(&mut self) {
        if let Some(face) = self.edit.as_mut().and_then(|e| e.entry.face_mut()) {
            face.clone_from(self.doc.selected.as_ref().unwrap());
        } else if !self.has_draft()
            && (self.tab != Tab::Mesh || matches!(self.geometry, Geometry::Block { .. }))
        {
            self.go(Tab::Faces);
        }
    }

    fn edit(&mut self, mut entry: Entry, index: Option<usize>) {
        self.doc.selected = entry.face_mut().filter(|id| !id.is_empty()).cloned();
        self.doc.probe = None;
        self.go(Tab::Edit);
        self.edit = Some(Edit { entry, index });
    }

    fn add(&mut self, kind: Icon) {
        let face = self.doc.selected.clone().unwrap_or_default();
        let entry = match kind {
            Icon::Support => Entry::Support(Constraint {
                face,
                lock: [true; 3],
            }),
            Icon::Force => Entry::Load(Load::Force {
                face,
                total_n: [0.0, 0.0, -500.0],
            }),
            Icon::Pressure => Entry::Load(Load::Pressure { face, mpa: 1.0 }),
            Icon::Gravity => Entry::Load(Load::Gravity {
                acceleration_m_s2: [0.0, 0.0, -9.80665],
            }),
            _ => return,
        };
        self.edit(entry, None);
    }

    fn face_ids_changed(&self) -> bool {
        self.geometry != self.doc.study.geometry
            || (matches!(self.geometry, Geometry::Stl { .. })
                && (self.settings.feature_angle_deg != self.doc.study.mesh.feature_angle_deg
                    || self.settings.split_stl_planes != self.doc.study.mesh.split_stl_planes))
    }

    fn remesh(&mut self) {
        let mut settings = self.settings.clone();
        if self.face_ids_changed() {
            settings.face_sizes.clear();
        }
        if !matches!(self.geometry, Geometry::Block { .. }) && self.doc.has_face_assignments() {
            self.dialog = Some(Dialog::Remesh {
                keep: self.doc.refinement(&self.geometry, &settings),
                clear: OnMesh::Remesh(self.geometry.clone(), settings),
            });
        } else {
            let result = self
                .doc
                .start_mesh(OnMesh::Remesh(self.geometry.clone(), settings));
            self.report(result);
        }
    }

    fn solve(&mut self) {
        if self.doc.job.is_none() && !self.has_draft() {
            let result = self.doc.solve();
            if self.report(result).is_some() {
                self.go(Tab::Results);
            }
        }
    }

    fn auto_scale(&self) -> f64 {
        let (Some(data), Some(sol)) = (&self.doc.meshed, &self.doc.solution) else {
            return 1.0;
        };
        let bounds = &data.stats;
        let span = (0..3)
            .map(|i| bounds.max_mm[i] - bounds.min_mm[i])
            .fold(0.0, f64::max);
        let scale = 0.06 * span / sol.summary.max_displacement_mm;
        if scale.is_finite() {
            scale
        } else {
            1.0
        }
    }

    fn tick(&mut self, ctx: &Context) {
        if self.doc.job.as_ref().is_some_and(jobs::Job::cancelling) && self.has_draft() {
            self.doc.keep_open_study();
        }
        let result = self.doc.poll();
        match self.report(result) {
            Some(Change::Restored) => {
                self.settings = self.doc.study.mesh.clone();
                self.geometry = self.doc.study.geometry.clone();
                self.filter.clear();
                if self.display.auto_warp {
                    self.display.warp = self.auto_scale();
                }
                self.go(if self.doc.solution.is_some() {
                    Tab::Results
                } else {
                    Tab::Study
                });
            }
            Some(Change::Meshed) => {
                self.settings = self.doc.study.mesh.clone();
                self.geometry = self.doc.study.geometry.clone();
                self.filter.clear();
                self.edit = None;
                if self.tab == Tab::Edit {
                    self.go(Tab::Faces);
                }
                self.viewport.fit();
                // A file normally stops after meshing. The built-in example
                // already starts its own solve when the mesh is installed.
                if self.launch.is_some() && self.doc.job.is_none() {
                    self.solve();
                }
            }
            Some(Change::Solved) if self.display.auto_warp => {
                self.display.warp = self.auto_scale();
            }
            _ => {}
        }
        let title = format!(
            "{}{} — Rattle FEA",
            self.doc.name,
            if self.doc.dirty { " *" } else { "" }
        );
        if self.title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn canvas(&mut self, ui: &mut Ui) {
        let Some(mesh) = self.doc.mesh() else {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.45 - 28.0).max(0.0));
                if let Some(job) = &self.doc.job {
                    ui.spinner();
                    ui.label(format!("{} {}", job.phase, self.doc.name));
                } else {
                    ui.heading("No mesh");
                    if self.doc.error.is_some() && ui.link("Review diagnostics").clicked() {
                        self.go(Tab::Diagnostics);
                    }
                    if primary(ui, "Build mesh").clicked() {
                        self.remesh();
                    }
                }
            });
            return;
        };
        let solution = self.doc.solution.as_deref();
        let scene = Scene {
            mesh,
            solution,
            study: &self.doc.study,
            generation: self.doc.generation,
            selected: self.doc.face_index(),
            field: if solution.is_some() {
                self.display.field
            } else {
                Field::Solid
            },
            warp: if solution.is_some() {
                self.display.warp
            } else {
                0.0
            },
            wireframe: self.display.wireframe,
            outline: self.display.outline && solution.is_some(),
            markers: self.display.markers,
        };
        if let Some(hit) = self.viewport.show(ui, scene) {
            if self.doc.pick(hit) {
                self.face_selected();
            }
        }
    }

    fn show(&mut self, ctx: &Context) {
        self.tick(ctx);
        let generation = self.doc.generation;
        if ctx.input(|i| i.viewport().close_requested())
            && !self.closing
            && (self.doc.dirty || self.has_draft())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.file_action(ctx, FileAction::Close);
        }
        if self.dialog.is_none() {
            self.shortcuts(ctx);
        }
        let width = ctx.content_rect().width();
        TopBottomPanel::top("commands")
            .exact_height(50.0)
            .frame(
                Frame::new()
                    .fill(WHITE)
                    .inner_margin(Margin::symmetric(10, 0)),
            )
            .show(ctx, |ui| self.commands(ui));
        TopBottomPanel::bottom("status")
            .exact_height(30.0)
            .frame(
                Frame::new()
                    .fill(WHITE)
                    .inner_margin(Margin::symmetric(12, 0)),
            )
            .show(ctx, |ui| self.status(ui));
        SidePanel::left("model")
            .default_width(206.0)
            .width_range(166.0..=(width * 0.21).clamp(170.0, 318.0))
            .frame(Frame::new().fill(WHITE))
            .show(ctx, |ui| {
                ui.add_enabled_ui(!self.has_draft(), |ui| self.tree(ui));
            });
        SidePanel::right("inspector")
            .default_width(291.0)
            .width_range(250.0..=(width * 0.32).clamp(256.0, 424.0))
            .frame(Frame::new().fill(WHITE))
            .show(ctx, |ui| self.inspector(ui));
        CentralPanel::default()
            .frame(Frame::new().fill(Color32::from_rgb(244, 247, 251)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.view_strip(ui);
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    self.canvas(ui);
                });
            });
        self.dialog(ctx);
        if self.doc.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
        self.finish_launch(ctx, generation);
    }
}

impl eframe::App for Desktop {
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        if self.launch.as_ref().is_some_and(launch::Launch::capturing) {
            // Keep the requested study and view stable, including hover popups.
            input
                .events
                .retain(|e| matches!(e, Event::Screenshot { .. }));
        }
    }

    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.show(ctx);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            self.viewport.destroy(gl);
        }
    }
}
