use super::*;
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
                if let Some((iteration, residual)) = job.progress() {
                    detail(ui, "Iteration", count(iteration));
                    detail(ui, "Relative residual", format!("{residual:.3e}"));
                    convergence(ui, &job.history(), self.doc.study.solver.relative_tolerance);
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

/// Plot true iteration positions on a logarithmic residual axis, including
/// the last reported point even when intermediate samples were decimated.
fn convergence(ui: &mut Ui, points: &[(usize, f64)], tolerance: f64) {
    let Some(&(last, _)) = points.last() else {
        return;
    };
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 101.0), Sense::hover());
    let graph = Rect::from_min_max(r.min + vec2(37.0, 8.0), r.max - vec2(5.0, 22.0));
    let p = ui.painter();
    let mut lo = tolerance.log10().floor();
    let mut hi: f64 = 0.0;
    for &(_, value) in points {
        if value > 0.0 && value.is_finite() {
            lo = lo.min(value.log10().floor());
            hi = hi.max(value.log10().ceil());
        }
    }
    let y = |exponent: f64| {
        graph.bottom() - graph.height() * ((exponent - lo) / (hi - lo).max(1.0)) as f32
    };
    let x = |n: usize| graph.left() + graph.width() * n as f32 / last.max(1) as f32;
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
    for (px, align, text) in [
        (graph.left(), Align2::LEFT_BOTTOM, "0".to_owned()),
        (graph.right(), Align2::RIGHT_BOTTOM, last.to_string()),
    ] {
        p.text(pos2(px, r.bottom()), align, text, font.clone(), DIM);
    }
    p.text(
        pos2(graph.center().x, r.bottom()),
        Align2::CENTER_BOTTOM,
        "Iteration",
        FontId::proportional(11.0),
        DIM,
    );
    let target = y(tolerance.log10());
    p.extend(Shape::dashed_line(
        &[pos2(graph.left(), target), pos2(graph.right(), target)],
        Stroke::new(1.0_f32, GREEN),
        4.0,
        3.0,
    ));
    let at = |&(n, v): &(usize, f64)| pos2(x(n), y(v.log10().max(lo)));
    let line: Vec<_> = points.iter().map(at).collect();
    p.circle_filled(*line.last().unwrap(), 2.6, ACCENT);
    p.add(Shape::line(line, Stroke::new(1.5_f32, ACCENT)));
    if let Some(pointer) = response.hover_pos() {
        let nearest = points
            .iter()
            .min_by(|a, b| {
                (x(a.0) - pointer.x)
                    .abs()
                    .total_cmp(&(x(b.0) - pointer.x).abs())
            })
            .unwrap();
        p.circle_filled(at(nearest), 3.0, ACCENT);
        response.on_hover_text(format!(
            "Iteration {}\nRelative residual {:.4e}\nTarget {:.2e}",
            nearest.0, nearest.1, tolerance
        ));
    }
}
