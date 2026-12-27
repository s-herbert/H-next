//! Settled message deck. The live caption scheduler and the playback clock
//! never depend on these transitions. A cached outgoing paragraph can only
//! survive an explicit move within one call, for the length of that move.
use super::{Element, Fill, Id, Input, Renderer, Scratch, Theme, style::Panel as Palette};
use iced_wgpu::core::{
    Clipboard, Color, Event, Font, Layout, Length, Pixels, Point, Rectangle, Shell, Size,
    Transformation, Widget, alignment, keyboard, layout, mouse,
    renderer::{self, Renderer as _},
    text::{self, Paragraph as _, Renderer as _, Span},
    widget::{Tree, tree},
    window,
};
use std::{ops::Range, sync::Arc, time::Instant};
mod flow;
mod paint;

type Paragraph = <Renderer as text::Renderer>::Paragraph;

#[derive(Clone, Copy)]
pub(super) struct Move {
    pub from: Id,
    pub swipe: bool,
    pub forward: bool,
}
#[derive(Clone, Copy, Debug)]
struct Pose {
    dx: f32,
    scale: f32,
    alpha: f32,
}
impl Pose {
    const REST: Self = Self {
        dx: 0.,
        scale: 1.,
        alpha: 1.,
    };
}
impl Move {
    fn duration(self) -> f32 {
        if self.swipe { 0.30 } else { 0.35 }
    }
    fn poses(self, progress: f32) -> (Pose, Pose) {
        let p = progress.clamp(0., 1.);
        let sign = if self.forward { 1. } else { -1. };
        if self.swipe {
            let rest = (1. - p).powi(3);
            let t = 1. - rest;
            (
                Pose {
                    dx: -sign * 0.72 * t,
                    scale: 1. - 0.02 * t,
                    alpha: rest,
                },
                Pose {
                    dx: sign * 0.72 * rest,
                    scale: 1. - 0.02 * rest,
                    alpha: t,
                },
            )
        } else {
            let rest = if p < 1. { 2f32.powf(-10. * p) } else { 0. };
            let t = 1. - rest;
            let (near, far) = if self.forward { (1., -0.5) } else { (-0.5, 1.) };
            (
                Pose {
                    dx: 0.,
                    scale: 1. + near * t,
                    alpha: rest,
                },
                Pose {
                    dx: 0.,
                    scale: 1. + far * rest,
                    alpha: t,
                },
            )
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LayoutMode {
    #[default]
    Reply,
    Report,
}
impl LayoutMode {
    fn line_height(self) -> f32 {
        match self {
            Self::Reply => 1.5, // H's Troika message layer
            Self::Report => 1.42,
        }
    }

    fn alignment(self) -> text::Alignment {
        match self {
            Self::Reply => text::Alignment::Center,
            Self::Report => text::Alignment::Left,
        }
    }
}

#[derive(PartialEq, Eq)]
struct Content<'a> {
    mode: LayoutMode,
    call: Id,
    reply: Id,
    answer: &'a Arc<str>,
    hits: &'a [Range<usize>],
}

struct Deck<'a> {
    page: Content<'a>,
    ink: Option<&'a Palette>,
    reduced: bool,
    movement: Option<Move>,
    thumb_visible: bool,
    alternatives: bool,
    page_keys: bool,
}

impl Scratch {
    pub(super) fn report_page(&self) -> Element<'_, Input, Theme, Renderer> {
        if self.active.preview.is_empty() {
            return super::text("Preview sends nothing. It uses the current prompt draft, the applied model and saved conversation variables.").size(16).height(Fill).into();
        }
        Element::new(Deck {
            page: Content {
                mode: LayoutMode::Report,
                call: self.active.call,
                reply: 0,
                answer: &self.active.preview,
                hits: &[],
            },
            ink: None,
            reduced: self.reduced,
            movement: None,
            thumb_visible: true,
            alternatives: false,
            page_keys: true,
        })
    }

