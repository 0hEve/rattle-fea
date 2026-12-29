use eframe::egui::{
    self, pos2, vec2, Align, Align2, Area, Button, Color32, Id, Layout, Order, Painter, Popup,
    PopupCloseBehavior, Rect, RichText, Sense, Ui,
};
use glam::DVec3;
use rattle_core::{Mesh, Solution, Tensor, V3};

use super::{Pick, View};
use crate::icons::Icon;
use crate::theme::{self, bold, font, SMALL};
use crate::widgets::{chooser, tool, value_field};

#[derive(PartialEq, Copy, Clone, Debug)]
pub enum Field {
    Solid,
    VonMises,
    PrincipalMax,
    PrincipalMin,
    Displacement,
    Ux,
    Uy,
    Uz,
    Sxx,
    Syy,
    Szz,
    Sxy,
    Syz,
    Szx,
}

impl Field {
    const STRESS: [Self; 9] = [
        Self::VonMises,
        Self::PrincipalMax,
        Self::PrincipalMin,
        Self::Sxx,
        Self::Syy,
        Self::Szz,
        Self::Sxy,
        Self::Syz,
        Self::Szx,
    ];
    const MOTION: [Self; 4] = [Self::Displacement, Self::Ux, Self::Uy, Self::Uz];

    pub fn title(self) -> &'static str {
        match self {
            Self::Solid => "No field",
            Self::VonMises => "von Mises stress",
            Self::PrincipalMax => "Max principal stress",
            Self::PrincipalMin => "Min principal stress",
            Self::Displacement => "Displacement",
            Self::Ux => "Displacement X",
            Self::Uy => "Displacement Y",
            Self::Uz => "Displacement Z",
            Self::Sxx => "Normal stress XX",
            Self::Syy => "Normal stress YY",
            Self::Szz => "Normal stress ZZ",
            Self::Sxy => "Shear stress XY",
            Self::Syz => "Shear stress YZ",
            Self::Szx => "Shear stress ZX",
        }
    }

    pub fn unit(self) -> &'static str {
        if self.nodal() {
            "mm"
        } else {
            "MPa"
        }
    }

    /// The value a pick shows, from the node or element the scale colors.
    pub fn sample(self, solution: &Solution, pick: Pick) -> f64 {
        if self.nodal() {
            self.displacement(solution.displacement[pick.node])
        } else {
            self.stress(solution.stress[pick.element])
        }
    }

    pub fn nodal(self) -> bool {
        matches!(self, Self::Displacement | Self::Ux | Self::Uy | Self::Uz)
    }

    pub fn displacement(self, u: V3) -> f64 {
        match self {
            Self::Displacement => DVec3::from_array(u).length(),
            Self::Ux => u[0],
            Self::Uy => u[1],
            Self::Uz => u[2],
            _ => unreachable!(),
        }
    }

    pub fn stress(self, s: Tensor) -> f64 {
        match self {
            Self::VonMises => rattle_core::von_mises(s),
            Self::PrincipalMax => rattle_core::principal_stresses(s)[0],
            Self::PrincipalMin => rattle_core::principal_stresses(s)[2],
            Self::Sxx => s[0],
            Self::Syy => s[1],
            Self::Szz => s[2],
            Self::Sxy => s[3],
            Self::Syz => s[4],
            Self::Szx => s[5],
            _ => unreachable!(),
        }
    }
}

const MAGNITUDE: [[u8; 3]; 7] = [
    [44, 66, 165],
    [25, 129, 210],
    [14, 182, 191],
    [89, 202, 128],
    [236, 218, 76],
    [246, 139, 53],
    [203, 48, 47],
];
const SIGNED: [[u8; 3]; 7] = [
    [36, 74, 164],
    [62, 132, 201],
    [146, 196, 226],
    [237, 241, 243],
    [244, 181, 145],
    [222, 99, 72],
    [177, 42, 48],
];

/// A value and the node or element that holds it.
pub(super) type Extreme = (f64, usize);

pub(super) struct Plot {
    pub field: Field,
    pub palette: [[u8; 3]; 7],
    pub min: Extreme,
    pub max: Extreme,
    low: f64,
    high: f64,
}

