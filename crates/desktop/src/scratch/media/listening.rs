//! The listening title and time stay on a fixed baseline. Read upwards
//! for the next songs. The queue, clock and transport share hit testing so
//! dragging a song across the stage never clicks through to another panel.
use super::*;
use crate::player::State as Deck;
use iced_wgpu::core::{
    Clipboard, Event, Layout, Length, Point, Rectangle, Shell, Size, Widget, layout, mouse,
    renderer,
    widget::{Tree, tree},
    window,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

mod paint;
#[cfg(test)]
mod tests;

const WIDTH: f32 = 218.;
const ROW: f32 = 21.;
const BUTTON: f32 = 24.;
const LEVEL: f32 = BUTTON * 6.;
const HOLD: Duration = Duration::from_millis(450);
const DOUBLE: Duration = Duration::from_millis(440);
const FADE: Duration = Duration::from_millis(220);

impl Scratch {
    pub(crate) fn listening_controls(&self) -> Option<MediaElement<'_>> {
        let deck = &self.state.media.decks[LISTENING];
        deck.labels.get(deck.index)?;
        let count = deck.labels.len() - 1;
        let rows = if self.playlist_open() {
            count
                .min((self.chrome.height() * 0.38 / ROW) as usize)
                .min(14)
        } else {
            0
        };
        Some(Element::new(Listening {
            deck,
            rows,
            position: self.position(LISTENING),
            remaining: self.media.remaining[LISTENING],
            pinned: self.media.playlist,
            hovering: self.media.hovering,
            offset: self.media.playlist_scroll.min(count - rows),
        }))
    }
}

struct Listening<'a> {
    deck: &'a Deck,
    position: i64,
    remaining: bool,
    pinned: bool,
    hovering: bool,
    rows: usize,
    offset: usize,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Hit {
    Title,
    Clock,
    Track(usize),
    Settings,
    Shuffle,
    Keep,
    LoopMode,
    Clear,
    Back,
    Play,
    Forward,
    Stop,
    Sound,
    Volume,
}
use Hit::*;

const KEYS: [Hit; 6] = [Clear, Back, Play, Forward, Stop, Sound];
const TOOLS: [Hit; 4] = [Settings, LoopMode, Shuffle, Keep];

struct Press {
    hit: Hit,
    point: Point,
    start: Instant,
    dragging: bool,
}
#[derive(Default)]
struct Gestures {
    labels: Arc<[String]>,
    index: usize,
    press: Option<Press>,
    last: Option<(Hit, Instant)>,
    volume_until: Option<Instant>,
    wheel: f32,
}
impl Gestures {
    fn sync(&mut self, view: &Listening<'_>) {
        let deck = view.deck;
        if self.index != deck.index || !Arc::ptr_eq(&self.labels, &deck.labels) {
            *self = Self {
                labels: deck.labels.clone(),
                index: deck.index,
                ..Self::default()
            };
        }
        // Escape can dismiss the playlist without forwarding the key.
        if !view.open() {
            if matches!(self.press.as_ref().map(|p| p.hit), Some(Track(_))) {
                self.press = None;
            }
            if matches!(self.last, Some((Track(_), _))) {
                self.last = None;
            }
            self.wheel = 0.;
        }
    }
    fn armed(&self, hit: Hit, now: Instant) -> bool {
        let limit = if hit == Clear {
            Duration::from_secs(2)
        } else {
            DOUBLE
        };
        self.last
            .is_some_and(|(key, at)| key == hit && now.saturating_duration_since(at) < limit)
    }
    fn dragging(&self) -> Option<usize> {
        match &self.press {
            Some(Press {
                hit: Track(i),
                dragging: true,
                ..
            }) => Some(*i),
            _ => None,
        }
    }
}

// H's displayed order is reversed and rotated around the current item.
// A drop above a row inserts *after* that track in forward play order.
// Choose the first equivalent slot when the insertion wraps.
fn drop_index(len: usize, from: usize, target: usize) -> usize {
    let after = target + 1 - usize::from(from < target);
    if after == len - 1 { 0 } else { after }
}

