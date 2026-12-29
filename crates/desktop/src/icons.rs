//! Two-tone vector icons. Gray is the part, color is what the command does to it.
use crate::theme::{self, Palette};
use eframe::egui::{emath::GuiRounding as _, epaint::PathShape, *};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Rattle,
    Open,
    Save,
    Block,
    Import,
    Material,
    Mesh,
    Support,
    Force,
    Pressure,
    Gravity,
    Solve,
    Stop,
    Results,
    Section,
    Export,
    Study,
    Face,
    Motion,
    Warning,
    Check,
    Add,
    Close,
    Down,
    Right,
    Fit,
    Edges,
    Outline,
    Markers,
    Extremes,
    Flip,
    Copy,
    Help,
}

type P = (f32, f32);

struct Pen<'a> {
    painter: &'a Painter,
    origin: Pos2,
    scale: f32,
    width: f32,
    ink: Color32,
    solid: [Color32; 3],
    palette: &'a Palette,
}

impl Pen<'_> {
    fn at(&self, (x, y): P) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn line(&self, points: &[P], color: Color32) {
        let points: Vec<_> = points.iter().map(|&p| self.at(p)).collect();
        self.painter
            .add(Shape::line(points, theme::stroke(self.width, color)));
    }

    fn fill(&self, points: &[P], fill: Color32) {
        let points = points.iter().map(|&p| self.at(p)).collect();
        self.painter
            .add(Shape::convex_polygon(points, fill, Stroke::NONE));
    }

    fn shape(&self, points: &[P], fill: Color32, line: Color32) {
        let points = points.iter().map(|&p| self.at(p)).collect();
        self.painter.add(PathShape::convex_polygon(
            points,
            fill,
            theme::stroke(self.width, line),
        ));
    }

    fn ring(&self, center: P, radius: f32, color: Color32) {
        self.painter.circle_stroke(
            self.at(center),
            radius * self.scale,
            theme::stroke(self.width, color),
        );
    }

    fn dot(&self, center: P, radius: f32, color: Color32) {
        self.painter
            .circle_filled(self.at(center), radius * self.scale, color);
    }

    /// An arrow with a filled head, drawn from tail to tip.
    fn arrow(&self, tail: P, tip: P, color: Color32) {
        let axis = (vec2(tip.0, tip.1) - vec2(tail.0, tail.1)).normalized();
        let side = axis.rot90();
        let neck = vec2(tip.0, tip.1) - axis * 5.0;
        let p = |v: Vec2| (v.x, v.y);
        self.painter.line_segment(
            [self.at(tail), self.at(p(neck))],
            theme::stroke(self.width * 1.25, color),
        );
        self.fill(&[tip, p(neck + side * 3.4), p(neck - side * 3.4)], color);
    }

    /// The part every icon refers to. Returns its top, left and right corners.
    fn cube(&self, center: P, r: f32, solid: [Color32; 3]) {
        let (x, y) = center;
        let (w, h) = (r * 0.87, r * 0.5);
        let top = [(x, y - r), (x + w, y - h), (x, y), (x - w, y - h)];
        let left = [(x - w, y - h), (x, y), (x, y + r), (x - w, y + h)];
        let right = [(x + w, y - h), (x, y), (x, y + r), (x + w, y + h)];
        for (quad, fill) in [(top, solid[0]), (left, solid[1]), (right, solid[2])] {
            self.fill(&quad, fill);
        }
        self.line(&[left[0], (x, y), right[0]], self.ink);
        self.line(&[(x, y), (x, y + r)], self.ink);
        let outline = [top[0], top[1], right[3], (x, y + r), left[3], top[3]];
        self.shape(&outline, Color32::TRANSPARENT, self.ink);
    }
}

impl Icon {
    pub fn draw(self, painter: &Painter, center: Pos2, size: f32, c: &Palette, ink: Color32) {
        let scale = size / 24.0;
        let origin = (center - Vec2::splat(size / 2.0)).round_to_pixels(painter.pixels_per_point());
        let pen = Pen {
            painter,
            origin,
            scale,
            width: (1.75 * scale).clamp(1.2, 1.7),
            ink,
            // On a filled button the solid sides become shades of the ink.
            solid: if ink == Color32::WHITE && !c.dark {
                [0.5, 0.3, 0.15].map(|a| ink.gamma_multiply(a))
            } else {
                c.solid
            },
            palette: c,
        };
        self.paint(&pen);
    }

