use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Painter, Rect, StrokeKind};
use glam::DVec3;
use rattle_core::{Mesh, Solution, Tensor, V3};

use super::Pick;

#[derive(PartialEq, Copy, Clone, Debug)]
pub enum Field {
    Solid,
    VonMises,
    PrincipalMax,
    PrincipalMin,
    Displacement,
    Ux,
    Uy,
    Uz,
    Sxx,
    Syy,
    Szz,
    Sxy,
    Syz,
    Szx,
}

impl Field {
    fn title(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::VonMises => "von Mises",
            Self::PrincipalMax => "Max principal",
            Self::PrincipalMin => "Min principal",
            Self::Displacement => "Displacement",
            Self::Ux => "Displacement X",
            Self::Uy => "Displacement Y",
            Self::Uz => "Displacement Z",
            Self::Sxx => "Stress XX",
            Self::Syy => "Stress YY",
            Self::Szz => "Stress ZZ",
            Self::Sxy => "Shear XY",
            Self::Syz => "Shear YZ",
            Self::Szx => "Shear ZX",
        }
    }

    pub fn probe(self, solution: &Solution, pick: Pick) -> String {
        if self.nodal() {
            format!(
                "Node {}  ·  {} mm",
                pick.node,
                number(self.displacement(solution.displacement[pick.node]))
            )
        } else {
            format!(
                "Element {}  ·  {} MPa",
                pick.element,
                number(self.stress(solution.stress[pick.element]))
            )
        }
    }

    fn nodal(self) -> bool {
        matches!(self, Self::Displacement | Self::Ux | Self::Uy | Self::Uz)
    }

    fn displacement(self, u: V3) -> f64 {
        match self {
            Self::Displacement => DVec3::from_array(u).length(),
            Self::Ux => u[0],
            Self::Uy => u[1],
            Self::Uz => u[2],
            _ => unreachable!(),
        }
    }

    fn stress(self, s: Tensor) -> f64 {
        match self {
            Self::VonMises => rattle_core::von_mises(s),
            Self::PrincipalMax => rattle_core::principal_stresses(s)[0],
            Self::PrincipalMin => rattle_core::principal_stresses(s)[2],
            Self::Sxx => s[0],
            Self::Syy => s[1],
            Self::Szz => s[2],
            Self::Sxy => s[3],
            Self::Syz => s[4],
            Self::Szx => s[5],
            _ => unreachable!(),
        }
    }
}

const MAGNITUDE: [[u8; 3]; 7] = [
    [44, 66, 165],
    [25, 129, 210],
    [14, 182, 191],
    [89, 202, 128],
    [236, 218, 76],
    [246, 139, 53],
    [203, 48, 47],
];
const SIGNED: [[u8; 3]; 7] = [
    [36, 74, 164],
    [62, 132, 201],
    [146, 196, 226],
    [237, 241, 243],
    [244, 181, 145],
    [222, 99, 72],
    [177, 42, 48],
];

pub(super) struct Plot {
    pub field: Field,
    pub palette: [[u8; 3]; 7],
    low: f64,
    high: f64,
}

impl Plot {
    pub fn new(field: Field, displacement: &[V3], stress: &[Tensor]) -> Self {
        // Use the entire analysis for the scale, including buried elements.
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut include = |v: f64| {
            low = low.min(v);
            high = high.max(v);
        };
        if field.nodal() {
            for &u in displacement {
                include(field.displacement(u));
            }
        } else {
            for &s in stress {
                include(field.stress(s));
            }
        }
        let signed = low < 0.0 && high > 0.0;
        if signed {
            high = high.max(-low);
            low = -high;
        } else if low != high && high - low < 0.005 * high.abs().max(low.abs()) {
            // Avoid turning solver noise in an almost uniform stress field
            // into a full rainbow with indistinguishable tick labels.
            low = low.min(0.0);
            high = high.max(0.0);
        }
        Self {
            field,
            low,
            high,
            palette: if signed { SIGNED } else { MAGNITUDE },
        }
    }

    pub fn values(&self, mesh: &Mesh, displacement: &[V3], stress: &[Tensor]) -> Vec<f32> {
        let field = self.field;
        let mut values = Vec::with_capacity(mesh.facets.len() * 3);
        for facet in &mesh.facets {
            if field.nodal() {
                values.extend(
                    facet
                        .nodes
                        .map(|i| self.normalize(field.displacement(displacement[i as usize]))),
                );
            } else {
                // Three identical scalars prevent any averaging between tets.
                let value = field.stress(stress[facet.owner as usize]);
                values.extend([self.normalize(value); 3]);
            }
        }
        values
    }

