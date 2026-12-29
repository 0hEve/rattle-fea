//! One panel at a time beside the model, no taller than its content.
use super::*;
use rattle_core::{Face, FaceSize, Mesh, MAX_FACE_SIZES, MAX_NODES, V3};
use std::path::Path;
use theme::{bold, BODY};

fn display_path<'a>(path: &'a Path, study: Option<&Path>) -> &'a Path {
    study
        .and_then(Path::parent)
        .and_then(|folder| path.strip_prefix(folder).ok())
        .unwrap_or_else(|| Path::new(path.file_name().unwrap_or_default()))
}

fn file_label(ui: &mut Ui, path: &Path, study: Option<&Path>) {
    ui.add(Label::new(display_path(path, study).to_string_lossy()).truncate())
        .on_hover_text(path.display().to_string());
}

pub(super) fn split_stl_planes(ui: &mut Ui, enabled: &mut bool) {
    ui.checkbox(enabled, "Separate flat STL faces")
        .on_hover_text("Keep flat seats and loading faces separate from adjoining fillets. Recheck face selections after meshing.");
}

impl Desktop {
    fn panel_title(&self) -> (Icon, &'static str) {
        match self.tab {
            Tab::Closed => unreachable!(),
            Tab::Study => (Icon::Study, "Study"),
            Tab::Geometry => (Icon::Block, "Geometry"),
            Tab::Material => (Icon::Material, "Material"),
            Tab::Mesh => (Icon::Mesh, "Mesh"),
            Tab::Faces => (Icon::Face, "Faces"),
            Tab::Edit => match &self.edit.as_ref().unwrap().entry {
                Entry::Support(_) => (Icon::Support, "Support"),
                Entry::Load(Load::Force { .. }) => (Icon::Force, "Force"),
                Entry::Load(Load::Pressure { .. }) => (Icon::Pressure, "Pressure"),
                Entry::Load(Load::Gravity { .. }) => (Icon::Gravity, "Gravity"),
            },
            Tab::Results => (Icon::Results, "Results"),
            Tab::Section => (Icon::Section, "Section"),
            Tab::Diagnostics => (Icon::Warning, "Diagnostics"),
        }
    }

