use eframe::egui::{pos2, Pos2, Rect, Vec2};
use glam::{DMat3, DMat4, DQuat, DVec3, DVec4};

use super::surface::Surface;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum View {
    Home,
    Iso,
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
}

impl View {
    pub const STANDARD: [View; 7] = [
        Self::Iso,
        Self::Front,
        Self::Back,
        Self::Right,
        Self::Left,
        Self::Top,
        Self::Bottom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Iso => "Isometric",
            Self::Front => "Front",
            Self::Back => "Back",
            Self::Right => "Right",
            Self::Left => "Left",
            Self::Top => "Top",
            Self::Bottom => "Bottom",
        }
    }

    /// Z up, with the XY drawing plane viewed from above in the top view.
    pub fn eye(self) -> DVec3 {
        match self {
            Self::Home => DVec3::new(0.65, -1.0, 0.62),
            Self::Iso => DVec3::new(1.0, -1.0, 1.0),
            Self::Front => -DVec3::Y,
            Self::Back => DVec3::Y,
            Self::Right => DVec3::X,
            Self::Left => -DVec3::X,
            Self::Top => DVec3::Z,
            Self::Bottom => -DVec3::Z,
        }
        .normalize()
    }

    pub fn rotation(self) -> DQuat {
        let back = self.eye();
        let right = match self {
            Self::Top | Self::Bottom => DVec3::X,
            _ => DVec3::Z.cross(back).normalize(),
        };
        DQuat::from_mat3(&DMat3::from_cols(right, back.cross(right), back)).conjugate()
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Pose {
    rotation: DQuat,
    focus: DVec3,
    scale: f64,
}

/// Orthographic CAD camera. Geometry is relative to the model center in mm.
/// The same transform drives the GPU, the inverse picking ray and annotations.
///
/// Snapping and fitting set a target and glide there, so the part never jumps
/// between two unrelated views. Direct input always takes over at once.
pub(super) struct Camera {
    pub view: Option<View>,
    pub fit: bool,
    target: Pose,
    shown: Pose,
    glide: Option<(Pose, f64)>,
    ease: bool,
    fit_scale: f64,
}

impl Default for Camera {
    fn default() -> Self {
        let pose = Pose {
            rotation: View::Home.rotation(),
            focus: DVec3::ZERO,
            scale: 1.0,
        };
        Self {
            view: Some(View::Home),
            fit: true,
            target: pose,
            shown: pose,
            glide: None,
            ease: false,
            fit_scale: 1.0,
        }
    }
}

impl Camera {
    pub fn rotation(&self) -> DQuat {
        self.shown.rotation
    }

    /// Unit vector from the model toward the viewer.
    pub fn eye(&self) -> DVec3 {
        self.shown.rotation.conjugate() * DVec3::Z
    }

    pub fn snap(&mut self, view: View) {
        self.view = Some(view);
        self.target.rotation = view.rotation();
        self.fit = true;
        self.ease = true;
    }

    pub fn ease(&mut self) {
        self.ease = true;
    }

    /// Advance to the current time. Returns true while still moving.
    pub fn step(&mut self, now: f64, duration: f32) -> bool {
        if std::mem::take(&mut self.ease) && self.shown != self.target {
            self.glide = Some((self.shown, now));
        }
        let Some((from, start)) = self.glide else {
            return false;
        };
        let t = (now - start) / duration as f64;
        if duration <= 0.0 || t >= 1.0 {
            self.settle(self.target);
            return false;
        }
        let t = 1.0 - (1.0 - t).powi(3);
        self.shown = Pose {
            rotation: from.rotation.slerp(self.target.rotation, t),
            focus: from.focus.lerp(self.target.focus, t),
            scale: from.scale * (self.target.scale / from.scale).powf(t),
        };
        true
    }

    fn settle(&mut self, pose: Pose) {
        self.shown = pose;
        self.target = pose;
        self.glide = None;
        self.ease = false;
    }

    pub fn orbit(&mut self, delta: Vec2) {
        let yaw = DQuat::from_rotation_z(delta.x as f64 * 0.008);
        let pitch = DQuat::from_rotation_x(delta.y as f64 * 0.008);
        self.settle(Pose {
            rotation: (pitch * self.shown.rotation * yaw).normalize(),
            ..self.shown
        });
        self.view = None;
    }

    fn offset(pose: Pose, delta: Vec2) -> DVec3 {
        pose.rotation.conjugate() * DVec3::new(delta.x as f64, -delta.y as f64, 0.0) / pose.scale
    }

    pub fn pan(&mut self, delta: Vec2) {
        self.settle(Pose {
            focus: self.shown.focus - Self::offset(self.shown, delta),
            ..self.shown
        });
    }

    pub fn zoom(&mut self, anchor: Vec2, multiplier: f64) {
        let before = Self::offset(self.shown, anchor);
        let mut pose = self.shown;
        pose.scale =
            (pose.scale * multiplier).clamp(self.fit_scale * 0.01, self.fit_scale * 1000.0);
        pose.focus += before - Self::offset(pose, anchor);
        self.settle(pose);
    }

    /// Frame the model inside `area`, the part of `rect` no panel covers.
    pub fn fit_model(
        &mut self,
        surface: &Surface,
        rect: Rect,
        area: Rect,
        warp: f64,
        outline: bool,
    ) {
        let rotation = self.target.rotation;
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = -lo;
        for node in &surface.nodes {
            let p = rotation * node.at(warp);
            lo = lo.min(p);
            hi = hi.max(p);
            if outline && warp != 0.0 {
                let p = rotation * node.base;
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        let span = hi - lo;
        let width = (area.width() * 0.84).max(40.0);
        let height = (area.height() * 0.8).max(40.0);
        let scale = (width as f64 / span.x).min(height as f64 / span.y);
        self.fit_scale = if scale.is_finite() { scale } else { 1.0 };
        self.target.scale = self.fit_scale;
        self.target.focus = rotation.conjugate() * (lo + hi) * 0.5;
        self.target.focus -= Self::offset(self.target, area.center() - rect.center());
        self.fit = false;
        if !self.ease && self.glide.is_none() {
            self.shown = self.target;
        }
    }

    pub fn project(&self, rect: Rect, point: DVec3) -> Pos2 {
        let p = (self.shown.rotation * (point - self.shown.focus)) * self.shown.scale;
        pos2(rect.center().x + p.x as f32, rect.center().y - p.y as f32)
    }

    pub fn ray(&self, rect: Rect, pixel: Pos2, depth: f64) -> (DVec3, DVec3) {
        let back = self.eye();
        let across = Self::offset(self.shown, pixel - rect.center());
        (self.shown.focus + across + depth * back, -back)
    }

    pub fn clip(&self, rect: Rect, depth: f64) -> [f32; 16] {
        let scale = DMat4::from_diagonal(DVec4::new(
            2.0 * self.shown.scale / rect.width() as f64,
            2.0 * self.shown.scale / rect.height() as f64,
            -1.0 / depth,
            1.0,
        ));
        (scale * DMat4::from_quat(self.shown.rotation) * DMat4::from_translation(-self.shown.focus))
            .as_mat4()
            .to_cols_array()
    }

    pub fn pixels_per_mm(&self) -> f64 {
        self.shown.scale
    }

    pub fn depth(&self, surface: &Surface, warp: f64) -> f64 {
        // Keep a finite, tight depth interval even when zooming far into a face.
        (self.shown.focus.length() + surface.radius + warp.abs() * surface.max_motion) * 1.02
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    #[test]
    fn projections_and_inverse_agree_after_navigation() {
        let rect = Rect::from_min_size(pos2(32., 9.), vec2(475., 610.));
        let mut camera = Camera::default();
        for view in View::STANDARD {
            camera.snap(view);
            assert!(!camera.step(0.0, 0.0));
            assert!((camera.rotation() * view.eye() - DVec3::Z).length() < 1e-12);
            assert!((camera.eye() - view.eye()).length() < 1e-12);
            camera.orbit(vec2(-11., 35.));
            camera.pan(vec2(8., -3.));
            let p = DVec3::new(-19., 7., 13.);
            let screen = camera.project(rect, p);
            camera.zoom(screen - rect.center(), 1.4);
            assert!(screen.distance(camera.project(rect, p)) < 0.001);
            let (origin, dir) = camera.ray(rect, screen, 200.);
            assert!((origin - p).cross(dir).length() < 0.001);
            let clip =
                glam::Mat4::from_cols_array(&camera.clip(rect, 200.)).transform_point3(p.as_vec3());
            let pixel = rect.center() + vec2(clip.x * rect.width(), -clip.y * rect.height()) * 0.5;
            assert!(screen.distance(pixel) < 0.001);
        }
    }
    #[test]
    fn views_glide_to_their_target_and_direct_input_takes_over_midway() {
        let mut camera = Camera::default();
        camera.snap(View::Top);
        assert!(camera.step(10.0, 0.2));
        assert!(camera.step(10.1, 0.2));
        let turn = camera.eye().angle_between(View::Top.eye());
        assert!(turn > 0.0 && turn < View::Home.eye().angle_between(View::Top.eye()));
        assert!(!camera.step(10.25, 0.2));
        assert!((camera.eye() - DVec3::Z).length() < 1e-12);
        camera.snap(View::Front);
        camera.step(20.0, 0.2);
        camera.step(20.05, 0.2);
        let before = camera.eye();
        camera.pan(vec2(3.0, 0.0));
        assert!(!camera.step(20.1, 0.2));
        assert_eq!(camera.eye(), before);
    }
}