impl Plot {
    pub fn new(field: Field, displacement: &[V3], stress: &[Tensor]) -> Self {
        // Use the entire analysis for the scale, including buried elements.
        let mut min = (f64::INFINITY, 0);
        let mut max = (f64::NEG_INFINITY, 0);
        let mut include = |i: usize, v: f64| {
            if v < min.0 {
                min = (v, i);
            }
            if v > max.0 {
                max = (v, i);
            }
        };
        if field.nodal() {
            for (i, &u) in displacement.iter().enumerate() {
                include(i, field.displacement(u));
            }
        } else {
            for (i, &s) in stress.iter().enumerate() {
                include(i, field.stress(s));
            }
        }
        let (mut low, mut high) = (min.0, max.0);
        let signed = low < 0.0 && high > 0.0;
        if signed {
            high = high.max(-low);
            low = -high;
        } else if low != high && high - low < 0.005 * high.abs().max(low.abs()) {
            // Avoid turning solver noise in an almost uniform stress field
            // into a full rainbow with indistinguishable tick labels.
            low = low.min(0.0);
            high = high.max(0.0);
        }
        Self {
            field,
            min,
            max,
            low,
            high,
            palette: if signed { SIGNED } else { MAGNITUDE },
        }
    }

    /// Whether the field varies enough for the location of its peak to matter.
    pub fn varies(&self) -> bool {
        self.max.0 - self.min.0 > 0.01 * self.max.0.abs().max(self.min.0.abs())
    }

    pub fn values(&self, mesh: &Mesh, displacement: &[V3], stress: &[Tensor]) -> Vec<f32> {
        let field = self.field;
        let mut values = Vec::with_capacity(mesh.facets.len() * 3);
        for facet in &mesh.facets {
            if field.nodal() {
                values.extend(
                    facet
                        .nodes
                        .map(|i| self.normalize(field.displacement(displacement[i as usize]))),
                );
            } else {
                // Three identical scalars prevent any averaging between tets.
                let value = field.stress(stress[facet.owner as usize]);
                values.extend([self.normalize(value); 3]);
            }
        }
        values
    }

    pub fn normalize(&self, value: f64) -> f32 {
        if self.high == self.low {
            return if self.high == 0.0 { 0.0 } else { 0.5 };
        }
        ((value - self.low) / (self.high - self.low)) as f32
    }

    fn color(&self, i: usize) -> Color32 {
        let [r, g, b] = self.palette[i];
        Color32::from_rgb(r, g, b)
    }

    /// The gradient with its ticks. The needle reads the point under the cursor.
    fn ruler(&self, ui: &mut Ui, needle: Option<f64>) {
        let c = theme::of(ui);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), Sense::hover());
        let p = ui.painter();
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 11.0));
        if self.high == self.low {
            let color = self.color(if self.high == 0.0 { 0 } else { 3 });
            p.rect_filled(bar, 2.0, color);
            let at = r.left_bottom() + vec2(0.0, 1.0);
            p.text(
                at,
                Align2::LEFT_BOTTOM,
                number(self.high),
                font(SMALL),
                c.dim,
            );
        } else {
            let x = |value: f64| bar.left() + bar.width() * self.normalize(value);
            let mut strip = egui::Mesh::default();
            for i in 0..=6 {
                let x = bar.left() + bar.width() * i as f32 / 6.0;
                strip.colored_vertex(pos2(x, bar.top()), self.color(i));
                strip.colored_vertex(pos2(x, bar.bottom()), self.color(i));
                let k = 2 * i as u32;
                if k > 0 {
                    strip.add_triangle(k - 2, k - 1, k);
                    strip.add_triangle(k, k - 1, k + 1);
                }
            }
            p.add(strip);
            // Fade the colors no element or node uses on a symmetric scale.
            for unused in [
                Rect::from_min_max(bar.min, pos2(x(self.min.0), bar.bottom())),
                Rect::from_min_max(pos2(x(self.max.0), bar.top()), bar.max),
            ] {
                if unused.width() > 1.5 {
                    p.rect_filled(unused, 0.0, c.panel.gamma_multiply(0.78));
                }
            }
            let pill = needle.map(|value| {
                let x = x(value).clamp(bar.left() + 1.0, bar.right() - 1.0);
                let text = p.layout_no_wrap(number(value), bold(SMALL), c.ink);
                let half = text.size().x / 2.0 + 6.0;
                let center = x.clamp(r.left() + half - 4.0, r.right() - half + 4.0);
                let at = pos2(center, r.bottom() - 6.5);
                let pill = Rect::from_center_size(at, vec2(2.0 * half, 17.0));
                (x, text, pill)
            });
            let steps = match bar.width() {
                w if w >= 400.0 => 6,
                w if w >= 250.0 => 4,
                _ => 2,
            };
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let x = bar.left() + bar.width() * t as f32;
                let text = number(self.low + t * (self.high - self.low));
                let text = p.layout_no_wrap(text, font(SMALL), c.dim);
                let left = match i {
                    0 => x,
                    i if i == steps => x - text.size().x,
                    _ => {
                        let tick = bar.bottom()..=bar.bottom() + 3.0;
                        p.vline(x, tick, theme::stroke(1.0, c.edge));
                        x - text.size().x / 2.0
                    }
                };
                let at = pos2(left, r.bottom() + 1.0 - text.size().y);
                let bounds = Rect::from_min_size(at, text.size()).expand2(vec2(3.0, 0.0));
                // The reading replaces any tick label it would run into.
                if pill.as_ref().is_none_or(|(.., p)| !p.intersects(bounds)) {
                    p.galley(at, text, c.dim);
                }
            }
            if let Some((x, text, pill)) = pill {
                let stem = bar.top() - 3.0..=pill.top();
                p.vline(x, stem.clone(), theme::stroke(4.0, c.panel));
                p.vline(x, stem, theme::stroke(2.0, c.ink));
                let line = theme::stroke(1.0, c.ink);
                p.rect(pill, 4.0, c.panel, line, egui::StrokeKind::Inside);
                p.galley(pill.center() - text.size() / 2.0, text, c.ink);
            }
        }
    }
}

