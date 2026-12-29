use super::*;
use crate::viewport::{Click, Field, View, Viewport};
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Shape, TextureId};
use rattle_core::{build_mesh, solve, Cancel, Load, Mesh, Study};

#[test]
fn raster_samples_retain_holes_and_omit_the_quad_diagonal() {
    let mut samples = Samples::new([0.; 3], [4., 2., 1.], Axis::Z);
    // One rectangular cut from a 2:2 split, surrounded by empty space.
    let [a, b, c, d] = [
        [1., 0.5, 0.3],
        [3., 0.5, 0.3],
        [3., 1.5, 0.3],
        [1., 1.5, 0.3],
    ];
    for vertices_mm in [[a, b, c], [a, c, d]] {
        samples.paint(Triangle {
            element_id: 17,
            vertices_mm,
            area_mm2: 1.,
            von_mises_mpa: None,
        });
    }
    let image = samples.image(None, None);
    assert_eq!(
        samples.owners.iter().filter(|&&id| id == 17).count(),
        512 * 256
    );
    assert_eq!(image[(512, 255)], BARE);
    assert_eq!(image[(256, 200)], LINING);
    assert_eq!(image[(10, 10)], Color32::TRANSPARENT);
    let rect = Rect::from_min_max(pos2(0., 0.), pos2(400., 200.));
    assert!(samples.sample(pos2(10., 10.), rect, 0.3).is_none());
    let (id, p) = samples.sample(pos2(150., 75.), rect, 0.3).unwrap();
    assert_eq!(id, 17);
    assert_eq!(p[2], 0.3);
    assert!((p[0] - 1.5).abs() <= 2. / 1024. && (p[1] - 1.25).abs() <= 2. / 1024.);
}

// Exercise the native widgets and texture uploads without opening a desktop window.
struct Harness {
    ctx: Context,
    viewport: Viewport,
    mesh: Mesh,
    study: Study,
    solution: Option<Solution>,
    generation: u64,
    time: f64,
    view: View,
    click: Option<Click>,
}

impl Harness {
    fn new(study: &str) -> Self {
        let study: Study = serde_json::from_str(study).unwrap();
        let mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
        let ctx = Context::default();
        theme::install(&ctx);
        Self {
            ctx,
            viewport: Viewport::default(),
            mesh,
            study,
            solution: None,
            generation: 1,
            time: 0.,
            view: View {
                field: Field::Solid,
                markers: false,
                ..View::default()
            },
            click: None,
        }
    }

    fn solve(&mut self) {
        self.solution =
            Some(solve(&self.mesh, &self.study, &Cancel::new(false), &|_, _| {}).unwrap());
        self.generation += 1;
    }

    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.25;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 720.))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.ctx.run(input, |ctx| {
            let scene = || Scene {
                mesh: &self.mesh,
                solution: self.solution.as_ref(),
                study: &self.study,
                marked: &self.study,
                generation: self.generation,
                selected: None,
                auto_warp: 80.,
            };
            egui::SidePanel::right("section")
                .exact_width(300.)
                .show(ctx, |ui| {
                    if self.viewport.sectioned() {
                        self.viewport.section_panel(ui, &scene());
                    }
                });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    let free = ui.max_rect();
                    self.click = self.viewport.show(ui, scene(), &mut self.view, free);
                });
        })
    }

    fn click(&mut self, label: &str) {
        self.frame(vec![]);
        let output = self.frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap_or_else(|| panic!("missing {label}"));
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(pos), click(true)]);
        self.frame(vec![click(false)]);
    }

    fn display(&self) -> &Display {
        self.viewport
            .section
            .state
            .as_ref()
            .unwrap()
            .cached
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
    }

    fn texture(&self) -> TextureId {
        self.display().texture.id()
    }
}

