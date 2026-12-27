//! One silent deck under the Iced text layer. No surface or device ownership.
use iced_wgpu::{
    Renderer,
    core::{Color, Font, Pixels, Point, Rectangle, Size, alignment, text},
    graphics::Viewport,
    primitive::{self, Renderer as _},
    wgpu::*,
};
use std::sync::Arc;

#[cfg(feature = "media")]
pub mod decode;
mod fonts;
mod screen;
#[cfg(feature = "media")]
pub mod video;
pub use fonts::reply_font;
pub use screen::{Frame, Orientation, Pose, Scene};

#[derive(Clone, Debug)]
pub struct Picture {
    pub pts_seconds: u32,
    yuv: Arc<[u8]>,
}

#[derive(Debug)]
struct Background {
    picture: Picture,
    time: f32,
}
struct StagePipeline {
    pipeline: RenderPipeline,
    bindings: BindGroup,
    texture: Texture,
    clock: Buffer,
    last: Option<Arc<[u8]>>,
}
impl primitive::Pipeline for StagePipeline {
    fn new(device: &Device, _: &Queue, format: TextureFormat) -> Self {
        let module = device.create_shader_module(include_wgsl!("stage.wgsl"));
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("video + mist"),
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
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("packed video planes"),
            size: Extent3d {
                width: 64,
                height: 54,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let clock = device.create_buffer(&BufferDescriptor {
            label: Some("mist time"),
            size: 16,
            usage: BufferUsages::COPY_DST | BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let bindings = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: clock.as_entire_binding(),
                },
            ],
        });
        Self {
            pipeline,
            bindings,
            texture,
            clock,
            last: None,
        }
    }
}
impl primitive::Primitive for Background {
    type Pipeline = StagePipeline;
    fn prepare(&self, p: &mut StagePipeline, _: &Device, q: &Queue, _: &Rectangle, _: &Viewport) {
        if !p
            .last
            .as_ref()
            .is_some_and(|prev| Arc::ptr_eq(prev, &self.picture.yuv))
        {
            q.write_texture(
                p.texture.as_image_copy(),
                &self.picture.yuv,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(64),
                    rows_per_image: None,
                },
                p.texture.size(),
            );
            p.last = Some(self.picture.yuv.clone());
        }
        q.write_buffer(&p.clock, 0, &self.time.to_le_bytes());
    }
    fn draw(&self, p: &StagePipeline, pass: &mut RenderPass<'_>) -> bool {
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &p.bindings, &[]);
        pass.draw(0..3, 0..1);
        true
    }
}

pub fn draw(renderer: &mut Renderer, size: Size, picture: Picture, time: f32, cue: &str) {
    use iced_wgpu::core::{Renderer as _, text::Renderer as _};
    let bounds = Rectangle::with_size(size);
    renderer.reset(bounds);
    renderer.draw_primitive(bounds, Background { picture, time });
    // Separate layers so that the text always draws above the custom primitive.
    renderer.with_layer(bounds, |renderer| {
        renderer.fill_text(
            text::Text {
                content: cue.into(),
                bounds: size,
                size: Pixels(32.),
                line_height: Default::default(),
                font: Font::DEFAULT,
                align_x: text::Alignment::Center,
                align_y: alignment::Vertical::Center,
                shaping: text::Shaping::Advanced,
                wrapping: text::Wrapping::None,
            },
            Point::new(size.width / 2., size.height / 2.),
            Color::WHITE,
            bounds,
        );
    });
}
