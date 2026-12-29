//! Colors, type and egui styling shared by the workbench and the viewport.
//!
//! The chrome is neutral gray in both themes so that a stress field is the
//! most colorful thing on screen. Each remaining hue has one meaning: blue is
//! the selection, green a support, orange a load and violet a body load.
use eframe::egui::{self, *};
use std::sync::Arc;

pub struct Palette {
    pub dark: bool,
    /// Ribbon and status line.
    pub chrome: Color32,
    /// Floating panels, menus and dialogs.
    pub panel: Color32,
    pub field: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub press: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub ink: Color32,
    pub dim: Color32,
    /// Filled controls. Use `mark` for blue text and icons on a panel.
    pub accent: Color32,
    pub accent_hover: Color32,
    pub mark: Color32,
    pub selected: Color32,
    pub support: Color32,
    pub load: Color32,
    pub gravity: Color32,
    pub good: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub axes: [Color32; 3],
    /// Light, middle and dark sides of the solids in icons and the view cube.
    pub solid: [Color32; 3],
    pub canvas: [Color32; 2],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub static LIGHT: Palette = Palette {
    dark: false,
    chrome: rgb(0xf5f5f6),
    panel: rgb(0xfcfcfd),
    field: rgb(0xffffff),
    raised: rgb(0xf0f1f3),
    hover: rgb(0xe8eaed),
    press: rgb(0xdadde2),
    line: rgb(0xd6d8dc),
    edge: rgb(0xb3b7be),
    ink: rgb(0x1c1e22),
    dim: rgb(0x5a5f68),
    accent: rgb(0x1f5cd1),
    accent_hover: rgb(0x174bb0),
    mark: rgb(0x1c56c6),
    selected: rgb(0xdce7fb),
    support: rgb(0x08785a),
    load: rgb(0xc6450d),
    gravity: rgb(0x6a49b4),
    good: rgb(0x0a7450),
    warn: rgb(0x8f5400),
    bad: rgb(0xb82a2a),
    axes: [rgb(0xc23b34), rgb(0x1b8551), rgb(0x2f66c4)],
    solid: [rgb(0xf8f8f9), rgb(0xd9dce0), rgb(0xb7bcc4)],
    canvas: [rgb(0xd7d9dc), rgb(0xf1f2f3)],
};

pub static DARK: Palette = Palette {
    dark: true,
    chrome: rgb(0x212326),
    panel: rgb(0x282a2e),
    field: rgb(0x1c1e20),
    raised: rgb(0x32353a),
    hover: rgb(0x3a3d43),
    press: rgb(0x474b52),
    line: rgb(0x3d4046),
    edge: rgb(0x5a5f67),
    ink: rgb(0xeceded),
    dim: rgb(0xa9adb5),
    accent: rgb(0x2d69da),
    accent_hover: rgb(0x255bc4),
    mark: rgb(0x86b4ff),
    selected: rgb(0x2b3d5f),
    support: rgb(0x3dc79c),
    load: rgb(0xff8d52),
    gravity: rgb(0xb8a0f6),
    good: rgb(0x46c897),
    warn: rgb(0xf0b250),
    bad: rgb(0xff827c),
    axes: [rgb(0xf0716a), rgb(0x4fc488), rgb(0x78a8f8)],
    solid: [rgb(0xb9bec6), rgb(0x858b95), rgb(0x5b6169)],
    canvas: [rgb(0x303236), rgb(0x1a1b1d)],
};

pub fn palette(visuals: &Visuals) -> &'static Palette {
    if visuals.dark_mode {
        &DARK
    } else {
        &LIGHT
    }
}

pub fn of(ui: &Ui) -> &'static Palette {
    palette(ui.visuals())
}

pub const BODY: f32 = 13.5;
pub const SMALL: f32 = 12.5;

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// `Stroke::new` cannot infer a float width from its generic argument.
pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke { width, color }
}

pub const FONT_LICENSE: &str = include_str!("../assets/fonts/OFL.txt");

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    // egui's own faces stay behind Barlow for symbols it does not cover.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, data) in [
        (
            "Barlow Medium",
            &include_bytes!("../assets/fonts/Barlow-Medium.ttf")[..],
        ),
        (
            "Barlow SemiBold",
            &include_bytes!("../assets/fonts/Barlow-SemiBold.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(data)));
        let family = if name.ends_with("Medium") {
            FontFamily::Proportional
        } else {
            FontFamily::Name("bold".into())
        };
        let mut faces = vec![name.to_owned()];
        faces.extend(fallback.iter().cloned());
        fonts.families.insert(family, faces);
    }
    fonts
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    // Follow the desktop. Some Linux desktops report no preference.
    ctx.options_mut(|o| o.fallback_theme = Theme::Light);
    ctx.set_theme(ThemePreference::System);
    for (theme, palette) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| apply(style, palette));
    }
}