    fn normalize(&self, value: f64) -> f32 {
        if self.high == self.low {
            return if self.high == 0.0 { 0.0 } else { 0.5 };
        }
        ((value - self.low) / (self.high - self.low)) as f32
    }

    pub fn compact(rect: Rect) -> bool {
        rect.width() < 575. || rect.height() < 365.
    }

    fn height(&self, rect: Rect) -> f32 {
        if self.high == self.low {
            12.
        } else {
            (rect.height() * 0.27).clamp(72., 175.)
        }
    }

    pub fn bounds(&self, rect: Rect, warp: f64, outline: bool) -> Rect {
        let size = if Self::compact(rect) {
            let reserve = if rect.width() >= 320. { 150. } else { 30. };
            vec2((rect.width() - reserve).clamp(135., 260.), 78.)
        } else {
            vec2(137., self.height(rect) + 73.)
        };
        let footer = if warp == 0. {
            0.
        } else if outline {
            40.
        } else {
            22.
        };
        Rect::from_min_size(rect.left_top() + vec2(15., 15.), size + vec2(0., footer))
    }

    pub fn legend(&self, painter: &Painter, rect: Rect, warp: f64, outline: bool) {
        let flat = self.high == self.low;
        let compact = Self::compact(rect);
        let label_color = Color32::from_rgb(39, 58, 76);
        let sub_color = Color32::from_rgb(75, 96, 116);
        let box_rect = self.bounds(rect, warp, outline);
        let corner = box_rect.min;
        painter.rect(
            box_rect,
            6.,
            Color32::from_white_alpha(231),
            (1., Color32::from_rgb(202, 212, 221)),
            StrokeKind::Inside,
        );
        painter.text(
            corner + vec2(12., 8.),
            Align2::LEFT_TOP,
            self.field.title(),
            FontId::proportional(14.),
            label_color,
        );
        let units = if self.field.nodal() {
            "Nodal  ·  mm"
        } else {
            "Raw per tet  ·  MPa"
        };
        painter.text(
            corner + vec2(12., 26.),
            Align2::LEFT_TOP,
            units,
            FontId::proportional(11.5),
            sub_color,
        );
        let bar = if compact {
            Rect::from_min_size(corner + vec2(12., 44.), vec2(box_rect.width() - 24., 8.))
        } else {
            Rect::from_min_size(corner + vec2(13., 54.), vec2(11., self.height(rect)))
        };
        let color = |i: usize| {
            let [r, g, b] = self.palette[i];
            Color32::from_rgb(r, g, b)
        };
        if flat {
            painter.rect_filled(bar, 2., color(if self.high == 0.0 { 0 } else { 3 }));
        } else {
            let mut strip = egui::Mesh::default();
            for i in 0..=6 {
                let t = i as f32 / 6.;
                if compact {
                    let x = bar.left() + bar.width() * t;
                    strip.colored_vertex(pos2(x, bar.top()), color(i));
                    strip.colored_vertex(pos2(x, bar.bottom()), color(i));
                } else {
                    let y = bar.bottom() - bar.height() * t;
                    strip.colored_vertex(pos2(bar.left(), y), color(i));
                    strip.colored_vertex(pos2(bar.right(), y), color(i));
                }
                let k = 2 * i as u32;
                if k > 0 {
                    strip.add_triangle(k - 2, k - 1, k);
                    strip.add_triangle(k, k - 1, k + 1);
                }
            }
            painter.add(strip);
        }
        let font = FontId::monospace(11.5);
        if compact {
            painter.text(
                bar.left_bottom() + vec2(0., 4.),
                Align2::LEFT_TOP,
                number(self.low),
                font.clone(),
                label_color,
            );
            if !flat {
                painter.text(
                    bar.right_bottom() + vec2(0., 4.),
                    Align2::RIGHT_TOP,
                    number(self.high),
                    font,
                    label_color,
                );
            }
        } else {
            let steps = if flat {
                0
            } else if bar.height() >= 120. {
                6
            } else {
                4
            };
            for i in 0..=steps {
                let t = if flat { 0.5 } else { i as f64 / steps as f64 };
                let y = bar.bottom() - bar.height() * t as f32;
                painter.hline(bar.right() + 2. ..=bar.right() + 7., y, (1., sub_color));
                painter.text(
                    pos2(bar.right() + 12., y),
                    Align2::LEFT_CENTER,
                    number(self.low + t * (self.high - self.low)),
                    font.clone(),
                    label_color,
                );
            }
        }
        if warp != 0. {
            let pos = box_rect.left_bottom() + vec2(12., -16.);
            if outline {
                painter.line_segment(
                    [pos, pos + vec2(16., 0.)],
                    (1.5, Color32::from_rgb(92, 105, 120)),
                );
                painter.text(
                    pos + vec2(22., 0.),
                    Align2::LEFT_CENTER,
                    "Undeformed",
                    FontId::proportional(11.5),
                    sub_color,
                );
            }
            let pos = pos - vec2(0., if outline { 18. } else { 0. });
            painter.text(
                pos,
                Align2::LEFT_CENTER,
                format!("Scale ×{}", number(warp)),
                FontId::proportional(12.),
                sub_color,
            );
        }
    }
}

