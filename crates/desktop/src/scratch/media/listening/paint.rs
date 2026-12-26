//! Small type and line art float on the scene. Give each a shadow for
//! contrast over video without putting the player in a card.
use super::*;
use iced_wgpu::core::{
    Color, Pixels,
    alignment::Vertical,
    image::{self, Renderer as _},
    renderer::Renderer as _,
    text::{self, Alignment, Renderer as _},
};
use look::{ACCENT, INK, Icon, WARN};

struct Ink<'a> {
    r: &'a mut Renderer,
    clip: Rectangle,
}
impl Ink<'_> {
    fn label(
        &mut self,
        bounds: Rectangle,
        name: String,
        size: f32,
        align: Alignment,
        color: Color,
    ) {
        let Some(clip) = bounds.intersection(&self.clip) else {
            return;
        };
        let x = match align {
            Alignment::Right => bounds.x + bounds.width,
            Alignment::Center => bounds.center_x(),
            _ => bounds.x,
        };
        let t = text::Text {
            content: name,
            bounds: bounds.size(),
            size: Pixels(size),
            line_height: Default::default(),
            font: look::FONT,
            align_x: align,
            align_y: Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        };
        let y = bounds.center_y().round();
        self.r.fill_text(
            t.clone(),
            Point::new(x, y + 1.),
            Color::BLACK.scale_alpha(0.84),
            clip,
        );
        self.r.fill_text(t, Point::new(x, y), color, clip);
    }
    fn symbol(&mut self, center: Point, icon: Icon, color: Color) {
        for (y, tint) in [(1., Color::BLACK.scale_alpha(0.58)), (0., color)] {
            self.r.draw_image(
                image::Image::new(look::handle(icon, tint)).opacity(tint.a),
                Rectangle::new(
                    Point::new(center.x - 8., center.y - 8. + y),
                    Size::new(16., 16.),
                ),
                self.clip,
            );
        }
    }
    fn line(&mut self, x: f32, y: f32, width: f32, color: Color) {
        self.r.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x,
                    y,
                    width,
                    height: 2.,
                },
                ..Default::default()
            },
            color,
        );
    }
}

