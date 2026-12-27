use super::*;
use jobs::Export;

const FIELDS: [(Field, &str); 14] = [
    (Field::Solid, "Solid"),
    (Field::VonMises, "von Mises · MPa"),
    (Field::PrincipalMax, "Max principal · MPa"),
    (Field::PrincipalMin, "Min principal · MPa"),
    (Field::Displacement, "Displacement · mm"),
    (Field::Ux, "X displacement · mm"),
    (Field::Uy, "Y displacement · mm"),
    (Field::Uz, "Z displacement · mm"),
    (Field::Sxx, "XX stress · MPa"),
    (Field::Syy, "YY stress · MPa"),
    (Field::Szz, "ZZ stress · MPa"),
    (Field::Sxy, "XY stress · MPa"),
    (Field::Syz, "YZ stress · MPa"),
    (Field::Szx, "ZX stress · MPa"),
];

fn brand(ui: &mut Ui) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(132.0, 32.0), Sense::click());
    let p = ui.painter();
    if response.hovered() {
        p.rect_filled(r, 5.0, HOVER);
    }
    let origin = r.min + vec2(5.0, 4.0);
    for (a, b, c, color) in [
        ((0, 6), (11, 0), (11, 12), ACCENT),
        ((0, 8), (11, 14), (0, 21), Color32::from_rgb(27, 65, 123)),
        ((13, 0), (23, 6), (13, 12), Color32::from_rgb(76, 150, 233)),
        ((13, 14), (23, 8), (23, 21), ACCENT),
        ((2, 22), (12, 16), (22, 22), Color32::from_rgb(49, 120, 213)),
    ] {
        let points = [a, b, c].map(|(x, y)| origin + vec2(x as f32, y as f32));
        p.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
    }
    p.text(
        r.left_center() + vec2(36.0, 0.0),
        Align2::LEFT_CENTER,
        "Rattle FEA",
        FontId::proportional(15.5),
        TEXT,
    );
    Icon::Chevron.draw(p, r.right_center() - vec2(11.0, 0.0), DIM);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "File"));
    response.on_hover_text("File")
}

fn divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(12.0, 23.0), Sense::hover());
    ui.painter()
        .vline(r.center().x, r.y_range(), Stroke::new(1.0_f32, LINE));
}

