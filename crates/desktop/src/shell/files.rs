use super::*;
use anyhow::{bail, Context as _};
use jobs::{Export, Work};
use rattle_core::V3;
use rfd::FileDialog;
use std::path::Path;

#[derive(Clone)]
pub(super) enum FileAction {
    New,
    Example,
    Import,
    Open,
    /// A study or solid dropped on the window.
    Dropped(PathBuf),
    Close,
}

pub(super) enum Dialog {
    Unsaved(FileAction),
    Remesh {
        clear: OnMesh,
        keep: Option<model::Refinement>,
    },
    Block(V3, MeshSettings),
    Import {
        path: PathBuf,
        stl: bool,
        scale: Option<f64>,
        mesh: MeshSettings,
    },
    About,
}

fn is_study(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
}

fn name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn destination(path: PathBuf, extension: &str) -> Result<PathBuf> {
    match path.extension().and_then(|s| s.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case(extension) => Ok(path),
        None => {
            let path = path.with_extension(extension);
            anyhow::ensure!(
                !path.try_exists()?,
                "Select {} explicitly to replace it",
                path.display()
            );
            Ok(path)
        }
        _ => bail!("Choose a .{extension} file"),
    }
}

fn study_dialog() -> FileDialog {
    FileDialog::new().add_filter("Rattle study", &["json"])
}

impl Desktop {
    fn replace(
        &mut self,
        study: Study,
        title: String,
        path: Option<PathBuf>,
        example: bool,
    ) -> Result<()> {
        let mut next = Document::new(study, title, path, self.doc.generation + 1);
        next.dirty = !example && next.path.is_none();
        self.doc.replace(next, example)?;
        self.settings = self.doc.study.mesh.clone();
        self.geometry = self.doc.study.geometry.clone();
        self.filter.clear();
        self.display = Display::default();
        self.viewport.reset();
        self.go(if example { Tab::Results } else { Tab::Study });
        Ok(())
    }

    /// Accept one study or solid from the file manager.
    pub(super) fn dropped(&mut self, ctx: &Context) {
        let path = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        if let Some(path) = path {
            self.file_action(ctx, FileAction::Dropped(path));
        }
    }

    fn import(&mut self, path: PathBuf) -> Result<()> {
        let stl = match path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
            .as_str()
        {
            "stl" => true,
            "step" | "stp" => false,
            _ => bail!("Choose a study (.json) or a STEP or STL file"),
        };
        self.dialog = Some(Dialog::Import {
            path,
            stl,
            scale: None,
            mesh: MeshSettings::default(),
        });
        Ok(())
    }

    pub(super) fn open(&mut self, path: PathBuf) -> Result<()> {
        let path = std::path::absolute(path)?;
        let study =
            jobs::read_study(&path).with_context(|| format!("Cannot open {}", path.display()))?;
        self.replace(study, name(&path), Some(path), false)
    }