fn apply(style: &mut Style, c: &Palette) {
    style.text_styles = [
        (TextStyle::Small, font(12.0)),
        (TextStyle::Body, font(BODY)),
        (TextStyle::Button, font(BODY)),
        (TextStyle::Monospace, font(BODY)),
        (TextStyle::Heading, bold(16.0)),
    ]
    .into();
    let s = &mut style.spacing;
    s.item_spacing = vec2(8.0, 6.0);
    s.button_padding = vec2(10.0, 4.0);
    s.interact_size.y = 26.0;
    s.icon_width = 16.0;
    s.icon_spacing = 7.0;
    s.window_margin = Margin::same(18);
    s.menu_margin = Margin::same(6);
    s.scroll = style::ScrollStyle::thin();
    style.interaction.selectable_labels = false;

    let shadow = |blur, alpha| Shadow {
        offset: [0, blur as i8 / 4],
        blur,
        spread: 0,
        color: Color32::from_black_alpha(if c.dark { alpha * 3 } else { alpha }),
    };
    let v = &mut style.visuals;
    v.panel_fill = c.chrome;
    v.window_fill = c.panel;
    v.window_stroke = stroke(1.0, if c.dark { c.edge } else { c.line });
    v.window_corner_radius = 8.into();
    v.menu_corner_radius = 7.into();
    v.window_shadow = shadow(28, 40);
    v.popup_shadow = shadow(16, 30);
    v.extreme_bg_color = c.field;
    v.text_edit_bg_color = Some(c.field);
    v.faint_bg_color = c.raised;
    v.selection.bg_fill = c.selected;
    v.selection.stroke = stroke(1.0, c.mark);
    v.hyperlink_color = c.mark;
    v.warn_fg_color = c.warn;
    v.error_fg_color = c.bad;
    v.weak_text_color = Some(c.dim);
    v.disabled_alpha = 0.42;
    v.handle_shape = style::HandleShape::Circle;
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = stroke(1.0, c.line);
    w.noninteractive.fg_stroke = stroke(1.0, c.ink);
    for (widget, fill, border) in [
        (&mut w.inactive, c.field, c.edge.gamma_multiply(0.8)),
        (&mut w.hovered, c.field, c.dim),
        (&mut w.active, c.press, c.mark),
        (&mut w.open, c.field, c.mark),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.fg_stroke = stroke(1.3, c.ink);
        widget.bg_stroke = stroke(1.0, border);
        widget.corner_radius = 4.into();
        widget.expansion = 0.0;
    }
}

/// The surface of everything that floats over the model.
pub fn floating(c: &Palette) -> Frame {
    Frame::new()
        .fill(c.panel)
        .stroke(stroke(1.0, c.line))
        .corner_radius(8)
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(if c.dark { 80 } else { 26 }),
        })
}

/// Motion follows the egui setting, so tests, snapshots and anyone who turns
/// animation off get the final state at once.
pub fn duration(ctx: &Context) -> f32 {
    if ctx.style().animation_time == 0.0 {
        0.0
    } else {
        0.2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let c = Rgba::from(c);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b() + 0.05
        };
        let (a, b) = (luminance(a), luminance(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_and_status_colors_stay_legible_in_both_themes() {
        for c in [&LIGHT, &DARK] {
            let surfaces = [c.chrome, c.panel, c.field, c.raised, c.hover];
            for text in [c.ink, c.dim, c.mark, c.good, c.warn, c.bad] {
                for surface in surfaces {
                    let ratio = contrast(text, surface);
                    assert!(ratio >= 4.5, "{text:?} on {surface:?} is {ratio:.2}");
                }
            }
            for fill in [c.accent, c.accent_hover] {
                assert!(contrast(Color32::WHITE, fill) >= 4.5, "{fill:?}");
            }
            for text in [c.ink, c.mark] {
                assert!(contrast(text, c.selected) >= 4.5);
            }
            // Load and support glyphs sit directly on the canvas.
            for glyph in [c.support, c.load, c.gravity] {
                for canvas in c.canvas {
                    assert!(contrast(glyph, canvas) >= 3.0, "{glyph:?}");
                }
            }
        }
    }
}
