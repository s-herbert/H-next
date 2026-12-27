//! Shared by the reply deck and the live caption rasterizer. Register the
//! bundled faces once, before taking the font system lock for layout.
use iced_graphics::text::{cosmic_text as cosmic, font_system};
use iced_wgpu::core::Font;
use std::sync::{Arc, LazyLock};
use unicode_segmentation::UnicodeSegmentation;

const REGULAR: &[u8] = include_bytes!("../fonts/DynaPuff-Regular.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../fonts/DynaPuff-SemiBold.ttf");
const BUBBLE: &[u8] = include_bytes!("../fonts/GameBubble.otf");
const REPLY: &str = "H-next DynaPuff";
const CAPTION: &str = "H-next Game Bubble";

pub(crate) struct Faces {
    bubble: Arc<cosmic::Font>,
    semibold: Arc<cosmic::Font>,
}

static FACES: LazyLock<Faces> = LazyLock::new(|| {
    let mut system = font_system().write().unwrap_or_else(|e| e.into_inner());
    let fonts = system.raw();
    // Scope the names to this stage so that an installed copy (which may
    // have different coverage or metrics) cannot win the family lookup.
    // Only the in-memory selector changes. The font bytes are untouched.
    let mut register = |name: &str, bytes: &'static [u8]| {
        use cosmic::fontdb::{Database, Source};
        let mut source = Database::new();
        source.load_font_source(Source::Binary(Arc::new(bytes)));
        let mut face = source.faces().next().expect("bundled stage font").clone();
        face.families[0].0 = name.to_owned();
        let weight = face.weight;
        let id = fonts.db_mut().push_face_info(face);
        fonts.get_font(id, weight).expect("readable stage font")
    };
    register(REPLY, REGULAR);
    Faces {
        bubble: register(CAPTION, BUBBLE),
        semibold: register(REPLY, SEMIBOLD),
    }
});

pub(crate) fn faces() -> &'static Faces {
    LazyLock::force(&FACES)
}

pub fn reply_font() -> Font {
    faces();
    Font::with_name(REPLY)
}

impl Faces {
    pub(crate) fn set_caption(
        &self,
        line: &mut cosmic::Buffer,
        fonts: &mut cosmic::FontSystem,
        text: &str,
    ) {
        use cosmic::{Attrs, Family, Shaping, Weight};
        let primary = Attrs::new().family(Family::Name(CAPTION));
        let secondary = Attrs::new()
            .family(Family::Name(REPLY))
            .weight(Weight::SEMIBOLD);

        // Prefer H's second face for e.g. an em dash or ellipsis. Keep each
        // grapheme whole and the source byte offsets intact for word timing.
        // Other scripts and joined emoji still get the platform fallback.
        let mut spans = Vec::new();
        let mut start = 0;
        if !text.is_ascii() {
            let bubble = self.bubble.as_swash().charmap();
            let puff = self.semibold.as_swash().charmap();
            for (offset, cluster) in text.grapheme_indices(true) {
                if cluster.chars().all(|c| bubble.map(c) != 0)
                    || !cluster.chars().all(|c| puff.map(c) != 0)
                {
                    continue;
                }
                if start < offset {
                    spans.push((&text[start..offset], primary.clone()));
                }
                spans.push((cluster, secondary.clone()));
                start = offset + cluster.len();
            }
        }
        if spans.is_empty() {
            line.set_text(fonts, text, &primary, Shaping::Advanced, None);
        } else {
            if start < text.len() {
                spans.push((&text[start..], primary.clone()));
            }
            line.set_rich_text(fonts, spans, &primary, Shaping::Advanced, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::{Buffer, Metrics, Weight};

    #[test]
    fn caption_faces_match_h_and_preserve_original_byte_ranges() {
        let faces = faces();
        let mut system = font_system().write().unwrap();
        let fonts = system.raw();
        let mut line = Buffer::new(fonts, Metrics::new(80., 120.));
        let text = "A…e\u{301}—z";
        faces.set_caption(&mut line, fonts, text);
        let run = line.layout_runs().next().unwrap();
        assert!(faces.bubble.data() == BUBBLE);
        assert!(faces.semibold.data() == SEMIBOLD);
        let bubble = (faces.bubble.id(), Weight::NORMAL);
        let puff = (faces.semibold.id(), Weight::SEMIBOLD);
        let actual: Vec<_> = run
            .glyphs
            .iter()
            .map(|glyph| {
                assert_ne!(glyph.glyph_id, 0);
                (
                    &text[glyph.start..glyph.end],
                    (glyph.font_id, glyph.font_weight),
                )
            })
            .collect();
        assert_eq!(
            actual,
            [
                ("A", bubble),
                ("…", puff),
                ("e\u{301}", puff),
                ("—", puff),
                ("z", bubble)
            ]
        );
    }
}
