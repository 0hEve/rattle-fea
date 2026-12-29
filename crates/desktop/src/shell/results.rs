//! The answer first, then the evidence that it can be trusted.
use super::*;
use crate::viewport::Field;
use jobs::Sample;
use theme::{bold, font, BODY, SMALL};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Balance {
    Force,
    Moment,
}

impl Desktop {
    pub(super) fn results(&mut self, ui: &mut Ui) {
        let c = theme::of(ui);
        let tolerance = self.doc.study.solver.relative_tolerance;
        let Some(solution) = &self.doc.solution else {
            if let Some(job) = &self.doc.job {
                ui.horizontal(|ui| {
                    ui.add(Spinner::new().size(15.0).color(c.mark));
                    ui.label(RichText::new(job.phase).font(bold(BODY)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let elapsed = format!("{:.1} s", job.start.elapsed().as_secs_f64());
                        ui.label(RichText::new(elapsed).color(c.dim));
                    });
                });
                let points = job.history();
                if let Some(last) = points.last() {
                    detail(ui, "Iteration", count(last.iteration));
                    detail(ui, "Relative residual", format!("{:.3e}", last.residual));
                    ui.add_space(4.0);
                    convergence(
                        ui,
                        &points,
                        tolerance,
                        &mut self.display.convergence_axis,
                        None,
                    );
                }
            } else {
                note(
                    ui,
                    "No current solution. Check the material, supports and loads, then solve the study.",
                );
                ui.add_space(4.0);
                if primary(ui, "Solve").clicked() {
                    self.solve();
                }
            }
            return;
        };
        let s = &solution.summary;
        let restrained = s.max_von_mises_restrained_vertices;
        let place = format!("Element {}", s.max_von_mises_element);
        let cue = (restrained > 0).then(|| format!("At a support, {restrained} of 4 corners held"));
        let stress = peak(
            ui,
            "Peak von Mises stress",
            s.max_von_mises_mpa,
            "MPa",
            &place,
            cue.as_deref(),
        );
        if stress
            .on_hover_ui(|ui| {
                ui.label(format!("Show this field   {} MPa", s.max_von_mises_mpa));
                if restrained > 0 {
                    ui.label("Peaks at restraints can be mesh-sensitive.\nRefine the mesh and compare the value and location.");
                }
            })
            .clicked()
        {
            self.display.view.field = Field::VonMises;
        }
        if let Some(reference) = self.doc.study.material.yield_mpa {
            yield_bar(ui, s.yield_ratio, reference);
        }
        ui.add_space(6.0);
        let place = format!("Node {}", s.max_displacement_node);
        if peak(
            ui,
            "Max displacement",
            s.max_displacement_mm,
            "mm",
            &place,
            None,
        )
        .on_hover_text(format!("Show this field   {} mm", s.max_displacement_mm))
        .clicked()
        {
            self.display.view.field = Field::Displacement;
        }
        let warnings = self.doc.warnings().len();
        let mut inspect_warnings = false;
        if warnings != 0 {
            let text = format!("Review warnings ({warnings})");
            ui.horizontal(|ui| {
                glyph(ui, Icon::Warning, c.warn);
                inspect_warnings = ui.link(RichText::new(text).color(c.warn)).clicked();
            });
        }

        ui.add_space(6.0);
        let run = format!(
            "in {} iterations, {:.3} s",
            count(s.iterations),
            s.solve_seconds
        );
        convergence(
            ui,
            &self.doc.convergence,
            tolerance,
            &mut self.display.convergence_axis,
            Some(&run),
        );
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            detail(
                ui,
                "Relative residual",
                format!("{:.3e}", s.relative_residual),
            );
            detail(
                ui,
                "Strain energy",
                format!("{} N·mm", number(s.strain_energy_n_mm)),
            );
        });

        heading(ui, "Equilibrium");
        let balance = &mut self.display.balance;
        segments(
            ui,
            balance,
            &[
                (Balance::Force, "Force, N", ""),
                (Balance::Moment, "Moment, N·mm", ""),
            ],
        );
        let (unit, applied, reaction, imbalance) = match *balance {
            Balance::Force => ("N", s.applied_n, s.reaction_n, s.imbalance_n),
            Balance::Moment => (
                "N·mm",
                s.applied_moment_n_mm,
                s.reaction_moment_n_mm,
                s.imbalance_moment_n_mm,
            ),
        };
        table(
            ui,
            AXES,
            &[
                ("Applied", applied),
                ("Reaction", reaction),
                ("Imbalance", imbalance),
            ],
            unit,
        );
        if *balance == Balance::Moment {
            detail(ui, "About", format!("{} mm", vector(s.moment_origin_mm)));
        }
        note(ui, s.backend.as_str());
        if inspect_warnings {
            self.go(Tab::Diagnostics);
        }
    }

    pub(super) fn probe(&self, ui: &mut Ui) {
        let (Some((node, element)), Some(mesh)) = (self.doc.probe, self.doc.mesh()) else {
            return;
        };
        let Some(solution) = &self.doc.solution else {
            heading(ui, "Probe");
            detail(ui, "Node", node);
            detail(ui, "Position", format!("{} mm", vector(mesh.nodes[node])));
            detail(ui, "Element", element);
            return;
        };
        let stress = solution.stress[element];
        let m = &self.doc.study.material;
        heading(ui, &format!("Element {element}"));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mpa = |v: f64| format!("{} MPa", number(v));
            detail(ui, "von Mises", mpa(rattle_core::von_mises(stress)));
            for (label, value) in ["Max principal", "Middle principal", "Min principal"]
                .into_iter()
                .zip(rattle_core::principal_stresses(stress))
            {
                detail(ui, label, mpa(value));
            }
        });
        let strain = rattle_core::elastic_strain(stress, m.young_mpa, m.poisson);
        table(
            ui,
            ["XX", "YY", "ZZ", "XY", "YZ", "ZX"],
            &[("Stress, MPa", stress), ("Strain, mm/mm", strain)],
            "",
        );
        note(
            ui,
            "Raw values of one element. Shear strains are engineering strains.",
        );
        heading(ui, &format!("Node {node}"));
        let v = solution.displacement[node];
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let size = number(v[0].hypot(v[1]).hypot(v[2]));
            detail(ui, "Displacement", format!("{size} mm"));
        });
        table(
            ui,
            AXES,
            &[
                ("Position, mm", mesh.nodes[node]),
                ("Motion, mm", v),
                ("Reaction, N", solution.reactions[node]),
            ],
            "",
        );
    }
}

