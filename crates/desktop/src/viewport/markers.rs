use std::collections::HashMap;

use eframe::egui::{vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Vec2};
use glam::DVec3;
use rattle_core::{Face, Load, Mesh};

use super::{camera::Camera, Scene, Surface};

const SUPPORT: Color32 = Color32::from_rgb(0, 130, 103);
const LOAD: Color32 = Color32::from_rgb(219, 78, 35);
const GRAVITY: Color32 = Color32::from_rgb(112, 82, 176);

struct Sample {
    base: DVec3,
    motion: DVec3,
    normal: DVec3,
}

type Edge = Option<(usize, bool)>;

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
        rect: Rect,
        camera: &Camera,
        surface: &Surface,
        scene: &Scene<'_>,
        warp: f64,
    ) {
        let eye = camera.rotation.conjugate() * DVec3::Z;
        let project = |s: &Sample| camera.project(rect, s.base + s.motion * warp);
        for c in &scene.study.constraints {
            if !c.lock.iter().any(|&v| v) {
                continue;
            }
            let mut shown = Vec::new();
            for s in self.face(scene.mesh, surface, &c.face, eye) {
                let pos = project(s);
                if spaced(&mut shown, pos) {
                    support(p, pos, camera.rotation * s.normal, c.lock);
                }
            }
        }
        for load in &scene.study.loads {
            match load {
                Load::Force { face, total_n } => {
                    let force = DVec3::from_array(*total_n);
                    if let Some(s) = self.face(scene.mesh, surface, face, eye).first() {
                        arrow(
                            p,
                            project(s),
                            camera.rotation * force.normalize_or_zero(),
                            force.dot(s.normal) < 0.,
                            43.,
                            LOAD,
                        );
                    }
                }
                Load::Pressure { face, mpa } if *mpa != 0.0 => {
                    let mut shown = Vec::new();
                    for s in self.face(scene.mesh, surface, face, eye) {
                        let pos = project(s);
                        if spaced(&mut shown, pos) {
                            let direction = -mpa.signum() * s.normal;
                            arrow(p, pos, camera.rotation * direction, *mpa > 0., 29., LOAD);
                        }
                    }
                }
                Load::Gravity { acceleration_m_s2 } => {
                    let dir = DVec3::from_array(*acceleration_m_s2).normalize_or_zero();
                    let origin = rect.right_top() + vec2(-67., 165.);
                    arrow(p, origin, camera.rotation * dir, false, 29., GRAVITY);
                    p.text(
                        origin - vec2(10., 0.),
                        Align2::RIGHT_CENTER,
                        "g",
                        FontId::proportional(14.),
                        GRAVITY,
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

fn support(p: &Painter, tip: Pos2, normal: DVec3, lock: [bool; 3]) {
    let projected = vec2(normal.x as f32, -normal.y as f32);
    let axis = if projected.length() < 0.1 {
        Vec2::DOWN
    } else {
        projected.normalized()
    };
    let side = axis.rot90();
    let base = tip + axis * 11.;
    let fixed = lock == [true; 3];
    let fill = if fixed { SUPPORT } else { Color32::WHITE };
    let corners = vec![tip, base - side * 6.5, base + side * 6.5];
    p.add(Shape::convex_polygon(
        corners.clone(),
        fill,
        (3., Color32::WHITE),
    ));
    p.add(Shape::convex_polygon(corners, fill, (1.3, SUPPORT)));
    let plate = base + axis * 3.5;
    p.line_segment([plate - side * 8., plate + side * 8.], (1.8, SUPPORT));
    if fixed {
        for n in [-5., 0., 5.] {
            let start = plate + side * n;
            p.line_segment([start, start + axis * 3.5 - side * 2.], (1.3, SUPPORT));
        }
    }
}

fn arrow(p: &Painter, anchor: Pos2, direction: DVec3, inward: bool, length: f32, color: Color32) {
    if direction == DVec3::ZERO {
        return;
    }
    let projected = vec2(direction.x as f32, -direction.y as f32);
    if projected.length() < 0.12 {
        // A dot points toward the viewer, a cross points away.
        p.circle(anchor, 7., Color32::WHITE, (2., color));
        if direction.z > 0. {
            p.circle_filled(anchor, 3., color);
        } else {
            for dx in [-3., 3.] {
                let d = vec2(dx, 3.);
                p.line_segment([anchor - d, anchor + d], (1.9, color));
            }
        }
        return;
    }
    let axis = projected.normalized();
    let side = axis.rot90();
    let start = if inward {
        anchor - axis * length
    } else {
        anchor
    };
    let end = start + axis * length;
    let wing = end - axis * 10.;
    p.line_segment([start, wing], (5., Color32::WHITE));
    p.line_segment([start, wing], (2.8, color));
    p.add(Shape::convex_polygon(
        vec![end, wing + side * 5., wing - side * 5.],
        color,
        (1., Color32::WHITE),
    ));
    if !inward {
        p.circle(start, 3.2, color, (1., Color32::WHITE));
    }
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
