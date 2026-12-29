//! Controls with one look across the ribbon, browser, panels and viewport.
use crate::icons::Icon;
use crate::theme::{self, bold, font, Palette, BODY, SMALL};
use eframe::egui::*;
use rattle_core::V3;

pub const AXES: [&str; 3] = ["X", "Y", "Z"];

/// A custom-painted button keeps egui's focus, keyboard and accessibility info.
fn target(ui: &mut Ui, size: Vec2, label: &str, selected: Option<bool>) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| match selected {
        Some(on) => WidgetInfo::selected(WidgetType::SelectableLabel, enabled, on, label),
        None => WidgetInfo::labeled(WidgetType::Button, enabled, label),
    });
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            5.0,
            theme::stroke(1.5, theme::of(ui).mark),
            StrokeKind::Inside,
        );
    }
    (rect, response)
}

fn state_fill(c: &Palette, response: &Response, on: bool) -> Color32 {
    if response.is_pointer_button_down_on() {
        c.press
    } else if on {
        c.selected
    } else if response.hovered() {
        c.hover
    } else {
        Color32::TRANSPARENT
    }
}

/// Ribbon commands always show their name. `slack` spreads them on wide windows.
pub fn ribbon(ui: &mut Ui, icon: Icon, label: &str, on: bool, slack: f32) -> Response {
    let c = theme::of(ui);
    let text = ui
        .painter()
        .layout_no_wrap(label.into(), font(SMALL), c.ink);
    let width = (text.size().x + 9.0 + slack).max(40.0 + slack);
    let (rect, response) = target(ui, vec2(width, 52.0), label, Some(on));
    let p = ui.painter();
    p.rect_filled(rect, 5.0, state_fill(c, &response, on));
    let ink = if on { c.mark } else { c.ink };
    icon.draw(p, rect.center_top() + vec2(0.0, 18.0), 23.0, c, ink);
    let at = pos2(
        rect.center().x - text.size().x / 2.0,
        rect.bottom() - 4.0 - text.size().y,
    );
    p.galley_with_override_text_color(at, text, ink);
    response
}

/// The one filled command in the window.
pub fn ribbon_primary(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let c = theme::of(ui);
    let (rect, response) = target(ui, vec2(62.0, 52.0), label, None);
    let p = ui.painter();
    let (fill, ink) = if !ui.is_enabled() {
        (c.raised, c.ink)
    } else if response.hovered() {
        (c.accent_hover, Color32::WHITE)
    } else {
        (c.accent, Color32::WHITE)
    };
    p.rect_filled(rect, 6.0, fill);
    if response.has_focus() {
        p.rect_stroke(
            rect.shrink(2.5),
            4.0,
            theme::stroke(1.5, Color32::WHITE),
            StrokeKind::Inside,
        );
    }
    icon.draw(p, rect.center_top() + vec2(0.0, 18.0), 20.0, c, ink);
    p.text(
        rect.center_bottom() - vec2(0.0, 5.0),
        Align2::CENTER_BOTTOM,
        label,
        bold(SMALL),
        ink,
    );
    response
}

/// A compact icon button. The name is its tooltip and accessible label.
pub fn tool(ui: &mut Ui, icon: Icon, name: &str, on: bool) -> Response {
    let c = theme::of(ui);
    let (rect, response) = target(ui, Vec2::splat(28.0), name, Some(on));
    let p = ui.painter();
    p.rect_filled(rect, 5.0, state_fill(c, &response, on));
    let ink = if on { c.mark } else { c.ink };
    icon.draw(p, rect.center(), 17.0, c, ink);
    response.on_hover_text(name)
}

/// A name with a chevron, for menus that show the current choice.
pub fn chooser(ui: &mut Ui, label: &str, strong: bool, max_width: f32) -> Response {
    let c = theme::of(ui);
    let mut job = text::LayoutJob::simple_singleline(
        label.into(),
        if strong { bold(BODY + 0.5) } else { font(BODY) },
        c.ink,
    );
    job.wrap = text::TextWrapping::truncate_at_width(max_width - 31.0);
    let text = ui.fonts_mut(|f| f.layout_job(job));
    let (rect, response) = target(ui, vec2(text.size().x + 31.0, 26.0), label, None);
    let p = ui.painter();
    p.rect_filled(rect, 5.0, state_fill(c, &response, false));
    let y = rect.center().y;
    p.galley(
        pos2(rect.left() + 8.0, y - text.size().y / 2.0),
        text,
        c.ink,
    );
    Icon::Down.draw(p, pos2(rect.right() - 13.0, y), 13.0, c, c.dim);
    response
}

