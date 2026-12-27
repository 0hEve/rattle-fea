use super::*;
use rattle_core::{Face, FaceSize, Mesh, MAX_FACE_SIZES, MAX_NODES, V3};
use std::path::Path;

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
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let title = match self.tab {
            Tab::Study => "Static study",
            Tab::Geometry => "Geometry",
            Tab::Material => "Material",
            Tab::Mesh => "Mesh",
            Tab::Faces => "Face inspection",
            Tab::Edit => self.edit.as_ref().unwrap().entry.title(),
            Tab::Results => "Results",
            Tab::Diagnostics => "Diagnostics",
        };
        if commands::panel_title(ui, title, (self.tab == Tab::Edit).then_some(Icon::Close)) {
            self.go(Tab::Faces);
        }
        ScrollArea::vertical()
            .id_salt(("properties", self.tab))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin::symmetric(14, 14))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if self.has_draft() {
                            if let Some(err) = &self.doc.error {
                                ui.colored_label(RED, err);
                            }
                        }
                        match self.tab {
                            Tab::Study => self.study(ui),
                            Tab::Geometry => self.geometry(ui),
                            Tab::Material => self.material(ui),
                            Tab::Mesh => self.mesh(ui),
                            Tab::Faces => self.faces(ui),
                            Tab::Edit => self.assignment(ui),
                            Tab::Results => self.results(ui),
                            Tab::Diagnostics => self.diagnostics(ui),
                        }
                    });
            });
    }

    fn study(&mut self, ui: &mut Ui) {
        ui.heading(&self.doc.name);
        ui.weak("Linear elastic · small displacement");
        if let Some(path) = &self.doc.path {
            file_label(ui, path, None);
        }
        section(ui, "Setup");
        let s = &self.doc.study;
        detail(ui, "Material", &s.material.name);
        detail(ui, "Supports", s.constraints.len());
        detail(ui, "Loads", s.loads.len());
        if let Some(m) = &self.doc.meshed {
            mesh_stats(ui, &m.stats);
        }
        if !matches!(s.geometry, Geometry::Block { .. }) && self.doc.has_face_assignments() {
            ui.colored_label(
                AMBER,
                "Check saved face assignments against the imported geometry before solving.",
            );
        }
        if ui.button("Inspect faces").clicked() {
            self.go(Tab::Faces);
        }
        section(ui, "Solver");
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
            value_field(&mut s.max_iterations)
                .range(1..=usize::MAX)
                .speed(10.0),
        );
        if changed {
            self.doc.inputs_changed();
        }
        section(ui, "Units");
        detail(ui, "Length", "mm");
        detail(ui, "Force", "N");
        detail(ui, "Stress and pressure", "MPa");
        detail(ui, "Density", "kg/m³");
        detail(ui, "Acceleration", "m/s²");
    }

    fn geometry(&mut self, ui: &mut Ui) {
        match &mut self.geometry {
            Geometry::Block { size_mm } => {
                ui.strong("Block dimensions · mm");
                axes(ui, size_mm, 0.1, true);
                ui.weak("The block starts at the origin and extends along the positive axes.");
            }
            Geometry::Step { path } => {
                ui.strong("STEP solid");
                file_label(ui, path, self.doc.path.as_deref());
                ui.weak("Source units converted to mm.");
            }
            Geometry::Stl { path, scale_to_mm } => {
                ui.strong("STL solid");
                file_label(ui, path, self.doc.path.as_deref());
                input(
                    ui,
                    "mm per source unit",
                    value_field(scale_to_mm).speed(0.01).max_decimals(10),
                );
            }
        }
        self.mesh_actions(ui);
        if let Some(m) = &self.doc.meshed {
            section(ui, "Current geometry");
            detail(ui, "Faces", count(m.mesh.faces.len()));
            detail(ui, "Volume · mm³", number(m.stats.volume_mm3));
            bounds(ui, m.stats.min_mm, m.stats.max_mm);
        }
    }

    fn mesh(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        ui.strong("Linear tetrahedra");
        ui.add_enabled_ui(s.divisions.is_none(), |ui| {
            input(
                ui,
                "Target size · mm",
                value_field(&mut s.size_mm).speed(0.05).max_decimals(8),
            );
        });
        if let Geometry::Block { size_mm } = self.geometry {
            let mut custom = s.divisions.is_some();
            if ui.checkbox(&mut custom, "Set divisions by axis").changed() {
                s.divisions =
                    custom.then(|| size_mm.map(|n| (n / s.size_mm).ceil().max(1.0) as usize));
            }
            if let Some(divisions) = &mut s.divisions {
                ui.columns(3, |cols| {
                    for ((col, value), axis) in cols.iter_mut().zip(divisions).zip(["X", "Y", "Z"])
                    {
                        col.label(axis);
                        col.add_sized(
                            [col.available_width(), 25.0],
                            value_field(value).range(1..=MAX_NODES),
                        );
                    }
                });
            }
        } else {
            let mut min = s.min_size_mm.is_some();
            if ui.checkbox(&mut min, "Set minimum target").changed() {
                s.min_size_mm = min.then_some(s.size_mm * 0.25);
            }
            if let Some(v) = &mut s.min_size_mm {
                input(
                    ui,
                    "Min. target · mm",
                    value_field(v).speed(0.01).max_decimals(8),
                );
                ui.weak("Edges can be shorter. Check the measured range under Current mesh.");
            }
            input(
                ui,
                "Curvature samples",
                value_field(&mut s.curvature_samples),
            );
            if matches!(self.geometry, Geometry::Stl { .. }) {
                input(
                    ui,
                    "Feature angle · °",
                    value_field(&mut s.feature_angle_deg).speed(0.5),
                );
                split_stl_planes(ui, &mut s.split_stl_planes);
            }
            ui.checkbox(&mut s.optimize, "Optimize mesh");
        }
        input(
            ui,
            "Node limit",
            value_field(&mut s.max_nodes)
                .range(1..=MAX_NODES)
                .speed(100.0),
        );
        if !matches!(self.geometry, Geometry::Block { .. }) && !self.face_ids_changed() {
            ui.add_enabled_ui(self.doc.job.is_none(), |ui| self.face_sizing(ui));
        }
        self.mesh_actions(ui);
        if let Some(m) = &self.doc.meshed {
            section(ui, "Current mesh");
            mesh_stats(ui, &m.stats);
            detail(ui, "Surface triangles", count(m.stats.triangles));
            detail(ui, "Shortest edge · mm", number(m.stats.min_edge_mm));
            detail(ui, "Longest edge · mm", number(m.stats.max_edge_mm));
            detail(ui, "Min. quality", number(m.stats.min_quality));
            detail(ui, "Mean quality", number(m.stats.mean_quality));
            ui.weak("Quality uses the tetrahedron mean ratio. A regular tetrahedron scores 1.");
        }
    }

    fn face_sizing(&mut self, ui: &mut Ui) {
        section(ui, "Local face sizing");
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
            ui.weak(if self.doc.mesh().is_some() {
                "Pick a surface in the viewport or choose a face above."
            } else if !self.settings.face_sizes.is_empty() {
                "Choose a saved size to edit or remove it."
            } else {
                "Build a mesh to choose a face."
            });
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
                };
                input(ui, "Face size · mm", length(&mut local.size_mm));
                input(ui, "Distance · mm", length(&mut local.distance_mm));
            });
            if local.size_mm >= s.size_mm || local.size_mm < s.min_size_mm.unwrap_or(0.0) {
                ui.colored_label(
                    AMBER,
                    "Use a face size below the target and at or above the minimum.",
                );
            }
            ui.weak("Spacing returns to the global target at this distance. Overlaps use the smallest size.");
            if ui.button("Remove sizing").clicked() {
                s.face_sizes.remove(i);
            }
        } else if self.doc.face_index().is_some() {
            let min = s.min_size_mm.unwrap_or(0.0).max(1e-9);
            if s.face_sizes.len() >= MAX_FACE_SIZES {
                ui.weak(format!(
                    "Up to {MAX_FACE_SIZES} faces can have local sizing."
                ));
            } else if min >= s.size_mm || min > 1e9 {
                ui.colored_label(AMBER, "Leave room between the minimum and target sizes.");
            } else if ui.button(format!("Add sizing for {face}")).clicked() {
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
            ui.colored_label(
                AMBER,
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
        ui.add_space(4.0);
        ui.add_enabled_ui(self.doc.job.is_none(), |ui| {
            ui.horizontal(|ui| {
                if primary(ui, label).clicked() {
                    self.remesh();
                }
                if self.has_draft() && ui.button("Revert").clicked() {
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
        ComboBox::from_id_salt("material")
            .width(ui.available_width())
            .truncate()
            .selected_text(label)
            .show_ui(ui, |ui| {
                for preset in &mats {
                    if ui.selectable_label(preset == m, &preset.name).clicked() {
                        *m = preset.clone();
                    }
                }
                if ui.selectable_label(label == "Custom", "Custom").clicked() {
                    m.name = "Custom".into();
                }
            });
        section(ui, "Isotropic properties");
        ui.label("Name");
        ui.add(TextEdit::singleline(&mut m.name).desired_width(f32::INFINITY));
        input(
            ui,
            "Young’s E · MPa",
            value_field(&mut m.young_mpa).speed(100.0).max_decimals(6),
        );
        input(
            ui,
            "Poisson’s ratio",
            value_field(&mut m.poisson).speed(0.001).max_decimals(8),
        );
        input(
            ui,
            "Density · kg/m³",
            value_field(&mut m.density_kg_m3).speed(1.0).max_decimals(6),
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
                "Yield · MPa",
                value_field(yield_mpa).speed(0.5).max_decimals(6),
            );
        }
        ui.weak("Editing a preset creates a custom material for this study. Verify the values for your grade and condition.");
        if *m != before {
            self.doc.inputs_changed();
        }
    }

    fn faces(&mut self, ui: &mut Ui) {
        let Some(mesh) = self.doc.mesh() else {
            ui.weak("Build a mesh to inspect faces.");
            return;
        };
        let face = self.doc.selected.as_deref().unwrap_or_default();
        if let Some(id) = face_list(ui, mesh, face, &mut self.filter) {
            self.select_face(id);
        }
        if let Some(index) = self.doc.face_index() {
            let face = &self.doc.mesh().unwrap().faces[index];
            face_details(ui, face);
            ui.horizontal_wrapped(|ui| {
                for (shape, label) in [
                    (Icon::Support, "Support"),
                    (Icon::Force, "Force"),
                    (Icon::Pressure, "Pressure"),
                ] {
                    if ui.button(label).clicked() {
                        self.add(shape);
                    }
                }
            });
            self.probe(ui);
        } else {
            ui.weak("Click a surface in the viewport or choose a face by ID. A viewport pick also probes the surface node and element.");
        }
    }

    fn assignment(&mut self, ui: &mut Ui) {
        let edit = self.edit.as_mut().unwrap();
        let mut valid = true;
        if let Some(face) = edit.entry.face_mut() {
            if let Some(data) = &self.doc.meshed {
                ui.label("Target face");
                if let Some(id) = face_list(ui, &data.mesh, face, &mut self.filter) {
                    face.clone_from(&id);
                    self.doc.selected = Some(id);
                    self.doc.probe = None;
                }
                if let Ok(index) = data.mesh.face_index(face) {
                    detail(ui, "Area · mm²", number(data.mesh.faces[index].area_mm2));
                } else {
                    valid = false;
                    if !face.is_empty() {
                        ui.colored_label(RED, format!("Missing face {face}"));
                    }
                    ui.weak("Choose a face above or click it in the viewport.");
                }
            } else {
                valid = false;
                ui.weak("Build a mesh to choose a face.");
            }
        }
        match &mut edit.entry {
            Entry::Support(c) => {
                section(ui, "Restrained translations");
                ui.horizontal(|ui| {
                    if ui.selectable_label(c.lock == [true; 3], "Fixed").clicked() {
                        c.lock = [true; 3];
                    }
                    for (lock, axis) in c.lock.iter_mut().zip(["X", "Y", "Z"]) {
                        ui.checkbox(lock, axis);
                    }
                });
                if !c.lock.contains(&true) {
                    valid = false;
                    ui.colored_label(AMBER, "Restrain at least one axis.");
                }
                ui.weak("Checked axes have zero displacement in global coordinates.");
            }
            Entry::Load(Load::Force { total_n, .. }) => {
                section(ui, "Total force · N");
                axes(ui, total_n, 1.0, false);
                valid &= total_n.iter().any(|n| *n != 0.0);
                ui.weak("The total vector is distributed by area across the chosen face.");
            }
            Entry::Load(Load::Pressure { mpa, .. }) => {
                section(ui, "Normal pressure");
                input(
                    ui,
                    "Pressure · MPa",
                    value_field(mpa).speed(0.01).max_decimals(10),
                );
                valid &= *mpa != 0.0;
                ui.weak("Positive pressure acts inward. Negative pressure pulls outward.");
            }
            Entry::Load(Load::Gravity { acceleration_m_s2 }) => {
                ui.strong("Acceleration · m/s²");
                axes(ui, acceleration_m_s2, 0.01, false);
                valid &= acceleration_m_s2.iter().any(|n| *n != 0.0);
                ui.weak("Applied to the whole body using the material density.");
            }
        }
        ui.add_space(5.0);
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
            cancel = ui.button("Cancel").clicked();
            if existing {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    delete = ui.button(RichText::new("Delete").color(RED)).clicked();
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
            self.go(if self.doc.selected.is_some() {
                Tab::Faces
            } else {
                Tab::Study
            });
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.doc.error {
            ui.horizontal(|ui| {
                icon(ui, Icon::Warning, RED);
                ui.colored_label(RED, "Operation failed");
            });
            ui.label(error);
            if ui.button("Copy error").clicked() {
                ui.ctx().copy_text(error.clone());
            }
            ui.separator();
        }
        let warnings = self.doc.warnings();
        if warnings.is_empty() {
            ui.weak(if self.doc.solution.is_some() {
                "No solver warnings."
            } else {
                "No current warnings."
            });
        }
        for warning in warnings {
            ui.horizontal(|ui| {
                icon(ui, Icon::Warning, AMBER);
                ui.colored_label(AMBER, "Warning");
            });
            ui.label(warning);
            ui.separator();
        }
        section(ui, "Review the model");
        ui.label("Check face assignments and units. Refine the mesh to check convergence, especially near restraints and sharp edges.");
        if ui.button("Mesh settings").clicked() {
            self.go(Tab::Mesh);
        }
    }
}

fn input(ui: &mut Ui, label: &str, value: DragValue<'_>) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_sized(
                [ui.available_width().min(104.0), 25.0],
                value.clamp_existing_to_range(false),
            )
            .changed()
        })
        .inner
    })
    .inner
}

pub(super) fn axes(ui: &mut Ui, values: &mut V3, speed: f64, positive: bool) {
    ui.columns(3, |cols| {
        for ((col, value), axis) in cols.iter_mut().zip(values).zip(["X", "Y", "Z"]) {
            col.label(RichText::new(axis).color(DIM));
            let mut drag = value_field(value).speed(speed).max_decimals(10);
            if positive {
                drag = drag.range(0.0..=f64::MAX).clamp_existing_to_range(false);
            }
            col.add_sized([col.available_width(), 27.0], drag);
        }
    });
}

fn mesh_stats(ui: &mut Ui, stats: &rattle_core::MeshStats) {
    detail(ui, "Nodes", count(stats.nodes));
    detail(ui, "Elements", count(stats.elements));
}

fn face_list(ui: &mut Ui, mesh: &Mesh, current: &str, filter: &mut String) -> Option<String> {
    let mut selected = None;
    ComboBox::from_id_salt("face")
        .width(ui.available_width())
        .truncate()
        .height(300.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(if current.is_empty() {
            "Choose face…"
        } else {
            current
        })
        .show_ui(ui, |ui| {
            ui.add(
                TextEdit::singleline(filter)
                    .desired_width(f32::INFINITY)
                    .hint_text("Filter by face ID"),
            );
            let faces: Vec<_> = mesh
                .faces
                .iter()
                .filter(|f| f.id.contains(filter.as_str()))
                .collect();
            if faces.is_empty() {
                ui.weak("No matching faces");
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
    detail(ui, "Area · mm²", number(f.area_mm2));
    detail(ui, "Triangles", count(f.triangles));
    detail(ui, "Mean normal", vector(f.normal));
    detail(ui, "Center · mm", vector(f.center_mm));
    bounds(ui, f.min_mm, f.max_mm);
    if ui.link("Copy face ID").clicked() {
        ui.ctx().copy_text(f.id.clone());
    }
    section(ui, "Add to this face");
}

fn bounds(ui: &mut Ui, min: V3, max: V3) {
    detail(ui, "Min · mm", vector(min));
    detail(ui, "Max · mm", vector(max));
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
