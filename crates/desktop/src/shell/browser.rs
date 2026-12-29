//! The study at a glance. Each row shows its key value and opens its panel.
use super::*;

impl Desktop {
    pub(super) fn browser(&mut self, ui: &mut Ui, height: f32) {
        let c = theme::of(ui);
        let open = self.panels.browser_open;
        let name = if self.doc.dirty {
            format!("{} •", self.doc.name)
        } else {
            self.doc.name.clone()
        };
        Frame::new().inner_margin(5).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 1.0);
            ui.horizontal(|ui| {
                let row = vec2(ui.available_width() - 30.0, 28.0);
                ui.allocate_ui(row, |ui| {
                    ui.add_enabled_ui(!self.has_draft(), |ui| {
                        let clicked = Row {
                            icon: Icon::Study,
                            label: &name,
                            value: "",
                            on: self.tab == Tab::Study,
                            indent: false,
                            tone: None,
                        }
                        .show(ui)
                        .on_hover_text("Study and solver settings")
                        .clicked();
                        if clicked {
                            self.toggle(Tab::Study);
                        }
                    });
                });
                let (icon, tip) = if open {
                    (Icon::Down, "Collapse the browser")
                } else {
                    (Icon::Right, "Expand the browser")
                };
                if tool(ui, icon, tip, false).clicked() {
                    self.panels.browser_open = !open;
                }
            });
            if !open {
                return;
            }
            scroll(ui, "browser", height - 46.0).show(ui, |ui| {
                ui.add_enabled_ui(!self.has_draft(), |ui| self.tree(ui));
            });
        });
        if !open {
            return;
        }
        let r = ui.min_rect();
        ui.painter()
            .hline(r.x_range(), r.top() + 36.0, theme::stroke(1.0, c.line));
    }

    fn tree(&mut self, ui: &mut Ui) {
        ui.add_space(5.0);
        let study = &self.doc.study;
        let faces = self.doc.mesh().map(|m| m.faces.len());
        let geometry = match (&study.geometry, &self.doc.meshed) {
            (Geometry::Block { size_mm }, _) => size_mm.map(number).join(" × "),
            (_, Some(data)) => extent(&data.stats).join(" × "),
            (Geometry::Step { .. }, None) => "STEP".into(),
            (Geometry::Stl { .. }, None) => "STL".into(),
        };
        let nodes = match &self.doc.meshed {
            Some(data) => format!("{} nodes", count(data.stats.nodes)),
            None => "None".into(),
        };
        let faces = faces.map(count).unwrap_or_default();
        let material = study.material.name.clone();
        for (icon, label, value, tab) in [
            (Icon::Block, "Geometry", &geometry, Tab::Geometry),
            (Icon::Face, "Faces", &faces, Tab::Faces),
            (Icon::Material, "Material", &material, Tab::Material),
            (Icon::Mesh, "Mesh", &nodes, Tab::Mesh),
        ] {
            let on = self.tab == tab;
            if row(ui, icon, label, value, on, false).clicked() {
                self.toggle(tab);
            }
        }

        let supports = self.doc.study.constraints.len();
        if group(ui, "Supports", "Add a support").clicked() {
            self.add(Kind::Support);
        }
        if supports == 0 {
            empty(ui, "None. The part is free to move.");
        }
        for i in 0..supports {
            let support = &self.doc.study.constraints[i];
            let label = if support.lock == [true; 3] {
                "Fixed".to_owned()
            } else {
                let locked: Vec<_> = AXES
                    .iter()
                    .zip(support.lock)
                    .filter_map(|(axis, on)| on.then_some(*axis))
                    .collect();
                format!("Hold {}", locked.join(", "))
            };
            let on = self.editing(|e| matches!(e, Entry::Support(_)), i);
            if row(ui, Icon::Support, &label, &support.face, on, true).clicked() {
                self.edit(Entry::Support(support.clone()), Some(i));
            }
        }

        let loads = self.doc.study.loads.len();
        let add = group(ui, "Loads", "Add a load");
        Popup::menu(&add).show(|ui| {
            for kind in Kind::LOADS {
                if ui.button(kind.name()).clicked() {
                    ui.close();
                    self.add(kind);
                }
            }
        });
        if loads == 0 {
            empty(ui, "None. Nothing acts on the part.");
        }
        for i in 0..loads {
            let load = &self.doc.study.loads[i];
            let size = |v: &[f64; 3]| number(v[0].hypot(v[1]).hypot(v[2]));
            let (icon, label, face) = match load {
                Load::Force { face, total_n } => (
                    Icon::Force,
                    format!("Force {} N", size(total_n)),
                    face.as_str(),
                ),
                Load::Pressure { face, mpa } => (
                    Icon::Pressure,
                    format!("Pressure {} MPa", number(*mpa)),
                    face.as_str(),
                ),
                Load::Gravity { acceleration_m_s2 } => (
                    Icon::Gravity,
                    format!("Gravity {} m/s²", size(acceleration_m_s2)),
                    "Body",
                ),
            };
            let on = self.editing(|e| matches!(e, Entry::Load(_)), i);
            if row(ui, icon, &label, face, on, true).clicked() {
                self.edit(Entry::Load(load.clone()), Some(i));
            }
        }

        let c = theme::of(ui);
        let warnings = self.doc.warnings().len() + usize::from(self.doc.error.is_some());
        let section = self.viewport.section_label();
        if self.doc.solution.is_none() && warnings == 0 && section.is_none() {
            return;
        }
        ui.add_space(5.0);
        ui.separator();
        ui.add_space(2.0);
        if let Some(solution) = &self.doc.solution {
            let peak = format!("{} MPa", number(solution.summary.max_von_mises_mpa));
            let on = self.tab == Tab::Results;
            if row(ui, Icon::Results, "Results", &peak, on, false).clicked() {
                self.toggle(Tab::Results);
            }
        }
        if let Some(plane) = section {
            let on = self.tab == Tab::Section;
            if row(ui, Icon::Section, "Section", &plane, on, false).clicked() {
                self.toggle(Tab::Section);
            }
        }
        if warnings > 0 {
            let clicked = Row {
                icon: Icon::Warning,
                label: "Diagnostics",
                value: &warnings.to_string(),
                on: self.tab == Tab::Diagnostics,
                indent: false,
                tone: Some(if self.doc.error.is_some() {
                    c.bad
                } else {
                    c.warn
                }),
            }
            .show(ui)
            .clicked();
            if clicked {
                self.toggle(Tab::Diagnostics);
            }
        }
    }

    fn editing(&self, kind: impl Fn(&Entry) -> bool, index: usize) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|edit| edit.index == Some(index) && kind(&edit.entry))
    }
}

/// Overall size to the micrometer. The panel lists the exact bounds.
pub(super) fn extent(stats: &rattle_core::MeshStats) -> [String; 3] {
    std::array::from_fn(|i| {
        let size = stats.max_mm[i] - stats.min_mm[i];
        number((size * 1e3).round() / 1e3)
    })
}

fn row(ui: &mut Ui, icon: Icon, label: &str, value: &str, on: bool, indent: bool) -> Response {
    Row {
        icon,
        label,
        value,
        on,
        indent,
        tone: None,
    }
    .show(ui)
}

fn group(ui: &mut Ui, name: &str, add: &str) -> Response {
    ui.add_space(5.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.add_space(7.0);
        ui.label(RichText::new(name).font(theme::bold(theme::BODY)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            tool(ui, Icon::Add, add, false)
        })
        .inner
    })
    .inner
}

fn empty(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(7.0);
        note(ui, text);
    });
}
