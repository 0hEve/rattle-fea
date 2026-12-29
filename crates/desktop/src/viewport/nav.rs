//! Looking around: the view cube with its axes, the view bar and the ruler.
use eframe::egui::{
    self, epaint::TextShape, pos2, vec2, Align2, Area, Color32, CursorIcon, Id, Key, Modifiers,
    Order, Painter, Popup, Rect, RectAlign, RichText, Sense, Shape, Stroke, Ui, Vec2,
};
use glam::DVec3;

use super::{
    camera::{Camera, View as Eye},
    field::number,
    View,
};
use crate::icons::Icon;
use crate::theme::{self, bold, font, SMALL};
use crate::widgets::{chooser, divider, tool, AXES};

pub(super) fn background(painter: &Painter, rect: Rect) {
    let [top, bottom] = theme::palette(&painter.ctx().style().visuals).canvas;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

pub(super) fn keys(ui: &Ui, camera: &mut Camera) {
    let ctx = ui.ctx();
    let busy = ctx.wants_keyboard_input()
        || Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some());
    if busy {
        return;
    }
    ui.input_mut(|input| {
        if input.consume_key(Modifiers::NONE, Key::F) {
            camera.fit = true;
            camera.ease();
        }
        if input.consume_key(Modifiers::NONE, Key::Home) {
            camera.snap(Eye::Home);
        }
    });
}

/// View and display controls along the bottom. Returns their height.
pub(super) fn bar(ui: &Ui, free: Rect, camera: &mut Camera, view: &mut View, solved: bool) -> Rect {
    let c = theme::of(ui);
    let area = Area::new(Id::new("view bar"))
        .order(Order::Middle)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(free.center_bottom())
        .constrain(false)
        .movable(false);
    area.show(ui.ctx(), |ui| {
        theme::floating(c).inner_margin(3).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if tool(ui, Icon::Fit, "Fit the model (F)", false).clicked() {
                    camera.fit = true;
                    camera.ease();
                }
                let name = camera.view.map_or("View", Eye::name);
                let menu = chooser(ui, name, false, 110.0).on_hover_text("Standard views");
                Popup::menu(&menu)
                    .align(RectAlign::TOP_START)
                    .gap(8.0)
                    .show(|ui| {
                        ui.set_width(118.0);
                        for eye in std::iter::once(Eye::Home).chain(Eye::STANDARD) {
                            let on = camera.view == Some(eye);
                            if ui.selectable_label(on, eye.name()).clicked() {
                                camera.snap(eye);
                                ui.close();
                            }
                        }
                    });
                divider(ui, 20.0);
                let mut toggle = |icon, name, value: &mut bool| {
                    if tool(ui, icon, name, *value).clicked() {
                        *value = !*value;
                    }
                };
                toggle(Icon::Edges, "Mesh edges", &mut view.edges);
                toggle(Icon::Markers, "Supports and loads", &mut view.markers);
                if solved {
                    toggle(Icon::Outline, "Undeformed outline", &mut view.outline);
                    toggle(Icon::Extremes, "Peak locations", &mut view.extremes);
                }
                divider(ui, 20.0);
                let help = tool(ui, Icon::Help, "Mouse and keyboard", false);
                Popup::menu(&help)
                    .align(RectAlign::TOP_END)
                    .gap(8.0)
                    .show(shortcuts);
            });
        });
    })
    .response
    .rect
}

fn shortcuts(ui: &mut Ui) {
    let c = theme::of(ui);
    let command = |key| {
        ui.ctx()
            .format_shortcut(&egui::KeyboardShortcut::new(Modifiers::COMMAND, key))
    };
    let rows = [
        ("Orbit", "Drag".to_owned()),
        ("Pan", "Right-drag or Shift-drag".into()),
        ("Zoom at the cursor", "Scroll or pinch".into()),
        ("Select and probe", "Click a face".into()),
        ("Align the view", "Click the cube".into()),
        ("Fit", "F".into()),
        ("Home view", "Home".into()),
        ("Solve", command(Key::Enter)),
        ("Cancel or deselect", "Esc".into()),
    ];
    egui::Grid::new("shortcuts")
        .spacing(vec2(22.0, 3.0))
        .show(ui, |ui| {
            for (action, input) in rows {
                ui.label(action);
                ui.label(RichText::new(input).font(font(SMALL)).color(c.dim));
                ui.end_row();
            }
        });
}

fn screen(v: DVec3) -> Vec2 {
    vec2(v.x as f32, -v.y as f32)
}

