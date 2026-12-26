//! The window wakes at the next chrome deadline. Neither a sleeping
//! controller nor a paused voice has to supply animation frames.
use super::*;
use iced_wgpu::core::{Event, Point, Size, keyboard, mouse, window::RedrawRequest as Redraw};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
mod shelf;
pub(super) use shelf::{Edge, shelf};

const LINGER: Duration = Duration::from_secs(3);
const TRAVEL: f32 = 0.21;

struct Reveal {
    until: Instant,
    amount: f32,
    last: Instant,
}
impl Reveal {
    fn new(now: Instant) -> Self {
        Self {
            until: now + LINGER,
            amount: 1.,
            last: now,
        }
    }
    fn show(&mut self, now: Instant) {
        if now >= self.until {
            self.last = now;
        }
        self.until = now + LINGER;
    }
    fn advance(&mut self, now: Instant, pinned: bool, reduced: bool) -> Redraw {
        let before = self.last;
        self.last = now;
        if pinned {
            self.until = now + LINGER;
        }
        if now < self.until {
            if self.amount < 1. {
                self.amount = if reduced {
                    1.
                } else {
                    (self.amount + now.saturating_duration_since(before).as_secs_f32() / 0.145)
                        .min(1.)
                };
                if self.amount < 1. {
                    return Redraw::NextFrame;
                }
            }
            if pinned {
                Redraw::Wait
            } else {
                Redraw::At(self.until)
            }
        } else {
            let time = now
                .saturating_duration_since(before.max(self.until))
                .as_secs_f32();
            self.amount = if reduced {
                0.
            } else {
                (self.amount - time / TRAVEL).max(0.)
            };
            if self.amount > 0. {
                Redraw::NextFrame
            } else {
                Redraw::Wait
            }
        }
    }
    fn inset(&self) -> f32 {
        (1. - self.amount).powi(3)
    }
}
pub(super) struct Chrome {
    size: Cell<Size>,
    now: Instant,
    top: Reveal,
    bottom: Reveal,
    sides: Reveal,
    cursor_until: Instant,
    held: bool,
    pub search: bool,
    pub composing: bool,
    last_status: String,
    notice_end: Instant,
    was_editing: bool,
    pub focus_composer: bool,
}
impl Default for Chrome {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            size: Cell::new(Size::new(1040., 720.)),
            now,
            top: Reveal::new(now),
            bottom: Reveal::new(now),
            sides: Reveal::new(now),
            cursor_until: now + LINGER,
            held: false,
            search: false,
            composing: false,
            last_status: String::new(),
            notice_end: now,
            was_editing: false,
            focus_composer: false,
        }
    }
}
impl Chrome {
    pub(super) fn reset(&mut self) {
        let size = self.size.get();
        *self = Self::default();
        self.size.set(size);
    }
    pub(super) fn width(&self) -> f32 {
        self.size.get().width
    }
    pub(super) fn height(&self) -> f32 {
        self.size.get().height
    }
    pub(super) fn top(&self) -> f32 {
        self.top.inset()
    }
    pub(super) fn bottom(&self) -> f32 {
        self.bottom.inset()
    }
    pub(super) fn sides(&self) -> f32 {
        self.sides.inset()
    }
    pub(super) fn notice(&self) -> bool {
        self.now < self.notice_end
    }
    pub(super) fn now(&self) -> Instant {
        self.now
    }
    pub(super) fn hide(&mut self) {
        for zone in [&mut self.top, &mut self.bottom, &mut self.sides] {
            zone.amount = 0.;
            zone.until = self.now;
        }
        self.cursor_until = self.now;
    }
    pub(super) fn welcome(&mut self) {
        let now = self.now.max(Instant::now());
        self.top = Reveal::new(now);
        self.bottom = Reveal::new(now);
        self.sides = Reveal::new(now);
        self.cursor_until = now + LINGER;
    }
    fn near(&mut self, p: Point) {
        if p.y <= 108. {
            self.top.show(self.now)
        }
        if p.y >= self.height() - 178. {
            self.bottom.show(self.now)
        }
        if p.x <= 76. || p.x >= self.width() - 76. {
            self.sides.show(self.now);
        }
        self.cursor_until = self.now + LINGER;
    }
}

