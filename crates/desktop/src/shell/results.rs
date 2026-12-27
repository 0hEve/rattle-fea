use super::*;
use jobs::Sample;
use rattle_core::V3;

impl Desktop {
    pub(super) fn results(&mut self, ui: &mut Ui) {
        let Some(solution) = &self.doc.solution else {
            if let Some(job) = &self.doc.job {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!(
                        "{}    {:.2} s",
                        job.phase,
                        job.start.elapsed().as_secs_f64()
                    ));
                });
                let points = job.history();
                if let Some(last) = points.last() {
                    detail(ui, "Iteration", count(last.iteration));
                    detail(ui, "Relative residual", format!("{:.3e}", last.residual));
                    convergence(
                        ui,
                        &points,
                        self.doc.study.solver.relative_tolerance,
                        &mut self.display.convergence_axis,
                    );
                }
            } else {
                ui.strong("No current solution");
                ui.label("Verify the material, supports and loads, then solve the study.");
                if primary(ui, "Solve").clicked() {
                    self.solve();
                }
            }
            return;
        };
        let s = &solution.summary;
        ui.horizontal(|ui| {
            icon(ui, Icon::Check, GREEN);
            ui.colored_label(GREEN, "Converged");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.weak(format!("{:.3} s", s.solve_seconds));
            });
        });
        if metric(
            ui,
            "Peak von Mises",
            s.max_von_mises_mpa,
            "MPa",
            format!("Element {}", s.max_von_mises_element),
            Some(s.max_von_mises_restrained_vertices),
        ) {
            self.display.field = Field::VonMises;
        }
        if metric(
            ui,
            "Max displacement",
            s.max_displacement_mm,
            "mm",
            format!("Node {}", s.max_displacement_node),
            None,
        ) {
            self.display.field = Field::Displacement;
        }
        let warnings = self.doc.warnings().len();
        let inspect_warnings = warnings != 0
            && ui
                .link(RichText::new(format!("Review warnings ({warnings})")).color(AMBER))
                .clicked();
        ui.add_space(5.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Convergence");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "Target {:e}",
                        self.doc.study.solver.relative_tolerance
                    ))
                    .size(11.5)
                    .color(GREEN),
                );
            });
        });
        convergence(
            ui,
            &self.doc.convergence,
            self.doc.study.solver.relative_tolerance,
            &mut self.display.convergence_axis,
        );
        detail(
            ui,
            "Relative residual",
            format!("{:.3e}", s.relative_residual),
        );
        detail(ui, "Iterations", count(s.iterations));
        ui.label(RichText::new(&s.backend).color(DIM).size(12.0));
        section(ui, "Force balance · N");
        balance(ui, "N", s.applied_n, s.reaction_n, s.imbalance_n);
        detail(ui, "Strain energy · N·mm", number(s.strain_energy_n_mm));
        ui.separator();
        CollapsingHeader::new(
            RichText::new("Yield and moment balance")
                .strong()
                .color(TEXT),
        )
        .show_unindented(ui, |ui| {
            if let Some(reference) = self.doc.study.material.yield_mpa {
                detail(ui, "Reference yield · MPa", number(reference));
                detail(
                    ui,
                    "Yield ratio",
                    s.yield_ratio
                        .map(number)
                        .unwrap_or_else(|| "Out of range".into()),
                );
                ui.weak("Peak von Mises stress divided by the reference yield strength.");
            } else {
                detail(ui, "Yield ratio", "No reference set");
            }
            section(ui, "Moment balance · N·mm");
            detail(ui, "Origin XYZ · mm", vector(s.moment_origin_mm));
            balance(
                ui,
                "N·mm",
                s.applied_moment_n_mm,
                s.reaction_moment_n_mm,
                s.imbalance_moment_n_mm,
            );
        });
        ui.add_space(6.0);
        ui.weak("Pick a surface to inspect a node and its adjacent element. Check stress peaks by refining the mesh.");
        if inspect_warnings {
            self.go(Tab::Diagnostics);
        }
    }

    pub(super) fn probe(&self, ui: &mut Ui) {
        let (Some((node, element)), Some(mesh)) = (self.doc.probe, self.doc.mesh()) else {
            return;
        };
        section(ui, "Surface probe");
        ui.horizontal(|ui| {
            icon(ui, Icon::Probe, ACCENT);
            ui.label(format!("Node {node}"));
        });
        detail(ui, "Position · mm", vector(mesh.nodes[node]));
        if let Some(solution) = &self.doc.solution {
            let v = solution.displacement[node];
            detail(ui, "Motion · mm", vector(v));
            detail(ui, "Magnitude · mm", number(v[0].hypot(v[1]).hypot(v[2])));
            detail(ui, "Reaction · N", vector(solution.reactions[node]));
            section(ui, &format!("Element {element} · MPa"));
            let stress = solution.stress[element];
            detail(ui, "von Mises", number(rattle_core::von_mises(stress)));
            for (label, value) in ["Max principal", "Middle principal", "Min principal"]
                .into_iter()
                .zip(rattle_core::principal_stresses(stress))
            {
                detail(ui, label, number(value));
            }
            let m = &self.doc.study.material;
            let strain = rattle_core::elastic_strain(stress, m.young_mpa, m.poisson);
            component_table(
                ui,
                ["XX", "YY", "ZZ", "XY", "YZ", "ZX"],
                &[("Stress · MPa", stress), ("Strain · mm/mm", strain)],
                "",
            );
            ui.weak("Raw element values. XY, YZ and ZX use engineering shear strain. Node coordinates are undeformed.");
        } else {
            detail(ui, "Element", element);
        }
    }
}