fn field_menu(ui: &mut Ui, field: &mut Field) {
    ui.set_width(176.0);
    ui.spacing_mut().item_spacing.y = 1.0;
    ui.spacing_mut().interact_size.y = 23.0;
    let c = theme::of(ui);
    for (group, fields) in [
        ("Stress, MPa", &Field::STRESS[..]),
        ("Displacement, mm", &Field::MOTION[..]),
    ] {
        ui.add_space(3.0);
        ui.label(
            RichText::new(format!("  {group}"))
                .font(font(SMALL))
                .color(c.dim),
        );
        for &choice in fields {
            entry(ui, field, choice);
        }
    }
    ui.separator();
    entry(ui, field, Field::Solid);
}

fn entry(ui: &mut Ui, field: &mut Field, choice: Field) {
    let on = *field == choice;
    let button = Button::new(choice.title())
        .selected(on)
        .frame_when_inactive(false)
        .min_size(vec2(ui.available_width(), 0.0));
    if ui.add(button).clicked() {
        *field = choice;
        ui.close();
    }
}

fn deformation(ui: &mut Ui, view: &mut View, auto: f64) {
    ui.spacing_mut().item_spacing.x = 2.0;
    // Right to left.
    let menu = tool(ui, Icon::Down, "Deformation presets", false);
    Popup::menu(&menu).show(|ui| {
        ui.set_width(226.0);
        let true_scale = !view.auto_warp && view.warp == 1.0;
        let none = !view.auto_warp && view.warp == 0.0;
        for (label, on, warp) in [
            ("Automatic, peak at 6% of the part", view.auto_warp, None),
            ("True scale, 1×", true_scale, Some(1.0)),
            ("Undeformed, 0×", none, Some(0.0)),
        ] {
            if ui.selectable_label(on, label).clicked() {
                view.auto_warp = warp.is_none();
                view.warp = warp.unwrap_or(auto);
                ui.close();
            }
        }
    });
    let speed = (view.warp * 0.01).max(0.01);
    let suffix = if view.auto_warp { "× auto" } else { "×" };
    let field = value_field(&mut view.warp)
        .range(0.0..=f32::MAX as f64)
        .speed(speed)
        .max_decimals(if view.auto_warp { 1 } else { 4 })
        .suffix(suffix);
    if ui
        .add_sized([88.0, 24.0], field)
        .on_hover_text("Deformation scale. Drag or type a factor. 0 shows the part undeformed.")
        .changed()
    {
        view.auto_warp = false;
    }
    let (r, icon) = ui.allocate_exact_size(vec2(22.0, 24.0), Sense::hover());
    let c = theme::of(ui);
    Icon::Motion.draw(ui.painter(), r.center(), 17.0, c, c.dim);
    icon.on_hover_text("Deformation scale");
}

