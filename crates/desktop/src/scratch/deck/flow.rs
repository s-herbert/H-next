//! Shape the visible part of a long reply. One glyph buffer per entire
//! imported message makes a bounds change scale with *all* of its glyphs.
//! Only the scroll thumb needs a total size, so it can use estimates for
//! unseen blocks. Keep an anchor in the visible text as estimates settle.
use super::{Color, LayoutMode, Line, Range, Size};
use iced_wgpu::core::text::Paragraph as _;
use unicode_segmentation::GraphemeCursor;

const LIMIT: usize = 4096;

fn split_at(text: &str) -> usize {
    if text.len() <= LIMIT {
        return text.len();
    }
    let end = text.floor_char_boundary(LIMIT);
    let floor = text.ceil_char_boundary(LIMIT / 2);
    let tail = &text[floor..end];
    if let Some(line) = tail.rfind('\n') {
        return floor + line + 1;
    }
    let mut cut = tail
        .rmatch_indices(char::is_whitespace)
        .next()
        .map_or(end, |(i, space)| floor + i + space.len());
    let mut cursor = GraphemeCursor::new(cut, text.len(), true);
    if !cursor.is_boundary(text, 0).unwrap_or(false) {
        // Avoid cutting even an unspaced word in the middle of an emoji,
        // except for a single pathological cluster larger than the limit.
        if let Ok(Some(boundary)) = cursor.prev_boundary(text, 0)
            && boundary > 0
        {
            cut = boundary;
        }
    }
    cut
}

struct Block {
    bytes: Range<usize>,
    first_row: f32,
    height: f32,
    line: Option<Line>,
}

struct Body<'a> {
    answer: &'a str,
    hits: &'a [Range<usize>],
    width: f32,
    font: f32,
    mode: LayoutMode,
}

impl Block {
    fn shape(&mut self, body: &Body<'_>) {
        if self.line.is_some() {
            return;
        }
        let mut text = &body.answer[self.bytes.clone()];
        if self.bytes.end < body.answer.len()
            && let Some(s) = text.strip_suffix('\n')
        {
            text = s.strip_suffix('\r').unwrap_or(s);
        }
        let from = self.bytes.start;
        let hits: Vec<_> = body
            .hits
            .iter()
            .filter_map(|hit| {
                let start = from.max(hit.start);
                let end = (from + text.len()).min(hit.end);
                (start < end).then(|| start - from..end - from)
            })
            .collect();
        let line = Line::new(
            text,
            body.width,
            body.font,
            self.first_row,
            Color::from_rgb(0.92, 0.96, 0.98),
            &hits,
            body.mode,
        );
        self.height = line
            .glyphs
            .min_height()
            .max(body.font * body.mode.line_height());
        self.line = Some(line);
    }
}

#[derive(Default)]
pub(super) struct Flow {
    blocks: Vec<Block>,
    kept: Range<usize>,
    width: f32,
    font: f32,
    mode: LayoutMode,
    height: f32,
    top: f32,
    tail: f32,
}

impl Flow {
    pub(super) fn reset(
        &mut self,
        answer: &str,
        width: f32,
        top: f32,
        tail: f32,
        mode: LayoutMode,
    ) {
        self.blocks.clear();
        self.kept = 0..0;
        self.width = width;
        self.mode = mode;
        self.font = match mode {
            LayoutMode::Reply if width < 300. => (width / 14.).clamp(16., 21.),
            LayoutMode::Reply => (width / 33.).clamp(21., 29.),
            LayoutMode::Report => 16.,
        };
        self.top = top;
        self.tail = tail;
        self.height = 0.;
        let mut start = 0;
        while start < answer.len() {
            let end = start + split_at(&answer[start..]);
            let text = &answer[start..end];
            let returns = text.bytes().filter(|&b| b == b'\n').count();
            let wraps = (text.len() as f32 * self.font * 0.5 / width).ceil();
            let height = wraps.max(1. + returns as f32) * self.font * mode.line_height();
            self.blocks.push(Block {
                bytes: start..end,
                // Use a stable origin for ink. Discovering a different
                // height above the scroll anchor must not recolor it.
                first_row: self.height / (self.font * mode.line_height()),
                height,
                line: None,
            });
            self.height += height;
            start = end;
        }
    }
    pub(super) fn bottom(&self) -> f32 {
        self.top + self.height
    }
    pub(super) fn height(&self) -> f32 {
        self.bottom() + self.tail
    }
    pub(super) fn lines(&self) -> impl Iterator<Item = &Line> {
        self.blocks[self.kept.clone()]
            .iter()
            .filter_map(|b| b.line.as_ref())
    }

