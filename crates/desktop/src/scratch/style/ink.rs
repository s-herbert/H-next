//! A slow, two-dimensional blend in the reply's own layout coordinates.
//! Neither the window clock nor the current scroll offset enters the mix.
use super::{Color, Colors, rgb};
use std::f32::consts::{PI, TAU};

const LAST: usize = 32;
pub(in crate::scratch) struct Ink {
    pub(in crate::scratch) colors: Colors,
    ramp: [Color; LAST + 1],
    balance: f32,
}

impl Ink {
    pub(super) fn new(colors: Colors) -> Self {
        let base = rgb(colors.base);
        let accent = rgb(colors.accent);
        let (l, c, h) = polar(base);
        let (l2, c2, h2) = polar(accent);
        // Follow the shorter hue arc. A gray endpoint has no meaningful
        // hue, so it simply fades into the other color.
        let start = if c < 0.005 { h2 } else { h };
        let arc = if c2 < 0.005 {
            0.
        } else {
            (h2 - start + PI).rem_euclid(TAU) - PI
        };
        let ramp = std::array::from_fn(|i| match i {
            0 => base,
            LAST => accent,
            _ => {
                let t = i as f32 / LAST as f32;
                let hue = start + arc * t;
                let chroma = c + (c2 - c) * t;
                srgb(l + (l2 - l) * t, chroma * hue.cos(), chroma * hue.sin())
            }
        });
        Self {
            colors,
            ramp,
            balance: f32::from(colors.balance) / 100.,
        }
    }
    pub(super) fn rail(&self, from: f32, to: f32) -> iced_wgpu::core::Background {
        use iced_wgpu::core::gradient::Linear;
        let mut rail = Linear::new(std::f32::consts::FRAC_PI_2);
        for i in 0..=6 {
            let at = i as f32 / 6.;
            let index = (from + at * (to - from)) * LAST as f32;
            rail = rail.add_stop(at, self.ramp[index.round() as usize]);
        }
        rail.into()
    }
    pub(in crate::scratch) fn solid(&self) -> Option<Color> {
        if self.balance == 0. || self.ramp[0] == self.ramp[LAST] {
            Some(self.ramp[0])
        } else if self.balance == 1. {
            Some(self.ramp[LAST])
        } else {
            None
        }
    }

    pub(in crate::scratch) fn row(&self, y: f32) -> impl Fn(f32) -> Color + '_ {
        // Two broad curves with different wavelengths move the warm edge
        // across the page. Keep a generous area of each end color.
        let slope = 0.50 * (0.39 * y + 0.37 * (0.56 * y).sin()).cos() + 0.09 * (0.18 * y).cos();
        let drift = 0.08 * (0.87 * y).sin() - 0.055 * (0.37 * y).sin();
        move |x| {
            let field = slope * x + drift + 0.16 * (2.6 * x + 0.36 * y).sin();
            let t = (self.balance + field * 4. * self.balance * (1. - self.balance)).clamp(0., 1.);
            let t = t * t * (3. - 2. * t);
            self.ramp[(t * LAST as f32).round() as usize]
        }
    }
}

// Oklab in linear sRGB. Interpolating lightness independently keeps the
// periwinkle between sky and rose luminous against a black background.
fn polar(color: Color) -> (f32, f32, f32) {
    let [r, g, b, _] = color.into_linear();
    let l = (0.4122215 * r + 0.5363325 * g + 0.0514460 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.107397 * b).cbrt();
    let s = (0.0883025 * r + 0.2817188 * g + 0.6299787 * b).cbrt();
    let light = 0.2104543 * l + 0.7936178 * m - 0.0040720 * s;
    let a = 1.9779985 * l - 2.4285922 * m + 0.4505937 * s;
    let b = 0.0259040 * l + 0.7827718 * m - 0.8086758 * s;
    (light, a.hypot(b), b.atan2(a))
}
fn srgb(light: f32, a: f32, b: f32) -> Color {
    let l = (light + 0.3963378 * a + 0.2158038 * b).powi(3);
    let m = (light - 0.1055613 * a - 0.0638542 * b).powi(3);
    let s = (light - 0.0894842 * a - 1.2914855 * b).powi(3);
    let r = 4.0767417 * l - 3.3077116 * m + 0.2309699 * s;
    let g = -1.268438 * l + 2.6097574 * m - 0.3413194 * s;
    let b = -0.0041961 * l - 0.7034186 * m + 1.7076147 * s;
    Color::from_linear_rgba(r.clamp(0., 1.), g.clamp(0., 1.), b.clamp(0., 1.), 1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balance_keeps_the_selected_endpoints_and_a_chromatic_middle() {
        let colors = Colors::default();
        let ink = Ink::new(colors);
        let center = ink.ramp[LAST / 2];
        assert!(center.b - center.g > 0.15 && center.b - center.r > 0.15);
        let light = polar(center).0;
        assert!((light - polar(rgb(colors.base)).0).abs() < 0.05);
        for (balance, color) in [(0, colors.base), (100, colors.accent)] {
            let ink = Ink::new(Colors { balance, ..colors });
            assert_eq!(ink.solid(), Some(rgb(color)));
        }
        let neutral = Ink::new(Colors {
            base: [0; 3],
            accent: [255; 3],
            ..colors
        });
        for tone in neutral.ramp {
            let [r, g, b, _] = tone.into_rgba8();
            assert_eq!([r, g, b], [g; 3]);
        }
    }
}