/// A combo box with the same chevron as every other menu.
pub fn combo(ui: &Ui, id: &str, selected: impl Into<WidgetText>) -> ComboBox {
    ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .truncate()
        .selected_text(selected)
        .icon(|ui: &Ui, rect, _: &style::WidgetVisuals, _| {
            let c = theme::of(ui);
            Icon::Down.draw(ui.painter(), rect.center(), 14.0, c, c.dim);
        })
}

/// A slider whose whole track is visible on a panel.
pub fn slider(ui: &mut Ui, value: &mut f64, range: std::ops::RangeInclusive<f64>) -> Response {
    let c = theme::of(ui);
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.selection.bg_fill = c.accent;
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.bg_fill = c.press;
            w.fg_stroke = theme::stroke(1.5, c.accent);
        }
        ui.spacing_mut().slider_rail_height = 4.0;
        ui.add(
            Slider::new(value, range)
                .show_value(false)
                .trailing_fill(true),
        )
    })
    .inner
}

/// A panel's content, scrolling only once it runs out of room. A mouse drag
/// or a quick click must not move it, but a finger can.
pub fn scroll(ui: &Ui, id: impl std::hash::Hash, height: f32) -> ScrollArea {
    let source = scroll_area::ScrollSource {
        drag: ui.input(|i| i.has_touch_screen()),
        ..scroll_area::ScrollSource::ALL
    };
    ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, true])
        .max_height(height)
        .scroll_source(source)
}

pub fn divider(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, height), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        theme::stroke(1.0, theme::of(ui).line),
    );
}

/// One entry in the browser. The value is what an engineer would check first.
pub struct Row<'a> {
    pub icon: Icon,
    pub label: &'a str,
    pub value: &'a str,
    pub on: bool,
    pub indent: bool,
    pub tone: Option<Color32>,
}

impl Row<'_> {
    pub fn show(self, ui: &mut Ui) -> Response {
        let c = theme::of(ui);
        let (r, response) = target(
            ui,
            vec2(ui.available_width(), 27.0),
            self.label,
            Some(self.on),
        );
        let p = ui.painter();
        p.rect_filled(r, 5.0, state_fill(c, &response, self.on));
        let y = r.center().y;
        let left = r.left() + if self.indent { 24.0 } else { 6.0 };
        let ink = self.tone.unwrap_or(c.ink);
        self.icon.draw(p, pos2(left + 9.0, y), 17.0, c, ink);
        let start = left + 25.0;
        let room = r.right() - 8.0 - start;
        let line = |text: &str, id, color, width| {
            let mut job = text::LayoutJob::simple_singleline(text.into(), id, color);
            job.wrap = text::TextWrapping::truncate_at_width(width);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let label = line(self.label, font(BODY), ink, room);
        let used = label.size().x + 10.0;
        let value = line(self.value, font(SMALL), c.dim, (room - used).max(0.0));
        let clipped =
            label.elided || value.elided || (room - used < 12.0 && !self.value.is_empty());
        p.galley(pos2(start, y - label.size().y / 2.0), label, ink);
        if room - used >= 12.0 {
            let at = pos2(r.right() - 8.0 - value.size().x, y - value.size().y / 2.0);
            p.galley(at, value, c.dim);
        }
        if clipped {
            response.on_hover_text(format!("{}   {}", self.label, self.value).trim_end())
        } else {
            response
        }
    }
}

pub fn primary(ui: &mut Ui, label: &str) -> Response {
    let c = theme::of(ui);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut w.inactive, c.accent),
            (&mut w.hovered, c.accent_hover),
            (&mut w.active, c.accent_hover),
        ] {
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
        }
        // Keyboard focus shares the hovered style. Ring it as well.
        let response = ui.add(
            Button::new(RichText::new(label).font(bold(BODY)).color(Color32::WHITE))
                .min_size(vec2(64.0, 28.0)),
        );
        if response.has_focus() {
            ui.painter().rect_stroke(
                response.rect.expand(2.0),
                6.0,
                theme::stroke(1.5, c.mark),
                StrokeKind::Middle,
            );
        }
        response
    })
    .inner
}

