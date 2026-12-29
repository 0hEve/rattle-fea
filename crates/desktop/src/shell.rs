//! The workbench: a ribbon in workflow order, the model full-bleed behind
//! floating panels, and a status line that says what to do next.
mod browser;
mod files;
mod inspector;
mod jobs;
mod launch;
mod model;
mod results;
mod ribbon;
mod status;
#[cfg(test)]
mod tests;

use crate::icons::Icon;
use crate::theme;
use crate::viewport::{Click, Scene, View, Viewport};
use crate::widgets::*;
use anyhow::Result;
use eframe::egui::*;
use files::{Dialog, FileAction};
use model::{Change, Document, Edit, Entry, OnMesh};
use rattle_core::{Constraint, Geometry, Load, MeshSettings, Study};
use std::path::PathBuf;
use std::time::Duration;

/// The panel beside the model. `Closed` leaves the whole canvas to the part.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Tab {
    Closed,
    Study,
    Geometry,
    Material,
    Mesh,
    Faces,
    Edit,
    Results,
    Section,
    Diagnostics,
}

/// Assignments that act on a face or the whole body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Support,
    Force,
    Pressure,
    Gravity,
}

impl Kind {
    const LOADS: [Self; 3] = [Self::Force, Self::Pressure, Self::Gravity];

    fn name(self) -> &'static str {
        match self {
            Self::Support => "Support",
            Self::Force => "Force",
            Self::Pressure => "Pressure",
            Self::Gravity => "Gravity",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Support => Icon::Support,
            Self::Force => Icon::Force,
            Self::Pressure => Icon::Pressure,
            Self::Gravity => Icon::Gravity,
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Self::Support => "Hold a face fixed or along chosen axes",
            Self::Force => "Spread a total force over a face",
            Self::Pressure => "Push or pull on a face at right angles",
            Self::Gravity => "Accelerate the whole body",
        }
    }
}

struct Display {
    view: View,
    convergence_axis: results::Axis,
    balance: results::Balance,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            view: View::default(),
            convergence_axis: results::Axis::Iteration,
            balance: results::Balance::Force,
        }
    }
}

struct Panels {
    browser_open: bool,
    browser_width: f32,
    inspector_width: f32,
}

impl Default for Panels {
    fn default() -> Self {
        Self {
            browser_open: true,
            browser_width: 226.0,
            inspector_width: 296.0,
        }
    }
}

