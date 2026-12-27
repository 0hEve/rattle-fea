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

/// Orthographic CAD camera. Geometry is relative to the model center in mm.
/// The same transform drives the GPU, the inverse picking ray and annotations.
pub(super) struct Camera {
    pub rotation: DQuat,
    pub view: Option<View>,
    pub fit: bool,
    focus: DVec3,
    scale: f64,
    fit_scale: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            rotation: View::Home.rotation(),
            view: Some(View::Home),
            fit: true,
            focus: DVec3::ZERO,
            scale: 1.0,
            fit_scale: 1.0,
        }
    }
}

impl Camera {
    pub fn snap(&mut self, view: View) {
        self.view = Some(view);
        self.rotation = view.rotation();
        self.fit = true;
    }

    pub fn orbit(&mut self, delta: Vec2) {
        let yaw = DQuat::from_rotation_z(delta.x as f64 * 0.008);
        let pitch = DQuat::from_rotation_x(delta.y as f64 * 0.008);
        self.rotation = (pitch * self.rotation * yaw).normalize();
        self.view = None;
    }

    fn offset(&self, delta: Vec2) -> DVec3 {
        self.rotation.conjugate() * DVec3::new(delta.x as f64, -delta.y as f64, 0.0) / self.scale
    }

    pub fn pan(&mut self, delta: Vec2) {
        self.focus -= self.offset(delta);
    }

    pub fn zoom(&mut self, anchor: Vec2, multiplier: f64) {
        let before = self.offset(anchor);
        self.scale =
            (self.scale * multiplier).clamp(self.fit_scale * 0.01, self.fit_scale * 1000.0);
        self.focus += before - self.offset(anchor);
    }

    pub fn fit_model(&mut self, surface: &Surface, rect: Rect, warp: f64, outline: bool) {
        let mut lo = DVec3::splat(f64::INFINITY);
        let mut hi = -lo;
        for node in &surface.nodes {
            let p = self.rotation * node.at(warp);
            lo = lo.min(p);
            hi = hi.max(p);
            if outline && warp != 0.0 {
                let p = self.rotation * node.base;
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        let span = hi - lo;
        let width = (rect.width() * 0.78).min((rect.width() - 112.0).max(rect.width() * 0.6));
        let height = (rect.height() * 0.72).min((rect.height() - 140.0).max(rect.height() * 0.55));
        self.focus = self.rotation.conjugate() * (lo + hi) * 0.5;
        let scale = (width as f64 / span.x).min(height as f64 / span.y);
        self.fit_scale = if scale.is_finite() { scale } else { 1.0 };
        self.scale = self.fit_scale;
        self.fit = false;
    }

    pub fn project(&self, rect: Rect, point: DVec3) -> Pos2 {
        let p = (self.rotation * (point - self.focus)) * self.scale;
        pos2(rect.center().x + p.x as f32, rect.center().y - p.y as f32)
    }

    pub fn ray(&self, rect: Rect, pixel: Pos2, depth: f64) -> (DVec3, DVec3) {
        let back = self.rotation.conjugate() * DVec3::Z;
        (
            self.focus + self.offset(pixel - rect.center()) + depth * back,
            -back,
        )
    }

    pub fn clip(&self, rect: Rect, depth: f64) -> [f32; 16] {
        let scale = DMat4::from_diagonal(DVec4::new(
            2.0 * self.scale / rect.width() as f64,
            2.0 * self.scale / rect.height() as f64,
            -1.0 / depth,
            1.0,
        ));
        (scale * DMat4::from_quat(self.rotation) * DMat4::from_translation(-self.focus))
            .as_mat4()
            .to_cols_array()
    }

    pub fn pixels_per_mm(&self) -> f64 {
        self.scale
    }

    pub fn depth(&self, surface: &Surface, warp: f64) -> f64 {
        // Keep a finite, tight depth interval even when zooming far into a face.
        (self.focus.length() + surface.radius + warp.abs() * surface.max_motion) * 1.02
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
            assert!((camera.rotation * view.eye() - DVec3::Z).length() < 1e-12);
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
}