    pub(super) fn reveal(
        &mut self,
        answer: &str,
        hits: &[Range<usize>],
        bounds: Size,
        y: f32,
        find: bool,
    ) -> f32 {
        let h = bounds.height.max(1.);
        let max = (self.height() - h).max(0.);
        let desired = y.clamp(0., max);
        if self.blocks.is_empty() {
            return desired;
        }
        let end = desired > 0. && desired == max;
        let target = hits.first().filter(|_| find);
        let mut anchor = 0;
        let mut base = self.top;
        while anchor + 1 < self.blocks.len() {
            let block = &self.blocks[anchor];
            // A short last block may fit entirely *below* the estimated
            // top of the final viewport. Anchor End to the real last block.
            if target.map_or(!end && desired < base + block.height, |r| {
                r.start < block.bytes.end
            }) {
                break;
            }
            base += block.height;
            anchor += 1;
        }
        let body = Body {
            answer,
            hits,
            width: self.width,
            font: self.font,
            mode: self.mode,
        };
        let block = &mut self.blocks[anchor];
        let estimated = block.height;
        block.shape(&body);
        let offset = if target.is_some() {
            block
                .line
                .as_ref()
                .and_then(|l| l.hits.first())
                .map_or(0., |hit| hit.y)
                - 0.35 * h
        } else if end {
            block.height + self.tail - h
        } else {
            let prev = desired - base;
            if prev > 0. && estimated != block.height {
                prev * block.height / estimated
            } else {
                prev
            }
        };
        let (mut lo, mut hi) = (anchor, anchor + 1);
        let mut start = 0.;
        let mut finish = block.height;
        while lo > 0 && start > offset - h {
            lo -= 1;
            self.blocks[lo].shape(&body);
            start -= self.blocks[lo].height;
        }
        while hi < self.blocks.len() && finish < offset + 2. * h {
            self.blocks[hi].shape(&body);
            finish += self.blocks[hi].height;
            hi += 1;
        }
        for i in self.kept.clone() {
            if !(lo..hi).contains(&i) {
                self.blocks[i].line = None;
            }
        }
        self.kept = lo..hi;
        base = self.top + self.blocks[..anchor].iter().map(|b| b.height).sum::<f32>();
        let mut top = base + start;
        for b in &mut self.blocks[lo..hi] {
            if let Some(l) = &mut b.line {
                l.top = top;
            }
            top += b.height;
        }
        self.height = top - self.top + self.blocks[hi..].iter().map(|b| b.height).sum::<f32>();
        (base + offset).clamp(0., (self.height() - h).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn hard_wraps_preserve_words_returns_and_glyph_clusters() {
        for text in [
            "日本語🧩⛰️🧑🏾‍🚀".repeat(1400),
            "hello   world abcdefg  ".repeat(780),
            "a\r\n  \r\n\u{2028} 🦋".repeat(1700),
            format!("{}\r\n{}", "t".repeat(LIMIT - 1), "b".repeat(101)),
        ] {
            let mut flow = Flow::default();
            flow.reset(&text, 900., 0., 6., LayoutMode::Reply);
            let mut rest = text.as_str();
            for block in &flow.blocks {
                let s = &text[block.bytes.clone()];
                assert!(!s.is_empty() && s.len() <= LIMIT);
                assert!(rest.starts_with(s));
                assert!(
                    text.grapheme_indices(true)
                        .any(|(i, _)| i == block.bytes.start)
                );
                rest = &rest[s.len()..];
            }
            assert!(rest.is_empty());
        }
    }

    #[test]
    fn huge_replies_bound_shaped_text_and_reveal_a_split_match() {
        let mut flow = Flow::default();
        let mut text = "Follow the wind as it passes through the leaves. ".repeat(24000);
        text.push_str("\n\nAnd now open your eyes.");
        let bounds = Size::new(720., 500.);
        flow.reset(&text, bounds.width, 68., 38., LayoutMode::Reply);
        assert!(flow.blocks.len() > 256);
        let middle = flow.blocks[129].bytes.end;
        let hits = [middle - 7..middle + 5, text.len() - 5..text.len() - 1];
        let prepared = |flow: &Flow| {
            let bytes = flow
                .blocks
                .iter()
                .filter(|b| b.line.is_some())
                .map(|b| b.bytes.len())
                .sum::<usize>();
            assert!(bytes > 0 && bytes <= 3 * LIMIT, "{bytes} bytes kept");
            assert_eq!(flow.lines().count(), flow.kept.len());
        };
        let mut y = flow.reveal(&text, &hits, bounds, 0., true);
        prepared(&flow);
        let mut marks = flow
            .lines()
            .flat_map(|l| l.hits.iter().map(move |r| l.top + r.y));
        assert!((marks.next().unwrap() - y - 175.).abs() < 2.);
        assert!(marks.next().unwrap() - y < 300.);
        drop(marks);
        // Smooth movement in both directions must survive shaping an
        // initially estimated block above or below the visible one.
        for direction in [1., -1.] {
            for _ in 0..80 {
                let anchor = flow.kept.start
                    + flow
                        .lines()
                        .position(|l| l.top + l.glyphs.min_height() > y + bounds.height * 0.5)
                        .unwrap();
                let relative = flow.blocks[anchor].line.as_ref().unwrap().top - y;
                y = flow.reveal(&text, &hits, bounds, y + direction * 150., false);
                prepared(&flow);
                let moved = flow.blocks[anchor].line.as_ref().unwrap().top - y;
                assert!((relative - moved - direction * 150.).abs() < 1.);
            }
        }
        let bottom = flow.reveal(&text, &hits, bounds, f32::MAX, false);
        assert!((bottom + bounds.height - flow.height()).abs() < 1.);
        assert_eq!(flow.kept.end, flow.blocks.len());
        assert!(flow.lines().any(|l| !l.hits.is_empty()));
        prepared(&flow);
        assert_eq!(flow.reveal(&text, &hits, bounds, 0., false), 0.);
        assert_eq!(flow.kept.start, 0);
        prepared(&flow);
    }
}