impl Desktop {
    pub(super) fn shortcuts(&mut self, ctx: &Context) {
        let key = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if key(Modifiers::COMMAND, Key::O) {
            self.file_action(ctx, FileAction::Open);
        } else if key(Modifiers::COMMAND, Key::N) {
            self.file_action(ctx, FileAction::New);
        } else if !self.has_draft() {
            let save_as = key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
            if save_as || key(Modifiers::COMMAND, Key::S) {
                let result = self.save(save_as);
                self.report(result);
            } else if key(Modifiers::COMMAND, Key::Enter) {
                self.solve();
            }
        }
        if !ctx.wants_keyboard_input()
            && !Popup::is_any_open(ctx)
            && key(Modifiers::NONE, Key::Escape)
        {
            self.doc.selected = None;
            self.doc.probe = None;
            if self.edit.is_some() {
                self.go(Tab::Faces);
            }
        }
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(180.0);
        for (label, action) in [
            ("New block…", FileAction::New),
            ("Open study…", FileAction::Open),
            ("Import STEP or STL…", FileAction::Import),
            ("Cantilever example", FileAction::Example),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                self.file_action(ui.ctx(), action);
            }
        }
        ui.separator();
        for (label, save_as) in [("Save study", false), ("Save study as…", true)] {
            if ui
                .add_enabled(!self.has_draft(), Button::new(label))
                .clicked()
            {
                ui.close();
                let result = self.save(save_as);
                self.report(result);
            }
        }
    }

    pub(super) fn commands(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let compact = ui.available_width() < 1110.0;
            let narrow = ui.available_width() < 920.0;
            Popup::menu(&brand(ui)).show(|ui| self.file_menu(ui));
            divider(ui);
            if command(ui, Icon::Open, "Open", true, false)
                .on_hover_text("Open study JSON")
                .clicked()
            {
                self.file_action(ui.ctx(), FileAction::Open);
            }
            if ui
                .add_enabled_ui(!self.has_draft(), |ui| {
                    command(ui, Icon::Save, "Save", true, false).on_hover_text("Save study JSON")
                })
                .inner
                .clicked()
            {
                let result = self.save(false);
                self.report(result);
            }
            divider(ui);
            if command(ui, Icon::Block, "New block", narrow, false)
                .on_hover_text("Create a new block")
                .clicked()
            {
                self.file_action(ui.ctx(), FileAction::New);
            }
            if command(ui, Icon::Import, "Import", narrow, false)
                .on_hover_text("Import STEP or STL")
                .clicked()
            {
                self.file_action(ui.ctx(), FileAction::Import);
            }
            divider(ui);
            ui.add_enabled_ui(!self.has_draft(), |ui| {
                for (shape, label, tab) in [
                    (Icon::Material, "Material", Tab::Material),
                    (Icon::Mesh, "Mesh", Tab::Mesh),
                ] {
                    if command(ui, shape, label, narrow, self.tab == tab)
                        .on_hover_text(label)
                        .clicked()
                    {
                        self.go(tab);
                    }
                }
                divider(ui);
                for (shape, label, tip) in [
                    (Icon::Support, "Support", "Add a fixed or axis support"),
                    (Icon::Force, "Force", "Add a total force on a face"),
                    (Icon::Pressure, "Pressure", "Add a surface pressure"),
                    (Icon::Gravity, "Gravity", "Add gravity to the entire body"),
                ] {
                    if command(ui, shape, label, compact, false)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.add(shape);
                    }
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let idle = self.doc.job.is_none();
                ui.add_enabled_ui(
                    idle && !self.has_draft() && self.doc.solution.is_some(),
                    |ui| {
                        let export = command(ui, Icon::Export, "Export", narrow, false)
                            .on_hover_text("Export current results");
                        Popup::menu(&export).show(|ui| {
                            for kind in [
                                Export::Nodes,
                                Export::Elements,
                                Export::Vtu,
                                Export::VtuBinary,
                            ] {
                                if ui
                                    .button(format!("{}  .{}", kind.name(), kind.extension()))
                                    .clicked()
                                {
                                    ui.close();
                                    let result = self.export(kind);
                                    self.report(result);
                                }
                            }
                        });
                    },
                );
                ui.add_space(6.0);
                let ready = idle && !self.has_draft();
                if ui
                    .add_enabled_ui(ready, |ui| command(ui, Icon::Solve, "Solve", false, false))
                    .inner
                    .on_hover_text("Solve the current study")
                    .on_disabled_hover_text(
                        "Finish the current operation or apply your edits first",
                    )
                    .clicked()
                {
                    self.solve();
                }
            });
        });
    }

    pub(super) fn tree(&mut self, ui: &mut Ui) {
        panel_title(ui, "Model", None);
        ScrollArea::vertical().id_salt("model tree").auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(8).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let study = &self.doc.study;
                let body = match study.geometry {
                    Geometry::Block { .. } => "Block",
                    Geometry::Step { .. } => "STEP solid",
                    Geometry::Stl { .. } => "STL solid",
                };
                if tree_row(ui, Icon::Setup, &self.doc.name, "Static", self.tab == Tab::Study).on_hover_text("Study and solver settings").clicked() {
                    self.go(Tab::Study);
                }
                let faces = self.doc.mesh().map(|m| count(m.faces.len())).unwrap_or_default();
                let name = self.doc.study.material.name.clone();
                for (shape, label, suffix, tab) in [
                    (Icon::Block, body, "", Tab::Geometry),
                    (Icon::Material, &name, "", Tab::Material),
                    (Icon::Mesh, "Mesh", "Tet4", Tab::Mesh),
                    (Icon::Face, "Faces", &faces, Tab::Faces),
                ] {
                    if tree_row(ui, shape, label, suffix, self.tab == tab).clicked() { self.go(tab); }
                }
                if let Some(add) = group(ui, "SUPPORTS", Some(self.doc.study.constraints.len())) {
                    if add.clicked() { self.add(Icon::Support); }
                }
                for i in 0..self.doc.study.constraints.len() {
                    let c = &self.doc.study.constraints[i];
                    let label = if c.lock == [true;3] { "Fixed".into() } else {
                        let axes: String = "XYZ".chars().zip(c.lock).filter_map(|(a,b)| b.then_some(a)).collect();
                        format!("Lock {axes}")
                    };
                    let selected = matches!(&self.edit, Some(Edit {entry:Entry::Support(_),index:Some(j)}) if *j==i);
                    if tree_row(ui, Icon::Support, &label, &c.face, selected).clicked() {
                        self.edit(Entry::Support(c.clone()), Some(i));
                    }
                }
                if let Some(add) = group(ui, "LOADS", Some(self.doc.study.loads.len())) {
                    Popup::menu(&add).show(|ui| {
                        for (shape, label) in [(Icon::Force, "Total force"),(Icon::Pressure, "Pressure"),(Icon::Gravity, "Gravity")] {
                            if ui.button(label).clicked() { ui.close(); self.add(shape); }
                        }
                    });
                }
                for i in 0..self.doc.study.loads.len() {
                    let load = &self.doc.study.loads[i];
                    let (shape,label,face) = match load {
                        Load::Force { face, .. } => (Icon::Force, "Total force", face.as_str()),
                        Load::Pressure { face, .. } => (Icon::Pressure, "Pressure", face.as_str()),
                        Load::Gravity { .. } => (Icon::Gravity, "Gravity", "Body"),
                    };
                    let selected = matches!(&self.edit, Some(Edit {entry:Entry::Load(_),index:Some(j)}) if *j==i);
                    if tree_row(ui, shape, label, face, selected).clicked() {
                        self.edit(Entry::Load(load.clone()), Some(i));
                    }
                }
                group(ui, "RESULTS", None);
                if tree_row(ui, Icon::Results, "Summary", "", self.tab == Tab::Results).clicked() {
                    self.go(Tab::Results);
                }
                ui.add_enabled_ui(self.doc.solution.is_some(), |ui| {
                    for (shape, label, field) in [(Icon::Stress, "von Mises", Field::VonMises), (Icon::Motion, "Displacement", Field::Displacement)] {
                        if tree_row(ui, shape, label, "", false).clicked() {
                            self.display.field = field;
                            self.go(Tab::Results);
                        }
                    }
                });
                let n = self.doc.warnings().len() + usize::from(self.doc.error.is_some());
                let (shape, count) = if n > 0 { (Icon::Warning,n.to_string()) } else { (Icon::Info,String::new()) };
                if tree_row(ui, shape, "Diagnostics", &count, self.tab == Tab::Diagnostics).clicked() {
                    self.go(Tab::Diagnostics);
                }
            });
        });
    }

    fn deformation(&mut self, ui: &mut Ui, label: bool) {
        if label {
            ui.label(RichText::new("Deformation").color(DIM));
        }
        let speed = (self.display.warp * 0.01).max(0.01);
        if ui
            .add(
                value_field(&mut self.display.warp)
                    .range(0.0..=f32::MAX as f64)
                    .speed(speed)
                    .max_decimals(4)
                    .suffix("×"),
            )
            .on_hover_text("Display scale. Enter 0 for undeformed or 1 for true scale.")
            .changed()
        {
            self.display.auto_warp = false;
        }
        if ui
            .selectable_label(self.display.auto_warp, "Auto")
            .on_hover_text("Scale peak motion to 6% of the part span")
            .clicked()
        {
            self.display.auto_warp = true;
            self.display.warp = self.auto_scale();
        }
    }

    pub(super) fn view_strip(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let solved = self.doc.solution.is_some();
        let top = ui.cursor().min;
        let rect = Rect::from_min_size(top, vec2(width, 43.0));
        ui.painter().rect_filled(rect, 0.0, WHITE);
        ui.painter()
            .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, LINE));
        ui.allocate_ui_with_layout(rect.size(), Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.add_space(6.0);
            let name = FIELDS
                .iter()
                .find(|(f, _)| *f == self.display.field)
                .unwrap()
                .1;
            ui.add_enabled_ui(solved, |ui| {
                ComboBox::from_id_salt("field")
                    .width(if width < 410.0 { 125.0 } else { 162.0 })
                    .height(400.0)
                    .truncate()
                    .selected_text(if solved { name } else { "Solid" })
                    .show_ui(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (field, label) in FIELDS {
                            ui.selectable_value(&mut self.display.field, field, label);
                        }
                    });
                if width >= 509.0 {
                    divider(ui);
                    self.deformation(ui, width > 610.0);
                } else {
                    let response = command(ui, Icon::Motion, "Deformation", true, false)
                        .on_hover_text("Deformation scale");
                    Popup::menu(&response)
                        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.horizontal(|ui| self.deformation(ui, true));
                        });
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(5.0);
                for (shape, tip, value) in [
                    (
                        Icon::Markers,
                        "Loads and supports",
                        &mut self.display.markers,
                    ),
                    (
                        Icon::Outline,
                        "Undeformed outline",
                        &mut self.display.outline,
                    ),
                    (Icon::Mesh, "Mesh edges", &mut self.display.wireframe),
                ] {
                    if command(ui, shape, tip, true, *value)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        *value = !*value;
                    }
                }
            });
        });
    }

    pub(super) fn status(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let narrow = ui.available_width() < 1050.0;
            if let Some(job) = &self.doc.job {
                ui.add(Spinner::new().size(14.0).color(ACCENT));
                let progress = job
                    .progress()
                    .map(|(i, r)| format!("  ·  Iter {i}  ·  {r:.2e}"))
                    .unwrap_or_default();
                let phase = if job.cancelling() {
                    "Cancelling"
                } else {
                    job.phase
                };
                ui.label(format!(
                    "{phase}  {:.1} s{progress}",
                    job.start.elapsed().as_secs_f32()
                ));
                if ui
                    .add_enabled(!job.cancelling(), Button::new("Cancel").small())
                    .clicked()
                {
                    job.cancel();
                }
            } else {
                let (label, color) = if self.doc.error.is_some() {
                    ("Error", RED)
                } else if self.doc.solution.is_some() {
                    ("Solved", GREEN)
                } else if self.doc.meshed.is_some() {
                    ("Meshed", ACCENT)
                } else {
                    ("No mesh", DIM)
                };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, color);
                ui.colored_label(color, label);
                let n = self.doc.warnings().len();
                if self.has_draft() {
                    ui.colored_label(AMBER, "Unapplied edits");
                } else if n != 0 || self.doc.error.is_some() {
                    let title = if self.doc.error.is_some() {
                        "Review error".into()
                    } else if n == 1 {
                        "1 warning".into()
                    } else {
                        format!("{n} warnings")
                    };
                    if ui.link(RichText::new(title).color(AMBER)).clicked() {
                        self.go(Tab::Diagnostics);
                    }
                }
                if !self.has_draft() && !self.doc.notice.is_empty() {
                    let limit = if narrow { 156.0 } else { 300.0 };
                    ui.add_sized(
                        [limit, 18.0],
                        Label::new(RichText::new(&self.doc.notice).color(DIM).size(12.0))
                            .truncate(),
                    )
                    .on_hover_text(&self.doc.notice);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("mm    N    MPa").color(DIM).size(12.0));
                if let Some(data) = &self.doc.meshed {
                    divider(ui);
                    ui.label(
                        RichText::new(format!(
                            "{} nodes    {} elements",
                            count(data.stats.nodes),
                            count(data.stats.elements)
                        ))
                        .size(12.0),
                    );
                    if !narrow {
                        if let Some(sol) = &self.doc.solution {
                            divider(ui);
                            ui.label(
                                RichText::new(format!(
                                    "{} iterations    {:.3} s",
                                    count(sol.summary.iterations),
                                    sol.summary.solve_seconds
                                ))
                                .size(12.0),
                            );
                        }
                    }
                }
            });
        });
    }
}