pub fn secondary(ui: &mut Ui, label: &str) -> Response {
    ui.add(Button::new(label).min_size(vec2(56.0, 28.0)))
}

/// A bordered command with its icon, at a fixed width.
pub fn action(ui: &mut Ui, icon: Icon, label: &str, width: f32) -> Response {
    let c = theme::of(ui);
    let (rect, response) = target(ui, vec2(width, 28.0), label, None);
    let p = ui.painter();
    let line = if response.hovered() { c.dim } else { c.edge };
    p.rect(
        rect,
        4.0,
        state_fill(c, &response, false),
        theme::stroke(1.0, line),
        StrokeKind::Inside,
    );
    let mut text = p.layout_no_wrap(label.into(), font(BODY), c.ink);
    if text.size().x + 27.0 > width {
        text = p.layout_no_wrap(label.into(), font(SMALL - 0.5), c.ink);
    }
    let left = rect.center().x - (text.size().x + 19.0) / 2.0;
    icon.draw(p, pos2(left + 7.5, rect.center().y), 15.0, c, c.ink);
    let at = pos2(left + 19.0, rect.center().y - text.size().y / 2.0);
    p.galley(at, text, c.ink);
    response
}

pub fn destructive(ui: &mut Ui, label: &str) -> Response {
    let color = theme::of(ui).bad;
    ui.add(Button::new(RichText::new(label).color(color)).min_size(vec2(56.0, 28.0)))
}

/// Mutually exclusive choices in one frame.
pub fn segments<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, &str, &str)],
) -> bool {
    let c = theme::of(ui);
    let before = *value;
    let texts: Vec<_> = choices
        .iter()
        .map(|&(choice, label, _)| {
            let ink = if *value == choice { c.ink } else { c.dim };
            let text = ui.painter().layout_no_wrap(label.into(), font(SMALL), ink);
            (text, ink)
        })
        .collect();
    let width = |text: &Galley| text.size().x + 16.0;
    let total: f32 = texts.iter().map(|(t, _)| width(t) + 1.0).sum();
    let (frame, group) = ui.allocate_exact_size(vec2(total + 3.0, 25.0), Sense::hover());
    ui.painter().rect_filled(frame, 5.0, c.raised);
    let mut x = frame.left() + 2.0;
    for (i, ((text, ink), &(choice, label, tip))) in texts.into_iter().zip(choices).enumerate() {
        let r = Rect::from_min_size(pos2(x, frame.top() + 2.0), vec2(width(&text), 21.0));
        x = r.right() + 1.0;
        let on = *value == choice;
        let response = ui.interact(r, group.id.with(i), Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, enabled, on, label));
        let p = ui.painter();
        if on {
            let fill = if c.dark { c.press } else { c.panel };
            p.rect(r, 4.0, fill, (1.0, c.line), StrokeKind::Inside);
        } else if response.hovered() {
            p.rect_filled(r, 4.0, c.hover);
        }
        if response.has_focus() {
            let line = theme::stroke(1.5, c.mark);
            p.rect_stroke(r, 4.0, line, StrokeKind::Inside);
        }
        p.galley(r.center() - text.size() / 2.0, text, ink);
        if response.clicked() {
            *value = choice;
        }
        if !tip.is_empty() {
            response.on_hover_text(tip);
        }
    }
    *value != before
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(bold(BODY)));
}

/// Explanations stay quieter than the values they describe.
pub fn note(ui: &mut Ui, text: impl Into<String>) {
    let c = theme::of(ui);
    ui.add(Label::new(RichText::new(text).font(font(SMALL)).color(c.dim)).wrap());
}

pub fn callout(ui: &mut Ui, icon: Icon, color: Color32, text: &str) {
    Frame::new()
        .fill(color.gamma_multiply(if theme::of(ui).dark { 0.16 } else { 0.09 }))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                glyph(ui, icon, color);
                ui.add(Label::new(sentence(text)).wrap());
            });
        });
}

/// Engine messages start in lower case so that they can be chained.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub fn glyph(ui: &mut Ui, icon: Icon, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
    icon.draw(ui.painter(), r.center(), 16.0, theme::of(ui), color);
}