/// The color scale names the field, changes it and reads it.
pub(super) fn scale(
    ui: &Ui,
    free: Rect,
    view: &mut View,
    plot: Option<&Plot>,
    auto: f64,
    needle: Option<f64>,
) -> Rect {
    // Share the top edge with the view cube when there is room.
    let room = free.width() - if free.width() >= 520.0 { 130.0 } else { 0.0 };
    let width = room.clamp(210.0, 580.0);
    let c = theme::of(ui);
    Area::new(Id::new("scale"))
        .order(Order::Middle)
        .fixed_pos(free.min)
        .constrain(false)
        .movable(false)
        .show(ui.ctx(), |ui| {
            theme::floating(c)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.set_width(width - 22.0);
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.add_space(-8.0);
                        let label = view.field.title();
                        let limit = ui.available_width() - 146.0;
                        let menu =
                            chooser(ui, label, true, limit).on_hover_text("Change the field");
                        Popup::menu(&menu)
                            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| field_menu(ui, &mut view.field));
                        if view.field != Field::Solid && width >= 430.0 {
                            let (unit, tip) = if view.field.nodal() {
                                (
                                    "mm at nodes",
                                    "Interpolated between the nodes of each element.",
                                )
                            } else {
                                (
                                    "MPa per element",
                                    "Raw element values. Nothing is averaged between elements.",
                                )
                            };
                            ui.label(RichText::new(unit).font(font(SMALL)).color(c.dim))
                                .on_hover_text(tip);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            deformation(ui, view, auto);
                        });
                    });
                    if let Some(plot) = plot {
                        plot.ruler(ui, needle);
                    }
                });
        })
        .response
        .rect
}

// The painter spans the whole window, including the space behind the panels.
// Keep the label in the same clear area we used to frame the model.
fn callout_rect(area: Rect, at: egui::Pos2, size: egui::Vec2, up: bool) -> Rect {
    let dx = if at.x + 24.0 + size.x <= area.right() {
        24.0
    } else {
        -24.0 - size.x
    };
    let room = 24.0 + size.y / 2.0;
    let above = (up && at.y - room >= area.top()) || at.y + room > area.bottom();
    let dy = if above { -room } else { 24.0 - size.y / 2.0 };
    let min = (at + vec2(dx, dy)).min(area.max - size).max(area.min);
    Rect::from_min_size(min, size)
}

/// Mark where the field peaks. A peak behind the surface gets a hollow ring.
pub(super) fn callout(
    p: &Painter,
    area: Rect,
    at: egui::Pos2,
    up: bool,
    hidden: bool,
    label: &str,
) {
    let c = theme::palette(&p.ctx().style().visuals);
    let text = p.layout_no_wrap(label.into(), bold(SMALL), c.ink);
    let size = text.size() + vec2(12.0, 5.0);
    let pill = callout_rect(area.shrink(4.0), at, size, up);
    let elbow = if at.x < pill.center().x {
        pill.left_center()
    } else {
        pill.right_center()
    };
    let line = [at + 5.0 * (elbow - at).normalized(), elbow];
    for (width, color) in [(3.0, c.panel), (1.2, c.ink)] {
        if hidden && width < 2.0 {
            p.extend(egui::Shape::dashed_line(&line, (width, color), 3.0, 2.5));
        } else {
            p.line_segment(line, (width, color));
        }
    }
    p.circle(
        at,
        4.5,
        if hidden { Color32::TRANSPARENT } else { c.ink },
        theme::stroke(1.6, if hidden { c.ink } else { c.panel }),
    );
    p.rect(
        pill,
        4.0,
        c.panel,
        theme::stroke(1.0, c.edge),
        egui::StrokeKind::Inside,
    );
    p.galley(pill.center() - text.size() / 2.0, text, c.ink);
}

