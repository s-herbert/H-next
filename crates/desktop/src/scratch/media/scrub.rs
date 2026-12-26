//! Scrub locally. A drag never seeks the decoder or moves the playback clock
//! until release, and a replacement source never inherits the gesture.
use super::*;
use crate::player::View;
use iced_wgpu::core::{
    Border, Clipboard, Color, Event, Layout, Length, Rectangle, Shell, Size, Widget, layout, mouse,
    renderer::{self, Renderer as _},
    touch,
    widget::Tree,
};
use std::sync::Arc;

pub(super) struct Drag {
    slot: usize,
    labels: Arc<[String]>,
    index: usize,
    epoch: u64,
    pub command: Command,
}
impl Drag {
    pub fn new(view: &View, slot: usize, command: Command) -> Self {
        let deck = &view.decks[slot];
        Self {
            slot,
            labels: deck.labels.clone(),
            index: deck.index,
            epoch: view.epoch,
            command,
        }
    }
    pub fn current(&self, view: &View, slot: usize) -> bool {
        let deck = &view.decks[slot];
        self.slot == slot
            && self.index == deck.index
            && Arc::ptr_eq(&self.labels, &deck.labels)
            && (slot != VIDEO || view.epoch == self.epoch)
    }
}

// Like H, devote most of the sound offset slider to small adjustments
// around zero while retaining the full ±20 second range.
fn offset_at(fraction: f32) -> i32 {
    let distance = fraction.clamp(0., 1.) * 2. - 1.;
    (distance.powi(3) * 2000.).round() as i32 * 10
}
fn offset_fraction(ms: i32) -> f32 {
    ((ms.clamp(-20_000, 20_000) as f32 / 20_000.).cbrt() + 1.) / 2.
}

impl Scratch {
    fn drag_command(&self, slot: usize) -> Option<&Command> {
        self.media
            .scrubbing
            .as_ref()
            .filter(|d| d.current(&self.state.media, slot))
            .map(|d| &d.command)
    }
    pub(super) fn position(&self, slot: usize) -> i64 {
        match self.drag_command(slot) {
            Some(Command::Seek(us)) => *us,
            _ => self.state.media.decks[slot].position,
        }
    }
    pub(super) fn seek_bar(&self, slot: usize, bottom: bool) -> Option<MediaElement<'static>> {
        let end = self.state.media.decks[slot].duration.filter(|d| *d > 0)?;
        Some(Element::new(Scrubber {
            slot,
            end: Some(end),
            bottom,
            fraction: (self.position(slot) as f32 / end as f32).clamp(0., 1.),
            dragging: matches!(self.drag_command(slot), Some(Command::Seek(_))),
        }))
    }
    pub(super) fn offset_bar(&self) -> (MediaElement<'static>, i32) {
        let offset = match self.drag_command(VIDEO) {
            Some(Command::Offset(ms)) => *ms,
            _ => self.state.media.decks[VIDEO].offset,
        };
        let bar = Scrubber {
            slot: VIDEO,
            end: None,
            bottom: false,
            fraction: offset_fraction(offset),
            dragging: matches!(self.drag_command(VIDEO), Some(Command::Offset(_))),
        };
        (Element::new(bar), offset)
    }
}

struct Scrubber {
    slot: usize,
    end: Option<i64>,
    bottom: bool,
    fraction: f32,
    dragging: bool,
}

impl Widget<Input, Theme, Renderer> for Scrubber {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Fixed(if self.bottom { 12. } else { 20. }))
    }
    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Fill, self.size().height)
    }
    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Input>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let inside = |p| bounds.contains(p) && viewport.contains(p);
        let preview = |x: f32| {
            let fraction = ((x - bounds.x) / bounds.width.max(1.)).clamp(0., 1.);
            let command = match self.end {
                Some(end) => Command::Seek((f64::from(fraction) * end as f64).round() as i64),
                None => Command::Offset(offset_at(fraction)),
            };
            Control::Scrub(self.slot, command)
        };
        let action = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(p) = cursor.position().filter(|p| inside(*p)) else {
                    return;
                };
                preview(p.x)
            }
            Event::Touch(touch::Event::FingerPressed { position, .. }) if inside(*position) => {
                preview(position.x)
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if self.dragging => {
                let Some(p) = cursor.land().position() else {
                    return;
                };
                preview(p.x)
            }
            Event::Touch(touch::Event::FingerMoved { position, .. }) if self.dragging => {
                preview(position.x)
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
                if self.dragging =>
            {
                Control::Release(self.slot)
            }
            Event::Touch(touch::Event::FingerLost { .. }) if self.dragging => Control::CancelDrag,
            _ => return,
        };
        shell.publish(Input::Media(action));
        shell.capture_event();
    }
    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if self.dragging || cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
    fn draw(
        &self,
        _: &Tree,
        r: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let active = self.dragging || cursor.is_over(bounds);
        let height = if active {
            4.
        } else if self.bottom {
            2.
        } else {
            3.
        };
        let y = if self.bottom {
            bounds.y + bounds.height - height / 2.
        } else {
            bounds.center_y()
        };
        let mut draw = |x, width, h: f32, color| {
            r.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x,
                        y: y - h / 2.,
                        width,
                        height: h,
                    },
                    border: Border::default().rounded(h / 2.),
                    ..Default::default()
                },
                color,
            );
        };
        let playhead = bounds.x + bounds.width * self.fraction;
        let start = if self.end.is_some() {
            bounds.x
        } else {
            bounds.center_x()
        };
        draw(
            bounds.x,
            bounds.width,
            height,
            Color::from_rgba(0.82, 0.92, 1., 0.18),
        );
        draw(
            start.min(playhead),
            (start - playhead).abs(),
            height,
            look::ACCENT,
        );
        if active || !self.bottom {
            let d = if active { 10. } else { 7. };
            draw(
                playhead - d / 2.,
                d,
                d,
                if active { look::INK } else { look::ACCENT },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sound_offset_is_fine_near_zero_and_symmetric() {
        assert_eq!(offset_at(0.625), 310);
        assert_eq!(offset_at(0.375), -310);
        for ms in [-20_000, -7500, -350, -50, 0, 50, 350, 7500, 20_000] {
            assert_eq!(offset_at(offset_fraction(ms)), ms);
        }
    }
}