impl Listening<'_> {
    pub(super) fn paint(
        &self,
        renderer: &mut Renderer,
        state: &Gestures,
        b: Rectangle,
        cursor: mouse::Cursor,
        clip: Rectangle,
    ) {
        let mut pen = Ink { r: renderer, clip };
        let now = Instant::now();
        let item = self.deck;
        let hit = cursor.position().and_then(|p| self.hit(b, p));
        let foot = b.y + b.height - BUTTON;
        let row = |n: usize| Rectangle {
            x: b.x + 5.,
            y: foot - (n + 1) as f32 * ROW,
            width: b.width - 10.,
            height: ROW,
        };
        let dragging = state.dragging();
        let target = match hit {
            Some(Track(i)) => Some(i),
            Some(Title | Clock) => Some(item.index),
            _ => None,
        };
        let accent = if item.error.is_some() { WARN } else { ACCENT };
        for line in 0..=self.rows {
            let i = if line == 0 {
                item.index
            } else {
                self.entry(line)
            };
            let mut bounds = row(line);
            let name = &item.labels[i];
            let stem = item
                .title_ranges
                .get(i)
                .and_then(|range| name.get(range.clone()))
                .unwrap_or(name);
            let color = if dragging == Some(i) {
                INK.scale_alpha(0.3)
            } else if target == Some(i) {
                Color::WHITE
            } else if line == 0 && (self.open() || item.error.is_some()) {
                accent
            } else {
                INK.scale_alpha(if line == 0 { 0.84 } else { 0.72 })
            };
            if dragging.is_some() && target == Some(i) && dragging != Some(i) {
                pen.line(bounds.x, bounds.y, bounds.width, ACCENT);
            }
            if line == 0 {
                let time = match item.duration {
                    Some(end) if self.remaining => format!("−{}", format_time(end - self.position)),
                    _ => format_time(self.position),
                };
                pen.label(bounds, time, 12., Alignment::Right, color);
                bounds.width -= self.clock_width();
            }
            pen.label(
                bounds,
                look::short(stem, if line == 0 { 24 } else { 31 }),
                13.,
                Alignment::Left,
                color,
            );
        }
        if self.open() {
            let mut top = row(self.rows + 1);
            let count = if self.rows > 0 { 4 } else { 2 };
            for (i, key) in TOOLS.iter().take(count).enumerate() {
                let (icon, active) = match key {
                    Settings => (Icon::List, false),
                    Shuffle => (Icon::Shuffle, false),
                    Keep => (Icon::Close, false),
                    _ => (Icon::Loop, item.repeat != Repeat::Off),
                };
                let x = b.x + b.width - BUTTON * (i as f32 + 0.5);
                let color = if hit == Some(*key) {
                    Color::WHITE
                } else if active {
                    ACCENT
                } else {
                    INK.scale_alpha(0.68)
                };
                pen.symbol(Point::new(x, top.center_y()), icon, color);
            }
            top.width -= BUTTON * count as f32;
            let removing =
                dragging.is_some() && cursor.land().position().is_some_and(|p| outside(b, p));
            let help = match hit {
                _ if removing => "Release to remove",
                _ if dragging.is_some() => "Move above",
                Some(Keep) => "Keep current only",
                Some(Shuffle) => "Shuffle",
                Some(Settings) => "Open player",
                Some(LoopMode) => match item.repeat {
                    Repeat::Off => "Repeat off",
                    Repeat::One => "Repeat one",
                    Repeat::All => "Repeat all",
                },
                Some(Track(_)) => "Double-click to play",
                Some(Title) if self.pinned => "Unpin playlist",
                Some(Title) => "Pin playlist",
                Some(Clock) if self.remaining => "Show elapsed",
                Some(Clock) => "Time remaining",
                _ if self.offset > 0 => "Scroll for next",
                _ => "",
            };
            if !help.is_empty() {
                pen.label(
                    top,
                    help.into(),
                    11.,
                    Alignment::Left,
                    if removing {
                        WARN
                    } else {
                        INK.scale_alpha(0.78)
                    },
                );
            }
        }
        let held = state
            .press
            .as_ref()
            .filter(|p| item.labels.len() > 1 && p.start.elapsed() >= HOLD)
            .map(|p| p.hit);
        let armed = state.armed(Clear, now);
        for (i, key) in KEYS.iter().copied().enumerate() {
            let center = Point::new(b.x + BUTTON * (i as f32 + 0.5), foot + BUTTON / 2.);
            let advance = held == Some(key);
            let icon = match key {
                Back if advance => Icon::Previous,
                Forward if advance => Icon::Next,
                Back => Icon::Retry,
                Forward => Icon::Forward,
                Play if item.running => Icon::Pause,
                Play => Icon::Play,
                Stop => Icon::Stop,
                Sound if item.muted => Icon::Mute,
                Sound => Icon::Volume,
                _ => Icon::Close,
            };
            let color = if key == Clear && armed || key == Sound && item.muted {
                WARN
            } else if advance {
                ACCENT
            } else if hit == Some(key) {
                Color::WHITE
            } else if key == Play {
                INK.scale_alpha(0.9)
            } else {
                INK.scale_alpha(0.62)
            };
            pen.symbol(center, icon, color);
            if matches!(key, Back | Forward) && !advance {
                pen.label(
                    Rectangle::new(
                        Point::new(center.x - 8., center.y - 7.),
                        Size::new(16., 16.),
                    ),
                    "10".into(),
                    6.,
                    Alignment::Center,
                    color,
                );
            }
        }
        let level = b.x + LEVEL + 4.;
        let space = b.width - LEVEL - 10.;
        if matches!(hit, Some(Volume | Sound))
            || state.press.as_ref().is_some_and(|p| p.hit == Volume)
            || state.volume_until.is_some_and(|end| now < end)
        {
            let y = foot + BUTTON / 2.;
            pen.line(level, y, space, INK.scale_alpha(0.35));
            pen.line(level, y, space * item.volume as f32 / 1000., INK);
        } else {
            let hint = match hit {
                Some(Clear) if armed => "Confirm",
                Some(Clear) => "Clear all",
                Some(Back) if held == hit => "Previous",
                Some(Forward) if held == hit => "Next",
                Some(Back) if item.labels.len() > 1 => "Hold for prev",
                Some(Forward) if item.labels.len() > 1 => "Hold for next",
                Some(Play) if item.running => "Pause",
                Some(Play) => "Play",
                Some(Stop) => "Stop",
                _ => "",
            };
            if !hint.is_empty() {
                pen.label(
                    Rectangle::new(Point::new(level, foot), Size::new(space, BUTTON)),
                    hint.into(),
                    11.,
                    Alignment::Right,
                    INK,
                );
            }
        }
    }
}