fn outside(bounds: Rectangle, point: Point) -> bool {
    point != Point::ORIGIN && !bounds.expand(24.).contains(point)
}

impl Listening<'_> {
    fn open(&self) -> bool {
        self.pinned || self.hovering
    }
    fn entry(&self, row: usize) -> usize {
        (self.deck.index + self.offset + row) % self.deck.labels.len()
    }
    fn clock_width(&self) -> f32 {
        controls::time_width(self.deck.duration.unwrap_or(self.position)) as f32 + 12.
    }
    fn hit(&self, b: Rectangle, point: Point) -> Option<Hit> {
        if !b.contains(point) {
            return None;
        }
        let x = point.x - b.x;
        let y = b.y + b.height - point.y;
        if y <= BUTTON {
            return Some(KEYS.get((x / BUTTON) as usize).copied().unwrap_or(Volume));
        }
        let row = ((y - BUTTON) / ROW) as usize;
        if row == 0 {
            return Some(
                if x >= b.width - self.clock_width() && self.deck.duration.is_some() {
                    Clock
                } else {
                    Title
                },
            );
        }
        if row <= self.rows {
            return Some(Track(self.entry(row)));
        }
        TOOLS
            .get(((b.width - x) / BUTTON) as usize)
            .copied()
            .filter(|h| self.rows > 0 || matches!(h, Settings | LoopMode))
    }
    fn action(&self, cmd: Command) -> Input {
        Input::Media(Control::Listening(
            self.deck.labels.clone(),
            self.deck.index,
            cmd,
        ))
    }
    fn volume(&self, b: Rectangle, point: Point) -> Input {
        let level = ((point.x - b.x - LEVEL - 4.) / (b.width - LEVEL - 10.)).clamp(0., 1.);
        self.action(Command::Volume((level * 1000.).round() as u32))
    }
    fn release(
        &self,
        state: &mut Gestures,
        b: Rectangle,
        point: Point,
        now: Instant,
    ) -> Option<Input> {
        let press = state.press.take()?;
        let target = self.hit(b, point);
        if let Track(from) = press.hit
            && press.dragging
        {
            if !self.open() {
                return None;
            }
            let to = match target {
                Some(Title | Clock) => self.deck.index,
                Some(Track(i)) if i != from => i,
                _ if outside(b, point) => return Some(self.action(Command::Remove(from))),
                _ => return None,
            };
            let slot = drop_index(self.deck.labels.len(), from, to);
            return (slot != from).then(|| self.action(Command::Reorder(from, slot)));
        }
        if Some(press.hit) != target {
            return None;
        }
        let held = now.duration_since(press.start) >= HOLD && self.deck.labels.len() > 1;
        let double = state.armed(press.hit, now);
        state.last = None;
        let item = self.deck;
        let cmd = match press.hit {
            Title => return Some(Input::Media(Control::Playlist)),
            Clock => return Some(Input::Media(Control::Remaining(LISTENING))),
            Settings => return Some(Input::Media(Control::OpenPlayer(LISTENING))),
            Shuffle => Command::Shuffle,
            Keep => Command::Keep,
            LoopMode => Command::Loop(match item.repeat {
                super::Repeat::Off => super::Repeat::One,
                super::Repeat::One => super::Repeat::All,
                super::Repeat::All => super::Repeat::Off,
            }),
            Track(i) if double => Command::Choose(i),
            Clear if double => Command::Clear,
            Track(_) | Clear => {
                state.last = Some((press.hit, now));
                return None;
            }
            Back if held => Command::Prev,
            Forward if held => Command::Next,
            Back => Command::Seek((self.position - 10_000_000).max(0)),
            Forward => Command::Seek(self.position.saturating_add(10_000_000)),
            Play if item.running => Command::Pause,
            Play => Command::Play,
            Stop => Command::Stop,
            Sound => Command::Mute(!item.muted),
            Volume => return None,
        };
        Some(self.action(cmd))
    }
}