pub(super) fn number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(0.001..10_000.0).contains(&value.abs()) {
        return format!("{value:.3e}");
    }
    let digits = (3.0 - value.abs().log10().floor()).max(0.0) as usize;
    let text = format!("{value:.digits$}");
    if digits > 0 {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_labels_clear_the_panels_scale_and_navigation() {
        let area = Rect::from_min_max(pos2(241., 145.), pos2(1048., 779.));
        let size = vec2(91., 22.);
        // The tip of the million-node cantilever sits by the Results panel.
        let tip = pos2(961., 566.);
        assert!(callout_rect(area, tip, size, true).right() < tip.x);
        for at in [
            area.min,
            area.right_top(),
            area.left_bottom(),
            area.max,
            tip,
        ] {
            for up in [false, true] {
                let label = callout_rect(area, at, size, up);
                assert!(area.contains_rect(label));
                assert!(!label.contains(at));
            }
        }
    }

    #[test]
    fn component_order_matches_the_engine() {
        let tensor = [-2., 3., 4., -5., 6., -7.];
        assert_eq!(
            [
                Field::Sxx,
                Field::Syy,
                Field::Szz,
                Field::Sxy,
                Field::Syz,
                Field::Szx
            ]
            .map(|field| field.stress(tensor)),
            tensor
        );
        let u = [3., -4., 0.];
        assert_eq!(
            [Field::Ux, Field::Uy, Field::Uz].map(|field| field.displacement(u)),
            u
        );
        assert_eq!(Field::Displacement.displacement(u), 5.);
    }

    #[test]
    fn principal_fields_use_signed_element_extrema_including_repeated_roots() {
        let stress = [
            [-8., -8., -8., 0., 0., 0.],
            [0., 0., 0., -12., 0., 0.],
            [5., 5., 5., 0., 0., 0.],
        ];
        for (field, values) in [
            (Field::PrincipalMax, [-8., 12., 5.]),
            (Field::PrincipalMin, [-8., -12., 5.]),
        ] {
            assert!(!field.nodal());
            assert_eq!(stress.map(|s| field.stress(s)), values);
            let plot = Plot::new(field, &[], &stress);
            assert_eq!(plot.palette, SIGNED);
            assert_eq!((plot.low, plot.high), (-12., 12.));
            // The callouts point at the elements that hold the extremes.
            assert_eq!(plot.max.0, values.into_iter().fold(f64::MIN, f64::max));
            assert_eq!(values[plot.max.1], plot.max.0);
            assert_eq!(values[plot.min.1], plot.min.0);
            assert!(plot.varies());
        }
    }

    #[test]
    fn raw_element_contours_do_not_average_at_shared_nodes() {
        let mesh = Mesh {
            facets: vec![
                rattle_core::Facet {
                    nodes: [0, 1, 2],
                    owner: 1,
                    face: 0,
                },
                rattle_core::Facet {
                    nodes: [1, 2, 3],
                    owner: 0,
                    face: 0,
                },
            ],
            ..Mesh::default()
        };
        let stress = [[-3.; 6], [1.; 6], [4.; 6]];
        let u = [[0.; 3], [1.; 3], [2.; 3], [4.; 3]];
        let contour = Plot::new(Field::Szz, &u, &stress);
        // The buried +4 element sets the upper limit.
        assert_eq!(
            contour.values(&mesh, &u, &stress),
            vec![0.625, 0.625, 0.625, 0.125, 0.125, 0.125]
        );
        let nodal = Plot::new(Field::Ux, &u, &stress);
        assert_eq!(
            nodal.values(&mesh, &u, &stress),
            vec![0., 0.25, 0.5, 0.25, 0.5, 1.]
        );
        let flat = Plot::new(Field::Syz, &u, &[[1.; 6]; 3]);
        assert_eq!(flat.normalize(1.), 0.5);
    }

    #[test]
    fn near_constant_fields_do_not_amplify_roundoff() {
        for x in [-10., 10.] {
            let contour = Plot::new(Field::Sxx, &[], &[[x; 6], [x + 1e-8; 6]]);
            assert!((contour.normalize(x) - contour.normalize(x + 1e-8)).abs() < 1e-6);
            assert!(!contour.varies());
        }
    }

    #[test]
    fn number_format_keeps_sign_and_integer_zeroes() {
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(-0.012345), "-0.01235");
        assert_eq!(number(1200.), "1200");
        assert_eq!(number(1.25e-8), "1.250e-8");
    }
}
