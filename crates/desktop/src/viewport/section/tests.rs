use super::*;
use crate::viewport::{Field, Viewport};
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
    assert_eq!(image[(512, 255)], Color32::from_rgb(191, 216, 240));
    assert_eq!(image[(256, 200)], INK);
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
}

impl Harness {
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        self.time += 0.25;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 720.))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                self.viewport.show(
                    ui,
                    Scene {
                        mesh: &self.mesh,
                        solution: self.solution.as_ref(),
                        study: &self.study,
                        generation: self.generation,
                        selected: None,
                        field: Field::Solid,
                        warp: 80.,
                        wireframe: false,
                        outline: true,
                        markers: false,
                    },
                );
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
fn view_menu_switches_planes_and_invalidates_only_for_plane_or_generation_changes() {
    let study: Study =
        serde_json::from_str(include_str!("../../../../../examples/bar.json")).unwrap();
    let mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
    let mut ui = Harness {
        ctx: Context::default(),
        viewport: Viewport::default(),
        mesh,
        study,
        solution: None,
        generation: 1,
        time: 0.,
    };
    ui.frame(vec![]);
    assert!(ui.viewport.section.state.is_none());
    ui.click("Home");
    ui.click("Section inspector");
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
    ui.solution = Some(solve(&ui.mesh, &ui.study, &Cancel::new(false), &|_, _| {}).unwrap());
    ui.generation += 1;
    let solved = ui.frame(vec![]);
    for label in [
        "Force (N)",
        "Cut (+X normal)",
        "Nodal (+X side)",
        "Cut − nodal",
    ] {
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
    ui.solution = Some(solve(&ui.mesh, &ui.study, &Cancel::new(false), &|_, _| {}).unwrap());
    ui.generation += 1;
    ui.frame(vec![]);
    let comparison = ui.display().section.free_body.as_ref().unwrap();
    assert_eq!(comparison.positive_side_nodal_n[0], 0.);
    assert!((comparison.positive_side_nodal_n[1] + 500.).abs() < 1e-8);
    ui.viewport.section.open = false;
    ui.frame(vec![]);
    assert!(ui.viewport.section.state.is_none());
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
        generation: 1,
        selected: None,
        field: Field::Solid,
        warp: 0.,
        wireframe: false,
        outline: false,
        markers: false,
    };
    let view = Display::new(&Context::default(), &scene, &[], Axis::Z, 8.25).unwrap();
    assert_eq!(view.section.triangle_count, 8 * 199 * 199);
    assert!(view.samples.owners.len() <= 1024 * 1024);
    assert!(!view.samples.owners.contains(&EMPTY));
    assert!((view.section.area_mm2 - 120. * 24.).abs() < 1e-9);
}
