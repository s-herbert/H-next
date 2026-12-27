//! A single native stage on the same surface as the Iced controls. Cache
//! glyph coverage and cluster positions once per entered unit. The shader
//! animates that mask from source progress, never a second audio clock.
use iced_graphics::text::{cosmic_text as cosmic, font_system};
use iced_wgpu::{
    Renderer,
    core::{
        Element, Layout, Length, Rectangle, Size, Theme, Widget, layout, mouse, renderer,
        widget::Tree,
    },
    graphics::Viewport,
    primitive::{self, Renderer as _},
    wgpu::*,
};
use std::sync::Arc;

/// Orthogonal transforms, applied in display space after axis exchange.
/// Texture memory stays in source order for both GPU and CPU consumers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Orientation {
    pub transpose: bool,
    pub flipped: [bool; 2],
}

#[derive(Clone)]
pub struct Frame {
    pub orientation: Orientation,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub pts_us: i64,
}
impl Frame {
    pub fn display_size(&self) -> (u32, u32) {
        if self.orientation.transpose {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
    #[cfg(feature = "media")]
    pub(crate) fn source_pixel(&self, mut x: usize, mut y: usize) -> usize {
        let (width, height) = self.display_size();
        if self.orientation.flipped[0] {
            x = width as usize - 1 - x;
        }
        if self.orientation.flipped[1] {
            y = height as usize - 1 - y;
        }
        if self.orientation.transpose {
            std::mem::swap(&mut x, &mut y);
        }
        y * self.width as usize + x
    }
}
impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Frame")
            .field(&self.width)
            .field(&self.height)
            .field(&self.pts_us)
            .finish()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub offset: [f32; 2],
    pub tilt: [f32; 2],
}
#[derive(Clone, Debug)]
pub struct Scene {
    /// Opaque stage behind replies and captions. Video keeps black bars.
    pub background: iced_wgpu::core::Color,
    pub pose: Pose,
    pub text: String,
    pub ahead: Option<Ahead>,
    pub accent_from: usize,
    pub onsets: Option<Arc<[u16]>>,
    pub word: u64,
    pub generation: u64,
    pub progress: f32,
    pub duration: f32,
    pub elapsed: f32,
    pub past_end: f32,
    pub seconds: f32,
    pub reduced: bool,
    pub size: f32,
    pub video: Option<Frame>,
    pub zoom: f32,
    pub offset: [f32; 2],
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            background: iced_wgpu::core::Color::BLACK,
            pose: Pose::default(),
            text: String::new(),
            ahead: None,
            accent_from: 0,
            onsets: None,
            word: 0,
            generation: 0,
            progress: 1.,
            duration: 0.25,
            elapsed: 1.,
            past_end: 0.,
            seconds: 0.,
            reduced: false,
            size: 80.,
            video: None,
            zoom: 1.,
            offset: [0.; 2],
        }
    }
}
/// A CPU raster hint only. It never becomes a draw command and carries no
/// authorization to make a cue visible, even if the original step stops.
#[derive(Clone)]
pub struct Ahead {
    word: u64,
    text: String,
    accent: usize,
    onsets: Option<Arc<[u16]>>,
}
impl std::fmt::Debug for Ahead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Upcoming glyphs")
    }
}
impl Scene {
    pub fn prepare_next(
        &mut self,
        word: u64,
        text: &str,
        accent: usize,
        onsets: Option<Arc<[u16]>>,
    ) {
        self.ahead = Some(Ahead {
            word,
            text: text.to_owned(),
            accent,
            onsets,
        })
    }
    pub fn view<'a, Message: 'a>(self) -> Element<'a, Message, Theme, Renderer> {
        // Register and warm the stage fonts on the first view, even when
        // it's empty. The first incoming cue shouldn't pay the setup cost.
        crate::fonts::faces();
        Element::new(self)
    }
}
impl<Message> Widget<Message, Theme, Renderer> for Scene {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }
    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }
    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width >= 1. && bounds.height >= 1. {
            renderer.draw_primitive(bounds, self.clone());
        }
    }
}
#[derive(PartialEq)]
struct Stamp {
    word: u64,
    generation: u64,
    text: String,
    accent: usize,
    onsets: Option<Arc<[u16]>>,
    width: u32,
    font: u32,
}
struct Mask {
    origin: f32,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}
