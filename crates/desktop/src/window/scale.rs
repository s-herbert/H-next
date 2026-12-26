//! One effective scale for Iced, stage, input and the IME anchor. Changing
//! monitors keeps the user's requested zoom, clamped to the current window.
use super::*;
use iced_winit::winit::keyboard::Key;

const MIN: i32 = 70;
const MAX: i32 = 200;
pub(super) const BASE: LogicalSize<u32> = LogicalSize::new(820, 560);

pub(super) struct Zoom(i32);
impl Default for Zoom {
    fn default() -> Self {
        Self(100)
    }
}

impl Zoom {
    fn ceiling(size: Size<u32>, dpi: f32) -> i32 {
        let fit = (size.width as f32 / BASE.width as f32)
            .min(size.height as f32 / BASE.height as f32)
            / dpi;
        (fit * 100.).floor().clamp(MIN as f32, MAX as f32) as i32
    }

    pub(super) fn viewport(&self, size: Size<u32>, dpi: f32) -> Viewport {
        let factor = self.0.min(Self::ceiling(size, dpi)) as f32 / 100.;
        Viewport::with_physical_size(size, dpi * factor)
    }

    pub(super) fn handle(
        &mut self,
        key: &Key,
        modifiers: ModifiersState,
        view: &Viewport,
        dpi: f32,
    ) -> bool {
        if !(modifiers.control_key() || modifiers.super_key()) || modifiers.alt_key() {
            return false;
        }
        let Key::Character(c) = key else {
            return false;
        };
        let cap = Self::ceiling(view.physical_size(), dpi);
        let current = self.0.min(cap);
        self.0 = match c.as_str() {
            "0" => 100,
            "=" | "+" => (current + 10).min(cap),
            "-" | "_" => (current - 10).max(MIN),
            _ => return false,
        };
        true
    }
}

impl Widgets {
    pub(super) fn rescale(&mut self, previous: &Viewport, next: &Viewport) {
        if previous.scale_factor() == next.scale_factor() {
            return;
        }
        let growth = previous.scale_factor() / next.scale_factor();
        if let mouse::Cursor::Available(point) = &mut self.cursor {
            point.x *= growth;
            point.y *= growth;
        }
        self.wheel = 0.;
        self.lateral = 0.;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_wgpu::core::Point;

    #[test]
    fn display_changes_clamp_only_the_effective_zoom_and_keep_physical_input_position() {
        let mut zoom = Zoom::default();
        let big = Size::new(3120, 2160);
        let old = zoom.viewport(big, 1.5);
        let add = Key::Character("+".into());
        let ctrl = ModifiersState::CONTROL;
        assert!(!zoom.handle(&add, ctrl | ModifiersState::ALT, &old, 1.5));
        assert!(!zoom.handle(&add, ModifiersState::empty(), &old, 1.5));
        for _ in 0..10 {
            assert!(zoom.handle(&add, ctrl, &old, 1.5));
        }
        let v = zoom.viewport(big, 1.5);
        assert_eq!(v.logical_size(), Size::new(1040., 720.));
        let mut w = Widgets {
            cursor: mouse::Cursor::Available(Point::new(1830., 82.)),
            ..Default::default()
        };
        w.rescale(&old, &v);
        assert_eq!(w.cursor.position().unwrap(), Point::new(915., 41.));
        let small = zoom.viewport(Size::new(1025, 700), 1.25);
        assert_eq!(small.logical_size(), Size::new(820., 560.));
        assert_eq!(zoom.viewport(big, 1.5).scale_factor(), 3.);
        assert!(zoom.handle(&Key::Character("-".into()), ctrl, &small, 1.25));
        assert_eq!(zoom.viewport(big, 1.).scale_factor(), 0.9);
        assert!(zoom.handle(&Key::Character("0".into()), ctrl, &small, 1.25));
        assert_eq!(zoom.viewport(big, 1.25).scale_factor(), 1.25);
    }
}
