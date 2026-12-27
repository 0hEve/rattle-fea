use eframe::egui::{self, *};

pub const WHITE: Color32 = Color32::WHITE;
pub const TEXT: Color32 = Color32::from_rgb(28, 41, 58);
pub const DIM: Color32 = Color32::from_rgb(82, 100, 121);
pub const LINE: Color32 = Color32::from_rgb(216, 224, 233);
pub const HOVER: Color32 = Color32::from_rgb(240, 244, 249);
pub const ACCENT: Color32 = Color32::from_rgb(26, 93, 186);
pub const SELECTED: Color32 = Color32::from_rgb(225, 238, 255);
pub const GREEN: Color32 = Color32::from_rgb(13, 125, 97);
pub const AMBER: Color32 = Color32::from_rgb(166, 87, 8);
pub const RED: Color32 = Color32::from_rgb(181, 53, 55);

pub fn install(ctx: &Context) {
    ctx.set_theme(Theme::Light);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = vec2(7.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 5.0);
        style.spacing.interact_size.y = 25.0;
        style.spacing.combo_width = 100.0;
        style.spacing.window_margin = Margin::same(16);
        style.spacing.menu_margin = Margin::same(5);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(13.0));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::proportional(17.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.0));
        let v = &mut style.visuals;
        v.panel_fill = WHITE;
        v.window_fill = WHITE;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.extreme_bg_color = HOVER;
        v.text_edit_bg_color = Some(WHITE);
        v.faint_bg_color = HOVER;
        v.selection.bg_fill = SELECTED;
        v.selection.stroke = Stroke::new(1.3_f32, ACCENT);
        v.hyperlink_color = ACCENT;
        v.warn_fg_color = AMBER;
        v.error_fg_color = RED;
        v.weak_text_color = Some(DIM);
        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        for (widget, fill, border) in [
            (&mut w.inactive, Color32::from_rgb(249, 251, 253), LINE),
            (&mut w.hovered, HOVER, Color32::from_rgb(166, 185, 206)),
            (&mut w.active, SELECTED, ACCENT),
            (&mut w.open, SELECTED, ACCENT),
        ] {
            widget.weak_bg_fill = fill;
            widget.bg_fill = fill;
            widget.fg_stroke = Stroke::new(1.4_f32, TEXT);
            widget.bg_stroke = Stroke::new(1.0_f32, border);
            widget.corner_radius = 4.into();
            widget.expansion = 0.0;
        }
    });
}

#[derive(Clone, Copy)]
pub enum Icon {
    Block,
    Import,
    Open,
    Save,
    Material,
    Mesh,
    Support,
    Force,
    Pressure,
    Gravity,
    Solve,
    Export,
    Setup,
    Face,
    Results,
    Stress,
    Motion,
    Info,
    Warning,
    Add,
    Outline,
    Markers,
    Check,
    Chevron,
    Close,
    Probe,
}