fn clusters(stamp: &Stamp) -> Vec<(usize, u16)> {
    use unicode_segmentation::UnicodeSegmentation;
    let accent = stamp.text.get(stamp.accent..).unwrap_or_default();
    let mut clusters = accent
        .grapheme_indices(true)
        .map(|(i, _)| (stamp.accent + i, 0))
        .collect::<Vec<_>>();
    let count = clusters.len();
    let measured = stamp
        .onsets
        .as_deref()
        .filter(|t| t.len() == count && t.is_sorted());
    for (i, (_, onset)) in clusters.iter_mut().enumerate() {
        *onset = measured.map_or_else(
            || (u64::from(u16::MAX) * i as u64 / count as u64) as u16,
            |t| t[i],
        );
    }
    clusters
}
#[cfg(test)]
thread_local! { static SHAPES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)}; }
fn shape(stamp: &Stamp, cache: &mut cosmic::SwashCache) -> Mask {
    #[cfg(test)]
    SHAPES.with(|calls| calls.set(calls.get() + 1));
    if stamp.text.is_empty() {
        return Mask {
            origin: 0.,
            w: 1,
            h: 1,
            rgba: vec![0; 4],
        };
    }
    use cosmic::{Buffer, Metrics, Wrap};
    let faces = crate::fonts::faces();
    let mut guard = font_system().write().unwrap_or_else(|e| e.into_inner());
    let fonts = guard.raw();
    // Bound the raster size and share the system's fallback fonts.
    if cache.image_cache.len() > 1024 {
        cache.image_cache.clear()
    }
    let mut em = stamp.font as f32;
    let max = stamp.width.clamp(8, 3072) as f32;
    let mut line = Buffer::new(fonts, Metrics::new(em, em * 1.5));
    line.set_wrap(fonts, Wrap::None);
    faces.set_caption(&mut line, fonts, &stamp.text);
    let mut advance = line.layout_runs().map(|x| x.line_w).fold(0., f32::max);
    if advance > max {
        em = (em * max / advance).max(8.);
        line.set_metrics(fonts, Metrics::new(em, em * 1.5));
        advance = line.layout_runs().map(|x| x.line_w).fold(0., f32::max);
    }
    let w = ((advance + em).ceil() as u32).clamp(1, 3584);
    let h = (em * 2.).ceil() as u32;
    let mut rgba = vec![0; (w * h * 4) as usize];
    let times = clusters(stamp);
    let mut origin = 0.;
    for run in line.layout_runs() {
        for glyph in run.glyphs {
            let p = glyph.physical(
                (
                    (w as f32 - run.line_w) / 2.,
                    (h as f32 - run.line_height) * 0.5,
                ),
                1.,
            );
            if glyph.start == 0 {
                origin = glyph.x - run.line_w * 0.5;
            }
            let accent = glyph.start >= stamp.accent;
            // Logical byte offsets survive bidi reordering. A ligature
            // takes the onset of its first cluster. All marks on the
            // same grapheme receive exactly the same sweep position.
            let position = times
                .partition_point(|(offset, _)| *offset <= glyph.start)
                .checked_sub(1)
                .map_or(0, |i| times[i].1);
            let [high, low] = position.to_be_bytes();
            cache.with_pixels(
                fonts,
                p.cache_key,
                cosmic::Color::rgb(255, 255, 255),
                |x, y, c| {
                    let x = p.x + x;
                    let y = run.line_y as i32 + p.y + y;
                    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                        return;
                    }
                    let at = (y as usize * w as usize + x as usize) * 4;
                    if c.a() > rgba[at] {
                        rgba[at..at + 4].copy_from_slice(&[
                            c.a(),
                            if accent { 255 } else { 0 },
                            high,
                            low,
                        ]);
                    }
                },
            );
        }
    }
    Mask { w, h, rgba, origin }
}

fn texture(device: &Device, w: u32, h: u32, format: TextureFormat) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("stage plane"),
        size: Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}
