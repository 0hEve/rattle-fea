//! State and the next step on the left, the size of the model on the right.
use super::*;
use theme::{font, SMALL};

impl Desktop {
    /// What the current panel or an incomplete study is waiting for.
    fn prompt(&self) -> &'static str {
        if let Some(edit) = &self.edit {
            let mut entry = edit.entry.clone();
            return match entry.face_mut() {
                Some(face) if face.is_empty() => "Click the face to act on, or choose it by ID",
                _ if edit.index.is_none() => "Choose Add to keep this, or press Esc to cancel",
                _ if self.has_draft() => "Choose Apply to keep this, or press Esc to cancel",
                _ => "Click another face to move this, or edit its values",
            };
        }
        if self.has_draft() {
            return "Mesh again to use the new settings, or revert them";
        }
        let study = &self.doc.study;
        if self.doc.error.is_some() {
            ""
        } else if self.doc.meshed.is_none() {
            "Build a mesh to pick faces"
        } else if self.doc.solution.is_some() {
            if self.doc.selected.is_some() {
                "Press Esc to deselect"
            } else {
                "Point at the part to read the field, click to probe"
            }
        } else if study.constraints.is_empty() {
            "Next, add a support to hold the part"
        } else if study.loads.is_empty() {
            "Next, add a force, a pressure or gravity"
        } else {
            "Ready to solve"
        }
    }

    pub(super) fn status(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        let edge = ui.max_rect().expand2(vec2(12.0, 0.0));
        let line = theme::stroke(1.0, c.line);
        ui.painter().hline(edge.x_range(), edge.top() + 0.5, line);
        let small = |text: String, color| RichText::new(text).font(font(SMALL)).color(color);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let width = ui.available_width();
            if let Some(job) = &self.doc.job {
                ui.add(Spinner::new().size(13.0).color(c.mark));
                let phase = if job.cancelling() {
                    "Cancelling"
                } else {
                    job.phase
                };
                let mut text = format!("{phase}, {:.1} s", job.start.elapsed().as_secs_f32());
                if let Some((iteration, residual)) = job.progress() {
                    text += &format!(", iteration {} at {residual:.1e}", count(iteration));
                }
                ui.label(small(text, c.ink));
            } else {
                let (state, color) = if self.doc.error.is_some() {
                    ("Error", c.bad)
                } else if self.doc.solution.is_some() {
                    ("Solved", c.good)
                } else if self.doc.meshed.is_some() {
                    ("Meshed", c.mark)
                } else {
                    ("No mesh", c.dim)
                };
                let (r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, color);
                ui.label(RichText::new(state).font(theme::bold(SMALL)).color(color));
                let warnings = self.doc.warnings().len();
                if self.doc.error.is_some() || warnings > 0 {
                    let text = match warnings {
                        _ if self.doc.error.is_some() => "Review error".into(),
                        1 => "1 warning".into(),
                        n => format!("{n} warnings"),
                    };
                    if ui.link(small(text, c.warn)).clicked() && !self.has_draft() {
                        self.go(Tab::Diagnostics);
                    }
                }
                // The next step matters more than a reminder about an old one.
                let study = &self.doc.study;
                let unfinished = study.constraints.is_empty() || study.loads.is_empty();
                let stale = unfinished && self.doc.notice == model::INPUTS_CHANGED;
                let quiet = self.edit.is_none() && !self.has_draft() && !stale;
                let text = if quiet && !self.doc.notice.is_empty() {
                    self.doc.notice.clone()
                } else {
                    self.prompt().to_owned()
                };
                let room = (width - 330.0).max(80.0);
                ui.scope(|ui| {
                    ui.set_max_width(room.min(ui.available_width()));
                    ui.add(Label::new(small(text.clone(), c.dim)).truncate())
                        .on_hover_text(text);
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(small("mm, N, MPa".into(), c.dim));
                if let Some(data) = &self.doc.meshed {
                    divider(ui, 13.0);
                    let text = format!(
                        "{} nodes, {} elements",
                        count(data.stats.nodes),
                        count(data.stats.elements)
                    );
                    ui.label(small(text, c.dim));
                }
            });
        });
    }
}