// Paths share a 20 × 20 grid. Keep the line weights in screen points on HiDPI displays.
impl Icon {
    pub fn draw(self, painter: &Painter, center: Pos2, color: Color32) {
        let p = |(x, y): (u8, u8)| center + vec2(x as f32 - 10.0, y as f32 - 10.0);
        let stroke = Stroke::new(1.45_f32, color);
        let line = |points: &[(u8, u8)]| {
            painter.add(Shape::line(points.iter().copied().map(p).collect(), stroke));
        };
        let dot = |at| {
            painter.circle_filled(p(at), 1.1, color);
        };
        let ring = |at, r| {
            painter.circle_stroke(p(at), r, stroke);
        };
        let triangle = |a, b, c| {
            painter.add(Shape::convex_polygon(
                vec![p(a), p(b), p(c)],
                color,
                Stroke::NONE,
            ));
        };
        match self {
            Self::Block => {
                line(&[
                    (2, 6),
                    (10, 2),
                    (18, 6),
                    (18, 14),
                    (10, 18),
                    (2, 14),
                    (2, 6),
                    (10, 10),
                    (18, 6),
                ]);
                line(&[(10, 10), (10, 18)]);
            }
            Self::Open => {
                line(&[(2, 16), (2, 4), (8, 4), (10, 6), (16, 6), (16, 9)]);
                line(&[(2, 16), (5, 9), (19, 9), (16, 16), (2, 16)]);
            }
            Self::Import | Self::Export => {
                line(&[(3, 12), (3, 17), (17, 17), (17, 12)]);
                line(&[(10, 2), (10, 13)]);
                if matches!(self, Self::Import) {
                    line(&[(6, 9), (10, 13), (14, 9)]);
                } else {
                    line(&[(6, 6), (10, 2), (14, 6)]);
                }
            }
            Self::Save => {
                line(&[(3, 3), (14, 3), (17, 6), (17, 17), (3, 17), (3, 3)]);
                line(&[(6, 3), (6, 8), (13, 8), (13, 3)]);
                line(&[(6, 17), (6, 12), (14, 12), (14, 17)]);
            }
            Self::Material => {
                line(&[(2, 6), (10, 2), (18, 6), (10, 10), (2, 6)]);
                for y in [10, 14] {
                    line(&[(2, y), (10, y + 4), (18, y)]);
                }
            }
            Self::Mesh => {
                line(&[
                    (2, 16),
                    (6, 3),
                    (18, 5),
                    (15, 17),
                    (2, 16),
                    (10, 10),
                    (6, 3),
                ]);
                line(&[(18, 5), (10, 10), (15, 17)]);
                dot((10, 10));
            }
            Self::Support => {
                line(&[(3, 13), (10, 3), (17, 13), (3, 13)]);
                line(&[(1, 13), (19, 13)]);
                for x in [5, 10, 15] {
                    line(&[(x, 14), (x - 3, 17)]);
                }
            }
            Self::Force => {
                line(&[(4, 16), (16, 4)]);
                line(&[(7, 4), (16, 4), (16, 13)]);
            }
            Self::Pressure => {
                for x in [4, 10, 16] {
                    line(&[(x, 3), (x, 12)]);
                    line(&[(x - 2, 9), (x, 12), (x + 2, 9)]);
                }
                line(&[(1, 16), (19, 16)]);
            }
            Self::Gravity => {
                ring((10, 5), 3.0);
                line(&[(10, 8), (10, 18)]);
                line(&[(6, 14), (10, 18), (14, 14)]);
            }
            Self::Solve => triangle((5, 2), (18, 10), (5, 18)),
            Self::Setup => {
                for (y, x) in [(5, 7), (10, 13), (15, 8)] {
                    line(&[(2, y), (x - 2, y)]);
                    line(&[(x + 2, y), (18, y)]);
                    ring((x, y), 1.9);
                }
            }
            Self::Face => {
                line(&[(2, 16), (7, 4), (18, 4), (13, 16), (2, 16)]);
                line(&[(6, 13), (13, 7)]);
            }
            Self::Results => {
                line(&[(3, 3), (3, 17), (18, 17)]);
                line(&[(7, 13), (7, 10)]);
                line(&[(11, 13), (11, 5)]);
                line(&[(15, 13), (15, 8)]);
            }
            Self::Stress => {
                ring((10, 10), 7.4);
                ring((11, 9), 4.3);
                dot((12, 8));
            }
            Self::Motion => {
                line(&[
                    (2, 5),
                    (8, 5),
                    (13, 7),
                    (18, 11),
                    (16, 15),
                    (10, 11),
                    (7, 10),
                    (2, 10),
                    (2, 5),
                ]);
            }
            Self::Info | Self::Warning => {
                if matches!(self, Self::Info) {
                    ring((10, 10), 7.5);
                    line(&[(10, 9), (10, 14)]);
                    dot((10, 6));
                } else {
                    line(&[(10, 2), (19, 17), (1, 17), (10, 2)]);
                    line(&[(10, 8), (10, 11)]);
                    dot((10, 14));
                }
            }
            Self::Add => {
                line(&[(4, 10), (16, 10)]);
                line(&[(10, 4), (10, 16)]);
            }
            Self::Outline => {
                line(&[(3, 8), (3, 3), (8, 3)]);
                line(&[(12, 3), (17, 3), (17, 8)]);
                line(&[(17, 12), (17, 17), (12, 17)]);
                line(&[(8, 17), (3, 17), (3, 12)]);
            }
            Self::Markers => {
                line(&[(5, 17), (5, 3), (16, 3), (13, 7), (16, 11), (5, 11)]);
            }
            Self::Check => line(&[(3, 10), (8, 15), (17, 5)]),
            Self::Chevron => line(&[(6, 8), (10, 12), (14, 8)]),
            Self::Close => {
                line(&[(5, 5), (15, 15)]);
                line(&[(5, 15), (15, 5)]);
            }
            Self::Probe => {
                ring((10, 10), 5.4);
                line(&[(10, 1), (10, 6)]);
                line(&[(10, 14), (10, 19)]);
                line(&[(1, 10), (6, 10)]);
                line(&[(14, 10), (19, 10)]);
            }
        }
    }
}

