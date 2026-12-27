use super::*;
use crate::viewport::Pick;
use std::time::Instant;

mod cancellation;
mod face_sizing;
mod refinement;

fn finish(doc: &mut Document) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while doc.job.is_some() {
        assert!(Instant::now() < deadline, "worker did not finish");
        doc.poll()?;
        std::thread::yield_now();
    }
    Ok(())
}

#[test]
fn study_paths_resolve_beside_json_and_survive_save_as() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("part folder");
    std::fs::create_dir(&folder).unwrap();
    let original = folder.join("bar.json");
    let copy = dir.path().join("copy.json");
    for geometry in [
        Geometry::Step {
            path: folder.join("bar.step"),
        },
        Geometry::Stl {
            path: folder.join("bar.stl"),
            scale_to_mm: 25.4,
        },
    ] {
        let study = Study {
            geometry,
            ..Study::default()
        };
        jobs::save_study(&study, &original).unwrap();
        let stored: Study = serde_json::from_slice(&std::fs::read(&original).unwrap()).unwrap();
        match stored.geometry {
            Geometry::Stl { path, .. } | Geometry::Step { path } => assert!(path.is_relative()),
            _ => panic!("missing CAD path"),
        }
        let opened = jobs::read_study(&original).unwrap();
        assert_eq!(opened.geometry, study.geometry);
        jobs::save_study(&opened, &copy).unwrap();
        let from_copy = jobs::read_study(&copy).unwrap();
        assert_eq!(from_copy.geometry, study.geometry);
        assert_eq!(from_copy.loads, study.loads);
        assert_eq!(from_copy.constraints, study.constraints);
    }
}

#[test]
fn rejected_and_cancelled_remesh_preserve_the_old_mesh_and_selections() {
    let mut doc = Document::new(Study::default(), "Bar".into(), None, 0);
    doc.start_mesh(OnMesh::Inspect).unwrap();
    finish(&mut doc).unwrap();
    assert!(doc.pick(Pick {
        face: 0,
        node: 0,
        element: 0
    }));
    let selected = doc.selected.clone();
    let generation = doc.generation;
    let geometry = doc.study.geometry.clone();
    let mut settings = doc.study.mesh.clone();
    settings.size_mm = 0.0;
    doc.start_mesh(OnMesh::Remesh(geometry.clone(), settings.clone()))
        .unwrap();
    assert!(finish(&mut doc).is_err());
    assert_eq!(doc.generation, generation);
    assert_eq!(doc.selected, selected);
    settings.size_mm = 8.0;
    doc.start_mesh(OnMesh::Remesh(geometry.clone(), settings.clone()))
        .unwrap();
    doc.job.as_ref().unwrap().cancel();
    finish(&mut doc).unwrap();
    assert_eq!(doc.generation, generation);
    assert_eq!(doc.selected, selected);
    assert_eq!(doc.study.mesh.size_mm, 4.0);
    doc.start_mesh(OnMesh::Remesh(geometry, settings)).unwrap();
    finish(&mut doc).unwrap();
    assert_eq!(doc.generation, generation + 1);
    assert!(doc.selected.is_none() && doc.probe.is_none());
    assert_eq!(doc.study.mesh.size_mm, 8.0);
    assert_eq!(doc.study.constraints, Study::default().constraints);
    assert_eq!(doc.study.loads, Study::default().loads);
    assert!(!doc.pick(Pick {
        face: usize::MAX,
        node: 0,
        element: 0
    }));
    assert!(!doc.pick(Pick {
        face: 0,
        node: usize::MAX,
        element: 0
    }));
}

#[test]
fn inputs_changed_during_work_cannot_install_stale_output() {
    let mut doc = Document::new(Study::default(), "Bar".into(), None, 7);
    doc.start_mesh(OnMesh::Solve).unwrap();
    doc.study.material = rattle_core::materials()[1].clone();
    doc.inputs_changed();
    finish(&mut doc).unwrap();
    assert_eq!(doc.generation, 7);
    assert!(doc.mesh().is_none() && doc.solution.is_none());
    assert!(doc.dirty);
}

