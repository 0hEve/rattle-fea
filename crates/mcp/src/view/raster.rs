//! Two samples per axis. Rasterize half-open scanlines so shared vertices
//! give identical coverage even when adjacent triangles have opposite winding.
use glam::{DVec3, DVec4};
use rattle_core::Facet;

use super::{invalid_view, view_limit, Call, Color, Result, BACKGROUND, HIGHLIGHT, WIDTH};

const STRIDE: usize = WIDTH * 2;
const TOP: usize = 60;
const BOTTOM: usize = 92;
const EMPTY: u32 = u32::MAX;

// Every scanline and covered sample costs a unit, including hidden fragments.
// Skinny triangles and folded, overlapping surfaces must not stall stdio.
const WORK_LIMIT: usize = 32_000_000;

#[derive(Clone, Copy)]
struct Sample {
    depth: f64,
    face: u32,
    color: Color,
}

pub(super) struct Frame {
    samples: Vec<Sample>,
    min: DVec3,
    offset: DVec3,
    scale: f64,
    height: usize,
    remaining: usize,
}

impl Frame {
    pub fn fit(facets: &[Facet], project: impl Fn(u32) -> DVec3, call: &Call) -> Result<Self> {
        let mut min = DVec3::splat(f64::INFINITY);
        let mut max = -min;
        for (i, facet) in facets.iter().enumerate() {
            if i.is_multiple_of(4096) {
                call.check()?;
            }
            for p in facet.nodes.map(&project) {
                if !p.is_finite() {
                    return Err(invalid_view());
                }
                min = min.min(p);
                max = max.max(p);
            }
        }
        if max.z <= min.z {
            return Err(invalid_view());
        }
        Self::from_bounds(min, max)
    }

    /// A plane cut has zero depth. Both kinds of view need two visible spans.
    pub fn from_bounds(min: DVec3, max: DVec3) -> Result<Self> {
        let span = max - min;
        let scale = ((WIDTH - 72) as f64 / span.x).min(544. / span.y);
        if !span.is_finite()
            || span.x.min(span.y) <= 0.
            || !scale.is_finite()
            || span.x.min(span.y) * scale < 2.
            || span.z * scale > 1e12
        {
            return Err(invalid_view());
        }
        let height = (span.y * scale).ceil().clamp(144., 544.) as usize + 8;
        let empty = Sample {
            depth: f64::NEG_INFINITY,
            face: EMPTY,
            color: BACKGROUND,
        };
        Ok(Self {
            samples: vec![empty; STRIDE * height * 2],
            // Subtract min before centering in pixels. A world-space midpoint
            // can round to an endpoint for small spans far from the origin.
            min,
            offset: DVec3::new(
                WIDTH as f64 - span.x * scale,
                height as f64 - span.y * scale,
                0.,
            ),
            scale,
            height,
            remaining: WORK_LIMIT,
        })
    }

    pub fn mm_per_pixel(&self) -> f64 {
        1. / self.scale
    }

    pub fn center_px(&self) -> [f64; 2] {
        [WIDTH as f64 / 2., TOP as f64 + self.height as f64 / 2.]
    }

    fn screen(&self, points: [DVec3; 3]) -> [DVec3; 3] {
        points.map(|p| (p - self.min) * self.scale * 2. + self.offset)
    }

    /// Use one face ID so only material/void boundaries get outlines.
    /// A flat section needs the exact legend color without surface lighting.
    pub fn draw_cut(&mut self, points: [DVec3; 3], value: f64) -> Result<()> {
        self.fill(self.screen(points), 0, palette(value), None, 1.)
    }

    pub fn draw(
        &mut self,
        points: [DVec3; 3],
        face: u32,
        selected: bool,
        values: Option<[f64; 3]>,
    ) -> Result<()> {
        let points = self.screen(points);
        let [a, b, c] = points;
        let n = (b - a).cross(c - a);
        if n.z.abs() < 1e-12 {
            return Ok(());
        }
        let normal = n.normalize() * n.z.signum();
        let light = (0.5 + 0.5 * normal.dot(DVec3::new(-0.43, -0.75, 0.5))).clamp(0., 1.);
        let solid = if selected {
            HIGHLIGHT.map(|c| (c as f64 * (0.81 + light * 0.25)) as u8)
        } else {
            mix([57, 82, 110], [208, 227, 242], light)
        };
        self.fill(points, face, solid, values, light)
    }

