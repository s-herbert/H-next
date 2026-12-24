//! The custom Iced integration owns IME dispatch, including the temporary
//! preedit. Never copy uncommitted text to the draft or announce secure text.
use super::*;
use iced_wgpu::core::{
    Point, Rectangle, Renderer as _, Text, alignment,
    input_method::{InputMethod, Purpose},
    text::{self, Paragraph, Renderer as _},
};

#[derive(Default)]
pub(super) struct Ime {
    method: Option<InputMethod>,
    area: Option<(Rectangle, Purpose)>,
    pub composing: bool,
    // Iced queues a weak paragraph until presentation.
    line: Option<<Renderer as text::Renderer>::Paragraph>,
}

impl Ime {
    pub fn update(&mut self, next: InputMethod) {
        self.composing =
            matches!(&next,InputMethod::Enabled{preedit:Some(p),..} if !p.content.is_empty());
        self.method = Some(next);
    }
    pub fn sync(&mut self, window: &Window, scale: f32) {
        let next = match &self.method {
            Some(InputMethod::Enabled {
                cursor, purpose, ..
            }) => Some((
                Rectangle {
                    x: cursor.x * scale,
                    y: cursor.y * scale,
                    width: cursor.width * scale,
                    height: cursor.height * scale,
                },
                *purpose,
            )),
            _ => None,
        };
        if self.area == next {
            return;
        }
        if self.area.is_some() != next.is_some() {
            window.set_ime_allowed(next.is_some())
        }
        if let Some((r, purpose)) = next {
            window.set_ime_purpose(conversion::ime_purpose(purpose));
            window.set_ime_cursor_area(
                iced_winit::winit::dpi::PhysicalPosition::new(r.x, r.y),
                iced_winit::winit::dpi::PhysicalSize::new(r.width, r.height),
            );
        }
        self.area = next;
    }
    pub fn draw(&mut self, renderer: &mut Renderer, view: Size) {
        self.line = None;
        let Some(InputMethod::Enabled {
            cursor,
            purpose: Purpose::Normal | Purpose::Terminal,
            preedit: Some(p),
        }) = &self.method
        else {
            return;
        };
        if p.content.is_empty() {
            return;
        }
        let mut spans: Vec<text::Span<'_, ()>> = vec![text::Span::new(p.content.as_str())];
        if let Some(s) = &p.selection
            && let Some(mark) = p.content.get(s.clone())
        {
            spans = vec![
                text::Span::new(&p.content[..s.start]),
                text::Span::new(if mark.is_empty() { "│" } else { mark })
                    .color(Color::from_rgb(0.55, 0.94, 0.92)),
                text::Span::new(&p.content[s.end..]),
            ];
        }
        let line = <Renderer as text::Renderer>::Paragraph::with_spans(Text {
            content: &spans,
            bounds: Size::new(view.width.max(1.), view.height.max(1.)),
            size: p.text_size.unwrap_or(Pixels(16.)),
            font: renderer.default_font(),
            line_height: Default::default(),
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
        });
        let size = line.min_bounds();
        let point = Point::new(
            cursor.x.min(view.width - size.width).max(0.),
            (cursor.y - size.height - 3.)
                .min(view.height - size.height)
                .max(0.),
        );
        let bounds = Rectangle::new(point, size);
        renderer.with_layer(bounds, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    ..Default::default()
                },
                BACKGROUND,
            );
            renderer.fill_paragraph(&line, point, Color::WHITE, bounds);
        });
        self.line = Some(line);
    }
}
