//! Draw annotations in the reserved margins, at final image resolution.
use ab_glyph::{point, Font, FontRef, ScaleFont};
use glam::DVec2;

use super::{
    camera,
    raster::{mix, palette},
    Color, Contour, HIGHLIGHT, WIDTH,
};

const INK: Color = [26, 47, 68];
const MUTED: Color = [69, 92, 116];

struct Canvas<'a> {
    pixels: &'a mut [Color],
    font: FontRef<'static>,
}

impl Canvas<'_> {
    fn label(
        &mut self,
        text: &str,
        x: usize,
        baseline: usize,
        size: f32,
        align: f32,
        color: Color,
    ) {
        let font = self.font.as_scaled(size);
        let advance = font.h_advance(font.glyph_id('0'));
        let mut x = x as f32 - advance * text.chars().count() as f32 * align;
        for ch in text.chars() {
            let glyph = font
                .glyph_id(ch)
                .with_scale_and_position(size, point(x, baseline as f32));
            if let Some(outline) = font.outline_glyph(glyph) {
                let origin = outline.px_bounds().min;
                outline.draw(|u, v, coverage| {
                    let x = origin.x as i32 + u as i32;
                    let y = origin.y as i32 + v as i32;
                    if (0..WIDTH as i32).contains(&x) && y >= 0 {
                        if let Some(pixel) = self.pixels.get_mut(y as usize * WIDTH + x as usize) {
                            *pixel = mix(*pixel, color, coverage.clamp(0., 1.) as f64);
                        }
                    }
                });
            }
            x += advance;
        }
    }

    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, color: Color) {
        for row in y..y + h {
            let i = row * WIDTH + x;
            self.pixels[i..i + w].fill(color);
        }
    }

    fn axes(&mut self, direction: &str, height: usize) {
        let center = DVec2::new(63., (height - 43) as f64);
        let rotation = camera(direction);
        for (axis, basis, color) in [
            ("X", rotation.x_axis, [195, 59, 64]),
            ("Y", rotation.y_axis, [17, 127, 91]),
            ("Z", rotation.z_axis, [40, 100, 198]),
        ] {
            let Some(unit) = basis.truncate().try_normalize() else {
                continue;
            };
            let label = center + unit * 34.;
            self.label(
                axis,
                label.x as usize,
                label.y as usize + 5,
                18.,
                0.5,
                color,
            );
            for y in height - 68..height - 17 {
                for x in 38..89 {
                    let p = DVec2::new(x as f64, y as f64) - center;
                    let distance = (p - unit * p.dot(unit).clamp(0., 23.)).length();
                    let pixel = &mut self.pixels[y * WIDTH + x];
                    *pixel = mix(*pixel, color, (1.7 - distance).clamp(0., 1.));
                }
            }
        }
    }

    fn ruler(&mut self, mm_per_pixel: f64, y: usize) {
        let limit = mm_per_pixel * 115.;
        let power = 10_f64.powf(limit.log10().floor());
        let length = power
            * if limit >= 5. * power {
                5.
            } else if limit >= 2. * power {
                2.
            } else {
                1.
            };
        let w = (length / mm_per_pixel).round() as usize;
        let x = WIDTH - 90;
        self.rect(x - w / 2, y, w, 2, INK);
        for end in [x - w / 2, x - w / 2 + w] {
            self.rect(end, y - 4, 2, 10, INK);
        }
        self.label(
            &format!("{} mm", number(length)),
            x,
            y + 26,
            17.,
            0.5,
            MUTED,
        );
    }

    fn scale(&mut self, c: &Contour, y: usize) {
        let [lo, hi] = c.legend;
        if lo == hi {
            self.rect(340, y, 16, 16, palette(if hi == 0. { 0. } else { 0.5 }));
            self.label(&number(hi), 368, y + 14, 19., 0., INK);
            return;
        }
        const W: usize = 420;
        let start = 158;
        for i in 0..=W {
            self.rect(start + i, y, 1, 13, palette(i as f64 / W as f64));
        }
        for i in 0..=4 {
            let x = start + i * W / 4;
            self.rect(x, y + 13, 1, 5, MUTED);
            let value = lo + (hi - lo) * (i as f64 / 4.);
            self.label(&number(value), x, y + 36, 17., 0.5, INK);
        }
    }
}

fn number(value: f64) -> String {
    if value == 0. {
        return "0".into();
    }
    if !(0.0001..1e7).contains(&value.abs()) {
        return format!("{value:.3e}");
    }
    let places = (3. - value.abs().log10().floor()) as usize;
    let text = format!("{value:.places$}");
    if places == 0 {
        text
    } else {
        text.trim_end_matches('0').trim_end_matches('.').into()
    }
}

pub(super) fn annotate(
    pixels: &mut [Color],
    direction: &str,
    mm_per_pixel: f64,
    selected: Option<(&str, bool)>,
    contour: Option<&Contour>,
    scale: f64,
    at_mm: Option<f64>,
) {
    let height = pixels.len() / WIDTH;
    let mut canvas = Canvas {
        pixels,
        font: FontRef::try_from_slice(epaint_default_fonts::HACK_REGULAR).unwrap(),
    };
    let mut view = match (direction, at_mm) {
        (d, Some(at)) => format!("Section {} = {} mm", d[..1].to_uppercase(), number(at)),
        ("iso", None) => "Isometric".into(),
        (d, None) => d.chars().rev().collect::<String>().to_uppercase(),
    };
    if let Some(c) = contour {
        let title = if c.displacement {
            "Displacement  [mm]"
        } else {
            "von Mises stress  [MPa]"
        };
        canvas.label(title, 28, 36, 23., 0., INK);
        if scale == 0. {
            view.push_str("   Undeformed");
        } else {
            view.push_str(&format!("   Deformation ×{}", number(scale)));
        }
        canvas.scale(c, height - 61);
    } else if let Some((id, visible)) = selected {
        let suffix = if visible { "" } else { "  (not visible)" };
        canvas.rect(28, 20, 16, 16, HIGHLIGHT);
        canvas.label(&format!("Face {id}{suffix}"), 56, 35, 22., 0., INK);
    } else {
        canvas.label("Geometry", 28, 36, 23., 0., INK);
    }
    canvas.label(&view, WIDTH - 28, 35, 19., 1., MUTED);
    canvas.axes(direction, height);
    canvas.ruler(mm_per_pixel, height - 55);
}