/// A peak value that switches the model to its field.
fn peak(
    ui: &mut Ui,
    label: &str,
    value: f64,
    unit: &str,
    place: &str,
    cue: Option<&str>,
) -> Response {
    let c = theme::of(ui);
    let below = if cue.is_some() { 17.0 } else { 0.0 };
    let size = vec2(ui.available_width(), 45.0 + below);
    let (full, response) = ui.allocate_exact_size(size, Sense::click());
    let r = full.with_max_y(full.bottom() - below);
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        let text = format!("{label}, {} {unit}, {place}", number(value));
        WidgetInfo::labeled(WidgetType::Button, enabled, text)
    });
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(full.expand2(vec2(7.0, 3.0)), 5.0, c.hover);
    }
    p.text(r.min, Align2::LEFT_TOP, label, font(BODY), c.dim);
    let number = p.text(
        r.left_bottom() + vec2(0.0, 2.0),
        Align2::LEFT_BOTTOM,
        number(value),
        bold(22.0),
        c.ink,
    );
    let unit = p.text(
        number.right_bottom() + vec2(5.0, -3.5),
        Align2::LEFT_BOTTOM,
        unit,
        font(BODY),
        c.dim,
    );
    let place = p.layout_no_wrap(place.into(), font(SMALL), c.dim);
    if unit.right() + 10.0 + place.size().x <= r.right() {
        let at = pos2(
            r.right() - place.size().x,
            r.bottom() - 2.5 - place.size().y,
        );
        p.galley(at, place, c.dim);
    }
    if let Some(cue) = cue {
        let at = full.left_bottom() + vec2(0.0, 2.0);
        p.text(at, Align2::LEFT_BOTTOM, cue, font(SMALL), c.warn);
    }
    response
}

