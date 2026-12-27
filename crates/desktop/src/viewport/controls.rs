use eframe::egui::{
    self, epaint::TextShape, pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Painter, Rect,
    RectAlign, Sense, Shape, StrokeKind, Ui, Vec2,
};
use glam::DVec3;

use super::{
    camera::{Camera, View},
    field::number,
    Field, Scene,
};

const INK: Color32 = Color32::from_rgb(47, 67, 87);
const BORDER: Color32 = Color32::from_rgb(177, 192, 207);
const ACTIVE: Color32 = Color32::from_rgb(213, 233, 255);

pub(super) fn background(painter: &Painter, rect: Rect) {
    let mut mesh = egui::Mesh::default();
    let top = Color32::from_rgb(220, 228, 237);
    let bottom = Color32::from_rgb(245, 248, 251);
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

pub(super) fn navigation(
    ui: &mut Ui,
    p: &Painter,
    rect: Rect,
    camera: &mut Camera,
    section_open: &mut bool,
) -> bool {
    if ui.rect_contains_pointer(rect) && !ui.ctx().wants_keyboard_input() {
        ui.input_mut(|input| {
            if input.consume_key(egui::Modifiers::NONE, Key::F) {
                camera.fit = true;
            }
            if input.consume_key(egui::Modifiers::NONE, Key::Home) {
                camera.snap(View::Home);
            }
        });
    }
    let mut blocked = false;
    if rect.width() >= 190. && rect.height() >= 100. {
        blocked |= toolbar(ui, p, rect, camera, section_open);
    }
    if rect.width() >= 320. && rect.height() >= 220. {
        blocked |= cube(ui, p, rect, camera);
    }
    if rect.width() >= 420. && rect.height() >= 300. {
        blocked |= triad(ui, p, rect, camera);
    }
    blocked
}

fn toolbar(ui: &Ui, p: &Painter, rect: Rect, camera: &mut Camera, section_open: &mut bool) -> bool {
    let bar = Rect::from_center_size(rect.center_bottom() - vec2(0., 33.), vec2(185., 33.));
    p.rect_filled(
        bar.translate(vec2(0., 2.)),
        7.,
        Color32::from_black_alpha(12),
    );
    p.rect(
        bar,
        7.,
        Color32::from_white_alpha(239),
        (1., BORDER),
        StrokeKind::Inside,
    );
    let cell = |left, right, id| {
        let r = Rect::from_min_max(
            bar.min + vec2(left, 1.),
            pos2(bar.left() + right, bar.bottom() - 1.),
        );
        let response = ui
            .interact(r, ui.id().with(id), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.hovered() {
            p.rect_filled(r.shrink(2.), 4., ACTIVE);
        }
        response
    };
    let fit = cell(1., 61., "fit");
    let view = cell(61., 151., "orientation");
    let help = cell(151., 184., "navigation-help");
    let center = fit.rect.center();
    for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
        let corner = center + vec2(-11. + 6.5 * x, 6.5 * y);
        p.line(
            vec![corner - vec2(4. * x, 0.), corner, corner - vec2(0., 4. * y)],
            (1.45, INK),
        );
    }
    p.text(
        center + vec2(10., 0.),
        Align2::CENTER_CENTER,
        "Fit",
        FontId::proportional(13.),
        INK,
    );
    for x in [fit.rect.right(), view.rect.right()] {
        p.vline(x, bar.top() + 8. ..=bar.bottom() - 8., (1., BORDER));
    }
    if fit.clicked() {
        camera.fit = true;
    }
    fit.on_hover_text("Fit model (F)");
    p.text(
        view.rect.center() - vec2(7., 0.),
        Align2::CENTER_CENTER,
        camera.view.map_or("View", View::name),
        FontId::proportional(13.),
        INK,
    );
    let c = view.rect.right_center() - vec2(14., 0.);
    p.line(
        vec![c + vec2(-3.5, -1.5), c + vec2(0., 2.), c + vec2(3.5, -1.5)],
        (1.5, INK),
    );
    let popup = egui::Popup::menu(&view)
        .align(RectAlign::TOP)
        .gap(6.)
        .width(130.);
    let open = popup.is_open();
    popup.show(|ui| {
        for preset in std::iter::once(View::Home).chain(View::STANDARD) {
            if ui
                .selectable_label(camera.view == Some(preset), preset.name())
                .clicked()
            {
                camera.snap(preset);
                ui.close();
            }
        }
        ui.separator();
        if ui
            .selectable_label(*section_open, "Section inspector")
            .clicked()
        {
            *section_open = !*section_open;
            ui.close();
        }
    });
    let c = help.rect.center();
    p.circle_stroke(c, 7., (1.2, INK));
    p.text(
        c,
        Align2::CENTER_CENTER,
        "?",
        FontId::proportional(12.),
        INK,
    );
    let popup = egui::Popup::menu(&help)
        .align(RectAlign::TOP_END)
        .gap(6.)
        .width(226.);
    let help_open = popup.is_open();
    popup.show(|ui| {
        ui.label("Click a face to select or probe");
        ui.label("Drag to orbit");
        ui.label("Shift-drag or right-drag to pan");
        ui.label("Scroll or pinch to zoom at the cursor");
        ui.label("F to fit  ·  Home to reset");
        ui.label("Click the cube or axes to align");
    });
    help.on_hover_text("Navigation controls");
    open || help_open || ui.rect_contains_pointer(bar)
}

fn screen(v: DVec3) -> Vec2 {
    vec2(v.x as f32, -v.y as f32)
}

fn cube(ui: &Ui, p: &Painter, rect: Rect, camera: &mut Camera) -> bool {
    let center = rect.right_top() + vec2(-68., 68.);
    let bounds = Rect::from_center_size(center, Vec2::splat(108.));
    let response = ui.interact(bounds, ui.id().with("view-cube"), Sense::click_and_drag());
    if response.dragged() {
        camera.orbit(response.drag_delta());
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    let mut snap = None;
    for face in View::STANDARD.into_iter().skip(1) {
        let rotation = camera.rotation * face.rotation().conjugate();
        let normal = rotation * DVec3::Z;
        if normal.z < 0.001 {
            continue;
        }
        let c = center + screen(normal) * 30.;
        let u = screen(rotation * DVec3::X) * 30.;
        let v = screen(rotation * DVec3::Y) * 30.;
        let quad = [c - u - v, c + u - v, c + u + v, c - u + v];
        let hot = response.hover_pos().is_some_and(|point| {
            let dp = point - c;
            dp.dot(v.rot90()).abs() <= u.dot(v.rot90()).abs()
                && dp.dot(u.rot90()).abs() <= v.dot(u.rot90()).abs()
        });
        let fill = match face {
            View::Top | View::Bottom => Color32::from_rgb(250, 252, 254),
            View::Right | View::Left => Color32::from_rgb(197, 211, 226),
            _ => Color32::from_rgb(230, 237, 245),
        };
        let stroke = Color32::from_rgb(120, 142, 164);
        p.add(Shape::convex_polygon(
            quad.to_vec(),
            if hot { ACTIVE } else { fill },
            egui::Stroke::NONE,
        ));
        for i in 0..4 {
            p.line_segment([quad[i], quad[(i + 1) % 4]], (1., stroke));
        }
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if response.clicked() {
                snap = Some(face);
            }
        }
        if normal.z > 0.28 {
            let mut axis = if u.length() >= 15. { u } else { v };
            if axis.x < 0. {
                axis = -axis;
            }
            let size = (axis.length() * 0.45).clamp(8., 10.5);
            let text =
                p.layout_no_wrap(face.name().to_uppercase(), FontId::proportional(size), INK);
            p.add(
                TextShape::new(c - text.size() * 0.5, text, INK)
                    .with_angle_and_anchor(axis.angle(), Align2::CENTER_CENTER),
            );
        }
    }
    if let Some(view) = snap {
        camera.snap(view);
        ui.ctx().request_repaint();
    }
    response.hovered() || response.dragged()
}

fn triad(ui: &Ui, p: &Painter, rect: Rect, camera: &mut Camera) -> bool {
    let center = rect.left_bottom() + vec2(64., -62.);
    let mut axes = [
        ("X", View::Right, View::Left, Color32::from_rgb(196, 66, 59)),
        ("Y", View::Back, View::Front, Color32::from_rgb(28, 137, 87)),
        (
            "Z",
            View::Top,
            View::Bottom,
            Color32::from_rgb(47, 110, 200),
        ),
    ]
    .map(|(name, pos, neg, color)| (camera.rotation * pos.eye(), name, pos, neg, color));
    axes.sort_by(|a, b| a.0.z.total_cmp(&b.0.z));
    let mut over = false;
    for (axis, _, _, _, color) in axes {
        p.line_segment([center, center + screen(axis) * 39.], (1.9, color));
    }
    p.circle_filled(center, 3.2, INK);
    for (axis, name, positive, negative, color) in axes {
        let delta = screen(axis) * 39.;
        let tip = center + delta;
        let next = if camera.view == Some(positive) {
            negative
        } else {
            positive
        };
        let response = ui
            .interact(
                Rect::from_center_size(tip, Vec2::splat(20.)),
                ui.id().with(("axis", name)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        if response.clicked() {
            camera.snap(next);
            ui.ctx().request_repaint();
        }
        over |= response.hovered();
        p.circle_filled(tip, if response.hovered() { 10. } else { 8. }, color);
        p.text(
            tip,
            Align2::CENTER_CENTER,
            name,
            FontId::proportional(11.),
            Color32::WHITE,
        );
        response.on_hover_text(next.name());
    }
    over
}

pub(super) fn annotations(p: &Painter, rect: Rect, camera: &Camera, scene: &Scene<'_>, warp: f64) {
    if scene.field == Field::Solid && warp != 0. {
        let suffix = if scene.outline { "  + original" } else { "" };
        p.text(
            rect.left_top() + vec2(16., 16.),
            Align2::LEFT_TOP,
            format!("Deformation ×{}{}", number(warp), suffix),
            FontId::proportional(13.),
            INK,
        );
    }
    if rect.width() >= 490. {
        let target = 92.0 / camera.pixels_per_mm();
        let power = 10.0_f64.powf(target.log10().floor());
        let length = [5., 2., 1.]
            .into_iter()
            .map(|n| n * power)
            .find(|&n| n <= target)
            .unwrap_or(power);
        let right = rect.right_bottom() - vec2(21., 23.);
        let left = right - vec2((length * camera.pixels_per_mm()) as f32, 0.);
        p.line_segment([left, right], (1.2, INK));
        for pt in [left, right] {
            p.line_segment([pt - vec2(0., 4.), pt + vec2(0., 1.)], (1.2, INK));
        }
        p.text(
            left.lerp(right, 0.5) - vec2(0., 5.),
            Align2::CENTER_BOTTOM,
            format!("{} mm", number(length)),
            FontId::proportional(11.5),
            INK,
        );
    }
}