    pub(super) fn save(&mut self, save_as: bool) -> Result<bool> {
        let path = match &self.doc.path {
            Some(path) if !save_as => path.clone(),
            _ => {
                let Some(path) = study_dialog()
                    .set_file_name(format!("{}.json", self.doc.name))
                    .save_file()
                else {
                    return Ok(false);
                };
                destination(path, "json")?
            }
        };
        if let Some(data) = &self.doc.meshed {
            self.doc.study.capture_face_checks(&data.mesh)?;
        } else if !matches!(self.doc.study.geometry, Geometry::Block { .. })
            && (self.doc.has_face_assignments() || !self.doc.study.mesh.face_sizes.is_empty())
        {
            bail!("Build the mesh before saving CAD face assignments or local sizes.");
        }
        jobs::save_study(&self.doc.study, &path)
            .with_context(|| format!("Cannot save {}", path.display()))?;
        self.doc.dirty = false;
        self.doc.name = name(&path);
        self.doc.notice = format!(
            "Saved {}",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
        self.doc.path = Some(path);
        Ok(true)
    }

    pub(super) fn export(&mut self, kind: Export) -> Result<()> {
        let (Some(data), Some(solution)) = (&self.doc.meshed, &self.doc.solution) else {
            bail!("Solve the current study first");
        };
        let ext = kind.extension();
        let Some(path) = FileDialog::new()
            .add_filter(kind.name(), &[ext])
            .set_file_name(format!(
                "{}-{}.{}",
                self.doc.name,
                kind.name().to_lowercase().replace(' ', "-"),
                ext
            ))
            .save_file()
        else {
            return Ok(());
        };
        self.doc.start(Work::Export(
            data.mesh.clone(),
            solution.clone(),
            kind,
            destination(path, ext)?,
        ))
    }

    pub(super) fn file_action(&mut self, ctx: &Context, action: FileAction) {
        if self.doc.dirty || self.has_draft() {
            self.dialog = Some(Dialog::Unsaved(action));
        } else {
            let result = self.perform(ctx, action);
            self.report(result);
        }
    }

    fn perform(&mut self, ctx: &Context, action: FileAction) -> Result<()> {
        match action {
            FileAction::New => {
                self.dialog = Some(Dialog::Block([120.0, 24.0, 16.0], MeshSettings::default()))
            }
            FileAction::Example => {
                self.replace(Study::default(), "Cantilever".into(), None, true)?
            }
            FileAction::Open => {
                if let Some(path) = study_dialog().pick_file() {
                    self.open(path)?;
                }
            }
            FileAction::Import => {
                if let Some(path) = FileDialog::new()
                    .add_filter("Solid geometry", &["step", "stp", "stl"])
                    .pick_file()
                {
                    self.import(path)?;
                }
            }
            FileAction::Dropped(path) if is_study(&path) => self.open(path)?,
            FileAction::Dropped(path) => self.import(path)?,
            FileAction::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        Ok(())
    }

    fn blank(&mut self, geometry: Geometry, title: String, mesh: MeshSettings) -> Result<()> {
        let study = Study {
            geometry,
            mesh,
            constraints: Vec::new(),
            loads: Vec::new(),
            ..Default::default()
        };
        self.replace(study, title, None, false)
    }

    pub(super) fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut accept = false;
        let mut save = false;
        let mut cancel = false;
        let mut refinement = None;
        let c = theme::palette(&ctx.style().visuals);
        let frame = Frame::window(&ctx.style()).inner_margin(Margin::same(20));
        let response = Modal::new("file dialog".into())
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(if c.dark { 130 } else { 70 }))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.spacing_mut().item_spacing.y = 9.0;
                let mut enabled = true;
                let label = match &mut dialog {
                    Dialog::Unsaved(_) => {
                        ui.heading("Keep your changes?");
                        ui.label(format!("{} has unsaved changes.", self.doc.name));
                        if self.has_draft() {
                            note(ui, "Cancel and apply the open editor to include those changes.");
                        }
                        "Discard"
                    }
                    Dialog::Remesh { keep, .. } => {
                        if keep.is_some() {
                            ui.set_width(486.0);
                            ui.heading("Keep face assignments?");
                            ui.label("Keep supports, forces and pressures only if the CAD file is unchanged and every selected face still matches. If a check fails, the current study stays intact.");
                            note(ui, "Clearing removes supports and surface loads. Gravity stays in either case.");
                        } else {
                            ui.heading("Rebuild imported faces?");
                            ui.label("A new mesh can reuse a face ID for a different surface. A successful remesh will remove all face supports, forces and pressures. Gravity stays in place.");
                        }
                        "Clear assignments and mesh"
                    }
                    Dialog::Block(dimensions, mesh) => {
                        ui.heading("New block");
                        components(ui, dimensions, 0.1, true, "mm");
                        ui.add_space(2.0);
                        mesh_size(ui, &mut mesh.size_mm);
                        enabled = dimensions.iter().all(|n| *n > 0.0) && mesh.size_mm > 0.0;
                        "Create and mesh"
                    }
                    Dialog::Import { path, stl, scale, mesh } => {
                        ui.heading(if *stl { "Import STL" } else { "Import STEP" });
                        ui.add(Label::new(path.file_name().unwrap_or_default().to_string_lossy()).truncate())
                            .on_hover_text(path.display().to_string());
                        if *stl {
                            note(ui, "STL files carry no units. Choose the unit this one was drawn in.");
                            let units = [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4)];
                            let known = units.iter().any(|(_, n)| *scale == Some(*n));
                            let mut choice = match *scale {
                                Some(_) if !known => Some(None),
                                scale => scale.map(Some),
                            };
                            let mut choices: Vec<_> = units
                                .iter()
                                .map(|&(unit, n)| (Some(Some(n)), unit, ""))
                                .collect();
                            choices.push((Some(None), "Custom", "Enter your own scale"));
                            if segments(ui, &mut choice, &choices) {
                                *scale = choice.map(|n| n.unwrap_or(2.0));
                            }
                            if let Some(n) = scale {
                                let field = value_field(n).speed(0.01).max_decimals(10).suffix(" mm");
                                input(ui, "One source unit", field);
                            }
                            enabled = scale.is_some_and(|s| s > 0.0 && s.is_finite());
                            inspector::split_stl_planes(ui, &mut mesh.split_stl_planes);
                        } else {
                            note(ui, "The STEP reader converts the file’s length units to mm.");
                        }
                        mesh_size(ui, &mut mesh.size_mm);
                        enabled &= mesh.size_mm > 0.0;
                        "Import and mesh"
                    }
                    Dialog::About => {
                        ui.set_width(440.0);
                        about(ui);
                        "Close"
                    }
                };
                ui.add_space(6.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // The safest useful action sits last and is the filled one.
                    match &mut dialog {
                        Dialog::About => cancel = secondary(ui, label).clicked(),
                        Dialog::Remesh { keep: keep @ Some(_), .. } => {
                            if primary(ui, "Keep assignments and mesh").clicked() {
                                refinement = keep.take();
                            }
                            accept = destructive(ui, label).clicked();
                        }
                        Dialog::Remesh { .. } => accept = destructive(ui, label).clicked(),
                        Dialog::Unsaved(_) => {
                            if !self.has_draft() {
                                save = primary(ui, "Save").clicked();
                            }
                            accept = destructive(ui, label).clicked();
                        }
                        _ => {
                            accept = ui
                                .add_enabled_ui(enabled, |ui| primary(ui, label))
                                .inner
                                .clicked();
                        }
                    }
                    if !matches!(dialog, Dialog::About) {
                        cancel = secondary(ui, "Cancel").clicked();
                    }
                });
            });
        if cancel || response.should_close() {
            return;
        }
        if let Some(checked) = refinement {
            let result = self.doc.start_mesh(OnMesh::Refine(checked));
            self.report(result);
            return;
        }
        if !accept && !save {
            self.dialog = Some(dialog);
            return;
        }
        let result = match dialog {
            Dialog::About => Ok(()),
            Dialog::Unsaved(action) => {
                if save {
                    let result = self.save(false);
                    if self.report(result) != Some(true) {
                        return;
                    }
                }
                self.perform(ctx, action)
            }
            Dialog::Remesh { clear, .. } => self.doc.start_mesh(clear),
            Dialog::Block(size_mm, mesh) => {
                self.blank(Geometry::Block { size_mm }, "Block".into(), mesh)
            }
            Dialog::Import {
                path,
                stl,
                scale,
                mesh,
            } => {
                let title = name(&path);
                let geometry = if stl {
                    Geometry::Stl {
                        path,
                        scale_to_mm: scale.unwrap(),
                    }
                } else {
                    Geometry::Step { path }
                };
                self.blank(geometry, title, mesh)
            }
        };
        self.report(result);
    }
}

fn mesh_size(ui: &mut Ui, size: &mut f64) {
    let field = value_field(size).speed(0.05).max_decimals(8).suffix(" mm");
    input(ui, "Target element size", field);
}

fn about(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let c = theme::of(ui);
        let (r, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
        Icon::Rattle.draw(ui.painter(), r.center(), 36.0, c, c.ink);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.heading("Rattle FEA");
            note(ui, format!("Version {}", env!("CARGO_PKG_VERSION")));
        });
    });
    ui.label(
        "Linear static analysis of one homogeneous, isotropic solid with four-node tetrahedra.",
    );
    note(ui, "Contact, plasticity, large displacement, buckling and dynamics are outside this model. Check mesh sensitivity before using a result.");
    ui.collapsing("Typeface license", |ui| {
        note(ui, "The interface is set in Barlow.");
        ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
            note(ui, theme::FONT_LICENSE);
        });
    });
}