fn group(ui: &mut Ui, text: &str, count: Option<usize>) -> Option<Response> {
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.add_space(5.0);
        ui.label(RichText::new(text).size(11.0).strong().color(DIM));
        if let Some(n) = count {
            ui.label(RichText::new(n.to_string()).size(11.0).color(DIM));
            Some(
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    command(ui, Icon::Add, "Add", true, false).on_hover_text("Add")
                })
                .inner,
            )
        } else {
            None
        }
    })
    .inner
}

pub(super) fn panel_title(ui: &mut Ui, text: &str, action: Option<Icon>) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::hover());
    let p = ui.painter();
    p.text(
        rect.left_center() + vec2(15.0, 3.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(15.0),
        TEXT,
    );
    p.hline(
        rect.x_range(),
        rect.bottom() + 6.0,
        Stroke::new(1.0_f32, LINE),
    );
    if let Some(shape) = action {
        let target =
            Rect::from_center_size(rect.right_center() + vec2(-20.0, 3.0), Vec2::splat(26.0));
        let res = ui.interact(target, ui.id().with("close"), Sense::click());
        if res.hovered() {
            p.rect_filled(target, 4.0, HOVER);
        }
        shape.draw(p, target.center(), DIM);
        return res.on_hover_text("Cancel").clicked();
    }
    false
}
