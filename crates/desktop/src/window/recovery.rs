//! Only presentation state belongs here. Device replacement must never
//! restart a request, transfer an action or predict a delivery receipt.
use super::*;
use iced_tiny_skia::core::{
    Point, Rectangle, Renderer as _, Text, alignment,
    text::{self, Renderer as _},
};
use std::sync::{
    Weak,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default, Clone)]
pub(super) struct Fault(Arc<AtomicBool>);
impl Fault {
    pub fn watch(&self, device: &wgpu::Device, window: Weak<Window>) {
        let lost = self.clone();
        let wake = window.clone();
        device.set_device_lost_callback(move |_, _| lost.mark(&wake));
        let fault = self.clone();
        device.on_uncaptured_error(Arc::new(move |error| {
            // Iced may submit once more between the driver reporting loss
            // and the next native redraw. Retire this generation as a unit.
            if !fault.failed() {
                eprintln!("Graphics error: {error}");
            }
            fault.mark(&window);
        }));
    }
    fn mark(&self, window: &Weak<Window>) {
        if !self.0.swap(true, Ordering::AcqRel)
            && let Some(w) = window.upgrade()
        {
            w.request_redraw()
        }
    }
    pub fn failed(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Allow one immediate rebuild. A flapping adapter should not leave the
/// event thread stuck in a cycle of device creation.
#[derive(Default)]
pub(super) struct Recovery {
    last: Option<Instant>,
}
impl Recovery {
    pub fn rebuild(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(3))
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[derive(Default)]
pub(super) struct Visibility {
    pub occluded: bool,
    pub empty: bool,
}
impl Visibility {
    pub fn drawable(&self) -> bool {
        !self.occluded && !self.empty
    }
    pub fn poll(&self, request: Option<Duration>, software: bool) -> Option<Duration> {
        let min = if !self.drawable() {
            125
        } else if software {
            50
        } else {
            0
        };
        request.map(|interval| interval.max(Duration::from_millis(min)))
    }
}

pub(super) struct TextView {
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    renderer: iced_tiny_skia::Renderer,
    mask: Option<tiny_skia::Mask>,
}
impl TextView {
    pub fn open(window: &Arc<Window>) -> Result<Self> {
        let ctx = softbuffer::Context::new(window.clone())?;
        let surface = softbuffer::Surface::new(&ctx, window.clone())?;
        Ok(Self {
            surface,
            renderer: iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(20.)),
            mask: None,
        })
    }
    pub fn paint(&mut self, window: &Window, view: &Viewport, app: &Scratch) -> Result<()> {
        let Size {
            width: w,
            height: h,
        } = view.physical_size();
        if self
            .mask
            .as_ref()
            .is_none_or(|m| (m.width(), m.height()) != (w, h))
        {
            self.surface.resize(w.try_into()?, h.try_into()?)?;
            self.mask = Some(tiny_skia::Mask::new(w, h).ok_or("invalid canvas")?);
        }
        let mut pixels = self.surface.buffer_mut()?;
        let mut image =
            tiny_skia::PixmapMut::from_bytes(bytemuck::cast_slice_mut(&mut pixels), w, h)
                .ok_or("invalid buffer")?;
        compose(&mut self.renderer, view, app.recovery_text());
        self.renderer.draw(
            &mut image,
            self.mask.as_mut().unwrap(),
            view,
            &[Rectangle::with_size(view.logical_size())],
            BACKGROUND,
        );
        window.pre_present_notify();
        pixels.present()?;
        Ok(())
    }
}

fn compose(
    renderer: &mut iced_tiny_skia::Renderer,
    view: &Viewport,
    (message, paused): (&str, bool),
) {
    let bounds = Rectangle::with_size(view.logical_size());
    renderer.reset(bounds);
    let mut line = |value: String, top: f32, size: f32, color: Color| {
        let at = Point::new(36., top);
        let area = Size::new(
            (bounds.width - 72.).max(1.),
            (bounds.height - top - 20.).max(1.),
        );
        renderer.fill_text(
            Text {
                content: value,
                bounds: area,
                size: Pixels(size),
                font: Font::DEFAULT,
                line_height: Default::default(),
                align_x: text::Alignment::Default,
                align_y: alignment::Vertical::Top,
                shaping: text::Shaping::Advanced,
                wrapping: text::Wrapping::WordOrGlyph,
            },
            at,
            color,
            Rectangle::new(at, area),
        );
    };
    line(
        "H-next    /    Graphics unavailable".into(),
        32.,
        24.,
        Color::WHITE,
    );
    let pause = if paused { "Resume" } else { "Pause" };
    line(
        format!(
            "Esc   Stop turn       Pause   {pause}       F8   Stop signal       F5   Retry graphics"
        ),
        80.,
        17.,
        Color::from_rgb(0.61, 0.87, 0.82),
    );
    // Keep the latest delivered words visible even during a long reply.
    use unicode_segmentation::UnicodeSegmentation;
    let mut start = message
        .grapheme_indices(true)
        .rev()
        .nth(224)
        .map_or(0, |(i, g)| i + g.len());
    if let Some((i, _)) = message[start..].rmatch_indices('\n').nth(5) {
        start += i + 1
    }
    let prefix = if start == 0 { "" } else { "…" };
    line(
        format!("{prefix}{}", &message[start..]),
        144.,
        24.,
        Color::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_windows_drain_events_at_low_rate_and_faults_do_not_spin() {
        let mut vis = Visibility::default();
        let tick = Some(Duration::from_millis(8));
        assert_eq!(vis.poll(tick, false), tick);
        vis.empty = true;
        assert!(!vis.drawable());
        assert_eq!(vis.poll(tick, false), Some(Duration::from_millis(125)));
        vis.occluded = true;
        vis.empty = false;
        assert!(!vis.drawable());
        assert_eq!(vis.poll(None, false), None);
        vis.occluded = false;
        assert!(vis.drawable());
        let mut policy = Recovery::default();
        let start = Instant::now();
        assert!(policy.rebuild(start));
        assert!(!policy.rebuild(start + Duration::from_millis(300)));
        assert!(policy.rebuild(start + Duration::from_secs(5)));
    }
    #[test]
    fn software_view_renders_the_latest_visible_text_and_clears_it() {
        let v = Viewport::with_physical_size(Size::new(820, 560), 1.);
        let mut r = iced_tiny_skia::Renderer::new(Font::DEFAULT, Pixels(20.));
        let mut count = |value: &str| {
            compose(&mut r, &v, (value, true));
            let rgba = iced_tiny_skia::window::compositor::screenshot(&mut r, &v, BACKGROUND);
            let ink = |a: &[u8]| a.as_chunks::<4>().0.iter().filter(|p| p[0] > 110).count();
            (ink(&rgba[..820 * 4 * 144]), ink(&rgba[820 * 4 * 144..]))
        };
        let (labels, words) = count(&(" \n".repeat(900) + "Hello עולם e\u{301}"));
        assert!(labels > 500 && words > 100);
        assert_eq!(count(""), (labels, 0));
    }
    #[test]
    #[ignore = "offscreen GPU loss, no window or device playback"]
    fn destroyed_device_cannot_poison_the_replacement_or_the_call() {
        let mut app = Scratch::new().unwrap();
        app.open_prompt_editor();
        let original = app.prompt_text();
        let old = super::super::probe::Display::new(820, 560);
        let stale = Fault::default();
        old.destroy(&stale);
        assert!(stale.failed());
        drop(old);
        let mut current = super::super::probe::Display::new(820, 560);
        let valid = Fault::default();
        current.watch(&valid);
        current.paint(&app);
        assert!(!valid.failed());
        assert_eq!(app.prompt_text(), original);
    }
}