    pub(super) fn inspector(&mut self, ui: &mut Ui, height: f32) {
        let c = theme::of(ui);
        let (icon, title) = self.panel_title();
        let mut close = false;
        ui.spacing_mut().item_spacing.y = 0.0;
        Frame::new()
            .inner_margin(Margin {
                left: 12,
                right: 5,
                top: 5,
                bottom: 4,
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(28.0);
                    glyph(ui, icon, c.ink);
                    ui.label(RichText::new(title).font(bold(15.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let tip = if self.has_draft() {
                            "Discard these changes"
                        } else {
                            "Close (Esc)"
                        };
                        close = tool(ui, Icon::Close, tip, false).clicked();
                    });
                });
            });
        let y = ui.min_rect().bottom();
        ui.painter()
            .hline(ui.min_rect().x_range(), y, theme::stroke(1.0, c.line));
        scroll(ui, ("inspector", self.tab), height - 40.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            Frame::new()
                .inner_margin(Margin {
                    left: 14,
                    right: 14,
                    top: 11,
                    bottom: 14,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.has_draft() {
                        if let Some(err) = &self.doc.error {
                            callout(ui, Icon::Warning, c.bad, err);
                        }
                    }
                    match self.tab {
                        Tab::Closed => {}
                        Tab::Study => self.study(ui),
                        Tab::Geometry => self.geometry(ui),
                        Tab::Material => self.material(ui),
                        Tab::Mesh => self.mesh(ui),
                        Tab::Faces => self.faces(ui),
                        Tab::Edit => self.assignment(ui),
                        Tab::Results => self.results(ui),
                        Tab::Section => self.section(ui),
                        Tab::Diagnostics => self.diagnostics(ui),
                    }
                });
        });
        if close {
            // Unapplied settings and edits are dropped, as with Revert.
            self.go(Tab::Closed);
            self.doc.selected = None;
            self.doc.probe = None;
        }
    }

    fn study(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        ui.label(RichText::new(&self.doc.name).font(bold(BODY)));
        match &self.doc.path {
            Some(path) => file_label(ui, path, None),
            None => note(ui, "Not saved yet"),
        }
        note(
            ui,
            "Linear static analysis of one solid, for small displacements in an elastic material.",
        );
        let s = &self.doc.study;
        if !matches!(s.geometry, Geometry::Block { .. }) && self.doc.has_face_assignments() {
            callout(
                ui,
                Icon::Warning,
                c.warn,
                "Check that each support and load is still on the face you expect before solving.",
            );
        }
        heading(ui, "Solver");
        let mut changed = false;
        let s = &mut self.doc.study.solver;
        changed |= input(
            ui,
            "Relative tolerance",
            value_field(&mut s.relative_tolerance)
                .range(1e-14..=1e-2)
                .speed(1e-10)
                .max_decimals(14)
                .custom_formatter(|n, _| format!("{n:.2e}")),
        );
        changed |= input(
            ui,
            "Iteration limit",
            count_field(&mut s.max_iterations)
                .range(1..=usize::MAX)
                .speed(10.0),
        );
        if changed {
            self.doc.inputs_changed();
        }
        heading(ui, "Units");
        tight(ui, |ui| {
            for (quantity, unit) in [
                ("Length", "mm"),
                ("Force", "N"),
                ("Stress and pressure", "MPa"),
                ("Density", "kg/m³"),
                ("Acceleration", "m/s²"),
            ] {
                detail(ui, quantity, unit);
            }
        });
    }

    fn geometry(&mut self, ui: &mut Ui) {
        match &mut self.geometry {
            Geometry::Block { size_mm } => {
                ui.label(RichText::new("Block").font(bold(BODY)));
                components(ui, size_mm, 0.1, true, "mm");
                note(
                    ui,
                    "One corner sits at the origin. The block extends along +X, +Y and +Z.",
                );
            }
            Geometry::Step { path } => {
                ui.label(RichText::new("STEP solid").font(bold(BODY)));
                file_label(ui, path, self.doc.path.as_deref());
                note(ui, "The file’s own length units are converted to mm.");
            }
            Geometry::Stl { path, scale_to_mm } => {
                ui.label(RichText::new("STL solid").font(bold(BODY)));
                file_label(ui, path, self.doc.path.as_deref());
                input(
                    ui,
                    "One source unit",
                    value_field(scale_to_mm)
                        .speed(0.01)
                        .max_decimals(10)
                        .suffix(" mm"),
                );
            }
        }
        // An unchanged part has nothing to apply. Remeshing lives under Mesh.
        if self.has_draft() || self.doc.mesh().is_none() {
            self.mesh_actions(ui);
        }
        if let Some(m) = &self.doc.meshed {
            heading(ui, "As meshed");
            let s = &m.stats;
            let size = browser::extent(s);
            let mass = s.volume_mm3 * 1e-9 * self.doc.study.material.density_kg_m3;
            tight(ui, |ui| {
                detail(ui, "Size", format!("{} mm", size.join(" × ")));
                detail(ui, "Volume", format!("{} mm³", number(s.volume_mm3)));
                detail(ui, "Mass", format!("{} kg", number(mass)));
                detail(ui, "Lowest corner", vector(s.min_mm));
                detail(ui, "Highest corner", vector(s.max_mm));
                detail(ui, "Faces", count(m.mesh.faces.len()));
            });
        }
    }

    fn mesh(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        ui.add_enabled_ui(s.divisions.is_none(), |ui| {
            input(
                ui,
                "Target size",
                value_field(&mut s.size_mm)
                    .speed(0.05)
                    .max_decimals(8)
                    .suffix(" mm"),
            );
        });
        if let Geometry::Block { size_mm } = self.geometry {
            let mut custom = s.divisions.is_some();
            if ui.checkbox(&mut custom, "Set divisions by axis").changed() {
                s.divisions =
                    custom.then(|| size_mm.map(|n| (n / s.size_mm).ceil().max(1.0) as usize));
            }
            if let Some(divisions) = &mut s.divisions {
                for (value, axis) in divisions.iter_mut().zip(AXES) {
                    input(
                        ui,
                        &format!("Cells along {axis}"),
                        value_field(value).range(1..=MAX_NODES),
                    );
                }
            }
        } else {
            let mut min = s.min_size_mm.is_some();
            if ui.checkbox(&mut min, "Set minimum target").changed() {
                s.min_size_mm = min.then_some(s.size_mm * 0.25);
            }
            if let Some(v) = &mut s.min_size_mm {
                input(
                    ui,
                    "Min. target",
                    value_field(v).speed(0.01).max_decimals(8).suffix(" mm"),
                );
                note(ui, "Edges can be shorter. Check the measured range below.");
            }
            input(
                ui,
                "Curvature samples",
                value_field(&mut s.curvature_samples).suffix(" / turn"),
            );
            if matches!(self.geometry, Geometry::Stl { .. }) {
                input(
                    ui,
                    "Feature angle",
                    value_field(&mut s.feature_angle_deg).speed(0.5).suffix("°"),
                );
                split_stl_planes(ui, &mut s.split_stl_planes);
            }
            ui.checkbox(&mut s.optimize, "Optimize mesh");
        }
        input(
            ui,
            "Node limit",
            count_field(&mut s.max_nodes)
                .range(1..=MAX_NODES)
                .speed(100.0),
        );
        if !matches!(self.geometry, Geometry::Block { .. }) && !self.face_ids_changed() {
            ui.add_enabled_ui(self.doc.job.is_none(), |ui| self.face_sizing(ui));
        }
        self.mesh_actions(ui);
        if let Some(m) = &self.doc.meshed {
            heading(ui, "Current mesh");
            let s = &m.stats;
            tight(ui, |ui| {
                detail(ui, "Nodes", count(s.nodes));
                detail(ui, "Linear tetrahedra", count(s.elements));
                detail(ui, "Surface triangles", count(s.triangles));
                detail(ui, "Shortest edge", format!("{} mm", number(s.min_edge_mm)));
                detail(ui, "Longest edge", format!("{} mm", number(s.max_edge_mm)));
                ui.scope(|ui| {
                    detail(ui, "Lowest quality", number(s.min_quality));
                    detail(ui, "Mean quality", number(s.mean_quality));
                })
                .response
                .on_hover_text("Mean ratio of each tetrahedron. A regular one scores 1.");
            });
        }
    }

    fn face_sizing(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        heading(ui, "Local face sizing");
        let current = self.doc.selected.as_deref().unwrap_or_default();
        let mut selected = self
            .doc
            .mesh()
            .and_then(|mesh| face_list(ui, mesh, current, &mut self.filter));
        // Keep saved sizes accessible even if a stale face ID prevented meshing.
        if !self.settings.face_sizes.is_empty() {
            ScrollArea::vertical()
                .id_salt("sized faces")
                .max_height(90.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for local in &self.settings.face_sizes {
                            let label = format!("{} · {} mm", local.face, number(local.size_mm));
                            if ui.selectable_label(local.face == current, label).clicked() {
                                selected = Some(local.face.clone());
                            }
                        }
                    });
                });
        }
        if let Some(id) = selected {
            self.select_face(id);
        }
        let Some(face) = self.doc.selected.as_deref() else {
            note(
                ui,
                if self.doc.mesh().is_some() {
                    "Click a face on the part to refine the mesh around it."
                } else if !self.settings.face_sizes.is_empty() {
                    "Choose a saved size to edit or remove it."
                } else {
                    "Build a mesh to choose a face."
                },
            );
            return;
        };
        let s = &mut self.settings;
        if let Some(i) = s.face_sizes.iter().position(|local| local.face == face) {
            let local = &mut s.face_sizes[i];
            ui.push_id(face, |ui| {
                let length = |v| {
                    value_field(v)
                        .speed(0.01)
                        .max_decimals(12)
                        .range(1e-9..=1e9)
                        .suffix(" mm")
                };
                input(ui, "Face size", length(&mut local.size_mm));
                input(ui, "Distance", length(&mut local.distance_mm));
            });
            if local.size_mm >= s.size_mm || local.size_mm < s.min_size_mm.unwrap_or(0.0) {
                callout(
                    ui,
                    Icon::Warning,
                    c.warn,
                    "Use a face size below the target and at or above the minimum.",
                );
            }
            note(
                ui,
                "Spacing returns to the target at this distance. Overlaps use the smallest size.",
            );
            if secondary(ui, "Remove sizing").clicked() {
                s.face_sizes.remove(i);
            }
        } else if self.doc.face_index().is_some() {
            let min = s.min_size_mm.unwrap_or(0.0).max(1e-9);
            if s.face_sizes.len() >= MAX_FACE_SIZES {
                note(
                    ui,
                    format!("Up to {MAX_FACE_SIZES} faces can have local sizing."),
                );
            } else if min >= s.size_mm || min > 1e9 {
                callout(
                    ui,
                    Icon::Warning,
                    c.warn,
                    "Leave room between the minimum and target sizes.",
                );
            } else if secondary(ui, &format!("Add sizing for {face}")).clicked() {
                s.face_sizes.push(FaceSize {
                    face: face.to_owned(),
                    size_mm: (s.size_mm * 0.25).clamp(min, 1e9),
                    distance_mm: (s.size_mm * 2.0).clamp(1e-9, 1e9),
                });
            }
        }
    }

    fn mesh_actions(&mut self, ui: &mut Ui) {
        if self.face_ids_changed() && !self.settings.face_sizes.is_empty() {
            callout(
                ui,
                Icon::Warning,
                theme::of(ui).warn,
                "Remeshing will clear local face sizes because face IDs may change.",
            );
        }
        let label = if self.has_draft() {
            "Apply and mesh"
        } else if self.doc.mesh().is_some() {
            "Remesh"
        } else {
            "Build mesh"
        };
        ui.add_space(6.0);
        ui.add_enabled_ui(self.doc.job.is_none(), |ui| {
            ui.horizontal(|ui| {
                let remesh = if self.has_draft() || self.doc.mesh().is_none() {
                    primary(ui, label)
                } else {
                    secondary(ui, label)
                };
                if remesh.clicked() {
                    self.remesh();
                }
                if self.has_draft() && secondary(ui, "Revert").clicked() {
                    self.settings = self.doc.study.mesh.clone();
                    self.geometry = self.doc.study.geometry.clone();
                }
            });
        });
    }

    fn material(&mut self, ui: &mut Ui) {
        let mats = rattle_core::materials();
        let m = &mut self.doc.study.material;
        let before = m.clone();
        let label = mats.iter().find(|x| *x == m).map_or("Custom", |x| &x.name);
        combo(ui, "material", label).show_ui(ui, |ui| {
            for preset in &mats {
                if ui.selectable_label(preset == m, &preset.name).clicked() {
                    *m = preset.clone();
                }
            }
            if ui.selectable_label(label == "Custom", "Custom").clicked() {
                m.name = "Custom".into();
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").color(theme::of(ui).dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(&mut m.name)
                        .desired_width(ui.available_width() - 28.0)
                        .margin(Margin::symmetric(8, 5)),
                );
            });
        });
        input(
            ui,
            "Young’s modulus",
            value_field(&mut m.young_mpa)
                .speed(100.0)
                .max_decimals(6)
                .suffix(" MPa"),
        );
        input(
            ui,
            "Poisson’s ratio",
            value_field(&mut m.poisson).speed(0.001).max_decimals(8),
        );
        input(
            ui,
            "Density",
            value_field(&mut m.density_kg_m3)
                .speed(1.0)
                .max_decimals(6)
                .suffix(" kg/m³"),
        );
        let mut has_yield = m.yield_mpa.is_some();
        if ui
            .checkbox(&mut has_yield, "Reference yield strength")
            .changed()
        {
            m.yield_mpa = has_yield.then_some(250.0);
        }
        if let Some(yield_mpa) = &mut m.yield_mpa {
            input(
                ui,
                "Yield",
                value_field(yield_mpa)
                    .speed(0.5)
                    .max_decimals(6)
                    .suffix(" MPa"),
            );
        }
        note(
            ui,
            "The material is isotropic and applies to this study only. Verify the values for your grade and condition.",
        );
        if *m != before {
            self.doc.inputs_changed();
        }
    }

    fn faces(&mut self, ui: &mut Ui) {
        let Some(mesh) = self.doc.mesh() else {
            note(ui, "Build a mesh to inspect faces.");
            return;
        };
        let face = self.doc.selected.as_deref().unwrap_or_default();
        if let Some(id) = face_list(ui, mesh, face, &mut self.filter) {
            self.select_face(id);
        }
        let Some(index) = self.doc.face_index() else {
            note(
                ui,
                "Click a face on the part. The point you click also reads the nearest node and its element.",
            );
            return;
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let width = (ui.available_width() - 10.0) / 3.0;
            for kind in [Kind::Support, Kind::Force, Kind::Pressure] {
                if action(ui, kind.icon(), kind.name(), width)
                    .on_hover_text(kind.tip())
                    .clicked()
                {
                    self.add(kind);
                }
            }
        });
        self.probe(ui);
        let face = &self.doc.mesh().unwrap().faces[index];
        face_details(ui, face);
    }

    fn assignment(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        let edit = self.edit.as_mut().unwrap();
        let mut valid = true;
        let mut normal = None;
        if let Some(face) = edit.entry.face_mut() {
            if let Some(data) = &self.doc.meshed {
                if let Some(id) = face_list(ui, &data.mesh, face, &mut self.filter) {
                    face.clone_from(&id);
                    self.doc.selected = Some(id);
                    self.doc.probe = None;
                }
                if let Ok(index) = data.mesh.face_index(face) {
                    let face = &data.mesh.faces[index];
                    let [x, y, z] = face.normal;
                    normal = (x.hypot(y).hypot(z) > 0.999).then_some(face.normal);
                    detail(ui, "Area", format!("{} mm²", number(face.area_mm2)));
                } else {
                    valid = false;
                    if !face.is_empty() {
                        callout(ui, Icon::Warning, c.bad, &format!("Missing face {face}"));
                    }
                    note(ui, "Click a face on the part, or choose one by ID.");
                }
            } else {
                valid = false;
                note(ui, "Build a mesh to choose a face.");
            }
        }
        match &mut edit.entry {
            Entry::Support(s) => {
                heading(ui, "Hold in place along");
                ui.horizontal(|ui| {
                    for (i, (lock, axis)) in s.lock.iter_mut().zip(AXES).enumerate() {
                        ui.checkbox(lock, RichText::new(axis).font(bold(BODY)).color(c.axes[i]));
                        ui.add_space(6.0);
                    }
                    if s.lock != [true; 3] && ui.link("All").clicked() {
                        s.lock = [true; 3];
                    }
                });
                if !s.lock.contains(&true) {
                    valid = false;
                    callout(ui, Icon::Warning, c.warn, "Hold at least one axis.");
                }
                note(
                    ui,
                    "The face cannot move along checked global axes. It can slide along the others.",
                );
            }
            Entry::Load(Load::Force { total_n, .. }) => {
                heading(ui, "Total force");
                components(ui, total_n, 1.0, false, "N");
                let [x, y, z] = *total_n;
                let size = x.hypot(y).hypot(z);
                detail(ui, "Magnitude", format!("{} N", number(size)));
                valid &= size != 0.0;
                ui.horizontal(|ui| {
                    if ui.button("Reverse").clicked() {
                        *total_n = total_n.map(|n| if n == 0.0 { 0.0 } else { -n });
                    }
                    let aim = ui
                        .add_enabled(normal.is_some() && size > 0.0, Button::new("Into the face"));
                    if aim
                        .on_hover_text("Point the same magnitude straight into the face")
                        .on_disabled_hover_text("Choose a flat face first")
                        .clicked()
                    {
                        // Clear round-off so an axis-aligned face gives whole numbers.
                        *total_n = normal.unwrap().map(|n| {
                            let v = -n * size;
                            if v.abs() < size * 1e-9 {
                                0.0
                            } else if (v.abs() - size).abs() < size * 1e-9 {
                                size.copysign(v)
                            } else {
                                v
                            }
                        });
                    }
                });
                note(ui, "Spread over the face by area, in global directions.");
            }
            Entry::Load(Load::Pressure { mpa, .. }) => {
                ui.add_space(4.0);
                input(
                    ui,
                    "Pressure",
                    value_field(mpa).speed(0.01).max_decimals(10).suffix(" MPa"),
                );
                valid &= *mpa != 0.0;
                note(ui, "Positive pushes into the face. Negative pulls outward.");
            }
            Entry::Load(Load::Gravity { acceleration_m_s2 }) => {
                components(ui, acceleration_m_s2, 0.01, false, "m/s²");
                valid &= acceleration_m_s2.iter().any(|n| *n != 0.0);
                note(ui, "Acts on the whole body through the material’s density.");
            }
        }
        ui.add_space(6.0);
        let existing = edit.index.is_some();
        let mut delete = false;
        let mut apply = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            apply = ui
                .add_enabled_ui(valid, |ui| {
                    primary(ui, if existing { "Apply" } else { "Add" })
                })
                .inner
                .clicked();
            cancel = secondary(ui, "Cancel").clicked();
            if existing {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    delete = destructive(ui, "Delete").clicked();
                });
            }
        });
        if delete || (apply && edit.changed(&self.doc.study)) {
            self.edit
                .take()
                .unwrap()
                .commit(&mut self.doc.study, delete);
            self.doc.inputs_changed();
        }
        if delete || apply || cancel {
            // The next pick should start fresh instead of loading a held face.
            self.go(Tab::Closed);
            self.doc.selected = None;
            self.doc.probe = None;
        }
    }

    fn section(&mut self, ui: &mut Ui) {
        if self.doc.mesh().is_none() {
            note(ui, "Build a mesh to cut a section.");
            return;
        }
        let scene = scene(&self.doc, None, 1.0);
        self.viewport.section_panel(ui, &scene);
        if !self.viewport.sectioned() {
            self.go(Tab::Closed);
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        if let Some(error) = &self.doc.error {
            callout(ui, Icon::Warning, c.bad, error);
            if secondary(ui, "Copy error").clicked() {
                ui.ctx().copy_text(error.clone());
            }
            ui.add_space(4.0);
        }
        for warning in self.doc.warnings() {
            callout(ui, Icon::Warning, c.warn, warning);
        }
        if !self.doc.warnings().is_empty() {
            note(
                ui,
                "Check face assignments and units. Refine the mesh to see whether peaks near restraints and sharp edges settle.",
            );
            ui.add_space(4.0);
            if secondary(ui, "Mesh settings").clicked() {
                self.go(Tab::Mesh);
            }
        } else if self.doc.error.is_none() {
            ui.horizontal(|ui| {
                glyph(ui, Icon::Check, c.good);
                ui.label("Nothing to review.");
            });
        }
    }
}