#[test]
fn edits_use_stable_face_ids_and_do_not_mutate_before_apply() {
    let mut study = Study::default();
    let mut edit = Edit {
        entry: Entry::Load(study.loads[0].clone()),
        index: Some(0),
    };
    assert!(!edit.changed(&study));
    *edit.entry.face_mut().unwrap() = "z+".into();
    assert!(edit.changed(&study));
    assert_eq!(study.loads, Study::default().loads);
    edit.commit(&mut study, false);
    assert!(matches!(&study.loads[0], Load::Force { face, .. } if face == "z+"));
    let c = Constraint {
        face: "z-".into(),
        lock: [false, false, true],
    };
    Edit {
        entry: Entry::Support(c.clone()),
        index: None,
    }
    .commit(&mut study, false);
    assert_eq!(study.constraints[1], c);
    Edit {
        entry: Entry::Support(c),
        index: Some(1),
    }
    .commit(&mut study, true);
    assert_eq!(study.constraints, Study::default().constraints);
}

#[test]
fn stale_checks_survive_value_edits_until_the_last_assignment_is_removed() {
    let mut study = Study::default();
    let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
    study.geometry = Geometry::Step {
        path: "part.step".into(),
    };
    study.loads.push(Load::Pressure {
        face: "x+".into(),
        mpa: 1.,
    });
    study.capture_face_checks(&mesh).unwrap();
    study.face_checks[1].area_mm2 *= 2.;
    let edit = |index| Edit {
        entry: Entry::Load(Load::Pressure {
            face: "x+".into(),
            mpa: 2.,
        }),
        index,
    };
    edit(Some(1)).commit(&mut study, false);
    assert!(study.verify_face_checks(&mesh).is_err());
    edit(Some(1)).commit(&mut study, true);
    assert!(study.verify_face_checks(&mesh).is_err());
    edit(Some(0)).commit(&mut study, true);
    assert_eq!(study.face_checks.len(), 1);
    edit(None).commit(&mut study, false);
    study.capture_face_checks(&mesh).unwrap();
    assert_eq!(study.face_checks[1].area_mm2, mesh.faces[1].area_mm2);
}

// Exercise egui's actual widgets and popup focus without a window or GL context.
struct UiTest {
    _dir: tempfile::TempDir,
    ctx: Context,
    app: Desktop,
    time: f64,
    screen: Vec2,
}

impl UiTest {
    fn new() -> Self {
        let ctx = Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bar.json");
        jobs::save_study(&Study::default(), &path).unwrap();
        let mut app = Desktop::new(&ctx, Some(path));
        finish(&mut app.doc).unwrap();
        Self {
            _dir: dir,
            ctx,
            app,
            time: 0.0,
            screen: vec2(1280.0, 800.0),
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.1;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.ctx.run(input, |ctx| self.app.show(ctx))
    }

    fn click(&mut self, text: &str) {
        self.click_n(text, 0);
    }

    fn visible_text(&mut self) -> Vec<String> {
        self.frame(vec![]);
        self.frame(vec![])
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                Shape::Text(t) if s.clip_rect.contains(t.visual_bounding_rect().center()) => {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    fn click_n(&mut self, text: &str, occurrence: usize) {
        let pos = self.text_pos(text, occurrence);
        self.click_pos(pos);
    }

    fn text_pos(&mut self, text: &str, occurrence: usize) -> Pos2 {
        self.frame(vec![]);
        let output = self.frame(vec![]);
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text().starts_with(text) => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .nth(occurrence)
            .unwrap_or_else(|| panic!("missing widget {text:?}"))
    }

    fn click_pos(&mut self, pos: Pos2) {
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos), click(true)]);
        self.frame(vec![click(false)]);
    }
}

#[test]
fn filter_a_face_then_add_and_remove_pressure_in_the_inspector() {
    let mut ui = UiTest::new();
    ui.click("Faces");
    assert_eq!(ui.app.tab, Tab::Faces);
    ui.click("Choose face");
    ui.click("Filter by face ID");
    ui.frame(vec![Event::Text("z+".into())]);
    assert_eq!(ui.app.filter, "z+");
    ui.click("z+    ");
    assert_eq!(ui.app.doc.selected.as_deref(), Some("z+"));
    ui.click("Pressure");
    ui.click("Add");
    assert!(
        matches!(&ui.app.doc.study.loads[1], Load::Pressure { face,mpa } if face=="z+" && *mpa==1.0)
    );
    ui.click_n("Pressure", 1); // The model tree entry, after the toolbar command.
    assert_eq!(ui.app.edit.as_ref().unwrap().index, Some(1));
    ui.click("Delete");
    assert_eq!(ui.app.doc.study.loads, Study::default().loads);
}