pub struct Desktop {
    doc: Document,
    viewport: Viewport,
    display: Display,
    panels: Panels,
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
        theme::install(ctx);
        let study = Study::default();
        let mut app = Self {
            geometry: study.geometry.clone(),
            settings: study.mesh.clone(),
            doc: Document::new(study, "Cantilever".into(), None, 0),
            viewport: Viewport::default(),
            display: Display::default(),
            panels: Panels::default(),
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

    /// A second click on an open panel's own command closes it.
    fn toggle(&mut self, tab: Tab) {
        self.go(if self.tab == tab { Tab::Closed } else { tab });
    }

    fn has_draft(&self) -> bool {
        self.geometry != self.doc.study.geometry
            || self.settings != self.doc.study.mesh
            || self.edit.as_ref().is_some_and(Edit::touched)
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

    fn deselect(&mut self) {
        self.doc.selected = None;
        self.doc.probe = None;
        if self.tab == Tab::Faces {
            self.go(Tab::Closed);
        }
    }

    fn edit(&mut self, mut entry: Entry, index: Option<usize>) {
        self.doc.selected = entry.face_mut().filter(|id| !id.is_empty()).cloned();
        self.doc.probe = None;
        self.go(Tab::Edit);
        self.edit = Some(Edit::new(entry, index));
    }

    fn add(&mut self, kind: Kind) {
        let face = self.doc.selected.clone().unwrap_or_default();
        let entry = match kind {
            Kind::Support => Entry::Support(Constraint {
                face,
                lock: [true; 3],
            }),
            Kind::Force => Entry::Load(Load::Force {
                face,
                total_n: [0.0, 0.0, -500.0],
            }),
            Kind::Pressure => Entry::Load(Load::Pressure { face, mpa: 1.0 }),
            Kind::Gravity => Entry::Load(Load::Gravity {
                acceleration_m_s2: [0.0, 0.0, -9.80665],
            }),
        };
        self.edit(entry, None);
    }

    /// The cut stays on while other panels are open. Its command shows the
    /// panel first and removes the cut from there.
    fn toggle_section(&mut self) {
        if self.viewport.sectioned() && self.tab == Tab::Section {
            self.viewport.set_section(false);
            self.go(Tab::Closed);
        } else {
            self.viewport.set_section(true);
            self.go(Tab::Section);
        }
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
                if self.display.view.auto_warp {
                    self.display.view.warp = self.auto_scale();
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
                if matches!(self.tab, Tab::Edit | Tab::Faces) {
                    self.go(Tab::Closed);
                }
                self.viewport.fit();
                // A file normally stops after meshing. The built-in example
                // already starts its own solve when the mesh is installed.
                if self.launch.is_some() && self.doc.job.is_none() {
                    self.solve();
                }
            }
            Some(Change::Solved) if self.display.view.auto_warp => {
                self.display.view.warp = self.auto_scale();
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

    fn canvas(&mut self, ui: &mut Ui, free: Rect) {
        if self.doc.mesh().is_none() {
            self.empty_canvas(ui, free);
            return;
        }
        // Show an assignment on the part while it is still being edited.
        let draft = self.edit.as_ref().map(|edit| {
            let mut study = self.doc.study.clone();
            edit.clone().commit(&mut study, false);
            study
        });
        let auto_warp = self.auto_scale();
        let scene = scene(&self.doc, draft.as_ref(), auto_warp);
        match self.viewport.show(ui, scene, &mut self.display.view, free) {
            Some(Click::Surface(hit)) => {
                if self.doc.pick(hit) {
                    self.face_selected();
                }
            }
            Some(Click::Background) if self.edit.is_none() && !self.has_draft() => self.deselect(),
            _ => {}
        }
    }

    fn empty_canvas(&mut self, ui: &mut Ui, free: Rect) {
        let c = theme::of(ui);
        let mut fill = Mesh::default();
        let r = ui.max_rect();
        for (at, color) in [
            (r.left_top(), c.canvas[0]),
            (r.right_top(), c.canvas[0]),
            (r.right_bottom(), c.canvas[1]),
            (r.left_bottom(), c.canvas[1]),
        ] {
            fill.colored_vertex(at, color);
        }
        fill.add_triangle(0, 1, 2);
        fill.add_triangle(0, 2, 3);
        ui.painter().add(fill);
        let body = Rect::from_center_size(free.center(), vec2(free.width().min(280.0), 130.0));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.vertical_centered(|ui| {
                if let Some(job) = &self.doc.job {
                    ui.add(Spinner::new().size(26.0).color(c.mark));
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("{} {}", job.phase, self.doc.name)).heading());
                } else {
                    ui.heading("This study has no mesh yet");
                    note(ui, "Mesh the part to pick faces, add loads and solve.");
                    ui.add_space(4.0);
                    if primary(ui, "Build mesh").clicked() {
                        self.remesh();
                    }
                    if self.doc.error.is_some() && ui.link("See what went wrong").clicked() {
                        self.go(Tab::Diagnostics);
                    }
                }
            });
        });
    }