/// A labelled cube standing in the corner of the global axes.
pub(super) fn cube(ui: &Ui, p: &Painter, center: egui::Pos2, camera: &mut Camera) -> bool {
    const R: f32 = 25.0;
    let c = theme::of(ui);
    let bounds = Rect::from_center_size(center, Vec2::splat(96.0));
    let response = ui.interact(bounds, ui.id().with("view-cube"), Sense::click_and_drag());
    if response.dragged() {
        camera.orbit(response.drag_delta());
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }
    let rotation = camera.rotation();
    let at = |v: DVec3| center + screen(rotation * v) * R;
    // An axis runs along a cube edge. Draw it over the cube only when one of
    // the two faces sharing that edge is visible.
    let axis = |k: usize| {
        let unit = DVec3::AXES[k];
        let corner = -DVec3::ONE;
        let facing = |i: usize| (rotation * -DVec3::AXES[i]).z > 0.001;
        let front = facing((k + 1) % 3) || facing((k + 2) % 3);
        let line = [at(corner), at(corner + unit * 2.75)];
        (front, line, at(corner + unit * 3.2))
    };
    let draw_axis = |k: usize| {
        let (_, line, tip) = axis(k);
        p.line_segment(line, theme::stroke(1.8, c.axes[k]));
        p.text(tip, Align2::CENTER_CENTER, AXES[k], bold(SMALL), c.axes[k]);
    };
    for k in 0..3 {
        if !axis(k).0 {
            draw_axis(k);
        }
    }
    let mut snap = None;
    for face in Eye::STANDARD.into_iter().skip(1) {
        let turn = rotation * face.rotation().conjugate();
        let normal = turn * DVec3::Z;
        if normal.z < 0.001 {
            continue;
        }
        let m = center + screen(normal) * R;
        let u = screen(turn * DVec3::X) * R;
        let v = screen(turn * DVec3::Y) * R;
        let quad = [m - u - v, m + u - v, m + u + v, m - u + v];
        let hot = response.hover_pos().is_some_and(|point| {
            let dp = point - m;
            dp.dot(v.rot90()).abs() <= u.dot(v.rot90()).abs()
                && dp.dot(u.rot90()).abs() <= v.dot(u.rot90()).abs()
        });
        let fill = match face {
            Eye::Top | Eye::Bottom => c.solid[0],
            Eye::Right | Eye::Left => c.solid[2],
            _ => c.solid[1],
        };
        p.add(Shape::convex_polygon(
            quad.to_vec(),
            if hot { c.accent } else { fill },
            Stroke::NONE,
        ));
        let line = if c.dark { c.canvas[1] } else { c.dim };
        for i in 0..4 {
            p.line_segment([quad[i], quad[(i + 1) % 4]], (1.0, line));
        }
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            if response.clicked() {
                snap = Some(face);
            }
        }
        if normal.z > 0.28 {
            let mut axis = if u.length() >= 13.0 { u } else { v };
            if axis.x < 0.0 {
                axis = -axis;
            }
            let size = (axis.length() * 0.42).clamp(8.0, 10.5);
            let ink = if hot {
                Color32::WHITE
            } else {
                theme::LIGHT.ink
            };
            let text = p.layout_no_wrap(face.name().into(), bold(size), ink);
            p.add(
                TextShape::new(m - text.size() * 0.5, text, ink)
                    .with_angle_and_anchor(axis.angle(), Align2::CENTER_CENTER),
            );
        }
    }
    for k in 0..3 {
        if axis(k).0 {
            draw_axis(k);
        }
    }
    if let Some(face) = snap {
        camera.snap(face);
        ui.ctx().request_repaint();
    }
    response.hovered() || response.dragged()
}

/// A round length for judging size at the current zoom.
pub(super) fn ruler(p: &Painter, right: egui::Pos2, camera: &Camera) {
    let ink = theme::palette(&p.ctx().style().visuals).dim;
    let target = 84.0 / camera.pixels_per_mm();
    let power = 10.0_f64.powf(target.log10().floor());
    let length = [5., 2., 1.]
        .into_iter()
        .map(|n| n * power)
        .find(|&n| n <= target)
        .unwrap_or(power);
    let left = right - vec2((length * camera.pixels_per_mm()) as f32, 0.);
    p.line_segment([left, right], (1.2, ink));
    for end in [left, right] {
        p.line_segment([end - vec2(0., 4.), end + vec2(0., 1.)], (1.2, ink));
    }
    p.text(
        pos2(left.lerp(right, 0.5).x, right.y - 4.0),
        Align2::CENTER_BOTTOM,
        format!("{} mm", number(length)),
        font(SMALL),
        ink,
    );
}