#[test]
fn create_a_blank_block_and_assign_partial_support_and_gravity() {
    let mut ui = UiTest::new();
    ui.click("New block");
    ui.click("Create and mesh");
    finish(&mut ui.app.doc).unwrap();
    assert!(ui.app.doc.dirty);
    assert!(ui.app.doc.study.constraints.is_empty());
    assert!(ui.app.doc.study.loads.is_empty());
    ui.click("Support");
    ui.click("Choose face");
    ui.click("x-    ");
    ui.click("Y");
    ui.click("Add");
    assert_eq!(
        ui.app.doc.study.constraints,
        [Constraint {
            face: "x-".into(),
            lock: [true, false, true]
        }]
    );
    ui.click("Gravity");
    ui.click("Add");
    assert_eq!(
        ui.app.doc.study.loads,
        [Load::Gravity {
            acceleration_m_s2: [0.0, 0.0, -9.80665]
        }]
    );
    ui.click("New block");
    ui.click("Cancel");
    assert!(ui.app.dialog.is_none());
    assert_eq!(ui.app.doc.study.loads.len(), 1);
}

#[test]
fn material_changes_round_trip_and_failed_open_retains_the_current_study() {
    let mut ui = UiTest::new();
    ui.click("Material");
    ui.click_n("Structural steel", 1);
    ui.click("Aluminium 6061");
    assert_eq!(ui.app.doc.study.material, rattle_core::materials()[1]);
    assert!(ui.app.doc.dirty);
    ui.app.save(false).unwrap();
    let path = ui.app.doc.path.clone().unwrap();
    let study = jobs::read_study(&path).unwrap();
    assert_eq!(study.material, ui.app.doc.study.material);
    let generation = ui.app.doc.generation;
    let bad = path.with_file_name("bad.json");
    std::fs::write(&bad, "{}").unwrap();
    assert!(ui.app.open(bad).is_err());
    assert_eq!(ui.app.doc.generation, generation);
    assert_eq!(ui.app.doc.path, Some(path));
}

#[test]
fn cantilever_solves_on_startup_then_input_edit_removes_results_and_plot() {
    let ctx = Context::default();
    let mut app = Desktop::new(&ctx, None);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.doc.job.is_some() {
        assert!(Instant::now() < deadline);
        app.tick(&ctx);
        std::thread::yield_now();
    }
    let solution = app.doc.solution.as_ref().unwrap();
    let summary = &solution.summary;
    assert!(summary.max_displacement_mm > 0.0 && summary.max_von_mises_mpa > 0.0);
    assert!(summary.relative_residual <= app.doc.study.solver.relative_tolerance);
    let points = &app.doc.convergence;
    let last = points.last().unwrap();
    assert_eq!(last.iteration, summary.iterations);
    assert_eq!(last.residual, summary.relative_residual);
    assert!(last.elapsed.as_secs_f64() >= summary.solve_seconds);
    assert!(points
        .windows(2)
        .all(|p| p[0].iteration < p[1].iteration && p[0].elapsed <= p[1].elapsed));
    assert!(app.display.warp > 1.0 && app.display.warp.is_finite());
    assert!((summary.reaction_n[2] - 500.0).abs() < 1e-4);
    let generation = app.doc.generation;
    let mesh = app.doc.meshed.as_ref().unwrap().mesh.clone();
    app.doc.study.material = rattle_core::materials()[1].clone();
    app.doc.inputs_changed();
    assert!(app.doc.solution.is_none());
    assert!(app.doc.convergence.is_empty());
    assert_eq!(app.doc.generation, generation + 1);
    assert!(std::sync::Arc::ptr_eq(
        &mesh,
        &app.doc.meshed.as_ref().unwrap().mesh
    ));
    assert!(app.export(jobs::Export::Nodes).is_err());
    app.solve();
    app.doc.study.loads.clear();
    app.doc.inputs_changed();
    finish(&mut app.doc).unwrap();
    assert!(app.doc.solution.is_none());
    assert_eq!(app.doc.generation, generation + 1);
}

#[test]
fn narrow_results_can_switch_the_convergence_axis_without_resolving() {
    let mut ui = UiTest::new();
    ui.screen = vec2(820., 520.);
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let solution = ui.app.doc.solution.clone().unwrap();
    let points = ui.app.doc.convergence.clone();
    let labels = ui.visible_text();
    assert!(labels.iter().any(|label| label == "Iteration"));
    assert!(labels.iter().any(|label| label == "Time"));
    assert_eq!(ui.app.display.convergence_axis, results::Axis::Iteration);
    ui.click("Time");
    assert_eq!(ui.app.display.convergence_axis, results::Axis::Time);
    ui.click("Iteration");
    assert_eq!(ui.app.display.convergence_axis, results::Axis::Iteration);
    assert!(ui.app.doc.job.is_none() && !ui.app.doc.dirty);
    assert!(std::sync::Arc::ptr_eq(
        &solution,
        ui.app.doc.solution.as_ref().unwrap()
    ));
    assert_eq!(ui.app.doc.convergence, points);
}

