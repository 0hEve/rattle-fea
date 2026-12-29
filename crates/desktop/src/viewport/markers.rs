use std::collections::HashMap;

use eframe::egui::{vec2, Align2, Color32, Painter, Pos2, Rect, Shape, Vec2};
use glam::DVec3;
use rattle_core::{Face, Load, Mesh};

use super::{camera::Camera, field::number, surface::Cut, Scene, Surface};
use crate::theme::{self, bold, Palette, SMALL};

struct Sample {
    base: DVec3,
    motion: DVec3,
    normal: DVec3,
}

type Edge = Option<(usize, bool)>;

/// Where the part is drawn and what is left of it.
pub(super) struct Placement {
    pub rect: Rect,
    /// The part of `rect` that no panel covers.
    pub free: Rect,
    pub gravity: Pos2,
    pub warp: f64,
    pub cut: Option<Cut>,
}

/// Loads and constraints can change without invalidating the mesh or solution.
/// Cache just the representative surface points.
pub(super) struct Anchors {
    facets: Vec<Vec<usize>>,
    samples: HashMap<(usize, Edge), Vec<Sample>>,
}

impl Anchors {
    pub fn new(mesh: &Mesh) -> Self {
        let mut facets = vec![Vec::new(); mesh.faces.len()];
        for (i, facet) in mesh.facets.iter().enumerate() {
            facets[facet.face as usize].push(i);
        }
        Self {
            facets,
            samples: HashMap::new(),
        }
    }

    fn face(&mut self, mesh: &Mesh, surface: &Surface, id: &str, eye: DVec3) -> &[Sample] {
        let Ok(index) = mesh.face_index(id) else {
            return &[];
        };
        let face = &mesh.faces[index];
        let normal = DVec3::from_array(face.normal);
        // Keep glyphs for a rear plane at its near rim. Projecting its center
        // through the part would make them look attached to the opposite face.
        let edge = if normal.length_squared() > 0.99 && normal.dot(eye) < -0.02 {
            let toward = eye.reject_from(normal);
            if toward.length_squared() < 0.01 {
                return &[];
            }
            let axis = toward.abs().max_position();
            Some((axis, toward[axis] > 0.0))
        } else {
            None
        };
        self.samples
            .entry((index, edge))
            .or_insert_with(|| samples(face, &self.facets[index], surface, edge))
    }

    pub fn paint(
        &mut self,
        p: &Painter,
        place: &Placement,
        camera: &Camera,
        surface: &Surface,
        scene: &Scene<'_>,
    ) {
        let &Placement {
            rect,
            free,
            gravity,
            warp,
            cut,
        } = place;
        let c = theme::palette(&p.ctx().style().visuals);
        let eye = camera.eye();
        let project = |s: &Sample| camera.project(rect, s.base + s.motion * warp);
        // A mark on removed material would float in the air.
        let kept = |s: &&Sample| !cut.is_some_and(|cut| cut.removes(s.base));
        for constraint in &scene.marked.constraints {
            if !constraint.lock.iter().any(|&v| v) {
                continue;
            }
            let mut shown = Vec::new();
            for s in self
                .face(scene.mesh, surface, &constraint.face, eye)
                .iter()
                .filter(kept)
            {
                let pos = project(s);
                if spaced(&mut shown, pos) {
                    support(p, c, pos, camera.rotation() * s.normal, constraint.lock);
                }
            }
        }
        for load in &scene.marked.loads {
            match load {
                Load::Force { face, total_n } => {
                    let force = DVec3::from_array(*total_n);
                    let mut samples = self.face(scene.mesh, surface, face, eye).iter();
                    if let Some(s) = samples.find(kept) {
                        let arrow = Arrow {
                            direction: camera.rotation() * force.normalize_or_zero(),
                            inward: force.dot(s.normal) < 0.,
                            length: 46.,
                            color: c.load,
                        };
                        let tail = arrow.paint(p, c, project(s));
                        label(
                            p,
                            c,
                            free,
                            tail,
                            &format!("{} N", number(force.length())),
                            c.load,
                        );
                    }
                }
                Load::Pressure { face, mpa } if *mpa != 0.0 => {
                    let mut shown = Vec::new();
                    for (i, s) in self.face(scene.mesh, surface, face, eye).iter().enumerate() {
                        let pos = project(s);
                        if spaced(&mut shown, pos) {
                            let arrow = Arrow {
                                direction: camera.rotation() * (-mpa.signum() * s.normal),
                                inward: *mpa > 0.,
                                length: 29.,
                                color: c.load,
                            };
                            let tail = arrow.paint(p, c, pos);
                            if i == 0 {
                                label(
                                    p,
                                    c,
                                    free,
                                    tail,
                                    &format!("{} MPa", number(mpa.abs())),
                                    c.load,
                                );
                            }
                        }
                    }
                }
                Load::Gravity { acceleration_m_s2 } => {
                    let value = DVec3::from_array(*acceleration_m_s2);
                    let arrow = Arrow {
                        direction: camera.rotation() * value.normalize_or_zero(),
                        inward: false,
                        length: 29.,
                        color: c.gravity,
                    };
                    arrow.paint(p, c, gravity);
                    let text = format!("{} m/s²", number(value.length()));
                    p.text(
                        gravity - vec2(9., 0.),
                        Align2::RIGHT_CENTER,
                        text,
                        bold(SMALL),
                        c.gravity,
                    );
                }
                _ => {}
            }
        }
    }
}

