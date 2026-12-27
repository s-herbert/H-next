//! A settled page repaints frequently over video and while scrolling.
//! Cache the tinted text with just the shaped blocks kept by Flow.
use super::*;
use crate::scratch::style::{Colors, Ink};
use iced_wgpu::graphics::text::{self as graphics, Renderer as _, cosmic_text as cosmic};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Tint(RefCell<Option<Cached>>);

struct Cached {
    colors: Colors,
    buffer: Arc<cosmic::Buffer>,
}

impl Line {
    fn sample<'a>(
        &self,
        ink: &'a Ink,
        run: &cosmic::LayoutRun<'_>,
    ) -> impl Fn(&cosmic::LayoutGlyph) -> Color + 'a {
        // A short line borrows some of its neighbors' width so a wrapped
        // word doesn't repeat the entire blend or lose its accent.
        let width = self.glyphs.min_width();
        let half = (0.68 * run.line_w + 0.32 * width).max(1.) / 2.;
        let sample = ink.row(self.first_row + run.line_top / run.line_height);
        move |glyph| sample((glyph.x + (glyph.w - width) / 2.) / half)
    }

    fn tinted(&self, ink: &Ink) -> cosmic::Buffer {
        let original = self.glyphs.buffer();
        let mut buffer = original.clone();
        let mut attrs: Vec<_> = original
            .lines
            .iter()
            .map(|l| l.attrs_list().clone())
            .collect();
        for run in original.layout_runs() {
            let source = original.lines[run.line_i].attrs_list();
            let sample = self.sample(ink, &run);
            for glyph in run.glyphs {
                if glyph.w > 0. {
                    let attr = source
                        .get_span(glyph.start)
                        .color(graphics::to_color(sample(glyph)));
                    attrs[run.line_i].add_span(glyph.start..glyph.end, &attr);
                }
            }
        }
        for (line, list) in buffer.lines.iter_mut().zip(attrs) {
            line.set_attrs_list(list);
        }
        buffer.shape_until_scroll(graphics::font_system().write().unwrap().raw(), false);
        buffer
    }

    pub(super) fn paint(
        &self,
        r: &mut Renderer,
        palette: Option<&Palette>,
        origin: Point,
        clip: Rectangle,
        alpha: f32,
    ) {
        let mut fill = |color: Color, region| {
            r.fill_paragraph(&self.glyphs, origin, color.scale_alpha(alpha), region);
        };
        let Some(panel) = palette else {
            return fill(self.color, clip);
        };
        let ink = &panel.ink;
        if let Some(color) = ink.solid() {
            return fill(color, clip);
        }
        if alpha < 1. || panel.save.is_some() {
            return self.transient(ink, origin, clip, fill);
        }
        let mut cached = self.tint.0.borrow_mut();
        if cached
            .as_ref()
            .is_some_and(|prev| prev.colors != ink.colors)
        {
            *cached = None;
        }
        let ready = cached.get_or_insert_with(|| Cached {
            colors: ink.colors,
            buffer: Arc::new(self.tinted(ink)),
        });
        r.fill_raw(graphics::Raw {
            buffer: Arc::downgrade(&ready.buffer),
            position: origin,
            color: self.color,
            clip_bounds: clip,
        });
    }

    // During a drag, repaint just the visible runs instead of rebuilding
    // a whole block on every pointer move. The same clips let us fade text
    // during page transitions (span colors override the renderer's alpha).
    fn transient(
        &self,
        ink: &Ink,
        origin: Point,
        clip: Rectangle,
        mut fill: impl FnMut(Color, Rectangle),
    ) {
        for run in self.glyphs.buffer().layout_runs() {
            let y = origin.y + run.line_top;
            if y >= clip.y + clip.height {
                break;
            }
            if y + run.line_height <= clip.y || run.glyphs.is_empty() {
                continue;
            }
            // Cryoglyph includes both rows that touch a clip edge. Stay
            // inside the extra leading so adjacent rows aren't resubmitted
            // for every color change along this one.
            let inset = 1.25;
            let Some(row) = clip.intersection(&Rectangle {
                y: y + inset,
                height: run.line_height - 2. * inset,
                ..clip
            }) else {
                continue;
            };
            let sample = self.sample(ink, &run);
            let mut left = row.x;
            let right = left + row.width;
            let mut previous = None;
            let mut segment = |x: f32, color: Color| {
                let edge = (origin.x + x).clamp(left, right);
                if let Some(prior) = previous
                    && prior != color
                {
                    if edge > left {
                        fill(
                            prior,
                            Rectangle {
                                x: left,
                                width: edge - left,
                                ..row
                            },
                        );
                    }
                    left = edge;
                }
                previous = Some(color);
            };
            let mut glyphs = run.glyphs.iter();
            while let Some(glyph) = if run.rtl {
                glyphs.next_back()
            } else {
                glyphs.next()
            } {
                if glyph.w > 0. {
                    segment(glyph.x, sample(glyph));
                }
            }
            if let Some(color) = previous
                && right > left
            {
                fill(
                    color,
                    Rectangle {
                        x: left,
                        width: right - left,
                        ..row
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_preserves_wrapped_clusters_bidi_and_search_bounds() {
        let ink = Palette::new(Default::default()).ink;
        let needle = 0..7;
        let line = Line::new(
            "Breathe… こんにちは.\r\nمرحبا café e\u{301}lan 🫧\nTake a long, slow breath.",
            200.,
            24.,
            0.,
            Color::WHITE,
            std::slice::from_ref(&needle),
            LayoutMode::Reply,
        );
        let tint = line.tinted(&ink);
        let shape = |buffer: &cosmic::Buffer| {
            buffer
                .layout_runs()
                .flat_map(|r| {
                    r.glyphs
                        .iter()
                        .map(move |g| (r.line_top, g.x, g.w, g.start, g.end, g.glyph_id, g.font_id))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(line.glyphs.buffer()), shape(&tint));
        assert_eq!(line.hits.len(), 1);
        assert!(tint.layout_runs().all(|run| {
            run.glyphs
                .iter()
                .all(|g| g.w == 0. || g.color_opt.is_some())
        }));
    }
}