    pub(super) fn style_sample(&self) -> Element<'_, Input, Theme, Renderer> {
        static SAMPLE: std::sync::LazyLock<Arc<str>> =
            std::sync::LazyLock::new(|| "Aa Bb Cc Dd Ee".into());
        Element::new(Deck {
            page: Content {
                mode: LayoutMode::Reply,
                call: self.active.call,
                reply: 0,
                answer: &SAMPLE,
                hits: &[],
            },
            ink: Some(&self.style),
            reduced: true,
            movement: None,
            thumb_visible: false,
            alternatives: false,
            page_keys: false,
        })
    }

    pub(super) fn settled_page(&self, reply: Id) -> Element<'_, Input, Theme, Renderer> {
        let card = &self.active.card;
        Element::new(Deck {
            page: Content {
                mode: LayoutMode::Reply,
                call: self.active.call,
                reply,
                answer: self.projection(),
                hits: if self.active.hit == Some(reply) {
                    &card.hits
                } else {
                    &[]
                },
            },
            ink: Some(&self.style),
            reduced: self.reduced,
            movement: card.movement,
            thumb_visible: self.cursor_visible(),
            alternatives: !self.editing() && card.alternatives.len() > 1 && !self.running(),
            page_keys: !self.editing()
                && !self.chrome.composing
                && !self.chrome.search
                && !self.quick.open
                && (!self.chrome.focus_composer || self.active.composer.content.is_empty()),
        })
    }
}

struct Line {
    glyphs: Paragraph,
    hits: Vec<Rectangle>,
    top: f32,
    first_row: f32,
    color: Color,
    tint: paint::Tint,
}
impl Line {
    fn new(
        content: &str,
        width: f32,
        size: f32,
        first_row: f32,
        color: Color,
        hits: &[Range<usize>],
        mode: LayoutMode,
    ) -> Self {
        let base = text::Text {
            content,
            bounds: Size::new(width, f32::INFINITY),
            size: Pixels(size),
            line_height: text::LineHeight::Relative(mode.line_height()),
            font: match mode {
                LayoutMode::Reply => h_stage::reply_font(),
                LayoutMode::Report => super::look::FONT,
            },
            align_x: mode.alignment(),
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::WordOrGlyph,
        };
        if hits.is_empty() {
            return Self {
                tint: Default::default(),
                glyphs: Paragraph::with_text(base),
                hits: vec![],
                top: 0.,
                first_row,
                color,
            };
        }
        let mut spans: Vec<Span<'_, (), Font>> = vec![];
        let mut marked = vec![];
        let mut start = 0;
        for range in hits {
            let (Some(before), Some(word)) =
                (content.get(start..range.start), content.get(range.clone()))
            else {
                continue;
            };
            if !before.is_empty() {
                spans.push(Span::new(before));
            }
            marked.push(spans.len());
            spans.push(Span::new(word));
            start = range.end;
        }
        if start < content.len() {
            spans.push(Span::new(&content[start..]));
        }
        let glyphs = Paragraph::with_spans(base.with_content(spans.as_slice()));
        let hits = marked
            .into_iter()
            .flat_map(|i| glyphs.span_bounds(i))
            .collect();
        Self {
            tint: Default::default(),
            glyphs,
            hits,
            top: 0.,
            first_row,
            color,
        }
    }
}