    /// Lay out the floating panels and return the canvas between them.
    fn floating(&mut self, ctx: &Context, canvas: Rect) -> Rect {
        const GAP: f32 = 8.0;
        let compact = canvas.width() < 1000.0;
        let limit = |width: f32, low: f32, share: f32| {
            width.clamp(low, (canvas.width() * share).clamp(low, 440.0))
        };
        let left = limit(
            self.panels.browser_width - if compact { 24.0 } else { 0.0 },
            186.0,
            0.26,
        );
        let right = limit(
            self.panels.inspector_width - if compact { 26.0 } else { 0.0 },
            262.0,
            0.36,
        );
        // Collapsed, the browser is just the name of the study.
        let left = if self.panels.browser_open {
            left
        } else {
            158.0
        };
        let height = canvas.height() - 2.0 * GAP;

        let c = theme::palette(&ctx.style().visuals);
        let panel = |id: &'static str, at: Pos2| {
            Area::new(Id::new(id))
                .order(Order::Middle)
                .fixed_pos(at)
                .constrain(false)
                .movable(false)
        };
        let browser = canvas.min + Vec2::splat(GAP);
        panel("browser", browser).show(ctx, |ui| {
            theme::floating(c).show(ui, |ui| {
                ui.set_width(left - 2.0);
                // An area starts from its last size. Let the content grow again.
                ui.set_max_height(height);
                self.browser(ui, height);
            });
        });
        let open = self.tab != Tab::Closed;
        if open {
            let at = pos2(canvas.right() - GAP - right, canvas.top() + GAP);
            panel("inspector", at).show(ctx, |ui| {
                theme::floating(c).show(ui, |ui| {
                    ui.set_width(right - 2.0);
                    ui.set_max_height(height);
                    self.inspector(ui, height);
                });
            });
            if let Some(delta) = splitter(ctx, "inspector edge", at.x, canvas.y_range()) {
                self.panels.inspector_width =
                    (right - delta).clamp(262.0, 440.0) + if compact { 26.0 } else { 0.0 };
            }
        }
        if self.panels.browser_open {
            let x = browser.x + left;
            if let Some(delta) = splitter(ctx, "browser edge", x, canvas.y_range()) {
                self.panels.browser_width =
                    (left + delta).clamp(186.0, 440.0) + if compact { 24.0 } else { 0.0 };
            }
        }

        // The model makes way for a panel instead of ending up underneath it.
        let ease = |id: &str, target: f32| {
            let time = theme::duration(ctx);
            if time == 0.0 {
                return target;
            }
            ctx.animate_value_with_time(Id::new(id), target, time)
        };
        let right = if open { right + GAP } else { 0.0 };
        let mut free = canvas;
        free.min.x += ease("left inset", left + GAP);
        free.max.x -= ease("right inset", right);
        free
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
            self.dropped(ctx);
        }
        let c = theme::palette(&ctx.style().visuals);
        let bar = |margin| {
            Frame::new()
                .fill(c.chrome)
                .inner_margin(Margin::symmetric(margin, 0))
        };
        TopBottomPanel::top("ribbon")
            .exact_height(60.0)
            .frame(bar(8))
            .show(ctx, |ui| self.ribbon(ui));
        TopBottomPanel::bottom("status")
            .exact_height(27.0)
            .frame(bar(12))
            .show(ctx, |ui| self.status(ui));
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
            let free = self.floating(ctx, ui.max_rect());
            self.canvas(ui, free);
        });
        self.dialog(ctx);
        if self.doc.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
        self.finish_launch(ctx, generation);
    }
}

fn scene<'a>(doc: &'a Document, draft: Option<&'a Study>, auto_warp: f64) -> Scene<'a> {
    Scene {
        mesh: doc.mesh().unwrap(),
        solution: doc.solution.as_deref(),
        study: &doc.study,
        marked: draft.unwrap_or(&doc.study),
        generation: doc.generation,
        selected: doc.face_index(),
        auto_warp,
    }
}

/// An invisible strip along a panel's edge. Returns the drag in points.
fn splitter(ctx: &Context, id: &str, x: f32, y: Rangef) -> Option<f32> {
    let rect = Rect::from_x_y_ranges(x - 4.0..=x + 4.0, y.shrink(14.0));
    let response = Area::new(Id::new(id))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .movable(false)
        .show(ctx, |ui| ui.allocate_rect(rect, Sense::drag()))
        .inner;
    let hot = response.hovered() || response.dragged();
    if hot {
        ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
        let c = theme::palette(&ctx.style().visuals);
        ctx.layer_painter(response.layer_id)
            .vline(x, rect.y_range(), theme::stroke(2.0, c.mark));
    }
    response.dragged().then(|| response.drag_delta().x)
}

impl eframe::App for Desktop {
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        if self.launch.as_ref().is_some_and(launch::Launch::capturing) {
            // Keep the requested study and view stable, including hover popups.
            input
                .events
                .retain(|e| matches!(e, Event::Screenshot { .. }));
            // File drops bypass the event list and can start a different study.
            input.dropped_files.clear();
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