/// Peak stress as a share of the reference yield strength.
fn yield_bar(ui: &mut Ui, ratio: Option<f64>, reference: f64) {
    let c = theme::of(ui);
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter();
    let track = Rect::from_min_size(r.min + vec2(0.0, 1.0), vec2(r.width(), 4.0));
    p.rect_filled(track, 2.0, c.press);
    let color = match ratio {
        Some(ratio) if ratio < 1.0 => c.dim,
        _ => c.bad,
    };
    let filled = ratio.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
    p.rect_filled(
        Rect::from_min_size(track.min, vec2(track.width() * filled, 4.0)),
        2.0,
        color,
    );
    // A share of a nominal strength carries no more than two or three digits.
    let share = match ratio {
        Some(ratio) if ratio >= 10.0 => format!("{ratio:.0} × yield"),
        Some(ratio) if ratio >= 0.1 => format!("{:.0}% of yield", 100.0 * ratio),
        Some(ratio) => format!("{:.2}% of yield", 100.0 * ratio),
        None => "Out of range".into(),
    };
    let at = r.left_bottom();
    p.text(at, Align2::LEFT_BOTTOM, share, font(SMALL), c.ink);
    p.text(
        r.right_bottom(),
        Align2::RIGHT_BOTTOM,
        format!("{} MPa", number(reference)),
        font(SMALL),
        c.dim,
    );
    response.on_hover_text(
        "Peak von Mises stress divided by the reference yield strength of the material. This is not a safety factor.",
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Iteration,
    Time,
}

impl Axis {
    fn fraction(self, sample: &Sample, last: &Sample) -> f32 {
        match self {
            Self::Iteration => sample.iteration as f32 / last.iteration.max(1) as f32,
            Self::Time => sample.elapsed.as_nanos() as f32 / last.elapsed.as_nanos().max(1) as f32,
        }
    }
}

fn time_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs_f64();
    if seconds < 0.001 {
        format!("{} µs", number(seconds * 1e6))
    } else if seconds < 1.0 {
        format!("{} ms", number(seconds * 1000.0))
    } else {
        format!("{} s", number(seconds))
    }
}