impl Widget<Input, Theme, Renderer> for Listening<'_> {
    fn size(&self) -> Size<Length> {
        let rows = if self.open() { self.rows + 2 } else { 1 };
        Size::new(
            Length::Fixed(WIDTH),
            Length::Fixed(BUTTON + rows as f32 * ROW),
        )
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Gestures>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Gestures::default())
    }
    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        tree.state.downcast_mut::<Gestures>().sync(self);
        let size = self.size();
        layout::atomic(limits, size.width, size.height)
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Input>,
        viewport: &Rectangle,
    ) {
        use mouse::Event::*;
        let state = tree.state.downcast_mut::<Gestures>();
        state.sync(self);
        let b = layout.bounds();
        let now = Instant::now();
        let point = cursor.position().filter(|p| viewport.contains(*p));
        let hit = point.and_then(|p| self.hit(b, p));
        let inside = point.is_some_and(|p| b.contains(p));
        let hover = |shell: &mut Shell<'_, Input>, enter| {
            if !self.pinned && self.hovering != enter {
                shell.publish(Input::Media(Control::HoverPlaylist(enter)));
            }
        };
        match event {
            Event::Window(window::Event::Unfocused) | Event::Mouse(CursorLeft) => {
                *state = Gestures::default();
                hover(shell, false);
                return;
            }
            Event::Mouse(CursorMoved { position }) => {
                if let Some(press) = state.press.as_mut() {
                    if matches!(press.hit, Track(_)) && press.point.distance(*position) >= 5. {
                        press.dragging = true;
                        state.last = None;
                    }
                    if press.hit == Volume {
                        shell.publish(self.volume(b, *position));
                    }
                } else {
                    hover(shell, inside && position.y < b.y + b.height - BUTTON);
                }
                if matches!(hit, Some(Volume | Sound)) {
                    state.volume_until = Some(now + FADE);
                    shell.request_redraw_at(now + FADE);
                }
                if state.press.is_some() || inside {
                    shell.request_redraw();
                }
                if state.press.is_none() {
                    return;
                }
            }
            Event::Mouse(WheelScrolled { delta }) if inside => {
                // Even at either end the wheel belongs here. Letting it
                // bubble to the stage would flip conversation pairs.
                if self.rows > 0 {
                    state.wheel += match delta {
                        mouse::ScrollDelta::Lines { y, .. } => *y,
                        mouse::ScrollDelta::Pixels { y, .. } => y / ROW,
                    };
                    let steps = state.wheel.trunc() as isize;
                    state.wheel = state.wheel.fract();
                    let max = self.deck.labels.len() - 1 - self.rows;
                    let offset = self.offset.saturating_add_signed(steps).min(max);
                    if offset != self.offset {
                        shell.publish(Input::Media(Control::PlaylistScroll(offset)));
                    }
                }
            }
            Event::Mouse(ButtonPressed(mouse::Button::Left)) if inside => {
                if let (Some(hit), Some(point)) = (hit, point) {
                    state.press = Some(Press {
                        hit,
                        point,
                        start: now,
                        dragging: false,
                    });
                    if hit == Volume {
                        shell.publish(self.volume(b, point));
                    }
                    if matches!(hit, Back | Forward) {
                        shell.request_redraw_at(now + HOLD);
                    }
                }
            }
            Event::Mouse(ButtonReleased(mouse::Button::Left)) if state.press.is_some() => {
                // An unavailable cursor (e.g. focus loss) never means removal.
                if let Some(p) = cursor.land().position().filter(|p| viewport.contains(*p))
                    && let Some(input) = self.release(state, b, p, now)
                {
                    shell.publish(input);
                }
                state.press = None;
                if !inside {
                    hover(shell, false);
                }
                if state.armed(Clear, now) {
                    shell.request_redraw_at(now + Duration::from_secs(2));
                }
            }
            _ => return,
        }
        shell.capture_event();
        shell.request_redraw();
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<Gestures>().dragging().is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
    fn draw(
        &self,
        tree: &Tree,
        r: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(clip) = layout.bounds().intersection(viewport) {
            self.paint(
                r,
                tree.state.downcast_ref::<Gestures>(),
                layout.bounds(),
                cursor,
                clip,
            );
        }
    }
}