struct Page {
    mode: LayoutMode,
    call: Id,
    reply: Id,
    answer: Arc<str>,
    hits: Vec<Range<usize>>,
    body: flow::Flow,
    bounds: Size,
    height: f32,
    y: f32,
}
impl Page {
    fn new(copy: &Content<'_>, size: Size) -> Self {
        let mut p = Self {
            mode: copy.mode,
            call: copy.call,
            reply: copy.reply,
            answer: copy.answer.to_owned(),
            hits: copy.hits.to_owned(),
            body: Default::default(),
            bounds: size,
            height: 0.,
            y: 0.,
        };
        p.reshape(size, true);
        p
    }
    fn content(&self) -> Content<'_> {
        Content {
            mode: self.mode,
            call: self.call,
            reply: self.reply,
            answer: &self.answer,
            hits: &self.hits,
        }
    }
    fn max(&self) -> f32 {
        (self.height - self.bounds.height).max(0.)
    }
    fn reshape(&mut self, size: Size, find: bool) {
        let ratio = if self.max() > 0. {
            self.y / self.max()
        } else {
            0.
        };
        self.bounds = size;
        let width = match self.mode {
            LayoutMode::Reply => (size.width - 36.).clamp(1., 980.),
            LayoutMode::Report => (size.width - 22.).max(1.),
        };
        self.body.reset(&self.answer, width, 5., 5., self.mode);
        self.height = self.body.height().max(0.);
        self.scroll(ratio * self.max(), find);
    }
    fn scroll(&mut self, y: f32, find: bool) {
        self.y = self
            .body
            .reveal(&self.answer, &self.hits, self.bounds, y, find);
        self.height = self.body.height().max(0.);
    }
    fn bar(&self, bounds: Rectangle) -> Rectangle {
        let h = (bounds.height * bounds.height / self.height.max(1.))
            .max(14.)
            .min(bounds.height);
        let y = bounds.y + (bounds.height - h) * (self.y / self.max().max(f32::EPSILON));
        Rectangle::new(
            Point::new(bounds.x + bounds.width - 6., y),
            Size::new(3., h),
        )
    }
    fn drag_thumb(&mut self, bounds: Rectangle, position: f32, offset: f32) {
        let delta = (bounds.height - self.bar(bounds).height).max(1.);
        self.scroll(
            ((position - bounds.y - offset) / delta).clamp(0., 1.) * self.max(),
            false,
        );
    }
    fn draw(&self, renderer: &mut Renderer, bounds: Rectangle, pose: Pose, ink: Option<&Palette>) {
        if pose.alpha <= 0.0 {
            return;
        }
        let center = bounds.center();
        let transform = Transformation::translate(center.x + pose.dx * bounds.width, center.y)
            * Transformation::scale(pose.scale)
            * Transformation::translate(-center.x, -center.y);
        let top = bounds.y - self.y
            + match self.mode {
                LayoutMode::Reply => (bounds.height - self.height).max(0.) / 2.,
                LayoutMode::Report => 0.,
            };
        let clip = bounds * transform.inverse();
        renderer.with_transformation(transform, |r| {
            for line in self.body.lines() {
                let x = match self.mode {
                    LayoutMode::Reply => center.x - line.glyphs.min_width() / 2.,
                    LayoutMode::Report => bounds.x + 4.,
                };
                let origin = Point::new(x, top + line.top);
                if origin.y >= clip.y + clip.height || origin.y + line.glyphs.min_height() <= clip.y
                {
                    continue;
                }
                for area in &line.hits {
                    r.fill_quad(
                        renderer::Quad {
                            bounds: *area + (origin - Point::ORIGIN),
                            ..Default::default()
                        },
                        Color::from_rgba(0.76, 0.56, 0.18, 0.48 * pose.alpha),
                    );
                }
                line.paint(r, ink, origin, clip, pose.alpha);
            }
        });
    }
}

struct Exit {
    page: Page,
    motion: Move,
    start: Option<Instant>,
    progress: f32,
}
#[derive(Default)]
struct State {
    page: Option<Page>,
    outgoing: Option<Exit>,
    drag: Option<(f32, Instant)>,
    swipe_start: Option<Point>,
    thumb: Option<f32>,
    velocity: f32,
    frame: Option<Instant>,
}
impl State {
    fn layout(&mut self, d: &Deck<'_>, size: Size) {
        if d.reduced {
            self.outgoing = None;
            self.velocity = 0.;
        }
        if let Some(p) = &mut self.page
            && p.content() == d.page
        {
            if p.bounds != size {
                p.reshape(size, false);
            }
            return;
        }
        let page = Page::new(&d.page, size);
        let previous = self.page.replace(page);
        let Some(mut old) = previous else { return };
        if old.mode == LayoutMode::Reply
            && d.page.mode == old.mode
            && (old.call, old.reply) == (d.page.call, d.page.reply)
        {
            // A cache or label refresh must not jump to the top. A new
            // search can intentionally move to the first match.
            if old.hits == d.page.hits {
                let page = self.page.as_mut().unwrap();
                page.scroll(old.y, false);
            }
            self.outgoing = None;
            return;
        }
        self.drag = None;
        self.swipe_start = None;
        self.thumb = None;
        self.velocity = 0.;
        self.frame = None;
        self.outgoing = None;
        if !d.reduced
            && old.mode == LayoutMode::Reply
            && d.page.mode == old.mode
            && old.call == d.page.call
            && let Some(motion) = d.movement.filter(|m| m.from == old.reply)
        {
            if old.bounds != size {
                old.reshape(size, false);
            }
            self.outgoing = Some(Exit {
                page: old,
                motion,
                start: None,
                progress: 0.,
            });
        }
    }
    fn tick(&mut self, now: Instant) -> bool {
        if let Some(exit) = &mut self.outgoing {
            exit.progress = now
                .saturating_duration_since(*exit.start.get_or_insert(now))
                .as_secs_f32()
                / exit.motion.duration();
            if exit.progress >= 1. {
                self.outgoing = None;
            }
        }
        let mut inertia = self.drag.is_none() && self.velocity.abs() > 8.;
        if inertia
            && let Some(p) = &mut self.page
            && let Some(last) = self.frame
        {
            let dt = now.saturating_duration_since(last).as_secs_f32().min(0.05);
            let retained = (-6.5 * dt).exp();
            p.scroll(p.y + self.velocity * (1. - retained) / 6.5, false);
            self.velocity *= retained;
            if p.y <= 0. || p.y >= p.max() {
                inertia = false;
                self.velocity = 0.;
            }
        }
        self.frame = inertia.then_some(now);
        inertia || self.outgoing.is_some()
    }
}