fn balance(ui: &mut Ui, unit: &str, applied: V3, reaction: V3, imbalance: V3) {
    component_table(
        ui,
        ["X", "Y", "Z"],
        &[
            ("Applied", applied),
            ("Reaction", reaction),
            ("Imbalance", imbalance),
        ],
        unit,
    );
}

fn component_table<const N: usize>(
    ui: &mut Ui,
    axes: [&str; N],
    columns: &[(&str, [f64; N])],
    unit: &str,
) {
    let size = vec2(ui.available_width(), 22.0 * (N + 1) as f32);
    let (r, response) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let gutter = 5.0 + 8.0 * axes[0].len() as f32;
    let w = (r.width() - gutter) / columns.len() as f32;
    let right = |i| r.left() + gutter + w * (i + 1) as f32;
    for (i, (name, _)) in columns.iter().enumerate() {
        p.text(
            pos2(right(i), r.top() + 10.0),
            Align2::RIGHT_CENTER,
            name,
            FontId::proportional(11.5),
            DIM,
        );
    }
    for (row, axis) in axes.into_iter().enumerate() {
        let y = r.top() + 33.0 + row as f32 * 22.0;
        p.text(
            pos2(r.left(), y),
            Align2::LEFT_CENTER,
            axis,
            FontId::proportional(12.0),
            DIM,
        );
        for (i, (name, values)) in columns.iter().enumerate() {
            let value = values[row];
            let text = number(value);
            let font = FontId::monospace(11.5_f32.min((w - 3.0) / (text.len() as f32 * 0.62)));
            let cell = p.text(pos2(right(i), y), Align2::RIGHT_CENTER, text, font, TEXT);
            ui.interact(cell, response.id.with((i, row)), Sense::hover())
                .on_hover_ui(|ui| {
                    ui.label(format!("{name} {axis}   {value} {unit}").trim_end());
                });
        }
    }
}