    fn paint(self, p: &Pen<'_>) {
        let c = p.palette;
        let ink = p.ink;
        let [light, mid, dark] = p.solid;
        match self {
            Self::Rattle => {
                // The five facets of the app icon.
                for (points, color) in [
                    ([(2.5, 7.0), (12.0, 2.0), (12.0, 11.0)], 0x34d9c5),
                    ([(12.0, 2.0), (21.5, 7.0), (12.0, 11.0)], 0xffc64d),
                    ([(2.5, 7.0), (12.0, 11.0), (2.5, 17.5)], 0x18a9ec),
                    ([(21.5, 7.0), (21.5, 17.5), (12.0, 11.0)], 0xff6b3d),
                ] {
                    let color =
                        Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8);
                    p.fill(&points, color);
                }
                p.fill(
                    &[(2.5, 17.5), (12.0, 11.0), (21.5, 17.5), (12.0, 22.5)],
                    Color32::from_rgb(0x28, 0x74, 0xe6),
                );
                let seam = if c.dark { c.panel } else { Color32::WHITE };
                p.line(&[(2.5, 7.0), (12.0, 11.0), (21.5, 7.0)], seam);
                p.line(&[(2.5, 17.5), (12.0, 11.0), (21.5, 17.5)], seam);
                p.line(&[(12.0, 2.0), (12.0, 11.0)], seam);
            }
            Self::Open => {
                p.shape(
                    &[
                        (2.5, 19.5),
                        (2.5, 4.5),
                        (9.0, 4.5),
                        (11.5, 7.0),
                        (19.5, 7.0),
                        (19.5, 19.5),
                    ],
                    mid,
                    ink,
                );
                p.shape(
                    &[(2.5, 19.5), (6.0, 10.5), (22.0, 10.5), (18.8, 19.5)],
                    light,
                    ink,
                );
            }
            Self::Save => {
                p.shape(
                    &[
                        (3.5, 3.5),
                        (17.0, 3.5),
                        (20.5, 7.0),
                        (20.5, 20.5),
                        (3.5, 20.5),
                    ],
                    mid,
                    ink,
                );
                p.shape(
                    &[(7.5, 3.5), (15.5, 3.5), (15.5, 9.0), (7.5, 9.0)],
                    light,
                    ink,
                );
                p.shape(
                    &[(6.5, 20.5), (6.5, 13.0), (17.5, 13.0), (17.5, 20.5)],
                    light,
                    ink,
                );
            }
            Self::Block => p.cube((12.0, 12.0), 10.0, p.solid),
            Self::Face => p.cube((12.0, 12.0), 10.0, [c.mark, mid, dark]),
            Self::Import => {
                p.cube((14.5, 14.5), 8.0, p.solid);
                p.arrow((1.5, 5.5), (12.0, 5.5), c.mark);
            }
            Self::Export => {
                p.shape(
                    &[
                        (4.0, 2.5),
                        (12.5, 2.5),
                        (17.0, 7.0),
                        (17.0, 21.5),
                        (4.0, 21.5),
                    ],
                    light,
                    ink,
                );
                p.line(&[(12.5, 2.5), (12.5, 7.0), (17.0, 7.0)], ink);
                p.arrow((9.0, 14.5), (22.5, 14.5), c.mark);
            }
            Self::Material => {
                // Section lining, as on a drawing.
                p.fill(&[(3.5, 3.5), (20.5, 3.5), (20.5, 20.5), (3.5, 20.5)], light);
                for i in 0..5 {
                    let d = 3.4 + 6.8 * i as f32;
                    let (a, b) = (d.min(17.0), (d - 17.0).max(0.0));
                    p.line(&[(3.5 + b, 3.5 + a), (3.5 + a, 3.5 + b)], c.mark);
                }
                p.shape(
                    &[(3.5, 3.5), (20.5, 3.5), (20.5, 20.5), (3.5, 20.5)],
                    Color32::TRANSPARENT,
                    ink,
                );
            }
            Self::Mesh => {
                p.fill(&[(3.0, 20.0), (12.0, 3.0), (21.0, 20.0)], light);
                p.fill(
                    &[(7.5, 11.5), (16.5, 11.5), (12.0, 20.0)],
                    c.mark.gamma_multiply(0.55),
                );
                p.line(&[(7.5, 11.5), (16.5, 11.5), (12.0, 20.0), (7.5, 11.5)], ink);
                p.shape(
                    &[(3.0, 20.0), (12.0, 3.0), (21.0, 20.0)],
                    Color32::TRANSPARENT,
                    ink,
                );
            }
            Self::Support => {
                p.shape(
                    &[(12.0, 3.5), (18.5, 14.5), (5.5, 14.5)],
                    c.support.gamma_multiply(0.35),
                    c.support,
                );
                p.line(&[(2.5, 17.0), (21.5, 17.0)], ink);
                for x in [6.0, 11.0, 16.0, 21.0] {
                    p.line(&[(x, 17.2), (x - 3.0, 21.0)], ink);
                }
            }
            Self::Force => {
                p.shape(
                    &[(2.5, 15.5), (21.5, 15.5), (21.5, 21.0), (2.5, 21.0)],
                    mid,
                    ink,
                );
                p.arrow((12.0, 1.5), (12.0, 14.5), c.load);
            }
            Self::Pressure => {
                p.shape(
                    &[(2.5, 15.5), (21.5, 15.5), (21.5, 21.0), (2.5, 21.0)],
                    mid,
                    ink,
                );
                p.line(&[(4.0, 3.5), (20.0, 3.5)], c.load);
                for x in [4.5, 12.0, 19.5] {
                    p.arrow((x, 3.5), (x, 14.5), c.load);
                }
            }
            Self::Gravity => {
                p.cube((12.0, 7.5), 6.0, p.solid);
                p.arrow((12.0, 13.5), (12.0, 23.0), c.gravity);
            }
            Self::Solve => p.fill(&[(6.0, 3.0), (20.5, 12.0), (6.0, 21.0)], ink),
            Self::Stop => p.fill(&[(5.5, 5.5), (18.5, 5.5), (18.5, 18.5), (5.5, 18.5)], ink),
            Self::Results => {
                for (i, rgb) in [
                    (44, 66, 165),
                    (14, 182, 191),
                    (89, 202, 128),
                    (236, 218, 76),
                    (203, 48, 47),
                ]
                .into_iter()
                .enumerate()
                {
                    let x = 3.0 + 3.6 * i as f32;
                    let y = 20.0 - 3.4 * i as f32;
                    p.fill(
                        &[(x, y - 2.5), (x + 3.6, y - 2.5), (x + 3.6, 21.0), (x, 21.0)],
                        Color32::from_rgb(rgb.0, rgb.1, rgb.2),
                    );
                }
                p.line(&[(3.0, 2.5), (3.0, 21.0), (21.8, 21.0)], ink);
            }
            Self::Section => {
                // The near half of the block is cut away along the blue plane.
                p.fill(&[(3.0, 8.0), (11.0, 4.0), (11.0, 16.5), (3.0, 20.5)], mid);
                p.line(&[(3.0, 8.0), (11.0, 4.0)], ink);
                p.shape(
                    &[(3.0, 8.0), (11.0, 12.0), (11.0, 22.0), (3.0, 18.0)],
                    mid,
                    ink,
                );
                p.shape(
                    &[(11.0, 12.0), (20.5, 7.2), (20.5, 17.2), (11.0, 22.0)],
                    c.mark.gamma_multiply(0.6),
                    c.mark,
                );
                p.shape(
                    &[(3.0, 8.0), (12.5, 3.2), (20.5, 7.2), (11.0, 12.0)],
                    light,
                    ink,
                );
            }
            Self::Study => {
                p.shape(
                    &[
                        (4.0, 2.5),
                        (14.5, 2.5),
                        (20.0, 8.0),
                        (20.0, 21.5),
                        (4.0, 21.5),
                    ],
                    light,
                    ink,
                );
                p.line(&[(14.5, 2.5), (14.5, 8.0), (20.0, 8.0)], ink);
                p.line(
                    &[(7.5, 17.5), (10.5, 13.0), (13.0, 15.0), (16.5, 10.5)],
                    c.mark,
                );
            }
            Self::Motion => {
                p.line(&[(2.5, 6.0), (21.5, 6.0)], ink.gamma_multiply(0.5));
                p.line(
                    &[
                        (2.5, 6.0),
                        (8.0, 6.7),
                        (13.0, 9.0),
                        (17.5, 12.7),
                        (21.0, 17.5),
                    ],
                    c.mark,
                );
                p.line(
                    &[
                        (2.5, 11.0),
                        (7.0, 11.6),
                        (11.0, 13.4),
                        (14.6, 16.4),
                        (17.3, 20.0),
                    ],
                    c.mark,
                );
                p.line(&[(21.0, 17.5), (17.3, 20.0)], c.mark);
                p.line(&[(2.5, 3.0), (2.5, 14.0)], ink);
            }
            Self::Warning => {
                p.shape(
                    &[(12.0, 3.0), (22.0, 20.5), (2.0, 20.5)],
                    ink.gamma_multiply(0.18),
                    ink,
                );
                p.line(&[(12.0, 9.5), (12.0, 14.5)], ink);
                p.dot((12.0, 17.4), 1.2, ink);
            }
            Self::Check => p.line(&[(4.0, 12.5), (9.5, 18.0), (20.0, 6.5)], ink),
            Self::Add => {
                p.line(&[(4.5, 12.0), (19.5, 12.0)], ink);
                p.line(&[(12.0, 4.5), (12.0, 19.5)], ink);
            }
            Self::Close => {
                p.line(&[(6.0, 6.0), (18.0, 18.0)], ink);
                p.line(&[(6.0, 18.0), (18.0, 6.0)], ink);
            }
            Self::Down => p.line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)], ink),
            Self::Right => p.line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)], ink),
            Self::Fit => {
                for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let at = |a: f32, b: f32| (12.0 + x * a, 12.0 + y * b);
                    p.line(&[at(9.5, 4.5), at(9.5, 9.5), at(4.5, 9.5)], ink);
                }
                p.fill(
                    &[(8.0, 8.0), (16.0, 8.0), (16.0, 16.0), (8.0, 16.0)],
                    ink.gamma_multiply(0.5),
                );
            }
            Self::Edges => {
                p.shape(
                    &[(3.5, 3.5), (20.5, 3.5), (20.5, 20.5), (3.5, 20.5)],
                    Color32::TRANSPARENT,
                    ink,
                );
                p.line(&[(3.5, 12.0), (20.5, 12.0)], ink);
                p.line(&[(12.0, 3.5), (12.0, 20.5)], ink);
                p.line(&[(3.5, 12.0), (12.0, 3.5)], ink);
                p.line(&[(3.5, 20.5), (20.5, 3.5)], ink);
                p.line(&[(12.0, 20.5), (20.5, 12.0)], ink);
            }
            Self::Outline => {
                p.fill(
                    &[(8.0, 9.5), (21.0, 9.5), (21.0, 21.0), (8.0, 21.0)],
                    ink.gamma_multiply(0.4),
                );
                for (a, b) in [
                    ((3.0, 3.0), (16.0, 3.0)),
                    ((16.0, 3.0), (16.0, 14.5)),
                    ((16.0, 14.5), (3.0, 14.5)),
                    ((3.0, 14.5), (3.0, 3.0)),
                ] {
                    p.painter.extend(Shape::dashed_line(
                        &[p.at(a), p.at(b)],
                        theme::stroke(p.width, ink),
                        2.6 * p.scale,
                        1.9 * p.scale,
                    ));
                }
            }
            Self::Markers => {
                p.shape(
                    &[(7.0, 11.0), (12.0, 19.0), (2.0, 19.0)],
                    ink.gamma_multiply(0.35),
                    ink,
                );
                p.line(&[(1.0, 21.8), (13.0, 21.8)], ink);
                p.arrow((17.5, 3.0), (17.5, 17.0), ink);
            }
            Self::Extremes => {
                // The callout itself: a point, a leader and a label.
                p.dot((5.0, 18.5), 3.0, ink);
                p.line(&[(5.0, 18.5), (11.0, 9.5)], ink);
                p.shape(
                    &[(8.5, 3.0), (22.0, 3.0), (22.0, 10.0), (8.5, 10.0)],
                    ink.gamma_multiply(0.3),
                    ink,
                );
            }
            Self::Flip => {
                p.line(&[(12.0, 2.5), (12.0, 21.5)], ink);
                p.fill(&[(9.0, 6.5), (9.0, 17.5), (2.0, 17.5)], ink);
                p.shape(
                    &[(15.0, 6.5), (15.0, 17.5), (22.0, 17.5)],
                    Color32::TRANSPARENT,
                    ink,
                );
            }
            Self::Copy => {
                p.shape(
                    &[(8.5, 8.5), (20.5, 8.5), (20.5, 20.5), (8.5, 20.5)],
                    Color32::TRANSPARENT,
                    ink,
                );
                p.line(
                    &[
                        (5.5, 15.5),
                        (3.5, 15.5),
                        (3.5, 3.5),
                        (15.5, 3.5),
                        (15.5, 5.5),
                    ],
                    ink,
                );
            }
            Self::Help => {
                p.ring((12.0, 12.0), 9.5, ink);
                p.painter.text(
                    p.at((12.0, 12.2)),
                    Align2::CENTER_CENTER,
                    "?",
                    theme::bold(13.5 * p.scale),
                    ink,
                );
            }
        }
    }
}