#[test]
fn panel_switches_planes_and_invalidates_only_for_plane_or_generation_changes() {
    let mut ui = Harness::new(include_str!("../../../../../examples/bar.json"));
    ui.frame(vec![]);
    assert!(ui.viewport.section.state.is_none());
    ui.viewport.set_section(true);
    ui.frame(vec![]);
    ui.frame(vec![]);
    assert!(ui.display().section.stress.is_none());
    assert!(ui.display().section.free_body.is_none());
    assert!(ui
        .viewport
        .section
        .state
        .as_ref()
        .unwrap()
        .applied
        .is_empty());
    assert_eq!(ui.display().section.area_mm2, 1000.);
    let first = ui.texture();
    ui.click("X");
    let output = ui.frame(vec![]);
    let second = ui.texture();
    assert_ne!(first, second);
    assert_eq!(ui.display().section.area_mm2, 100.);
    let image = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Mesh(m) if m.texture_id == second => Some(m.calc_bounds()),
            _ => None,
        })
        .unwrap();
    ui.frame(vec![Event::PointerMoved(image.center())]);
    let hover = ui.frame(vec![]);
    assert_eq!(hover.platform_output.cursor_icon, CursorIcon::Crosshair);
    assert_eq!(ui.texture(), second);
    assert!(!hover.textures_delta.set.iter().any(|(id, _)| *id == second));

    ui.click("50.00 mm");
    ui.frame(vec![Event::Text("52.375".into())]);
    ui.frame(vec![Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    let typed = ui.texture();
    assert_ne!(typed, second);
    assert_eq!(ui.viewport.section.state.as_ref().unwrap().at, 52.375);
    assert_eq!(ui.display().section.element_count, 96);
    assert!(ui
        .frame(vec![])
        .shapes
        .iter()
        .any(|s| { matches!(&s.shape, Shape::Text(t) if t.galley.text() == "52.375 mm") }));
    ui.solve();
    ui.frame(vec![]);
    let solved = ui.frame(vec![]);
    for label in ["Force through the cut, N", "Cut", "Nodal", "Cut − nodal"] {
        assert!(
            solved
                .shapes
                .iter()
                .any(|s| { matches!(&s.shape, Shape::Text(t) if t.galley.text() == label) }),
            "missing {label}"
        );
    }
    assert_ne!(ui.texture(), typed);
    let stress = ui.display().section.stress.as_ref().unwrap();
    assert_eq!(stress.max.xyz_mm[0], 52.375);
    assert!((stress.resultant_n[0] - 1000.).abs() < 1e-5);
    assert!((stress.mean_von_mises_mpa - 10.).abs() < 1e-6);
    let comparison = ui.display().section.free_body.as_ref().unwrap();
    assert!((comparison.positive_side_nodal_n[0] - 1000.).abs() < 1e-8);
    assert!(comparison.resultant_minus_nodal_n[0].abs() < 1e-5);

    // Same geometry and plane, new solved load. Never reuse the bar's forces.
    ui.study.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [0., -500., 0.],
    }];
    ui.solve();
    ui.frame(vec![]);
    let comparison = ui.display().section.free_body.as_ref().unwrap();
    assert_eq!(comparison.positive_side_nodal_n[0], 0.);
    assert!((comparison.positive_side_nodal_n[1] + 500.).abs() < 1e-8);
    ui.viewport.set_section(false);
    ui.frame(vec![]);
    assert!(ui.viewport.section.state.is_none());
}