/// Rows of facts read as one block.
fn tight(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
}

fn face_list(ui: &mut Ui, mesh: &Mesh, current: &str, filter: &mut String) -> Option<String> {
    let mut selected = None;
    let label = if current.is_empty() {
        "Choose face…"
    } else {
        current
    };
    combo(ui, "face", label)
        .height(300.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.add(
                TextEdit::singleline(filter)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(8, 5))
                    .hint_text("Filter by face ID"),
            );
            let faces: Vec<_> = mesh
                .faces
                .iter()
                .filter(|f| f.id.contains(filter.as_str()))
                .collect();
            if faces.is_empty() {
                note(ui, "No matching faces");
            }
            ScrollArea::vertical().max_height(225.0).show_rows(
                ui,
                25.0,
                faces.len(),
                |ui, range| {
                    for f in &faces[range] {
                        let label = format!("{}    {} mm²", f.id, number(f.area_mm2));
                        if ui.selectable_label(current == f.id, label).clicked() {
                            selected = Some(f.id.clone());
                            filter.clear();
                            ui.close();
                        }
                    }
                },
            );
        });
    selected
}

fn face_details(ui: &mut Ui, f: &Face) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| heading(ui, &format!("Face {}", f.id)));
        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
            if tool(ui, Icon::Copy, "Copy face ID", false).clicked() {
                ui.ctx().copy_text(f.id.clone());
            }
        });
    });
    let mm = |v: V3| format!("{} mm", vector(v));
    tight(ui, |ui| {
        detail(ui, "Area", format!("{} mm²", number(f.area_mm2)));
        detail(ui, "Mean normal", vector(f.normal));
        detail(ui, "Center", mm(f.center_mm));
        detail(ui, "Lowest corner", mm(f.min_mm));
        detail(ui, "Highest corner", mm(f.max_mm));
        detail(ui, "Triangles", count(f.triangles));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_labels_only_reveal_the_project_relative_path() {
        let project = Path::new("workspace").join("models").join("study.json");
        let body = project.with_file_name("parts").join("body.step");
        assert_eq!(
            display_path(&body, Some(&project)),
            Path::new("parts").join("body.step")
        );
        assert_eq!(display_path(&project, None), Path::new("study.json"));
        let outside = Path::new("separate").join("source").join("part.stl");
        assert_eq!(
            display_path(&outside, Some(&project)),
            Path::new("part.stl")
        );
    }
}