fn upload(q: &Queue, t: &Texture, data: &[u8]) {
    q.write_texture(
        t.as_image_copy(),
        data,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(t.width() * 4),
            rows_per_image: None,
        },
        t.size(),
    );
}
pub struct Surface {
    pipeline: RenderPipeline,
    uniform: iced_wgpu::wgpu::Buffer,
    bind: Option<BindGroup>,
    stamp: Option<Stamp>,
    prepared: Option<(Stamp, Mask)>,
    current: Texture,
    previous: Texture,
    video: Texture,
    previous_visible: f32,
    opacity: f32,
    origin: f32,
    shift: f32,
    video_data: Option<Arc<[u8]>>,
    cache: cosmic::SwashCache,
    sampler: Sampler,
}
// Seven vec4f entries shared with Settings in screen.wgsl.
type StageUniform = [f32; 7 * 4];

impl primitive::Pipeline for Surface {
    fn new(d: &Device, _: &Queue, format: TextureFormat) -> Self {
        let module = d.create_shader_module(include_wgsl!("screen.wgsl"));
        let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("H stage"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let uniform = d.create_buffer(&BufferDescriptor {
            label: Some("presentation"),
            size: size_of::<StageUniform>() as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let sampler = d.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            uniform,
            bind: None,
            stamp: None,
            prepared: None,
            current: texture(d, 1, 1, TextureFormat::Rgba8Unorm),
            previous: texture(d, 1, 1, TextureFormat::Rgba8Unorm),
            video: texture(d, 1, 1, TextureFormat::Rgba8UnormSrgb),
            previous_visible: 0.,
            opacity: 0.,
            origin: 0.,
            shift: 0.,
            video_data: None,
            cache: cosmic::SwashCache::new(),
            sampler,
        }
    }
}
impl primitive::Primitive for Scene {
    type Pipeline = Surface;
    fn prepare(
        &self,
        p: &mut Surface,
        d: &Device,
        q: &Queue,
        bounds: &Rectangle,
        viewport: &Viewport,
    ) {
        let scale = viewport.scale_factor();
        let width = bounds.width * scale;
        let height = bounds.height * scale;
        let font = (self.size.clamp(22., 168.) * scale)
            .min(height * 0.58)
            .clamp(8., 256.) as u32;
        let stamp = Stamp {
            word: self.word,
            generation: self.generation,
            text: self.text.clone(),
            accent: self.accent_from,
            onsets: self.onsets.clone(),
            width: (width * 0.86) as u32,
            font,
        };
        let changed = p.stamp.as_ref() != Some(&stamp);
        if changed {
            let prior = p.stamp.as_ref().filter(|old| {
                old.generation == stamp.generation
                    && old.word != stamp.word
                    && !old.text.is_empty()
                    && !stamp.text.is_empty()
                    && old.font == stamp.font
                    && old.width == stamp.width
            });
            let append =
                prior.is_some_and(|old| stamp.accent != 0 && stamp.text.starts_with(&old.text));
            let mask = match p.prepared.take() {
                Some((key, mask)) if key == stamp => mask,
                _ => shape(&stamp, &mut p.cache),
            };
            p.previous_visible = if prior.is_some() && !append {
                p.opacity
            } else {
                0.
            };
            // Start the extended line on its previous first cluster and
            // ease toward the new center, including right-to-left text.
            p.shift = if append {
                (p.origin - mask.origin).clamp(-width * 0.15, width * 0.15)
            } else {
                0.
            };
            p.origin = mask.origin;
            std::mem::swap(&mut p.current, &mut p.previous);
            if (p.current.width(), p.current.height()) != (mask.w, mask.h) {
                p.current = texture(d, mask.w, mask.h, TextureFormat::Rgba8Unorm);
            }
            upload(q, &p.current, &mask.rgba);
            p.stamp = Some(stamp);
            p.bind = None;
        }
        // Use an otherwise unchanged frame to prime one CPU mask. Keep
        // at most one spare and validate every shaping input before reuse.
        // Only the active stamp is uploaded. A pause or seek drops the hint.
        if !changed && let Some(a) = &self.ahead {
            let key = Stamp {
                word: a.word,
                generation: self.generation,
                text: a.text.clone(),
                accent: a.accent,
                onsets: a.onsets.clone(),
                width: (width * 0.86) as u32,
                font,
            };
            if p.prepared.as_ref().is_none_or(|(k, _)| k != &key) {
                let mask = shape(&key, &mut p.cache);
                p.prepared = Some((key, mask));
            }
        } else {
            p.prepared = None;
        }
        let video = self.video.as_ref().filter(|v| {
            v.width > 0
                && v.height > 0
                && v.width <= d.limits().max_texture_dimension_2d
                && v.height <= d.limits().max_texture_dimension_2d
                && (v.width * v.height * 4) as usize == v.rgba.len()
        });
        if let Some(v) = video {
            if p.video_data
                .as_ref()
                .is_none_or(|last| !Arc::ptr_eq(last, &v.rgba))
            {
                if (p.video.width(), p.video.height()) != (v.width, v.height) {
                    p.video = texture(d, v.width, v.height, TextureFormat::Rgba8UnormSrgb);
                    p.bind = None;
                }
                upload(q, &p.video, &v.rgba);
                p.video_data = Some(v.rgba.clone());
            }
        } else if p.video_data.take().is_some() {
            p.video = texture(d, 1, 1, TextureFormat::Rgba8UnormSrgb);
            p.bind = None;
        }
        if p.bind.is_none() {
            let views =
                [&p.current, &p.previous, &p.video].map(|t| t.create_view(&Default::default()));
            p.bind = Some(d.create_bind_group(&BindGroupDescriptor {
                label: Some("stage bindings"),
                layout: &p.pipeline.get_bind_group_layout(0),
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: p.uniform.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Sampler(&p.sampler),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::TextureView(&views[0]),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: BindingResource::TextureView(&views[1]),
                    },
                    BindGroupEntry {
                        binding: 4,
                        resource: BindingResource::TextureView(&views[2]),
                    },
                ],
            }))
        }
        // H holds the settled word for 500 ms and gives the outgoing
        // glyphs 560 ms. Silence is measured on the speech clock.
        let exit = if self.reduced {
            (self.past_end >= 0.5) as u8 as f32
        } else {
            ((self.past_end - 0.5) / 0.56).clamp(0., 1.)
        };
        p.opacity = 1. - exit;
        let orientation = video.map(|v| v.orientation).unwrap_or_default();
        let [red, green, blue, _] = self.background.into_linear();
        let values: StageUniform = [
            width,
            height,
            if self.reduced {
                1.
            } else {
                self.progress.clamp(0., 1.)
            },
            if self.reduced { 0. } else { self.seconds },
            video.is_some() as u8 as f32,
            p.previous_visible,
            self.reduced as u8 as f32,
            self.zoom.clamp(0.5, 5.),
            self.offset[0],
            self.offset[1],
            self.text.is_empty() as u8 as f32,
            0.,
            (self.pose.offset[0] * scale).clamp(-width * 0.4, width * 0.4),
            (self.pose.offset[1] * scale).clamp(-height * 0.35, height * 0.35),
            self.pose.tilt[0],
            self.pose.tilt[1],
            orientation.transpose as u8 as f32,
            if orientation.flipped[0] { -1. } else { 1. },
            if orientation.flipped[1] { -1. } else { 1. },
            0.,
            self.elapsed,
            exit,
            p.shift,
            self.duration,
            red,
            green,
            blue,
            1.,
        ];
        let bytes = values.map(f32::to_le_bytes);
        q.write_buffer(&p.uniform, 0, bytes.as_flattened());
    }
    fn draw(&self, p: &Surface, pass: &mut RenderPass<'_>) -> bool {
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, p.bind.as_ref().unwrap(), &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accent_times_use_logical_clusters_even_with_mixed_byte_lengths() {
        let mut stamp = Stamp {
            word: 1,
            generation: 1,
            text: "A e\u{301}aה".into(),
            accent: 2,
            onsets: Some(Arc::from([0, 51234, 55111])),
            width: 400,
            font: 60,
        };
        assert_eq!(clusters(&stamp), [(2, 0), (5, 51234), (6, 55111)]);
        let mut cache = cosmic::SwashCache::new();
        let mask = shape(&stamp, &mut cache);
        let pixels = mask.rgba.as_chunks::<4>().0;
        assert!(
            pixels
                .iter()
                .any(|a| a[0] > 120 && a[1] > 0 && u16::from_be_bytes([a[2], a[3]]) == 51234)
        );
        stamp.onsets = Some(Arc::from([0, 30000]));
        assert_eq!(clusters(&stamp), [(2, 0), (5, 21845), (6, 43690)]);
    }

    #[test]
    fn caption_font_switches_keep_each_graphemes_speech_onset() {
        let times = [0, 17100, 29500, 44200, 55300];
        let stamp = Stamp {
            word: 1,
            generation: 1,
            text: "Now A…e\u{301}—z".into(),
            accent: 4,
            onsets: Some(Arc::from(times)),
            width: 400,
            font: 80,
        };
        let mask = shape(&stamp, &mut cosmic::SwashCache::new());
        let pixels = mask.rgba.as_chunks::<4>().0;
        for time in times {
            assert!(
                pixels.iter().any(|px| px[0] > 100
                    && px[1] > 0
                    && u16::from_be_bytes([px[2], px[3]]) == time),
                "missing onset {time}"
            );
        }
    }

    #[test]
    fn logical_ranges_survive_shaping_and_clusters() {
        let mut cache = cosmic::SwashCache::new();
        for word in ["Ready", "مرحبا", "東京", "e\u{301}lan", "again 🌊"] {
            let mask = shape(
                &Stamp {
                    word: 1,
                    generation: 1,
                    text: format!("Now {word}"),
                    accent: 4,
                    onsets: None,
                    width: 400,
                    font: 64,
                },
                &mut cache,
            );
            let pixels = mask.rgba.as_chunks::<4>().0;
            assert!(pixels.iter().any(|c| c[0] > 128 && c[1] == 0));
            assert!(pixels.iter().any(|c| c[0] > 128 && c[1] > 0), "{word}");
        }
    }
    #[test]
    #[ignore = "offscreen GPU check"]
    fn caption_pixels_and_reduced_motion() {
        use iced_wgpu::{
            Engine,
            core::{Color, Font, Pixels, Renderer as _},
            graphics::Shell,
            wgpu,
        };
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let mut renderer = Renderer::new(
            Engine::new(
                &adapter,
                device,
                queue,
                TextureFormat::Rgba8UnormSrgb,
                None,
                Shell::headless(),
            ),
            Font::DEFAULT,
            Pixels(16.),
        );
        let viewport = Viewport::with_physical_size(Size::new(768, 300), 1.);
        let mut draw = |scene: Scene| {
            let bounds = Rectangle::with_size(viewport.logical_size());
            renderer.reset(bounds);
            renderer.draw_primitive(bounds, scene);
            renderer.screenshot(&viewport, Color::BLACK)
        };
        let mut scene = Scene::default();
        let empty = draw(scene.clone());
        assert!(
            empty
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| *px == [0, 0, 0, 255])
        );
        let plum = Color::from_rgb8(42, 29, 62);
        let mut colored = scene.clone();
        colored.background = plum;
        let background = draw(colored);
        assert!(
            background
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == plum.into_rgba8())
        );
        let mut hint = scene.clone();
        let onsets = Some(Arc::<[u16]>::from([0, 55000]));
        hint.prepare_next(15, "oo", 0, onsets.clone());
        assert!(empty == draw(hint.clone()));
        let prepared = SHAPES.with(|n| n.get());
        assert!(empty == draw(hint));
        let mut held_vowel = Scene {
            word: 15,
            text: "oo".into(),
            onsets,
            duration: 1.,
            progress: 0.2,
            ..Default::default()
        };
        let light = |pixels: &[u8], left: bool| {
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    let x = i % 768;
                    p[1] > 180 && if left { x < 378 } else { x > 390 }
                })
                .count()
        };
        let early = draw(held_vowel.clone());
        assert_eq!(
            prepared,
            SHAPES.with(|n| n.get()),
            "rasterized a warm word on its entry frame"
        );
        assert!(light(&early, true) > 200);
        assert_eq!(light(&early, false), 0);
        held_vowel.progress = 0.84;
        let arrived = draw(held_vowel.clone());
        assert!(light(&arrived, false) > 200);
        held_vowel.progress = 0.01;
        held_vowel.reduced = true;
        assert!(light(&draw(held_vowel), false) > 200);
        assert!(empty == draw(scene.clone()));

        scene.text = "Let go.".into();
        scene.accent_from = 4;
        scene.progress = 0.1;
        let start = draw(scene.clone());
        let white = |data: &[u8]| {
            data.as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[1] > 220)
                .count()
        };
        let mut colored = scene.clone();
        colored.background = plum;
        let shapes = SHAPES.with(|n| n.get());
        let words = draw(colored.clone());
        assert_eq!(shapes, SHAPES.with(|n| n.get()));
        assert_eq!(words[..4], plum.into_rgba8());
        assert!(white(&words) > 350);
        colored.past_end = 1.2;
        assert!(draw(colored) == background);
        assert_eq!(white(&empty), 0);
        assert!(white(&start) > 350);
        scene.progress = 0.8;
        let next = draw(scene.clone());
        assert!(start != next);
        assert!(next == draw(scene.clone()));
        let mut late = scene.clone();
        late.onsets = Some(Arc::from([0, 62000, 64999]));
        let delayed = draw(late);
        assert!(
            next != delayed,
            "held vowel should delay the following glyph"
        );
        assert!(next == draw(scene.clone()));
        let mut held = scene.clone();
        held.past_end = 0.49;
        assert!(next == draw(held.clone()));
        held.past_end = 0.90;
        let fading = draw(held.clone());
        assert!(white(&fading) < white(&next));
        held.past_end = 1.2;
        assert!(empty == draw(held));
        assert!(next == draw(scene.clone()));
        let mut moved = scene.clone();
        moved.pose.offset = [68., 45.];
        let shifted = draw(moved.clone());
        let center = |data: &[u8]| {
            let mut total = 0;
            let mut count = 0;
            for (i, pixel) in data.as_chunks::<4>().0.iter().enumerate() {
                if pixel[1] > 220 {
                    total += i % 768;
                    count += 1;
                }
            }
            total / count
        };
        assert_eq!(center(&shifted) - center(&next), 68);
        moved.pose.tilt = [0.58, 0.3];
        let tilted = draw(moved);
        assert!(tilted != shifted && white(&tilted) > 200);
        scene.reduced = true;
        let calm = draw(scene.clone());
        scene.seconds = 55.;
        scene.progress = 0.01;
        assert!(calm == draw(scene.clone()));
        if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
            let path =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/word.rgba");
            std::fs::write(path, next).unwrap()
        }
        scene.text.clear();
        scene.video = Some(Frame {
            orientation: Default::default(),
            width: 2,
            height: 2,
            rgba: Arc::from([230; 16]),
            pts_us: 1,
        });
        let video = draw(scene.clone());
        assert!(white(&video) > 80000);
        let mut colored = scene.clone();
        colored.background = plum;
        assert!(
            video == draw(colored),
            "stage color tinted video or letterboxing"
        );
        // A CCW quarter turn puts the blue right edge above the red left edge.
        // Vary only the transform between draws to exercise the upload cache.
        scene.video = Some(Frame {
            orientation: Orientation {
                transpose: true,
                flipped: [false, true],
            },
            width: 2,
            height: 1,
            rgba: Arc::from([255, 0, 0, 255, 0, 0, 255, 255]),
            pts_us: 2,
        });
        let rotated = draw(scene.clone());
        let pixel = |bytes: &[u8], x: usize, y: usize| -> [u8; 4] {
            let start = 4 * (y * 768 + x);
            bytes[start..start + 4].try_into().unwrap()
        };
        assert_eq!(pixel(&rotated, 384, 40), [0, 0, 255, 255]);
        assert_eq!(pixel(&rotated, 384, 259), [255, 0, 0, 255]);
        assert!(pixel(&rotated, 220, 150)[0] < 64);
        scene.video.as_mut().unwrap().orientation.flipped[1] = false;
        let mirrored = draw(scene.clone());
        assert_eq!(pixel(&mirrored, 384, 40), [255, 0, 0, 255]);
        assert_eq!(pixel(&mirrored, 384, 259), [0, 0, 255, 255]);
        scene.video = None;
        assert!(draw(scene) == empty);
    }
}