fn spaced(shown: &mut Vec<Pos2>, point: Pos2) -> bool {
    if shown.iter().any(|p| p.distance(point) < 23.) {
        return false;
    }
    shown.push(point);
    true
}

fn samples(face: &Face, facets: &[usize], surface: &Surface, edge: Edge) -> Vec<Sample> {
    let center = DVec3::from_array(face.center_mm) - surface.origin;
    let size = DVec3::from_array(face.max_mm) - DVec3::from_array(face.min_mm);
    let mut axes = [0, 1, 2];
    axes.sort_by(|&i, &j| size[j].total_cmp(&size[i]));
    let u = DVec3::AXES[axes[0]] * size[axes[0]] * 0.34;
    let v = DVec3::AXES[axes[1]] * size[axes[1]] * 0.31;
    let offsets = if let Some((axis, high)) = edge {
        let limit = if high { face.max_mm } else { face.min_mm };
        let rim = DVec3::AXES[axis] * (limit[axis] - face.center_mm[axis]);
        let along = if axes[0] == axis { v } else { u };
        vec![rim, rim - along, rim + along]
    } else if size[axes[0]] > 2.5 * size[axes[1]] {
        vec![DVec3::ZERO, -u, u, -0.5 * u, 0.5 * u]
    } else {
        vec![DVec3::ZERO, -u - v, -u + v, u - v, u + v]
    };
    offsets
        .into_iter()
        .filter_map(|offset| {
            let target = center + offset;
            // A face centroid can lie in a hole. Keep every glyph on a real
            // triangle, with the local normal and interpolated displacement.
            let (i, base) = facets
                .iter()
                .map(|&i| (i, closest_point(target, surface.points(i, 0.0))))
                .min_by(|(_, a), (_, b)| {
                    a.distance_squared(target)
                        .total_cmp(&b.distance_squared(target))
                })?;
            let [a, b, c] = surface.points(i, 0.);
            let [da, db, dc] = surface.triangles[i].map(|n| surface.nodes[n as usize].motion);
            let area = (b - a).cross(c - a);
            let u = (base - a).cross(c - a).dot(area) / area.length_squared();
            let v = (b - a).cross(base - a).dot(area) / area.length_squared();
            let motion = da + (db - da) * u + (dc - da) * v;
            Some(Sample {
                base,
                motion,
                normal: area.normalize(),
            })
        })
        .collect()
}

fn closest_point(point: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
    let normal = (b - a).cross(c - a);
    let q = point - (point - a).project_onto(normal);
    let mut best = q;
    let mut distance = f64::INFINITY;
    for (x, y) in [(a, b), (b, c), (c, a)] {
        let edge = y - x;
        if edge.cross(q - x).dot(normal) < 0.0 {
            let t = (q - x).dot(edge) / edge.length_squared();
            let candidate = x + edge * t.clamp(0., 1.);
            let d = candidate.distance_squared(q);
            if d < distance {
                best = candidate;
                distance = d;
            }
        }
    }
    best
}