/// Both axes use recorded coordinates, even after thinning a long trace.
/// `run` describes a finished solve.
fn convergence(ui: &mut Ui, points: &[Sample], tolerance: f64, axis: &mut Axis, run: Option<&str>) {
    let c = theme::of(ui);
    let Some(last) = points.last() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Convergence").font(bold(BODY)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            segments(
                ui,
                axis,
                &[
                    (Axis::Iteration, "Iteration", "Plot by solver iteration"),
                    (
                        Axis::Time,
                        "Time",
                        "Plot by elapsed time since the solve started",
                    ),
                ],
            );
        });
    });
    if let Some(run) = run {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            glyph(ui, Icon::Check, c.good);
            ui.label(RichText::new("Converged").color(c.good));
            ui.label(RichText::new(run).color(c.dim));
        });
    }
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 118.0), Sense::hover());
    let graph = Rect::from_min_max(r.min + vec2(34.0, 8.0), r.max - vec2(4.0, 20.0));
    let label_y = r.bottom() - 7.0;
    let p = ui.painter();
    let mut lo = tolerance.log10().floor();
    let mut hi: f64 = 0.0;
    for point in points {
        let value = point.residual;
        if value > 0.0 && value.is_finite() {
            lo = lo.min(value.log10().floor());
            hi = hi.max(value.log10().ceil());
        }
    }
    let y = |exponent: f64| {
        graph.bottom() - graph.height() * ((exponent - lo) / (hi - lo).max(1.0)) as f32
    };
    let x = |point: &Sample| graph.left() + graph.width() * axis.fraction(point, last);
    let small = font(12.0);
    for exponent in [hi, ((hi + lo) / 2.0).round(), lo] {
        let py = y(exponent);
        p.hline(graph.x_range(), py, theme::stroke(1.0, c.line));
        p.text(
            pos2(graph.left() - 7.0, py),
            Align2::RIGHT_CENTER,
            format!("1e{exponent:.0}"),
            small.clone(),
            c.dim,
        );
    }
    let end = match axis {
        Axis::Iteration => count(last.iteration),
        Axis::Time => time_label(last.elapsed),
    };
    p.text(
        pos2(graph.left(), label_y),
        Align2::LEFT_CENTER,
        "0",
        small.clone(),
        c.dim,
    );
    p.text(
        pos2(graph.right(), label_y),
        Align2::RIGHT_CENTER,
        end,
        small.clone(),
        c.dim,
    );
    let target = y(tolerance.log10());
    p.extend(Shape::dashed_line(
        &[pos2(graph.left(), target), pos2(graph.right(), target)],
        theme::stroke(1.2, c.good),
        5.0,
        3.0,
    ));
    p.text(
        pos2(graph.left() + 4.0, target - 2.0),
        Align2::LEFT_BOTTOM,
        format!("Target {tolerance:e}"),
        small,
        c.good,
    );
    let at = |point: &Sample| pos2(x(point), y(point.residual.log10().max(lo)));
    let line: Vec<_> = points.iter().map(at).collect();
    let end = *line.last().unwrap();
    p.add(Shape::line(line, theme::stroke(1.8, c.mark)));
    p.circle(end, 3.6, c.mark, theme::stroke(1.5, c.panel));
    if let Some(pointer) = response.hover_pos() {
        let nearest = points
            .iter()
            .min_by(|a, b| {
                (x(a) - pointer.x)
                    .abs()
                    .total_cmp(&(x(b) - pointer.x).abs())
            })
            .unwrap();
        p.vline(x(nearest), graph.y_range(), theme::stroke(1.0, c.edge));
        p.circle(at(nearest), 4.0, c.mark, theme::stroke(1.5, c.panel));
        response.on_hover_text(format!(
            "Iteration {}\nElapsed {}\nRelative residual {:.4e}\nTarget {:.2e}",
            nearest.iteration,
            time_label(nearest.elapsed),
            nearest.residual,
            tolerance
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_axis_uses_recorded_times_including_setup_and_submillisecond_steps() {
        let point = |iteration, micros| Sample {
            iteration,
            elapsed: Duration::from_micros(micros),
            residual: 1.0,
        };
        let first = point(0, 100);
        let middle = point(4, 600);
        let last = point(8, 800);
        assert_eq!(Axis::Time.fraction(&first, &last), 0.125);
        assert_eq!(Axis::Time.fraction(&middle, &last), 0.75);
        assert_eq!(Axis::Iteration.fraction(&middle, &last), 0.5);
        assert_eq!(Axis::Time.fraction(&last, &last), 1.0);
        assert_eq!(Axis::Time.fraction(&point(0, 0), &point(0, 0)), 0.0);
        assert_eq!(time_label(last.elapsed), "800 µs");
        assert_eq!(time_label(Duration::from_micros(1250)), "1.25 ms");
        assert_eq!(time_label(Duration::from_millis(1250)), "1.25 s");
    }

    #[test]
    fn narrow_time_plot_picks_by_elapsed_time_and_keeps_its_labels_apart() {
        let ctx = Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.interaction.tooltip_delay = 0.0);
        let points = [(0, 10_000), (4, 80_000), (8, 90_123)].map(|(iteration, nanos)| Sample {
            iteration,
            elapsed: Duration::from_nanos(nanos),
            residual: 1.0 / (iteration + 1) as f64,
        });
        let mut axis = Axis::Time;
        let mut frame = |time| {
            let input = RawInput {
                // Minimum inspector width after margins. At 89% of the plot,
                // the closest sample is iteration 4 by time but 8 by iteration.
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(222., 240.))),
                time: Some(time),
                events: vec![Event::PointerMoved(pos2(197., 70.))],
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    convergence(ui, &points, 1e-8, &mut axis, None);
                });
            })
        };
        frame(0.0);
        frame(0.1);
        let output = frame(0.2);
        let label = |prefix: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text().starts_with(prefix) => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {prefix}"))
        };
        assert!(label("Convergence").right() + 6.0 < label("Iteration").left());
        assert!(label("0").right() + 6.0 < label("90.123 µs").left());
        label("Iteration 4\nElapsed 80 µs\nRelative residual 2.0000e-1");
    }
}