/// A name and its value on one line, or two when they do not fit.
pub fn detail(ui: &mut Ui, label: &str, value: impl ToString) {
    let c = theme::of(ui);
    let value = value.to_string();
    let label = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font(BODY), c.dim);
    let shown = ui
        .painter()
        .layout_no_wrap(value.clone(), font(BODY), c.ink);
    if label.size().x + shown.size().x + 12.0 > ui.available_width() {
        ui.label(RichText::new(label.text()).color(c.dim));
        ui.add(Label::new(value).wrap());
        return;
    }
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
    let y = r.center().y;
    let p = ui.painter();
    p.galley(pos2(r.left(), y - label.size().y / 2.0), label, c.dim);
    let at = pos2(r.right() - shown.size().x, y - shown.size().y / 2.0);
    p.galley(at, shown, c.ink);
}

pub fn input(ui: &mut Ui, label: &str, value: DragValue<'_>) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(theme::of(ui).dim));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_sized(
                [ui.available_width().min(118.0), 26.0],
                value.clamp_existing_to_range(false),
            )
            .changed()
        })
        .inner
    })
    .inner
}

/// Three global components, lettered in the colors of the view cube's axes.
pub fn components(ui: &mut Ui, values: &mut V3, speed: f64, positive: bool, unit: &str) -> bool {
    let c = theme::of(ui);
    let mut changed = false;
    for (i, value) in values.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(14.0, 26.0), Sense::hover());
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                AXES[i],
                bold(BODY),
                c.axes[i],
            );
            let mut drag = value_field(value)
                .speed(speed)
                .max_decimals(10)
                .suffix(format!(" {unit}"));
            if positive {
                drag = drag.range(0.0..=f64::MAX).clamp_existing_to_range(false);
            }
            changed |= ui.add_sized([ui.available_width(), 26.0], drag).changed();
        });
    }
    changed
}

/// Rows of numbers under named columns. Hover for the value before rounding.
pub fn table<const N: usize>(
    ui: &mut Ui,
    rows: [&str; N],
    columns: &[(&str, [f64; N])],
    unit: &str,
) {
    let c = theme::of(ui);
    let size = vec2(ui.available_width(), 21.0 * (N + 1) as f32);
    let (r, response) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let gutter = 8.0 + 8.5 * rows[0].len() as f32;
    let w = (r.width() - gutter) / columns.len() as f32;
    let right = |i| r.left() + gutter + w * (i + 1) as f32;
    for (i, (name, _)) in columns.iter().enumerate() {
        let at = pos2(right(i), r.top() + 10.0);
        p.text(at, Align2::RIGHT_CENTER, name, font(SMALL), c.dim);
    }
    p.hline(r.x_range(), r.top() + 21.0, theme::stroke(1.0, c.line));
    for (row, axis) in rows.into_iter().enumerate() {
        let y = r.top() + 32.5 + row as f32 * 21.0;
        let color = if N == 3 { c.axes[row] } else { c.dim };
        let at = pos2(r.left(), y);
        p.text(at, Align2::LEFT_CENTER, axis, bold(SMALL), color);
        for (i, (name, values)) in columns.iter().enumerate() {
            let value = values[row];
            let text = number(value);
            let mut cell = p.layout_no_wrap(text.clone(), font(BODY), c.ink);
            if cell.size().x > w - 6.0 {
                let fit = BODY * (w - 6.0) / cell.size().x;
                cell = p.layout_no_wrap(text, font(fit), c.ink);
            }
            let min = pos2(right(i) - cell.size().x, y - cell.size().y / 2.0);
            let bounds = Rect::from_min_size(min, cell.size());
            p.galley(min, cell, c.ink);
            ui.interact(bounds, response.id.with((i, row)), Sense::hover())
                .on_hover_ui(|ui| {
                    ui.label(format!("{name} {axis}   {value} {unit}").trim_end());
                });
        }
    }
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
pub fn parse(text: &str) -> Option<f64> {
    text.trim()
        .replace('−', "-")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// Whole numbers with thousands separators, typed with or without them.
pub fn count_field(value: &mut usize) -> DragValue<'_> {
    DragValue::new(value)
        .custom_formatter(|n, _| count(n as usize))
        .custom_parser(|text| parse(&text.replace(',', "")))
}

pub fn value_field<T: emath::Numeric>(value: &mut T) -> DragValue<'_> {
    DragValue::new(value).custom_parser(parse)
}