#[test]
fn solved_field_and_component_selection_keep_the_same_solution() {
    let mut ui = UiTest::new();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let generation = ui.app.doc.generation;
    ui.click("Max displacement");
    assert_eq!(ui.app.display.field, Field::Displacement);
    ui.click("Displacement · mm");
    ui.click("ZX stress");
    assert_eq!(ui.app.display.field, Field::Szx);
    assert_eq!(ui.app.doc.generation, generation);
    ui.screen = vec2(820., 520.);
    ui.click("Peak von Mises");
    assert_eq!(ui.app.display.field, Field::VonMises);
    ui.click("von Mises · MPa");
    ui.click("Max principal · MPa");
    assert_eq!(ui.app.display.field, Field::PrincipalMax);
    ui.click("Max principal · MPa");
    ui.click("Min principal · MPa");
    assert_eq!(ui.app.display.field, Field::PrincipalMin);
    assert!(ui.visible_text().iter().any(|label| label == "Iteration"));
    assert_eq!(ui.app.doc.generation, generation);
}

#[test]
fn peak_restraint_cue_leaves_warnings_and_field_selection_available() {
    let mut ui = UiTest::new();
    ui.screen = vec2(820., 520.);
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    assert!(!ui
        .visible_text()
        .iter()
        .any(|s| s.ends_with("/4 restrained")));

    ui.app.doc.study.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [100., 0., 0.],
    }];
    ui.app.doc.study.material.yield_mpa = Some(0.1);
    ui.app.doc.inputs_changed();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let labels = ui.visible_text();
    assert!(labels.iter().any(|s| s == "1/4 restrained"));
    assert!(labels.iter().any(|s| s == "Review warnings (1)"));
    ui.click("Max displacement");
    let cue = ui.text_pos("1/4 restrained", 0);
    ui.frame(vec![Event::PointerMoved(cue)]);
    ui.time += 1.0;
    assert!(ui
        .visible_text()
        .iter()
        .any(|s| s.contains("Refine the mesh")));
    ui.click_pos(cue);
    assert_eq!(ui.app.display.field, Field::VonMises);
    ui.click("Review warnings");
    assert_eq!(ui.app.tab, Tab::Diagnostics);
}

#[test]
fn expanded_results_show_the_solved_yield_ratio_and_moments_about_node_zero() {
    let mut ui = UiTest::new();
    ui.screen = vec2(820., 1200.);
    // Translate the cantilever so a hard-coded zero origin would be visible.
    let mesh = std::sync::Arc::get_mut(&mut ui.app.doc.meshed.as_mut().unwrap().mesh).unwrap();
    mesh.grid = None;
    for point in &mut mesh.nodes {
        for (x, shift) in point.iter_mut().zip([10., -15., 30.]) {
            *x += shift;
        }
    }
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let initial = ui.visible_text();
    assert!(initial.iter().any(|s| s == "Force balance · N"));
    assert!(!initial.iter().any(|s| s == "Moment balance · N·mm"));
    ui.click("Yield and moment balance");
    let expanded = ui.visible_text();
    let summary = &ui.app.doc.solution.as_ref().unwrap().summary;
    for label in [
        "Yield ratio",
        "Moment balance · N·mm",
        "Origin XYZ · mm",
        "10, -15, 30",
        "-6000",
        "60000",
        "-60000",
    ] {
        assert!(expanded.iter().any(|s| s == label), "missing {label}");
    }
    assert!(expanded.contains(&number(summary.yield_ratio.unwrap())));
    ui.app.doc.study.material.yield_mpa = None;
    ui.app.doc.inputs_changed();
    ui.app.solve();
    finish(&mut ui.app.doc).unwrap();
    assert!(ui.visible_text().iter().any(|s| s == "No reference set"));
}

