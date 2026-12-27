use super::*;
use anyhow::{bail, Context as _};
use jobs::{Export, Work};
use rattle_core::V3;
use rfd::FileDialog;
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) enum FileAction {
    New,
    Example,
    Import,
    Open,
    Close,
}

pub(super) enum Dialog {
    Unsaved(FileAction),
    Remesh {
        clear: OnMesh,
        keep: Option<model::Refinement>,
    },
    Block(V3, f64),
    Import {
        path: PathBuf,
        stl: bool,
        scale: Option<f64>,
        size: f64,
    },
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
        self.settings = study.mesh.clone();
        self.geometry = study.geometry.clone();
        self.doc = Document::new(study, title, path, self.doc.generation + 1);
        self.doc.dirty = !example && self.doc.path.is_none();
        self.filter.clear();
        self.display = Display::default();
        self.viewport.reset();
        self.go(if example { Tab::Results } else { Tab::Study });
        self.doc.start_mesh(if example {
            OnMesh::Solve
        } else {
            OnMesh::Inspect
        })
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
                self.dialog = Some(Dialog::Block(
                    [120.0, 24.0, 16.0],
                    MeshSettings::default().size_mm,
                ))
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
                    let stl = match path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                        .as_str()
                    {
                        "stl" => true,
                        "step" | "stp" => false,
                        _ => bail!("Choose a STEP or STL file"),
                    };
                    self.dialog = Some(Dialog::Import {
                        path,
                        stl,
                        scale: None,
                        size: MeshSettings::default().size_mm,
                    });
                }
            }
            FileAction::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        Ok(())
    }

    fn blank(&mut self, geometry: Geometry, title: String, size_mm: f64) -> Result<()> {
        let study = Study {
            geometry,
            mesh: MeshSettings {
                size_mm,
                ..Default::default()
            },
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
        let response = Modal::new("file dialog".into())
            .frame(Frame::popup(&ctx.style()).inner_margin(16))
            .backdrop_color(Color32::from_black_alpha(54))
            .show(ctx, |ui| {
                ui.set_width(344.0);
                ui.spacing_mut().item_spacing.y = 10.0;
                let mut enabled = true;
                let label = match &mut dialog {
                    Dialog::Unsaved(_) => {
                        ui.heading("Keep your changes?");
                        ui.label(format!("{} has unsaved changes.", self.doc.name));
                        if self.has_draft() {
                            ui.label("Cancel and apply the open editor to include those changes.");
                        }
                        "Discard"
                    }
                    Dialog::Remesh { keep, .. } => {
                        if keep.is_some() {
                            ui.set_width(486.0);
                            ui.heading("Keep face assignments?");
                            ui.label("Keep supports, forces and pressures only if the CAD file is unchanged and every selected face still matches. If a check fails, the current study stays intact.");
                            ui.weak("Clearing removes supports and surface loads. Gravity stays in either case.");
                        } else {
                            ui.heading("Rebuild imported faces?");
                            ui.label("A new mesh can reuse a face ID for a different surface. A successful remesh will remove all face supports, forces and pressures. Gravity stays in place.");
                        }
                        "Clear assignments and mesh"
                    }
                    Dialog::Block(dimensions, size) => {
                        ui.heading("New block");
                        ui.label("Dimensions in mm");
                        inspector::axes(ui, dimensions, 0.1, true);
                        mesh_size(ui, size);
                        enabled = dimensions.iter().all(|n| *n > 0.0) && *size > 0.0;
                        "Create and mesh"
                    }
                    Dialog::Import { path, stl, scale, size } => {
                        ui.heading(if *stl { "Import STL" } else { "Import STEP" });
                        ui.add(Label::new(path.file_name().unwrap_or_default().to_string_lossy()).truncate())
                            .on_hover_text(path.display().to_string());
                        if *stl {
                            ui.label("STL has no units. Choose the source unit.");
                            ui.horizontal(|ui| {
                                for (unit, multiplier) in [("mm", 1.0), ("cm", 10.0), ("m", 1000.0), ("in", 25.4)] {
                                    ui.selectable_value(scale, Some(multiplier), unit);
                                }
                                if ui.button("Custom").clicked() { *scale = Some(1.0); }
                            });
                            if let Some(n) = scale {
                                ui.horizontal(|ui| {
                                    ui.label("mm per source unit");
                                    ui.add(value_field(n).speed(0.01).max_decimals(10));
                                });
                            }
                            enabled = scale.is_some_and(|s| s > 0.0 && s.is_finite());
                        } else {
                            ui.label("The STEP reader converts the file’s length units to mm.");
                        }
                        mesh_size(ui, size);
                        enabled &= *size > 0.0;
                        "Import and mesh"
                    }
                };
                ui.separator();
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Dialog::Remesh { keep: keep @ Some(_), .. } = &mut dialog {
                            if primary(ui, "Keep assignments and mesh").clicked() {
                                refinement = keep.take();
                            }
                            accept = ui.button(RichText::new(label).color(RED)).clicked();
                        } else if matches!(dialog, Dialog::Unsaved(_)) {
                            if !self.has_draft() {
                                save = primary(ui, "Save").clicked();
                            }
                            accept = ui.button(RichText::new(label).color(RED)).clicked();
                        } else {
                            accept = ui.add_enabled_ui(enabled, |ui| primary(ui, label)).inner.clicked();
                        }
                    });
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
            Dialog::Block(size_mm, size) => {
                self.blank(Geometry::Block { size_mm }, "Block".into(), size)
            }
            Dialog::Import {
                path,
                stl,
                scale,
                size,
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
                self.blank(geometry, title, size)
            }
        };
        self.report(result);
    }
}

fn mesh_size(ui: &mut Ui, size: &mut f64) {
    ui.horizontal(|ui| {
        ui.label("Target element size");
        ui.add(value_field(size).speed(0.05).max_decimals(8).suffix(" mm"));
    });
}