fn support(p: &Painter, c: &Palette, tip: Pos2, normal: DVec3, lock: [bool; 3]) {
    let projected = vec2(normal.x as f32, -normal.y as f32);
    let axis = if projected.length() < 0.1 {
        Vec2::DOWN
    } else {
        projected.normalized()
    };
    let side = axis.rot90();
    let base = tip + axis * 11.;
    let fixed = lock == [true; 3];
    let fill = if fixed { c.support } else { c.panel };
    let corners = vec![tip, base - side * 6.5, base + side * 6.5];
    p.add(Shape::convex_polygon(
        corners.clone(),
        fill,
        (3., c.canvas[1]),
    ));
    p.add(Shape::convex_polygon(corners, fill, (1.3, c.support)));
    let plate = base + axis * 3.5;
    p.line_segment([plate - side * 8., plate + side * 8.], (1.8, c.support));
    if fixed {
        for n in [-5., 0., 5.] {
            let start = plate + side * n;
            p.line_segment([start, start + axis * 3.5 - side * 2.], (1.3, c.support));
        }
    }
}

struct Arrow {
    /// Unit direction in view space.
    direction: DVec3,
    inward: bool,
    length: f32,
    color: Color32,
}

impl Arrow {
    /// Paint at an anchor on the surface and return a point clear of the shaft
    /// for the magnitude.
    fn paint(&self, p: &Painter, c: &Palette, anchor: Pos2) -> Pos2 {
        let color = self.color;
        let halo = c.canvas[1];
        if self.direction == DVec3::ZERO {
            return anchor;
        }
        let projected = vec2(self.direction.x as f32, -self.direction.y as f32);
        if projected.length() < 0.12 {
            // A dot points toward the viewer, a cross points away.
            p.circle(anchor, 7., halo, (2., color));
            if self.direction.z > 0. {
                p.circle_filled(anchor, 3., color);
            } else {
                for dx in [-3., 3.] {
                    let d = vec2(dx, 3.);
                    p.line_segment([anchor - d, anchor + d], (1.9, color));
                }
            }
            return anchor - vec2(0., 19.);
        }
        let axis = projected.normalized();
        let side = axis.rot90();
        let start = if self.inward {
            anchor - axis * self.length
        } else {
            anchor
        };
        let end = start + axis * self.length;
        let wing = end - axis * 11.;
        p.line_segment([start, wing], (5.5, halo));
        p.line_segment([start, wing], (3., color));
        p.add(Shape::convex_polygon(
            vec![end, wing + side * 5.5, wing - side * 5.5],
            color,
            (1., halo),
        ));
        if !self.inward {
            p.circle(start, 3.2, color, (1., halo));
        }
        if self.inward {
            start - axis * 12.
        } else {
            end + axis * 12.
        }
    }
}

fn label(p: &Painter, c: &Palette, free: Rect, at: Pos2, text: &str, color: Color32) {
    let text = p.layout_no_wrap(text.into(), bold(SMALL), color);
    let mut pill = Rect::from_center_size(at, text.size() + vec2(8., 2.));
    if free.contains(at) {
        // Slide clear of the panels while the arrow itself is in view.
        let x = pill.center().x.clamp(
            free.left() + pill.width() / 2.,
            (free.right() - pill.width() / 2.).max(free.left() + pill.width() / 2.),
        );
        pill.set_center(Pos2::new(x, at.y));
    }
    p.rect_filled(pill, 4., c.panel.gamma_multiply(0.86));
    p.galley(pill.center() - text.size() / 2., text, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_projection_respects_triangle_boundary() {
        let tri = [DVec3::ZERO, DVec3::X, DVec3::Y];
        assert_eq!(
            closest_point(DVec3::new(0.2, 0.3, 1.), tri),
            DVec3::new(0.2, 0.3, 0.)
        );
        assert_eq!(closest_point(DVec3::ONE, tri), DVec3::new(0.5, 0.5, 0.));
        assert_eq!(closest_point(DVec3::new(-1., 2., 0.), tri), DVec3::Y);
    }
}