#[test]
#[ignore = "Requires Gmsh with OpenCASCADE and HXT"]
fn import_solve_and_confirm_cad_remesh() {
    for stl in [false, true] {
        let mut ui = UiTest::new();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/cad")
            .join(if stl { "bar-binary.stl" } else { "bar.step" });
        ui.app.dialog = Some(Dialog::Import {
            path,
            stl,
            scale: None,
            mesh: MeshSettings::default(),
        });
        let split = "Separate flat STL faces";
        assert_eq!(ui.visible_text().iter().any(|s| s == split), stl);
        if stl {
            ui.click(split);
            ui.click("Import and mesh");
            assert!(ui.app.doc.job.is_none());
            assert!(matches!(
                ui.app.dialog,
                Some(Dialog::Import { scale: None, .. })
            ));
            let frame = ui.frame(vec![]);
            let units = frame
                .shapes
                .iter()
                .rev()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.text() == "mm" => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            ui.click_pos(units);
            assert!(matches!(
                ui.app.dialog,
                Some(Dialog::Import {
                    scale: Some(1.0),
                    ..
                })
            ));
        }
        ui.click("Import and mesh");
        finish(&mut ui.app.doc).unwrap();
        assert_eq!(ui.app.doc.study.mesh.split_stl_planes, stl);
        let mesh = ui.app.doc.mesh().unwrap();
        let end = |sign: f64| {
            mesh.faces
                .iter()
                .find(|f| f.normal[0] * sign > 0.99999)
                .unwrap()
                .id
                .clone()
        };
        let (left, right) = (end(-1.0), end(1.0));
        assert!(left.starts_with(if stl { "stl:" } else { "step:" }));
        ui.app.select_face(left);
        ui.click("Support");
        ui.click("Add");
        ui.app.select_face(right);
        ui.click("Force");
        if let Entry::Load(Load::Force { total_n, .. }) = &mut ui.app.edit.as_mut().unwrap().entry {
            *total_n = [1000.0, 0.0, 0.0];
        }
        ui.click("Add");
        ui.app.doc.study.material.poisson = 0.0;
        ui.click("Solve");
        finish(&mut ui.app.doc).unwrap();
        let summary = &ui.app.doc.solution.as_ref().unwrap().summary;
        assert!((summary.max_displacement_mm - 0.005).abs() < 1e-7);
        assert!((summary.max_von_mises_mpa - 10.0).abs() < 1e-3);
        let saved = ui._dir.path().join("assigned.json");
        ui.app.doc.path = Some(saved.clone());
        ui.app.save(false).unwrap();
        let mut study = jobs::read_study(&saved).unwrap();
        assert_eq!(study.mesh.split_stl_planes, stl);
        assert_eq!(study.face_checks.len(), 2);
        study
            .verify_face_checks(ui.app.doc.mesh().unwrap())
            .unwrap();
        ui.click("Mesh");
        assert_eq!(ui.visible_text().iter().any(|s| s == split), stl);
        ui.click("Remesh");
        ui.click("Cancel");
        assert!(ui.app.doc.solution.is_some());
        assert_eq!(ui.app.doc.study.face_checks, study.face_checks);
        if stl {
            ui.app.select_face(study.face_checks[1].id.clone());
            ui.click("Add sizing");
            ui.click("Apply and mesh");
            ui.click("Keep assignments and mesh");
            finish(&mut ui.app.doc).unwrap();
            assert!(ui.app.doc.has_face_assignments());
            assert_eq!(ui.app.doc.study.mesh.face_sizes.len(), 1);
            ui.click(split);
            ui.click("Apply and mesh");
            assert!(!ui
                .visible_text()
                .iter()
                .any(|s| s == "Keep assignments and mesh"));
        } else {
            ui.click("Remesh");
        }
        ui.click("Clear assignments and mesh");
        finish(&mut ui.app.doc).unwrap();
        assert!(!ui.app.doc.study.mesh.split_stl_planes);
        assert!(ui.app.doc.study.mesh.face_sizes.is_empty());
        assert!(!ui.app.doc.has_face_assignments());
        assert!(ui.app.doc.study.face_checks.is_empty());
        assert!(ui.app.doc.solution.is_none());
        assert!(ui.app.doc.selected.is_none());

        // Simulate reopening against a face with the same tag and opposite normal.
        study.face_checks[1].normal[0] *= -1.;
        jobs::save_study(&study, &saved).unwrap();
        ui.app.open(saved.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while ui.app.doc.job.is_some() {
            assert!(Instant::now() < deadline);
            ui.app.tick(&ui.ctx);
            std::thread::yield_now();
        }
        assert_eq!(ui.app.tab, Tab::Diagnostics);
        assert!(ui.app.doc.error.as_ref().unwrap().contains("mean normal"));
        assert!(ui.app.doc.mesh().is_some() && ui.app.doc.has_face_assignments());
        assert!(ui.app.doc.solve().is_err());
        assert!(ui.app.save(false).is_err());
        assert_eq!(jobs::read_study(&saved).unwrap(), study);
        ui.click("Total force");
        ui.click("Delete");
        ui.app.select_face(study.face_checks[1].id.clone());
        ui.click("Pressure");
        ui.click("Add");
        ui.app.save(false).unwrap();
        let fresh = jobs::read_study(&saved).unwrap();
        assert_eq!(fresh.face_checks.len(), 2);
        fresh
            .verify_face_checks(ui.app.doc.mesh().unwrap())
            .unwrap();
        assert_eq!(fresh.mesh.split_stl_planes, stl);
        ui.click("New block");
        ui.click("Create and mesh");
        finish(&mut ui.app.doc).unwrap();
        assert!(!ui.app.settings.split_stl_planes);
        ui.click("Mesh");
        assert!(!ui.visible_text().iter().any(|s| s == split));
    }
}

#[test]
fn picking_the_solved_surface_uses_face_id_and_probes_the_current_mesh() {
    let mut ui = UiTest::new();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    ui.app.display.warp = ui.app.auto_scale();
    ui.frame(vec![]);
    let output = ui.frame(vec![]);
    assert!(output
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Iteration")));
    // Inside the center of the cantilever at the initial camera orientation.
    ui.click_pos(pos2(652.0, 430.0));
    let doc = &ui.app.doc;
    let (node, element) = doc.probe.unwrap();
    let mesh = doc.mesh().unwrap();
    assert!(node < mesh.nodes.len() && element < mesh.tets.len());
    assert_eq!(
        doc.selected.as_deref(),
        Some(mesh.faces[doc.face_index().unwrap()].id.as_str())
    );
    assert_eq!(ui.app.tab, Tab::Faces);
    let stress = doc.solution.as_ref().unwrap().stress[element];
    let m = &doc.study.material;
    let strain = rattle_core::elastic_strain(stress, m.young_mpa, m.poisson);
    ui.screen = vec2(820., 1200.);
    let labels = ui.visible_text();
    for (label, value) in ["Max principal", "Middle principal", "Min principal"]
        .into_iter()
        .zip(rattle_core::principal_stresses(stress))
    {
        let pair = [label.to_owned(), number(value)];
        assert!(labels.windows(2).any(|w| w == pair), "missing {pair:?}");
    }
    assert!(labels
        .windows(2)
        .any(|w| w == ["Stress · MPa", "Strain · mm/mm"]));
    for (i, axis) in ["XX", "YY", "ZZ", "XY", "YZ", "ZX"].into_iter().enumerate() {
        let row = [axis.to_owned(), number(stress[i]), number(strain[i])];
        assert!(labels.windows(3).any(|w| w == row), "missing {row:?}");
    }
}

#[test]
fn solved_export_menu_offers_both_grid_encodings() {
    let mut ui = UiTest::new();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    ui.click("Export");
    let labels = ui.visible_text();
    assert!(labels.iter().any(|s| s == "Volume mesh  .vtu"));
    assert!(labels.iter().any(|s| s == "Binary volume mesh  .vtu"));
}

#[test]
fn export_workers_publish_the_current_core_fields() {
    use jobs::{Export, Work};
    let mut doc = Document::new(Study::default(), "Bar".into(), None, 0);
    doc.start_mesh(OnMesh::Solve).unwrap();
    finish(&mut doc).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mesh = doc.meshed.as_ref().unwrap().mesh.clone();
    let solution = doc.solution.as_ref().unwrap().clone();
    for kind in [
        Export::Nodes,
        Export::Elements,
        Export::Vtu,
        Export::VtuBinary,
    ] {
        let path = dir
            .path()
            .join(format!("{}.{}", kind.name(), kind.extension()));
        doc.start(Work::Export(
            mesh.clone(),
            solution.clone(),
            kind,
            path.clone(),
        ))
        .unwrap();
        finish(&mut doc).unwrap();
        let mut expected = Vec::new();
        match kind {
            Export::Nodes => rattle_core::write_nodes_csv(&mut expected, &mesh, &solution),
            Export::Elements => rattle_core::write_elements_csv(&mut expected, &mesh, &solution),
            Export::Vtu => rattle_core::write_vtu(&mut expected, &mesh, &solution),
            Export::VtuBinary => rattle_core::write_vtu_binary(&mut expected, &mesh, &solution),
        }
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), expected);
    }
    assert_eq!(dir.path().read_dir().unwrap().count(), 4);
}