pub fn icon(ui: &mut Ui, shape: Icon, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    shape.draw(ui.painter(), r.center(), color);
}

fn interactive(ui: &mut Ui, size: Vec2, label: &str) -> (Rect, Response) {
    let (rect, res) = ui.allocate_exact_size(size, Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    (rect, res)
}

pub fn command(ui: &mut Ui, shape: Icon, label: &str, compact: bool, active: bool) -> Response {
    let text = ui
        .painter()
        .layout_no_wrap(label.into(), FontId::proportional(13.0), TEXT);
    let width = if compact { 30.0 } else { text.size().x + 39.0 };
    let (rect, res) = interactive(ui, vec2(width, 30.0), label);
    let primary = matches!(shape, Icon::Solve);
    let hover = res.hovered() || res.has_focus();
    let (fill, color) = if primary {
        (
            if hover {
                Color32::from_rgb(20, 75, 156)
            } else {
                ACCENT
            },
            WHITE,
        )
    } else if active {
        (SELECTED, ACCENT)
    } else {
        (if hover { HOVER } else { Color32::TRANSPARENT }, TEXT)
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, fill);
    shape.draw(painter, pos2(rect.left() + 15.0, rect.center().y), color);
    if !compact {
        painter.galley_with_override_text_color(
            pos2(rect.left() + 30.0, rect.center().y - text.size().y / 2.0),
            text,
            color,
        );
    }
    res
}

pub fn tree_row(ui: &mut Ui, shape: Icon, label: &str, suffix: &str, active: bool) -> Response {
    let (r, res) = interactive(ui, vec2(ui.available_width(), 28.0), label);
    let p = ui.painter();
    if active || res.hovered() || res.has_focus() {
        p.rect_filled(r, 4.0, if active { SELECTED } else { HOVER });
    }
    let y = r.center().y;
    let color = if active { ACCENT } else { DIM };
    shape.draw(p, pos2(r.left() + 16.0, y), color);
    let right = p.text(
        pos2(r.right() - 8.0, y),
        Align2::RIGHT_CENTER,
        suffix,
        FontId::proportional(12.0),
        color,
    );
    let clip = Rect::from_min_max(r.min, pos2(right.left() - 4.0, r.bottom()));
    let name = p.with_clip_rect(clip).text(
        pos2(r.left() + 33.0, y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        if active { ACCENT } else { TEXT },
    );
    if name.right() > clip.right() {
        res.on_hover_text(label)
    } else {
        res
    }
}

pub fn primary(ui: &mut Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).color(WHITE))
            .fill(ACCENT)
            .stroke(Stroke::NONE)
            .min_size(vec2(0.0, 28.0)),
    )
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(3.0);
    ui.label(RichText::new(title).strong().color(TEXT).size(13.0));
}

pub fn detail(ui: &mut Ui, label: &str, value: impl ToString) {
    let value = value.to_string();
    let width = |s: &str, f: FontId| ui.painter().layout_no_wrap(s.to_owned(), f, TEXT).size().x;
    let needed = width(label, FontId::proportional(13.0)) + width(&value, FontId::monospace(12.0));
    if needed + ui.spacing().item_spacing.x > ui.available_width() {
        ui.label(RichText::new(label).color(DIM));
        ui.add(Label::new(RichText::new(value).monospace()).wrap());
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.monospace(value);
        });
    });
}

pub fn number(n: f64) -> String {
    if n == 0.0 {
        return "0".into();
    }
    if !(0.001..100_000.0).contains(&n.abs()) {
        return format!("{n:.3e}");
    }
    let decimals = (4.0 - n.abs().log10().floor()).max(1.0) as usize;
    format!("{n:.decimals$}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

pub fn vector(v: [f64; 3]) -> String {
    v.map(number).join(", ")
}

pub fn count(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", count(n / 1000), n % 1000)
    }
}

/// Reject NaN and infinity at entry so the JSON writer cannot turn them into null.
pub fn value_field<T: emath::Numeric>(value: &mut T) -> DragValue<'_> {
    DragValue::new(value).custom_parser(|text| {
        text.trim()
            .replace('−', "-")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    })
}