    fn fill(
        &mut self,
        points: [DVec3; 3],
        face: u32,
        solid: Color,
        values: Option<[f64; 3]>,
        light: f64,
    ) -> Result<()> {
        let scalars = values.unwrap_or_default();
        let mut vertices: [DVec4; 3] = std::array::from_fn(|i| points[i].extend(scalars[i]));
        vertices.sort_unstable_by(|a, b| a.y.total_cmp(&b.y));
        let [a, b, c] = vertices;
        let first = |v: f64| (v - 0.5).ceil() as usize;
        let rows = first(a.y)..first(c.y).min(self.height * 2);
        self.remaining = self
            .remaining
            .checked_sub(rows.len())
            .ok_or_else(view_limit)?;
        for row in rows {
            let y = row as f64 + 0.5;
            let at = |p: DVec4, q: DVec4| p.lerp(q, (y - p.y) / (q.y - p.y));
            let mut left = at(a, c);
            let mut right = if y < b.y { at(a, b) } else { at(b, c) };
            if left.x > right.x {
                std::mem::swap(&mut left, &mut right);
            }
            let columns = first(left.x)..first(right.x).min(STRIDE);
            self.remaining = self
                .remaining
                .checked_sub(columns.len())
                .ok_or_else(view_limit)?;
            for x in columns {
                let t = (x as f64 + 0.5 - left.x) / (right.x - left.x);
                let depth = left.z + (right.z - left.z) * t;
                let sample = &mut self.samples[row * STRIDE + x];
                if depth > sample.depth {
                    let color = if values.is_some() {
                        let value = left.w + (right.w - left.w) * t;
                        palette(value).map(|c| (c as f64 * (0.87 + light * 0.13)).round() as u8)
                    } else {
                        solid
                    };
                    *sample = Sample { depth, face, color };
                }
            }
        }
        Ok(())
    }

    /// Find visible selections and ink only visible face boundaries, never
    /// interior triangulation or hidden edges. Fit guarantees a clear margin.
    pub fn resolve(self, face: Option<u32>, call: &Call) -> Result<(Vec<Color>, bool)> {
        let mut pixels = vec![BACKGROUND; (TOP + self.height + BOTTOM) * WIDTH];
        let mut visible = false;
        let mut covered = 0;
        for y in 0..self.height {
            if y.is_multiple_of(32) {
                call.check()?;
            }
            for x in 0..WIDTH {
                let start = 2 * (y * STRIDE + x);
                let mut sum = [0_u16; 3];
                for i in [start, start + 1, start + STRIDE, start + STRIDE + 1] {
                    let s = self.samples[i];
                    let mut color = s.color;
                    if s.face != EMPTY {
                        covered += 1;
                        visible |= Some(s.face) == face;
                        if [i - 1, i + 1, i - STRIDE, i + STRIDE]
                            .iter()
                            .any(|&j| self.samples[j].face != s.face)
                        {
                            color = mix(color, [20, 42, 64], 0.78);
                        }
                    }
                    for k in 0..3 {
                        sum[k] += color[k] as u16;
                    }
                }
                pixels[(TOP + y) * WIDTH + x] = sum.map(|v| ((v + 2) / 4) as u8);
            }
        }
        // An edge-on diagonal can have a large bounding box but almost no area.
        if covered < 4 * WIDTH {
            return Err(invalid_view());
        }
        Ok((pixels, visible))
    }
}

pub(super) fn mix(a: Color, b: Color, t: f64) -> Color {
    std::array::from_fn(|k| (a[k] as f64 * (1. - t) + b[k] as f64 * t).round() as u8)
}

/// The desktop magnitude palette, shared by contour pixels and the scale bar.
pub(super) fn palette(t: f64) -> Color {
    const COLORS: [Color; 7] = [
        [44, 66, 165],
        [25, 129, 210],
        [14, 182, 191],
        [89, 202, 128],
        [236, 218, 76],
        [246, 139, 53],
        [203, 48, 47],
    ];
    let x = t.clamp(0., 1.) * 6.;
    let i = (x as usize).min(5);
    mix(COLORS[i], COLORS[i + 1], x - i as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersecting_triangles_change_depth_order_inside_the_same_scanline() {
        let tilted = [
            DVec3::new(0., 0., -1.),
            DVec3::new(100., 0., 1.),
            DVec3::new(0., 20., -1.),
        ];
        let flat = tilted.map(|p| p.with_z(0.));
        let facet = Facet {
            face: 0,
            owner: 0,
            nodes: [0, 1, 2],
        };
        let build = || Frame::fit(&[facet], |i| tilted[i as usize], &Call::default()).unwrap();
        for order in [[0, 1], [1, 0]] {
            let mut frame = build();
            for index in order {
                frame
                    .draw([tilted, flat][index], index as u32, false, None)
                    .unwrap();
            }
            assert_eq!(frame.samples[48 * STRIDE + 300].face, 1);
            assert_eq!(frame.samples[48 * STRIDE + 1100].face, 0);
            frame.remaining = 1;
            let error = frame.draw(tilted, 0, false, None).unwrap_err();
            assert_eq!(error.0["code"], "view_limit");
        }
    }
}