impl Scratch {
    pub(crate) fn composer_focus(&mut self, focus: bool) {
        self.chrome.focus_composer = focus;
    }
    pub(crate) fn viewport(&self, size: Size) {
        self.chrome.size.set(size);
    }
    pub(super) fn compact(&self) -> bool {
        if self.editing() {
            self.drawer_width() < 972.
        } else {
            self.chrome.width() < 1060.
        }
    }
    pub(super) fn shown(&self) -> Option<Id> {
        self.active
            .deck
            .get(self.active.index)
            .map(|pair| pair.assistant)
    }
    pub(crate) fn cursor_visible(&self) -> bool {
        self.editing()
            || self.chrome.cursor_until > self.chrome.now
            || self.chrome.held
            || self.chrome.top.amount > 0.
            || self.chrome.bottom.amount > 0.
            || self.chrome.sides.amount > 0.
    }
    pub(crate) fn search_open(&self) -> bool {
        self.chrome.search
    }
    pub(super) fn toggle_search(&mut self) {
        if self.chrome.search {
            self.forget_find();
            self.clear_hit();
            self.active.query.clear();
            self.chrome.search = false;
        } else {
            self.chrome.search = true;
        }
        self.chrome.top = Reveal::new(self.chrome.now);
    }
    pub(crate) fn escape(&mut self) {
        #[cfg(feature = "media")]
        let was_open = self.playlist_open();
        // An escape during a drag cancels that drag, even when this key
        // also needs to stop a turn or interrupt a replay.
        #[cfg(feature = "media")]
        self.close_playlist();
        if self.state.active.is_none() && (self.state.replay.is_some() || self.state.checking_voice)
        {
            self.update(Input::Skip);
            return;
        }
        if self.state.busy() || self.mic.is_some() || self.active.review.is_some() {
            self.update(Input::Stop);
            return;
        }
        if self.editing() {
            self.update(Input::ReturnToStage);
            return;
        }
        #[cfg(feature = "media")]
        if was_open {
            return;
        }
        if self.quick.open {
            self.update(Input::Quick(quick::Control::Toggle));
        } else if self.chrome.search {
            self.toggle_search();
        } else {
            self.update(Input::Section(settings::Page::Files));
        }
    }
    /// Only ordinary typing on the bare stage implicitly focuses the
    /// composer. Leave shortcuts, list navigation and preedit to the owner.
    pub(crate) fn type_to_write(&self) -> bool {
        !self.editing() && !self.chrome.focus_composer && !self.chrome.search && !self.quick.open
    }
    pub(crate) fn chrome_event(&mut self, event: &Event, composing: bool) -> Redraw {
        use iced_wgpu::core::window::Event as Window;
        let editing = self.editing();

        if matches!(event, Event::Window(Window::Unfocused))
            || (editing && !self.chrome.was_editing)
        {
            self.chrome.held = false;
            #[cfg(feature = "media")]
            self.cancel_media_drag();
        }

        if editing {
            self.chrome.was_editing = true;
            return Redraw::Wait;
        }
        #[cfg(feature = "media")]
        let (playlist, video) = (self.playlist_open(), self.state.media.picture.is_some());
        #[cfg(not(feature = "media"))]
        let (playlist, video) = (false, false);
        let ui = &mut self.chrome;
        ui.composing = composing;
        let now = match event {
            Event::Window(Window::RedrawRequested(t)) => *t,
            _ => Instant::now(),
        };
        let now = now.max(ui.now);
        ui.now = now;
        if std::mem::take(&mut ui.was_editing) {
            ui.welcome()
        }
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => ui.near(*position),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => ui.held = true,
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => ui.held = false,
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                ui.bottom.show(now);
                ui.sides.show(now);
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => {
                use keyboard::{Key, key::Named};
                ui.bottom = Reveal::new(now);
                if !matches!(key, Key::Character(_)) {
                    ui.top.show(now);
                    if matches!(key, Key::Named(Named::ArrowLeft | Named::ArrowRight)) {
                        ui.sides.show(now)
                    }
                }
            }
            Event::InputMethod(_) => ui.bottom = Reveal::new(now),
            Event::Window(Window::Focused) => ui.welcome(),
            _ => (),
        }
        if self.active.status != ui.last_status {
            ui.last_status.clone_from(&self.active.status);
            ui.notice_end = now + Duration::from_secs(5);
        }
        let empty = self.active.deck.is_empty() && !video;
        let engaged = ui.composing
            || self.mic.is_some()
            || self.quick.open
            || playlist
            || (ui.focus_composer && !self.active.composer.content.is_empty());
        // A drag can cross the whole display, including the far edge.
        let held = ui.held;
        let mut next = ui
            .top
            .advance(
                now,
                empty || ui.search || held && ui.top.amount > 0.,
                self.reduced,
            )
            .min(ui.bottom.advance(
                now,
                empty || engaged || held && ui.bottom.amount > 0.,
                self.reduced,
            ))
            .min(
                ui.sides
                    .advance(now, held && ui.sides.amount > 0., self.reduced),
            );
        for due in [ui.cursor_until, ui.notice_end] {
            if due > now {
                next = next.min(Redraw::At(due))
            }
        }
        next.min(self.notice_frame())
    }
}