fn metric(
    ui: &mut Ui,
    label: &str,
    value: f64,
    unit: &str,
    location: String,
    restrained_vertices: Option<usize>,
) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 5.0, if response.hovered() { SELECTED } else { HOVER });
    p.text(
        r.min + vec2(10.0, 8.0),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(12.0),
        DIM,
    );
    p.text(
        r.right_top() + vec2(-10.0, 8.0),
        Align2::RIGHT_TOP,
        location,
        FontId::proportional(11.5),
        DIM,
    );
    let rect = p.text(
        r.left_bottom() + vec2(10.0, -6.0),
        Align2::LEFT_BOTTOM,
        number(value),
        FontId::proportional(23.0),
        TEXT,
    );
    let unit_rect = p.text(
        rect.right_bottom() + vec2(6.0, -3.0),
        Align2::LEFT_BOTTOM,
        unit,
        FontId::proportional(13.0),
        DIM,
    );
    if let Some(n) = restrained_vertices.filter(|&n| n > 0) {
        let cue = p.layout_no_wrap(format!("{n}/4 restrained"), FontId::proportional(11.5), DIM);
        let pos = r.right_bottom() - cue.size() - vec2(10.0, 9.0);
        if pos.x >= unit_rect.right() + 6.0 {
            p.galley(pos, cue, DIM);
        }
    }
    response
        .on_hover_ui(|ui| {
            ui.label(format!("Show field    {value} {unit}"));
            if let Some(n) = restrained_vertices {
                ui.label(format!("Vertices with at least one locked axis    {n} of 4"));
                if n > 0 {
                    ui.label("Peaks at restraints can be mesh-sensitive. Refine the mesh and compare the peak value and location.");
                }
            }
        })
        .clicked()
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
fn convergence(ui: &mut Ui, points: &[Sample], tolerance: f64, axis: &mut Axis) {
    let Some(last) = points.last() else {
        return;
    };
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 75.0), Sense::hover());
    let graph = Rect::from_min_max(r.min + vec2(37.0, 8.0), r.max - vec2(5.0, 0.0));
    let controls = ui.allocate_ui_with_layout(
        vec2(r.width(), 20.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.spacing_mut().button_padding = vec2(5.0, 2.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(r.width() / 2.0 - 46.0);
            ui.selectable_value(axis, Axis::Iteration, RichText::new("Iteration").size(11.5))
                .on_hover_text("Plot by solver iteration");
            ui.selectable_value(axis, Axis::Time, RichText::new("Time").size(11.5))
                .on_hover_text("Plot by elapsed time since the solve started");
        },
    );
    let label_y = controls.response.rect.center().y;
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
    let font = FontId::monospace(10.5);
    for exponent in [hi, ((hi + lo) / 2.0).round(), lo] {
        let py = y(exponent);
        p.hline(graph.x_range(), py, Stroke::new(1.0_f32, LINE));
        p.text(
            pos2(graph.left() - 6.0, py),
            Align2::RIGHT_CENTER,
            format!("1e{exponent:.0}"),
            font.clone(),
            DIM,
        );
    }
    let end = match axis {
        Axis::Iteration => last.iteration.to_string(),
        Axis::Time => time_label(last.elapsed),
    };
    p.text(
        pos2(graph.left(), label_y),
        Align2::LEFT_CENTER,
        "0",
        font.clone(),
        DIM,
    );
    p.text(
        pos2(graph.right(), label_y),
        Align2::RIGHT_CENTER,
        end,
        font,
        DIM,
    );
    let target = y(tolerance.log10());
    p.extend(Shape::dashed_line(
        &[pos2(graph.left(), target), pos2(graph.right(), target)],
        Stroke::new(1.0_f32, GREEN),
        4.0,
        3.0,
    ));
    let at = |point: &Sample| pos2(x(point), y(point.residual.log10().max(lo)));
    let line: Vec<_> = points.iter().map(at).collect();
    p.circle_filled(*line.last().unwrap(), 2.6, ACCENT);
    p.add(Shape::line(line, Stroke::new(1.5_f32, ACCENT)));
    if let Some(pointer) = response.hover_pos() {
        let nearest = points
            .iter()
            .min_by(|a, b| {
                (x(a) - pointer.x)
                    .abs()
                    .total_cmp(&(x(b) - pointer.x).abs())
            })
            .unwrap();
        p.circle_filled(at(nearest), 3.0, ACCENT);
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
    fn narrow_time_plot_picks_by_elapsed_time_and_keeps_the_tick_clear() {
        let ctx = Context::default();
        style::install(&ctx);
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
                events: vec![Event::PointerMoved(pos2(197., 40.))],
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    convergence(ui, &points, 1e-8, &mut axis);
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
        assert!(label("Time").right() + 6.0 < label("90.123 µs").left());
        label("Iteration 4\nElapsed 80 µs\nRelative residual 2.0000e-1");
    }
}
