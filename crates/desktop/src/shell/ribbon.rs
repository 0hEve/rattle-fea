//! Commands from left to right in the order a study is built.
use super::*;
use jobs::Export;

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SOLVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);

fn menu_item(ui: &mut Ui, label: &str, keys: Option<&KeyboardShortcut>) -> bool {
    let mut button = Button::new(label).min_size(vec2(ui.available_width(), 0.0));
    if let Some(keys) = keys {
        button = button.shortcut_text(ui.ctx().format_shortcut(keys));
    }
    let clicked = ui.add(button).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

impl Desktop {
    pub(super) fn shortcuts(&mut self, ctx: &Context) {
        let key = |keys: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(keys));
        if key(&OPEN) {
            self.file_action(ctx, FileAction::Open);
        } else if key(&NEW) {
            self.file_action(ctx, FileAction::New);
        } else if !self.has_draft() {
            // Test Shift first. egui ignores extra modifiers on the plain one.
            let save_as = key(&SAVE_AS);
            if save_as || key(&SAVE) {
                let result = self.save(save_as);
                self.report(result);
            } else if key(&SOLVE) {
                self.solve();
            }
        }
        if !ctx.wants_keyboard_input()
            && !Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            // One step at a time: the open edit, then the pick, then the panel.
            if self.edit.is_some() {
                self.go(Tab::Closed);
                self.deselect();
            } else if !self.has_draft() {
                if self.doc.selected.is_some() {
                    self.deselect();
                } else {
                    self.go(Tab::Closed);
                }
            }
        }
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        ui.set_width(216.0);
        ui.spacing_mut().item_spacing.y = 1.0;
        for (label, keys, action) in [
            ("New block…", Some(&NEW), FileAction::New),
            ("Open study…", Some(&OPEN), FileAction::Open),
            ("Import STEP or STL…", None, FileAction::Import),
            ("Cantilever example", None, FileAction::Example),
        ] {
            if menu_item(ui, label, keys) {
                self.file_action(ui.ctx(), action);
            }
        }
        ui.separator();
        ui.add_enabled_ui(!self.has_draft(), |ui| {
            for (label, keys, save_as) in [("Save", &SAVE, false), ("Save as…", &SAVE_AS, true)] {
                if menu_item(ui, label, Some(keys)) {
                    let result = self.save(save_as);
                    self.report(result);
                }
            }
        });
        ui.separator();
        ui.menu_button("Appearance", |ui| {
            let current = ui.ctx().options(|o| o.theme_preference);
            for (label, choice) in [
                ("Match the system", ThemePreference::System),
                ("Light", ThemePreference::Light),
                ("Dark", ThemePreference::Dark),
            ] {
                if ui.selectable_label(current == choice, label).clicked() {
                    set_theme(ui.ctx(), choice);
                    ui.close();
                }
            }
        });
        if menu_item(ui, "About Rattle FEA", None) {
            self.dialog = Some(Dialog::About);
        }
    }

    fn export_menu(&mut self, ui: &mut Ui) {
        ui.set_width(276.0);
        for (kind, about) in [
            (Export::Nodes, "displacement and reaction"),
            (Export::Elements, "stress tensors"),
            (Export::Vtu, "ParaView, text"),
            (Export::VtuBinary, "ParaView, compact"),
        ] {
            let label = format!("{}  .{}", kind.name(), kind.extension());
            let button = Button::new(label)
                .shortcut_text(about)
                .min_size(vec2(ui.available_width(), 0.0));
            if ui.add(button).clicked() {
                ui.close();
                let result = self.export(kind);
                self.report(result);
            }
        }
    }

    pub(super) fn ribbon(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        let edge = ui.max_rect().expand2(vec2(8.0, 0.0));
        let line = theme::stroke(1.0, c.line);
        ui.painter()
            .hline(edge.x_range(), edge.bottom() - 0.5, line);
        // Every label fits at the minimum window width. Extra room goes to
        // the buttons, up to an even rhythm.
        let slack = ((ui.available_width() - 790.0) / 13.0).clamp(0.0, 12.0);
        let idle = self.doc.job.is_none();
        let draft = self.has_draft();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            let file = ribbon(ui, Icon::Rattle, "File", false, slack);
            Popup::menu(&file).show(|ui| self.file_menu(ui));
            if ribbon(ui, Icon::Open, "Open", false, slack)
                .on_hover_text("Open a study (.json)")
                .clicked()
            {
                self.file_action(ui.ctx(), FileAction::Open);
            }
            let save = ui.add_enabled_ui(!draft, |ui| ribbon(ui, Icon::Save, "Save", false, slack));
            if save.inner.on_hover_text("Save the study (.json)").clicked() {
                let result = self.save(false);
                self.report(result);
            }
            divider(ui, 38.0);
            for (icon, label, tip, action) in [
                (
                    Icon::Block,
                    "Block",
                    "Start from a rectangular block",
                    FileAction::New,
                ),
                (
                    Icon::Import,
                    "Import",
                    "Start from a STEP or STL solid",
                    FileAction::Import,
                ),
            ] {
                if ribbon(ui, icon, label, false, slack)
                    .on_hover_text(tip)
                    .clicked()
                {
                    self.file_action(ui.ctx(), action);
                }
            }
            divider(ui, 38.0);
            ui.add_enabled_ui(!draft, |ui| {
                for (icon, label, tip, tab) in [
                    (
                        Icon::Material,
                        "Material",
                        "Stiffness, density and yield reference",
                        Tab::Material,
                    ),
                    (
                        Icon::Mesh,
                        "Mesh",
                        "Element size and local refinement",
                        Tab::Mesh,
                    ),
                ] {
                    if ribbon(ui, icon, label, self.tab == tab, slack)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.toggle(tab);
                    }
                }
                divider(ui, 38.0);
                for kind in std::iter::once(Kind::Support).chain(Kind::LOADS) {
                    if ribbon(ui, kind.icon(), kind.name(), false, slack)
                        .on_hover_text(kind.tip())
                        .clicked()
                    {
                        self.add(kind);
                    }
                }
            });
            divider(ui, 38.0);
            self.solve_button(ui, idle, draft);
            divider(ui, 38.0);
            ui.add_enabled_ui(!draft, |ui| {
                if ribbon(
                    ui,
                    Icon::Results,
                    "Results",
                    self.tab == Tab::Results,
                    slack,
                )
                .on_hover_text("Peaks, convergence and balance")
                .clicked()
                {
                    self.toggle(Tab::Results);
                }
                let section = ui.add_enabled_ui(self.doc.mesh().is_some(), |ui| {
                    ribbon(
                        ui,
                        Icon::Section,
                        "Section",
                        self.viewport.sectioned(),
                        slack,
                    )
                });
                if section
                    .inner
                    .on_hover_text("Cut the part open along a plane")
                    .clicked()
                {
                    self.toggle_section();
                }
                let solved = idle && self.doc.solution.is_some();
                ui.add_enabled_ui(solved, |ui| {
                    let export = ribbon(ui, Icon::Export, "Export", false, slack)
                        .on_hover_text("Write the solution to a file")
                        .on_disabled_hover_text("Solve the study first");
                    Popup::menu(&export).show(|ui| self.export_menu(ui));
                });
            });
        });
    }

    /// The same place starts and stops the work.
    fn solve_button(&mut self, ui: &mut Ui, idle: bool, draft: bool) {
        if idle {
            let keys = ui.ctx().format_shortcut(&SOLVE);
            let solve = ui.add_enabled_ui(!draft, |ui| ribbon_primary(ui, Icon::Solve, "Solve"));
            if solve
                .inner
                .on_hover_text(format!("Solve the study ({keys})"))
                .on_disabled_hover_text("Apply or cancel the open edit first")
                .clicked()
            {
                self.solve();
            }
        } else if let Some(job) = &self.doc.job {
            let stop = ui.add_enabled_ui(!job.cancelling(), |ui| {
                ribbon_primary(ui, Icon::Stop, "Cancel")
            });
            if stop
                .inner
                .on_hover_text(format!("Stop {}", job.phase.to_lowercase()))
                .clicked()
            {
                job.cancel();
            }
        }
    }
}

/// Keep the native title bar in step with the chosen theme.
pub(super) fn set_theme(ctx: &Context, preference: ThemePreference) {
    ctx.set_theme(preference);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(match preference {
        ThemePreference::System => SystemTheme::SystemDefault,
        ThemePreference::Light => SystemTheme::Light,
        ThemePreference::Dark => SystemTheme::Dark,
    }));
}
