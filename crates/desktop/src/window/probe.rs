//! GPU qualification uses the same widget tree and stage as the window.
//! No swapchain, native window, clipboard, user profile or audio device.
use super::*;
use std::sync::{Mutex, MutexGuard};

/// All native fixtures share one physical GPU and Iced font system.
/// Competing offscreen windows and device-destruction probes can stall
/// timing-sensitive tests. Serialize only the lifetime of test displays.
pub(super) fn display_slot() -> MutexGuard<'static, ()> {
    static SLOT: Mutex<()> = Mutex::new(());
    SLOT.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(crate) struct Display {
    device: wgpu::Device,
    target: wgpu::TextureView,
    widgets: Widgets,
    viewport: Viewport,
    renderer: Renderer,
    submit: u64,
    // Release after all renderer resources.
    _slot: MutexGuard<'static, ()>,
}
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub(crate) const PERIOD_NS: u64 = 1_000_000_000 / 60;

impl Display {
    pub(super) fn watch(&self, fault: &super::recovery::Fault) {
        fault.watch(&self.device, std::sync::Weak::new());
    }
    pub(super) fn destroy(&self, fault: &super::recovery::Fault) {
        self.watch(fault);
        self.device.destroy();
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
    }
    pub fn new(width: u32, height: u32) -> Self {
        let slot = display_slot();
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let info = adapter.get_info();
        eprintln!(
            "Timing target {} {:?} {width}x{height} at 60 Hz",
            info.name, info.backend
        );
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Offscreen call"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let mut this = Self {
            renderer: Renderer::new(
                Engine::new(
                    &adapter,
                    device.clone(),
                    queue,
                    FORMAT,
                    None,
                    Shell::headless(),
                ),
                look::FONT,
                Pixels(15.),
            ),
            device,
            target,
            widgets: Widgets::default(),
            viewport: Viewport::with_physical_size(Size::new(width, height), 1.),
            submit: 0,
            _slot: slot,
        };
        let s = Scratch::new().unwrap();
        this.paint(&s);
        this
    }
    pub fn paint(&mut self, s: &Scratch) -> Duration {
        self.paint_timed(s).2
    }
    /// Cumulative times through widget layout, submission and GPU completion.
    pub fn paint_timed(&mut self, s: &Scratch) -> (u64, u64, Duration) {
        let start = Instant::now();
        self.widgets.draw(s, &mut self.renderer, &self.viewport);
        let widgets = start.elapsed().as_nanos() as u64;
        self.renderer
            .present(Some(BACKGROUND), FORMAT, &self.target, &self.viewport);
        let submitted = start.elapsed().as_nanos() as u64;
        s.caption_drawn(submitted, PERIOD_NS);
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        self.submit = (self.submit * 7 + submitted.min(20_000_000)) / 8;
        s.display_feedback(self.submit + PERIOD_NS / 2);
        (widgets, submitted, start.elapsed())
    }
}

impl Display {
    pub(crate) fn focus(&mut self, app: &Scratch, id: &'static str) {
        self.widgets.restore(app);
        let mut ui = UserInterface::build(
            app.view(),
            self.viewport.logical_size(),
            std::mem::take(&mut self.widgets.cache),
            &mut self.renderer,
        );
        ui.operate(
            &self.renderer,
            &mut iced_wgpu::core::widget::operation::focusable::focus(WidgetId::new(id)),
        );
        self.widgets.cache = ui.into_cache();
    }

    /// Capture the current viewport after the normal focus/IME cache restore.
    pub(crate) fn editor(&mut self, app: &Scratch) -> Vec<u8> {
        // Collect focus during this draw. A second layout pass would
        // invalidate Iced's weak editor buffer before the screenshot.
        self.widgets.reader.start();
        self.widgets.draw(app, &mut self.renderer, &self.viewport);
        assert_eq!(
            self.widgets.focused.id,
            Some(WidgetId::new("prompt-editor"))
        );
        self.renderer.screenshot(&self.viewport, BACKGROUND)
    }
}

impl Display {
    pub(crate) fn input(&mut self, app: &mut Scratch, event: Event) -> window::RedrawRequest {
        self.widgets.input(
            app,
            &mut self.renderer,
            &self.viewport,
            &mut iced_wgpu::core::clipboard::Null,
            event,
        )
    }
    pub(crate) fn frame(&mut self, app: &mut Scratch, at: Instant, name: &str) -> Vec<u8> {
        self.widgets
            .frame(app, &mut self.renderer, &self.viewport, at);
        let pixels = self.renderer.screenshot(&self.viewport, BACKGROUND);
        if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
            std::fs::write(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../target/{name}.rgba")),
                &pixels,
            )
            .unwrap();
        }
        pixels
    }
}