#[test]
fn cap_follows_the_deformed_elements_and_hides_what_was_cut_away() {
    let mut ui = Harness::new(include_str!("../../../../../examples/bar.json"));
    ui.solve();
    ui.viewport.set_section(true);
    ui.frame(vec![]);
    ui.click("X");
    ui.frame(vec![]);
    let surface = &ui.viewport.cache.as_ref().unwrap().surface;
    let cut = ui.viewport.section.cut(surface).unwrap();
    // The initial view looks toward −X, so the far end is removed.
    assert_eq!((cut.normal, cut.offset), (DVec3::X, 0.));
    let (cap, serial) = ui.viewport.section.cap().unwrap();
    assert!(!cap.triangles.is_empty());
    // A bar in tension stretches in proportion to X.
    let end = ui.solution.as_ref().unwrap().summary.max_displacement_mm;
    for [base, motion] in cap.triangles.iter().flat_map(|t| &t.corners) {
        assert!((base.x - 50.).abs() < 1e-9);
        assert!((motion.x - end / 2.).abs() < 1e-7, "{motion:?}");
    }
    let plot = Plot::new(Field::Ux, &ui.solution.as_ref().unwrap().displacement, &[]);
    let values = cap.values(&plot, ui.solution.as_ref().unwrap());
    assert!(values.iter().all(|v| (v - 0.5).abs() < 1e-3));

    let toward = |x: f64| DVec3::new(x, 0.2, 0.1);
    let (_, t, _) = cap
        .pick(toward(100.), -DVec3::X, surface.origin, 0.)
        .unwrap();
    assert!((t - 100.).abs() < 1e-9);
    // Without the cap in the way the ray only finds the far end of the bar.
    let near = surface.pick(&ui.mesh, toward(100.), -DVec3::X, 0., None);
    let (hit, _) = near.unwrap();
    assert_eq!(ui.mesh.faces[hit.face].id, "x+");
    let behind = surface.pick(&ui.mesh, toward(100.), -DVec3::X, 0., Some(cut));
    assert_eq!(ui.mesh.faces[behind.unwrap().0.face].id, "x-");

    // An orbit reuses the cap. Flipping shows the other half of the same cut.
    ui.frame(vec![]);
    assert_eq!(ui.viewport.section.cap().unwrap().1, serial);
    ui.viewport.section.state.as_mut().unwrap().flip = true;
    let surface = &ui.viewport.cache.as_ref().unwrap().surface;
    let flipped = ui.viewport.section.cut(surface).unwrap();
    assert_eq!(flipped.normal, -DVec3::X);
    assert!(flipped.removes(DVec3::new(-1., 0., 0.)));

    // Between two layers of nodes some tetrahedra leave quadrilaterals. Their
    // diagonals are not element edges.
    ui.viewport.section.state.as_mut().unwrap().shift(52.375);
    ui.frame(vec![]);
    let (cap, next) = ui.viewport.section.cap().unwrap();
    assert_ne!(next, serial);
    let drawn = cap.vertices(DVec3::new(50., 5., 5.));
    assert!(drawn.iter().all(|v| (v.position[0] - 2.375).abs() < 1e-4));
    let halves = cap.triangles.iter().filter(|t| t.joined).count();
    assert!(halves > 0);
    let diagonals = drawn.iter().filter(|v| v.neighbor[3] == 0).count();
    assert_eq!(diagonals, 2 * halves);
}

#[test]
fn dragging_the_handle_moves_the_plane_without_orbiting_or_selecting() {
    let mut ui = Harness::new(include_str!("../../../../../examples/bar.json"));
    ui.viewport.set_section(true);
    for _ in 0..4 {
        ui.frame(vec![]);
    }
    let start = ui.viewport.section.state.as_ref().unwrap().at;
    let output = ui.frame(vec![]);
    let accent = theme::LIGHT.accent;
    let handle = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Circle(c) if c.fill == accent => Some(c.center),
            _ => None,
        })
        .unwrap();
    let eye = ui.viewport.camera.eye();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.frame(vec![Event::PointerMoved(handle), button(handle, true)]);
    let up = handle - vec2(0., 12.);
    ui.frame(vec![Event::PointerMoved(up)]);
    ui.frame(vec![button(up, false)]);
    assert!(ui.click.is_none());
    assert_eq!(ui.viewport.camera.eye(), eye);
    assert!(ui.viewport.section.state.as_ref().unwrap().at > start);

    // A cut held back on a large mesh resumes as soon as the button is up,
    // even when the handle is hidden because the view faces the plane.
    let state = ui.viewport.section.state.as_mut().unwrap();
    state.shift(4.);
    state.waiting = true;
    ui.viewport.camera.snap(crate::viewport::camera::View::Top);
    ui.frame(vec![]);
    assert!(ui.viewport.section.cap().is_some());
}

#[test]
#[ignore = "one million nodes, more cut triangles than the staging budget"]
fn large_cut_replays_without_gaps_and_keeps_a_bounded_pick_buffer() {
    let mut study = Study::default();
    study.mesh.divisions = Some([199, 199, 24]);
    let mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
    assert_eq!(mesh.nodes.len(), 1_000_000);
    let scene = Scene {
        mesh: &mesh,
        solution: None,
        study: &study,
        marked: &study,
        generation: 1,
        selected: None,
        auto_warp: 0.,
    };
    let view = Display::new(&Context::default(), &scene, &[], Axis::Z, 8.25).unwrap();
    assert_eq!(view.section.triangle_count, 8 * 199 * 199);
    assert!(view.samples.owners.len() <= 1024 * 1024);
    assert!(!view.samples.owners.contains(&EMPTY));
    assert_eq!(view.cap.triangles.len(), view.section.triangle_count);
    assert!((view.section.area_mm2 - 120. * 24.).abs() < 1e-9);
}