pub(super) fn number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !(0.001..10_000.0).contains(&value.abs()) {
        return format!("{value:.3e}");
    }
    let digits = (3.0 - value.abs().log10().floor()).max(0.0) as usize;
    let text = format!("{value:.digits$}");
    if digits > 0 {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_order_matches_the_engine() {
        let tensor = [-2., 3., 4., -5., 6., -7.];
        assert_eq!(
            [
                Field::Sxx,
                Field::Syy,
                Field::Szz,
                Field::Sxy,
                Field::Syz,
                Field::Szx
            ]
            .map(|field| field.stress(tensor)),
            tensor
        );
        let u = [3., -4., 0.];
        assert_eq!(
            [Field::Ux, Field::Uy, Field::Uz].map(|field| field.displacement(u)),
            u
        );
        assert_eq!(Field::Displacement.displacement(u), 5.);
    }

    #[test]
    fn principal_fields_use_signed_element_extrema_including_repeated_roots() {
        let stress = [
            [-8., -8., -8., 0., 0., 0.],
            [0., 0., 0., -12., 0., 0.],
            [5., 5., 5., 0., 0., 0.],
        ];
        for (field, values) in [
            (Field::PrincipalMax, [-8., 12., 5.]),
            (Field::PrincipalMin, [-8., -12., 5.]),
        ] {
            assert!(!field.nodal());
            assert_eq!(stress.map(|s| field.stress(s)), values);
            let plot = Plot::new(field, &[], &stress);
            assert_eq!(plot.palette, SIGNED);
            assert_eq!((plot.low, plot.high), (-12., 12.));
        }
    }

    #[test]
    fn raw_element_contours_do_not_average_at_shared_nodes() {
        let mesh = Mesh {
            facets: vec![
                rattle_core::Facet {
                    nodes: [0, 1, 2],
                    owner: 1,
                    face: 0,
                },
                rattle_core::Facet {
                    nodes: [1, 2, 3],
                    owner: 0,
                    face: 0,
                },
            ],
            ..Mesh::default()
        };
        let stress = [[-3.; 6], [1.; 6], [4.; 6]];
        let u = [[0.; 3], [1.; 3], [2.; 3], [4.; 3]];
        let contour = Plot::new(Field::Szz, &u, &stress);
        // The buried +4 element sets the upper limit.
        assert_eq!(
            contour.values(&mesh, &u, &stress),
            vec![0.625, 0.625, 0.625, 0.125, 0.125, 0.125]
        );
        let nodal = Plot::new(Field::Ux, &u, &stress);
        assert_eq!(
            nodal.values(&mesh, &u, &stress),
            vec![0., 0.25, 0.5, 0.25, 0.5, 1.]
        );
        let flat = Plot::new(Field::Syz, &u, &[[1.; 6]; 3]);
        assert_eq!(flat.normalize(1.), 0.5);
    }

    #[test]
    fn near_constant_fields_do_not_amplify_roundoff() {
        for x in [-10., 10.] {
            let contour = Plot::new(Field::Sxx, &[], &[[x; 6], [x + 1e-8; 6]]);
            assert!((contour.normalize(x) - contour.normalize(x + 1e-8)).abs() < 1e-6);
        }
    }

    #[test]
    fn number_format_keeps_sign_and_integer_zeroes() {
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(-0.012345), "-0.01235");
        assert_eq!(number(1200.), "1200");
        assert_eq!(number(1.25e-8), "1.250e-8");
    }
}