impl Widget<Input, Theme, Renderer> for Deck<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }
    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let size = limits.resolve(Fill, Fill, Size::ZERO);
        tree.state.downcast_mut::<State>().layout(self, size);
        layout::Node::new(size)
    }
    fn draw(
        &self,
        tree: &Tree,
        r: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let Some(page) = state.page.as_ref() else {
            return;
        };
        r.with_layer(clip, |r| {
            if let Some(exit) = &state.outgoing {
                let (outgoing, incoming) = exit.motion.poses(exit.progress);
                exit.page.draw(r, bounds, outgoing, self.ink);
                page.draw(r, bounds, incoming, self.ink);
            } else {
                page.draw(r, bounds, Pose::REST, self.ink);
            }
            if self.thumb_visible && page.max() > 0. {
                let bar = page.bar(bounds);
                r.fill_quad(
                    renderer::Quad {
                        bounds: bar,
                        ..Default::default()
                    },
                    Color::from_rgba(0.8, 0.93, 0.98, 0.38),
                );
            }
        });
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
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            if state.tick(*now) {
                shell.request_redraw();
            }
            return;
        }
        let Some(page) = &mut state.page else { return };
        let limit = page.max();
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modifiers,
                ..
            }) if self.page_keys && modifiers.is_empty() => {
                use keyboard::key::Named;
                let delta = (bounds.height - 38.).max(1.);
                let y = match key {
                    Named::PageUp => page.y - delta,
                    Named::PageDown => page.y + delta,
                    Named::Home if page.mode == LayoutMode::Report => 0.,
                    Named::End if page.mode == LayoutMode::Report => limit,
                    _ => return,
                };
                state.velocity = 0.;
                page.scroll(y, false);
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(bounds) => {
                let dy = match delta {
                    mouse::ScrollDelta::Lines { x, y } | mouse::ScrollDelta::Pixels { x, y }
                        if self.page.mode == LayoutMode::Reply && x.abs() > y.abs() =>
                    {
                        return;
                    }
                    mouse::ScrollDelta::Lines { y, .. } => -44. * y,
                    mouse::ScrollDelta::Pixels { y, .. } => -*y,
                };
                state.velocity = 0.;
                let next = (page.y + dy).clamp(0., limit);
                if next == page.y {
                    return;
                } // At the edge, pass the notch to pair navigation.
                page.scroll(next, false);
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if limit > 0. || self.alternatives =>
            {
                let Some(p) = cursor.position_over(bounds) else {
                    return;
                };
                let bar = page.bar(bounds);
                if limit > 0. && p.x >= bar.x - 9. {
                    let offset = if (bar.y..=bar.y + bar.height).contains(&p.y) {
                        p.y - bar.y
                    } else {
                        bar.height / 2.
                    };
                    page.drag_thumb(bounds, p.y, offset);
                    state.thumb = Some(offset);
                } else {
                    state.swipe_start = self.alternatives.then_some(p);
                    state.drag = Some((p.y, Instant::now()));
                }
                state.velocity = 0.;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.thumb.is_some() => {
                page.drag_thumb(bounds, position.y, state.thumb.unwrap());
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) if state.drag.is_some() => {
                let now = Instant::now();
                let (prev, last) = state.drag.replace((position.y, now)).unwrap();
                // Horizontal drags change alternatives only on release.
                // Once a long reply is scrolling, lock to the vertical axis.
                if let Some(start) = state.swipe_start {
                    let delta = *position - start;
                    if delta.y.abs() < 8. || delta.x.abs() > delta.y.abs() * 1.35 {
                        return;
                    }
                    state.swipe_start = None;
                }
                let dy = prev - position.y;
                page.scroll(page.y + dy, false);
                if !self.reduced {
                    let dt = now.saturating_duration_since(last).as_secs_f32().max(0.004);
                    state.velocity = (0.35 * state.velocity + 0.65 * dy / dt).clamp(-2500., 2500.);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.drag.is_some() || state.thumb.is_some() =>
            {
                state.thumb = None;
                if let Some(start) = state.swipe_start.take()
                    && self.alternatives
                    && let Some(point) = cursor.position()
                {
                    let delta = point - start;
                    if delta.x.abs() > 58. && delta.x.abs() > delta.y.abs() * 1.35 {
                        shell.publish(Input::Swipe(if delta.x < 0. { 1 } else { -1 }));
                    }
                }
                if let Some((_, last)) = state.drag.take()
                    && last.elapsed().as_millis() > 100
                {
                    state.velocity = 0.;
                }
                state.frame = Some(Instant::now());
            }
            Event::Window(window::Event::Unfocused) | Event::Mouse(mouse::Event::CursorLeft) => {
                state.drag = None;
                state.swipe_start = None;
                state.thumb = None;
                state.velocity = 0.;
                return;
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
        let state = tree.state.downcast_ref::<State>();
        if state.drag.is_some() || state.thumb.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds())
            && state.page.as_ref().is_some_and(|p| p.max() > 0.)
        {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_keep_dynapuff_when_highlighted_and_reports_keep_the_ui_face() {
        let line = |mode, hits: &[Range<usize>]| {
            Line::new("Stay here…", 480., 26., 0., Color::WHITE, hits, mode)
        };
        let plain = line(LayoutMode::Reply, &[]);
        let hit = 5..9;
        let marked = line(LayoutMode::Reply, std::slice::from_ref(&hit));
        let report = line(LayoutMode::Report, &[]);
        assert_eq!(report.glyphs.font(), super::super::look::FONT);
        assert_eq!(marked.hits.len(), 1);
        assert_eq!(plain.glyphs.min_bounds(), marked.glyphs.min_bounds());
        let mut system = iced_wgpu::graphics::text::font_system().write().unwrap();
        let db = system.raw().db();
        for reply in [plain, marked] {
            assert_eq!(reply.glyphs.min_height(), 39.);
            let run = reply.glyphs.buffer().layout_runs().next().unwrap();
            assert!(!run.glyphs.is_empty());
            for glyph in run.glyphs {
                let face = db.face(glyph.font_id).unwrap();
                assert_eq!(face.post_script_name, "DynaPuff-Regular");
                assert_ne!(glyph.glyph_id, 0);
            }
        }
    }

    #[test]
    fn long_history_reports_scroll_to_the_final_line_and_reset_on_change() {
        let bounds = Rectangle::new(Point::new(46., 86.), Size::new(840., 450.));
        let size = bounds.size();
        let content: Arc<str> = format!(
            "{}Final line",
            format!("{}\n", "x".repeat(4095)).repeat(300)
        )
        .into();
        let mut d = Deck {
            page: Content {
                mode: LayoutMode::Report,
                call: 2,
                reply: 0,
                answer: &content,
                hits: &[],
            },
            ink: None,
            reduced: true,
            movement: None,
            thumb_visible: true,
            alternatives: false,
            page_keys: true,
        };
        let mut state = State::default();
        state.layout(&d, size);
        let page = state.page.as_mut().unwrap();
        assert!(page.max() > 10000.);
        let bottom = bounds.y + size.height;
        for y in [bounds.y + 124., bottom, bounds.y, bottom] {
            page.drag_thumb(bounds, y, 4.);
            assert!(page.body.lines().count() <= 4);
            if y == bottom {
                assert!((page.y - page.max()).abs() < 1.);
                let last = page.body.lines().last().unwrap();
                assert!((last.top + last.glyphs.min_height() - page.y - size.height).abs() < 12.);
            } else if y == bounds.y {
                assert_eq!(page.y, 0.);
            }
        }
        let next: Arc<str> = "New report ".repeat(1400).into();
        d.page.answer = &next;
        state.layout(&d, size);
        assert_eq!(state.page.as_ref().unwrap().y, 0.);
        assert!(state.outgoing.is_none());
    }
}
