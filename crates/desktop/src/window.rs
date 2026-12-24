mod recovery;
use recovery::{Fault, Recovery, TextView, Visibility};
mod ime;
#[cfg(test)]
pub(crate) mod probe;
mod scale;
mod settings;
use crate::scratch::settings::Control as Setting;
use crate::scratch::{Input, Pane, Scratch};
use iced_wgpu::core::widget::{Id as WidgetId, Operation as WidgetOperation, operation::Focusable};
use iced_wgpu::{
    Engine, Renderer,
    core::{Color, Event, Font, Pixels, Size, Theme, event, keyboard, mouse, renderer, window},
    graphics::{Shell, Viewport},
    wgpu,
};
use iced_winit::{
    Clipboard, conversion,
    runtime::{
        UserInterface,
        user_interface::{Cache, State},
    },
    winit::{
        application::ApplicationHandler,
        dpi::LogicalSize,
        event::WindowEvent,
        event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
        keyboard::ModifiersState,
        window::{Window, WindowId},
    },
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const BACKGROUND: Color = Color::from_rgb(0.07, 0.08, 0.09);

#[derive(Default)]
struct Widgets {
    cache: Cache,
    page: (h_call::store::Id, Pane),
    call: Cache,
    prompts: Cache,
    prior: Cache,
    navigate: settings::Navigation,
    cursor: mouse::Cursor,
    wheel: f32,
    ime: ime::Ime,
    pointer: mouse::Interaction,
    reader: crate::scratch::reader::Reader,
    focused: Focused,
}
#[derive(Default)]
struct Focused(Option<WidgetId>);
impl WidgetOperation for Focused {
    fn focusable(
        &mut self,
        id: Option<&WidgetId>,
        _: iced_wgpu::core::Rectangle,
        state: &mut dyn Focusable,
    ) {
        if state.is_focused() {
            self.0 = id.cloned()
        }
    }
    fn traverse(&mut self, f: &mut dyn FnMut(&mut dyn WidgetOperation)) {
        f(self)
    }
}
impl Widgets {
    fn restore(&mut self, scratch: &Scratch) {
        let page = scratch.pane();
        if self.page == page {
            return;
        }
        let current = std::mem::take(&mut self.cache);
        if self.page.0 != page.0 {
            self.prior = Cache::default();
            self.prompts = Cache::default();
            self.call = Cache::default()
        } else if !self.ime.composing {
            match self.page.1 {
                Pane::Call => self.call = current,
                Pane::Prompts => self.prompts = current,
                Pane::Other if page.1 == Pane::Settings => self.prior = current,
                _ => {}
            }
        }
        self.navigate.open = page.1 == Pane::Settings;
        let prior = std::mem::take(&mut self.prior);
        self.cache = match page.1 {
            Pane::Call => std::mem::take(&mut self.call),
            Pane::Prompts => std::mem::take(&mut self.prompts),
            Pane::Settings => {
                self.prior = prior;
                Cache::default()
            }
            Pane::Other if self.page.1 == Pane::Settings => prior,
            _ => Cache::default(),
        };
        self.ime
            .update(iced_wgpu::core::input_method::InputMethod::Disabled);
        self.wheel = 0.;
        self.page = page;
    }
    fn input(
        &mut self,
        scratch: &mut Scratch,
        renderer: &mut Renderer,
        viewport: &Viewport,
        clipboard: &mut dyn iced_wgpu::core::Clipboard,
        event: Event,
    ) -> window::RedrawRequest {
        self.restore(scratch);
        match &event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                self.cursor = mouse::Cursor::Available(*position)
            }
            Event::Mouse(mouse::Event::CursorLeft) => self.cursor = mouse::Cursor::Unavailable,
            _ => {}
        }
        if let Event::InputMethod(e) = &event {
            self.ime.composing =
                matches!(e,iced_wgpu::core::input_method::Event::Preedit(s,_) if !s.is_empty());
        }
        if self.ime.composing
            && matches!(
                &event,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(
                        keyboard::key::Named::Enter
                            | keyboard::key::Named::Tab
                            | keyboard::key::Named::Escape
                    ),
                    ..
                })
            )
        {
            return window::RedrawRequest::Wait;
        }
        if scratch.finding_setting()
            && !self.ime.composing
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                ..
            }) = &event
        {
            use keyboard::key::Named;
            let step = match key {
                Named::ArrowUp => Some(-1),
                Named::ArrowDown => Some(1),
                Named::PageUp => Some(-6),
                Named::PageDown => Some(6),
                _ => None,
            };
            if let Some(delta) = step {
                scratch.update(Input::Settings(Setting::Step(delta)));
                return window::RedrawRequest::NextFrame;
            }
        }
        let mut search = None;
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(letter),
            modifiers,
            repeat: false,
            ..
        }) = &event
            && !self.ime.composing
            && modifiers.command()
            && !modifiers.alt()
        {
            if letter.eq_ignore_ascii_case("k") {
                scratch.update(Input::Settings(Setting::Toggle));
                return window::RedrawRequest::NextFrame;
            }
            if letter.eq_ignore_ascii_case("m") {
                scratch.toggle_map();
                return window::RedrawRequest::NextFrame;
            }
            if letter.eq_ignore_ascii_case("l") && !scratch.editing() {
                search = Some("composer");
            }
            if letter.eq_ignore_ascii_case("f") {
                search = scratch.find_focus();
            }
        }
        let mut messages = vec![];
        let mut ui = UserInterface::build(
            scratch.view(),
            viewport.logical_size(),
            std::mem::take(&mut self.cache),
            renderer,
        );
        self.navigate.apply(&mut ui, renderer);
        if let Some(id) = search {
            use iced_wgpu::core::widget::{Id, operation::focusable};
            ui.operate(renderer, &mut focusable::focus(Id::new(id)));
            self.cache = ui.into_cache();
            return window::RedrawRequest::NextFrame;
        }
        let (state, statuses) = ui.update(
            std::slice::from_ref(&event),
            self.cursor,
            renderer,
            clipboard,
            &mut messages,
        );
        if statuses.first() == Some(&event::Status::Ignored)
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Tab),
                modifiers,
                ..
            }) = &event
        {
            use iced_wgpu::core::widget::{
                Operation,
                operation::{Outcome, focusable},
            };
            let mut op: Box<dyn Operation> = if modifiers.shift() {
                Box::new(focusable::focus_previous())
            } else {
                Box::new(focusable::focus_next())
            };
            ui.operate(renderer, &mut op);
            while let Outcome::Chain(mut next) = op.finish() {
                ui.operate(renderer, &mut next);
                op = next;
            }
        }
        self.cache = ui.into_cache();
        if statuses.first() == Some(&event::Status::Ignored) && !scratch.editing() {
            match event {
                Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                    self.wheel += match delta {
                        mouse::ScrollDelta::Lines { y, .. } => y,
                        mouse::ScrollDelta::Pixels { y, .. } => y / 100.,
                    };
                    if self.wheel.abs() >= 1. {
                        messages.push(Input::Page(if self.wheel > 0. { -1 } else { 1 }));
                        self.wheel = 0.;
                    }
                }
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key),
                    ..
                }) => {
                    use keyboard::key::Named;
                    match key {
                        Named::ArrowUp => messages.push(Input::Page(-1)),
                        Named::ArrowDown => messages.push(Input::Page(1)),
                        Named::ArrowLeft => messages.push(Input::Swipe(-1)),
                        Named::ArrowRight => messages.push(Input::Swipe(1)),
                        _ => (),
                    }
                }
                _ => (),
            }
        }
        for message in messages {
            if let Input::Paste(image_only) = message {
                let text = if image_only {
                    None
                } else {
                    clipboard.read(iced_wgpu::core::clipboard::Kind::Standard)
                };
                scratch.paste(text);
            } else {
                let section = Scratch::settings_section(&message);
                scratch.update(message);
                if section.is_some() && !scratch.finding_setting() {
                    self.navigate.section = section;
                }
            }
        }
        match state {
            State::Updated {
                redraw_request,
                input_method,
                mouse_interaction,
                ..
            } => {
                if matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
                    self.ime.update(input_method);
                    self.pointer = mouse_interaction;
                }
                redraw_request
            }
            State::Outdated => window::RedrawRequest::NextFrame,
        }
    }
    fn draw(&mut self, scratch: &Scratch, renderer: &mut Renderer, viewport: &Viewport) {
        self.restore(scratch);
        let mut ui = UserInterface::build(
            scratch.view(),
            viewport.logical_size(),
            std::mem::take(&mut self.cache),
            renderer,
        );
        self.navigate.apply(&mut ui, renderer);
        if self.reader.active {
            self.focused.0 = None;
            ui.operate(renderer, &mut self.focused);
        }
        ui.draw(
            renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            self.cursor,
        );
        self.cache = ui.into_cache();
        self.ime.draw(renderer, viewport.logical_size());
    }
}

#[cfg(test)]
#[test]
#[ignore = "offscreen GPU test, no OS window or clipboard"]
fn offscreen_setup_click() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let engine = Engine::new(
        &adapter,
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        None,
        Shell::headless(),
    );
    let mut renderer = Renderer::new(engine, Font::DEFAULT, Pixels(16.));
    let view = Viewport::with_physical_size(Size::new(1040, 720), 1.);
    let mut widgets = Widgets::default();
    let mut scratch = Scratch::new().unwrap();
    widgets.draw(&scratch, &mut renderer, &view);
    let before = renderer.screenshot(&view, BACKGROUND);
    let save = |name: &str, buf: &[u8]| {
        if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
            std::fs::write(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../target/{name}.rgba")),
                buf,
            )
            .unwrap();
        }
    };
    save("call", &before);
    #[derive(Default)]
    struct Offline(Option<String>);
    impl iced_wgpu::core::Clipboard for Offline {
        fn read(&self, _: iced_wgpu::core::clipboard::Kind) -> Option<String> {
            self.0.clone()
        }
        fn write(&mut self, _: iced_wgpu::core::clipboard::Kind, content: String) {
            self.0 = Some(content)
        }
    }
    let mut clipboard = Offline::default();
    // 125% monitor, 120% application zoom. Deliver physical pointer
    // coordinates all the way through winit conversion to Iced.
    let mut zoom = scale::Zoom::default();
    let size = Size::new(1560, 1080);
    for _ in 0..2 {
        let add = iced_winit::winit::keyboard::Key::Character("=".into());
        assert!(zoom.handle(
            &add,
            ModifiersState::CONTROL,
            &zoom.viewport(size, 1.25),
            1.25
        ));
    }
    let scaled = zoom.viewport(size, 1.25);
    assert_eq!(scaled.logical_size(), view.logical_size());
    widgets.rescale(&view, &scaled);
    widgets.draw(&scratch, &mut renderer, &scaled);
    let larger = renderer.screenshot(&scaled, BACKGROUND);
    assert_eq!(larger.len(), 1560 * 1080 * 4);
    save("scaled", &larger);
    let at = conversion::window_event(
        WindowEvent::CursorMoved {
            device_id: iced_winit::winit::event::DeviceId::dummy(),
            position: iced_winit::winit::dpi::PhysicalPosition::new(1372.5, 61.5),
        },
        scaled.scale_factor(),
        ModifiersState::empty(),
    )
    .unwrap();
    for e in [
        at,
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        widgets.input(&mut scratch, &mut renderer, &scaled, &mut clipboard, e);
    }
    widgets.rescale(&scaled, &view);
    assert!(scratch.editing());
    widgets.draw(&scratch, &mut renderer, &view);
    let after = renderer.screenshot(&view, BACKGROUND);
    save("setup", &after);
    assert!(before != after);
    assert!(
        after
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 180)
            .count()
            > 400
    );
    scratch.update(Input::Setup);
    scratch.update(Input::Compose("Can you read this aloud?".to_owned()));
    scratch.update(Input::Send);
    let limit = Instant::now() + Duration::from_secs(4);
    while !scratch.has_cue() {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(4));
        scratch.tick();
    }
    scratch.update(Input::Pause);
    widgets.draw(&scratch, &mut renderer, &view);
    let spoken = renderer.screenshot(&view, BACKGROUND);
    save("line", &spoken);
    assert!(spoken != before && spoken != after);
    let small = Viewport::with_physical_size(Size::new(820, 560), 1.);
    widgets.draw(&scratch, &mut renderer, &small);
    let compact = renderer.screenshot(&small, BACKGROUND);
    save("compact", &compact);
    scratch.update(Input::Focus);
    widgets.draw(&scratch, &mut renderer, &view);
    let focused = renderer.screenshot(&view, BACKGROUND);
    save("focus", &focused);
    assert!(spoken != focused);
    scratch.update(Input::Stop);
    let key = |k: &'static str, code, mods| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(k.into()),
            modified_key: keyboard::Key::Character(k.into()),
            physical_key: keyboard::key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers: mods,
            text: Some(k.into()),
            repeat: false,
        })
    };
    use iced_wgpu::core::input_method::Event as Ime;
    use keyboard::{
        Modifiers,
        key::{Code, Named},
    };
    let named = |n: Named, code, modifiers| {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(n),
            modified_key: keyboard::Key::Named(n),
            physical_key: keyboard::key::Physical::Code(code),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };
    let send_key = |mods| named(Named::Enter, Code::Enter, mods);
    let paint = || Event::Window(window::Event::RedrawRequested(Instant::now()));
    for e in [
        key("l", Code::KeyL, Modifiers::CTRL),
        paint(),
        Event::InputMethod(Ime::Opened),
        Event::InputMethod(Ime::Preedit("語語a".into(), Some(0..7))),
        paint(),
        send_key(Modifiers::empty()),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert!(widgets.ime.composing);
    assert!(scratch.composed().is_empty());
    assert!(!scratch.running());
    widgets.draw(&scratch, &mut renderer, &small);
    let preedit = renderer.screenshot(&small, BACKGROUND);
    save("ime", &preedit);
    assert!(
        preedit
            .as_chunks::<4>()
            .0
            .as_chunks::<820>()
            .0
            .iter()
            .skip(427)
            .take(65)
            .any(|row| row[112..180]
                .iter()
                .any(|rgb| rgb[1] > 170 && rgb[1] - rgb[0].min(rgb[1]) > 40)),
        "visible preedit text"
    );
    for e in [
        Event::InputMethod(Ime::Preedit(String::new(), None)),
        Event::InputMethod(Ime::Commit("漢語".into())),
        Event::InputMethod(Ime::Closed),
        send_key(Modifiers::SHIFT),
        key("a", Code::KeyA, Modifiers::empty()),
        key("z", Code::KeyZ, Modifiers::CTRL),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert_eq!(scratch.composed().replace('\r', ""), "漢語\n");
    assert!(!scratch.running());
    widgets.input(
        &mut scratch,
        &mut renderer,
        &small,
        &mut clipboard,
        key("y", Code::KeyY, Modifiers::CTRL),
    );
    assert_eq!(scratch.composed().replace('\r', ""), "漢語\na");
    for k in [
        key("f", Code::KeyF, Modifiers::CTRL),
        key("r", Code::KeyR, Modifiers::empty()),
        key("m", Code::KeyM, Modifiers::CTRL),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, k);
    }
    assert_eq!(scratch.search_term(), "r");
    assert!(scratch.editing());
    widgets.draw(&scratch, &mut renderer, &small);
    let branches = renderer.screenshot(&small, BACKGROUND);
    save("branches", &branches);
    assert_ne!(branches, compact);
    scratch.update(Input::Stop);
    assert!(!scratch.editing());
    assert_eq!(scratch.composed().replace('\r', ""), "漢語\na");
    for e in [
        key("l", Code::KeyL, Modifiers::CTRL),
        send_key(Modifiers::empty()),
        key("q", Code::KeyQ, Modifiers::empty()),
        send_key(Modifiers::empty()),
        key("f", Code::KeyF, Modifiers::CTRL),
        named(Named::ArrowUp, Code::ArrowUp, Modifiers::empty()),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert!(scratch.queued());
    assert!(scratch.composed().is_empty());
    for e in [
        key("l", Code::KeyL, Modifiers::CTRL),
        named(Named::ArrowUp, Code::ArrowUp, Modifiers::empty()),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert!(!scratch.queued());
    assert_eq!(scratch.composed(), "q");
    scratch.update(Input::Stop);
    scratch.update(Input::Setup);
    scratch.open_prompt_editor();
    widgets.draw(&scratch, &mut renderer, &view);
    save("editor", &renderer.screenshot(&view, BACKGROUND));
    // Restore focus and selection even when another pane had keyboard
    // input for many frames. No real clipboard or window in this test.
    let mut ui = UserInterface::build(
        scratch.view(),
        view.logical_size(),
        std::mem::take(&mut widgets.cache),
        &mut renderer,
    );
    ui.operate(
        &renderer,
        &mut iced_wgpu::core::widget::operation::focusable::focus(
            iced_wgpu::core::widget::Id::new("prompt-editor"),
        ),
    );
    widgets.cache = ui.into_cache();
    clipboard.0 = Some("🌊 hello שלום ".repeat(600));
    for e in [
        key("a", Code::KeyA, Modifiers::CTRL),
        key("v", Code::KeyV, Modifiers::CTRL),
        paint(),
    ] {
        widgets.input(&mut scratch, &mut renderer, &view, &mut clipboard, e);
    }
    assert_eq!(
        scratch.prompt_text(),
        clipboard.0.as_ref().unwrap().as_str()
    );
    widgets.input(
        &mut scratch,
        &mut renderer,
        &view,
        &mut clipboard,
        key("a", Code::KeyA, Modifiers::CTRL),
    );
    // A temporary settings search may take focus but must restore
    // the selected prompt text, caret and editor cache on dismissal.
    for e in [
        key("k", Code::KeyK, Modifiers::CTRL),
        paint(),
        key("p", Code::KeyP, Modifiers::empty()),
        paint(),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert!(scratch.finding_setting());
    widgets.draw(&scratch, &mut renderer, &small);
    save("settings", &renderer.screenshot(&small, BACKGROUND));
    for e in [key("k", Code::KeyK, Modifiers::CTRL), paint()] {
        widgets.input(&mut scratch, &mut renderer, &view, &mut clipboard, e);
    }
    assert_eq!(scratch.prompt_text(), "🌊 hello שלום ".repeat(600));
    scratch.update(Input::Setup);
    scratch.update(Input::Script(true));
    scratch.update(Input::CaptionSize(39));
    widgets.draw(&scratch, &mut renderer, &small);
    clipboard.0 = Some("👍".into());
    widgets.input(
        &mut scratch,
        &mut renderer,
        &small,
        &mut clipboard,
        key("v", Code::KeyV, Modifiers::CTRL),
    );
    assert_eq!(scratch.composed(), "q👍");
    scratch.update(Input::Setup);
    for e in [paint(), key("d", Code::KeyD, Modifiers::empty())] {
        widgets.input(&mut scratch, &mut renderer, &view, &mut clipboard, e);
    }
    assert_eq!(scratch.prompt_text(), "d");
    widgets.input(
        &mut scratch,
        &mut renderer,
        &view,
        &mut clipboard,
        key("z", Code::KeyZ, Modifiers::CTRL),
    );
    assert_eq!(scratch.prompt_text(), "🌊 hello שלום ".repeat(600));
    for e in [
        key("k", Code::KeyK, Modifiers::CTRL),
        key("p", Code::KeyP, Modifiers::empty()),
        key("i", Code::KeyI, Modifiers::empty()),
        key("t", Code::KeyT, Modifiers::empty()),
        key("c", Code::KeyC, Modifiers::empty()),
        key("h", Code::KeyH, Modifiers::empty()),
        send_key(Modifiers::empty()),
    ] {
        widgets.input(&mut scratch, &mut renderer, &small, &mut clipboard, e);
    }
    assert!(!scratch.finding_setting());
    assert_eq!(widgets.navigate.section, Some("playback"));
    widgets.draw(&scratch, &mut renderer, &small);
    save("playback", &renderer.screenshot(&small, BACKGROUND));
    let mut ui = UserInterface::build(
        scratch.view(),
        small.logical_size(),
        std::mem::take(&mut widgets.cache),
        &mut renderer,
    );
    settings::assert_visible(&mut ui, &mut renderer, "playback");
    drop(ui);
    assert_eq!(scratch.prompt_text(), "🌊 hello שלום ".repeat(600));
    assert_eq!(scratch.composed(), "q👍");
}

type Proxy = iced_winit::winit::event_loop::EventLoopProxy<accesskit_winit::Event>;
struct Gpu {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    renderer: Renderer,
    fault: Fault,
}
impl Gpu {
    fn open(window: &Arc<Window>) -> Result<Self> {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone())?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
        let fault = Fault::default();
        fault.watch(&device, Arc::downgrade(window));
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("unsupported surface")?;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = 1;
        if let Some(format) = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(wgpu::TextureFormat::is_srgb)
        {
            config.format = format;
        }
        surface.configure(&device, &config);
        let engine = Engine::new(
            &adapter,
            device.clone(),
            queue,
            config.format,
            None,
            Shell::headless(),
        );
        let renderer = Renderer::new(engine, Font::DEFAULT, Pixels(16.));
        if fault.failed() {
            return Err("graphics device lost at startup".into());
        }
        Ok(Self {
            surface,
            config,
            device,
            renderer,
            fault,
        })
    }
}
struct Desktop {
    access: accesskit_winit::Adapter,
    window: Arc<Window>,
    gpu: Option<Box<Gpu>>,
    text: Option<TextView>,
    visibility: Visibility,
    recovery: Recovery,
    view: Viewport,
    zoom: scale::Zoom,
    widgets: Widgets,
    clipboard: Clipboard,
    modifiers: ModifiersState,
    wake: Option<Instant>,
    next_poll: Instant,
    refresh: u64,
    submit_ns: u64,
}
impl Desktop {
    fn open(events: &ActiveEventLoop, title: &str, proxy: Proxy) -> Result<Self> {
        let window = Arc::new(
            events.create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_title(title)
                    .with_inner_size(LogicalSize::new(1040, 720))
                    .with_min_inner_size(scale::BASE),
            )?,
        );
        let access = accesskit_winit::Adapter::with_event_loop_proxy(events, &window, proxy);
        let size = window.inner_size();
        let zoom = scale::Zoom::default();
        let view = zoom.viewport(
            Size::new(size.width.max(1), size.height.max(1)),
            window.scale_factor() as f32,
        );
        let gpu = Gpu::open(&window)
            .map(Box::new)
            .map_err(|e| eprintln!("Graphics unavailable: {e}"))
            .ok();
        let clipboard = Clipboard::connect(window.clone());
        window.set_visible(true);
        window.request_redraw();
        Ok(Self {
            access,
            window,
            gpu,
            text: None,
            visibility: Visibility {
                empty: size.width == 0 || size.height == 0,
                ..Default::default()
            },
            recovery: Recovery::default(),
            view,
            zoom,
            clipboard,
            widgets: Widgets::default(),
            modifiers: ModifiersState::default(),
            wake: None,
            next_poll: Instant::now(),
            refresh: 0,
            submit_ns: 0,
        })
    }
    fn publish(&mut self, scratch: &Scratch) {
        self.refresh = self
            .window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .and_then(|rate| 1_000_000_000_000u64.checked_div(rate.into()))
            .unwrap_or_default();
        let size = self
            .window
            .outer_size()
            .to_logical::<u32>(self.window.scale_factor());
        let state = if self.window.fullscreen().is_some() {
            "fullscreen".to_string()
        } else {
            self.window.is_maximized().to_string()
        };
        scratch.window_state(state, format!("{}x{}", size.width, size.height));
    }
    fn set_viewport(&mut self, size: Size<u32>) {
        let next = self.zoom.viewport(size, self.window.scale_factor() as f32);
        self.widgets.rescale(&self.view, &next);
        self.view = next;
    }
    fn resize(&mut self) {
        let size = self.window.inner_size();
        self.visibility.empty = size.width == 0 || size.height == 0;
        if !self.visibility.drawable() {
            self.wake = None;
            return;
        }
        self.set_viewport(Size::new(size.width, size.height));
        if let Some(gpu) = &mut self.gpu
            && !gpu.fault.failed()
        {
            gpu.config.width = size.width;
            gpu.config.height = size.height;
            gpu.surface.configure(&gpu.device, &gpu.config);
        }
        self.window.request_redraw();
    }
    fn recover(&mut self, app: &mut Scratch, retry: bool) {
        // Drop every old swapchain reference before binding the same window.
        self.gpu = None;
        self.text = None;
        self.submit_ns = 0;
        self.wake = None;
        app.display_feedback(0);
        self.widgets.ime = Default::default();
        self.window.set_ime_allowed(false);
        if retry {
            match Gpu::open(&self.window) {
                Ok(gpu) => self.gpu = Some(Box::new(gpu)),
                Err(error) => eprintln!("Graphics recovery failed: {error}"),
            }
        }
        if self.gpu.is_none() {
            app.cancel_mic()
        }
        self.window.set_title(&app.title());
        self.window.request_redraw();
    }
    fn paint(&mut self, app: &mut Scratch) {
        if !self.visibility.drawable() {
            return;
        }
        if self.gpu.is_none() {
            self.wake = None;
            let result = (|| -> Result<()> {
                if self.text.is_none() {
                    self.text = Some(TextView::open(&self.window)?);
                }
                self.text
                    .as_mut()
                    .unwrap()
                    .paint(&self.window, &self.view, app)
            })();
            if result.is_err() {
                self.window
                    .set_title("H-next    Graphics unavailable    Esc Stop    Pause    F5 Retry");
            }
            self.read(app);
            return;
        }
        if let Err(e) = self.paint_gpu(app) {
            eprintln!("Graphics reset: {e}");
            let retry = self.recovery.rebuild(Instant::now());
            self.recover(app, retry);
        }
    }
    fn paint_gpu(&mut self, app: &mut Scratch) -> Result<()> {
        let gpu = self.gpu.as_mut().unwrap();
        if gpu.fault.failed() {
            return Err("graphics device lost".into());
        }
        let now = Instant::now();
        let redraw = self.widgets.input(
            app,
            &mut gpu.renderer,
            &self.view,
            &mut self.clipboard,
            Event::Window(window::Event::RedrawRequested(now)),
        );
        self.widgets
            .ime
            .sync(&self.window, self.view.scale_factor());
        if let Some(icon) = conversion::mouse_interaction(self.widgets.pointer) {
            self.window.set_cursor(icon)
        }
        self.wake = match redraw {
            window::RedrawRequest::NextFrame => Some(now),
            window::RedrawRequest::At(t) => Some(t),
            window::RedrawRequest::Wait => None,
        };
        let output = match gpu.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Outdated) => {
                self.resize();
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => {
                self.wake = Some(now + Duration::from_millis(40));
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        let acquired = Instant::now();
        app.refresh_stage();
        self.widgets.draw(app, &mut gpu.renderer, &self.view);
        let target = output.texture.create_view(&Default::default());
        gpu.renderer
            .present(Some(BACKGROUND), gpu.config.format, &target, &self.view);
        self.window.pre_present_notify();
        output.present();
        if gpu.fault.failed() {
            return Err("graphics device lost during submission".into());
        }
        app.caption_drawn(acquired.elapsed().as_nanos() as u64, self.refresh);
        self.read(app);
        // The next FIFO refresh is an estimate. Keep it separate from
        // measured CPU submission and from the speech delivery clock.
        let submit = (acquired.elapsed().as_nanos() as u64).min(20_000_000);
        self.submit_ns = (7 * self.submit_ns + submit) / 8;
        app.display_feedback(self.submit_ns + self.refresh / 2);
        #[cfg(feature = "media")]
        app.submitted();
        Ok(())
    }
    fn read(&mut self, app: &Scratch) {
        if self.widgets.reader.active {
            self.access.update_if_active(|| {
                self.widgets
                    .reader
                    .tree(app, self.widgets.focused.0.as_ref())
            });
        }
    }
}

struct App {
    proxy: Proxy,
    scratch: Scratch,
    desktop: Option<Desktop>,
    error: Option<Box<dyn std::error::Error>>,
}
impl ApplicationHandler<accesskit_winit::Event> for App {
    fn user_event(&mut self, _: &ActiveEventLoop, event: accesskit_winit::Event) {
        let Some(d) = &mut self.desktop else { return };
        if event.window_id != d.window.id() {
            return;
        }
        use accesskit_winit::WindowEvent::*;
        match event.window_event {
            InitialTreeRequested => d.widgets.reader.start(),
            AccessibilityDeactivated => d.widgets.reader = Default::default(),
            ActionRequested(action) => {
                if let Some(message) = d.widgets.reader.action(&self.scratch, &action) {
                    match message {
                        Input::Stop if d.gpu.is_none() => self.scratch.stop_from_recovery(),
                        Input::Pause if d.gpu.is_none() => self.scratch.pause_from_recovery(),
                        input => self.scratch.update(input),
                    }
                }
            }
        }
        d.window.request_redraw();
    }
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.desktop.is_none() {
            match Desktop::open(events, &self.scratch.title(), self.proxy.clone()) {
                Ok(mut d) => {
                    d.publish(&self.scratch);
                    self.desktop = Some(d)
                }
                Err(e) => {
                    self.error = Some(e);
                    events.exit();
                }
            }
        }
    }
    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(d) = &mut self.desktop else { return };
        d.access.process_event(&d.window, &event);
        match event {
            WindowEvent::DroppedFile(ref p) if d.gpu.is_some() => {
                #[cfg(feature = "media")]
                self.scratch.dropped(p.clone());
                #[cfg(not(feature = "media"))]
                self.scratch
                    .update(Input::Files(crate::scratch::files::Action::Drop(p.clone())));
                d.window.request_redraw();
                return;
            }
            WindowEvent::Focused(false) => self.scratch.cancel_mic(),
            WindowEvent::CloseRequested => {
                self.scratch.update(Input::Stop);
                events.exit();
                return;
            }
            WindowEvent::RedrawRequested => {
                d.paint(&mut self.scratch);
                return;
            }
            WindowEvent::Occluded(hidden) => {
                d.visibility.occluded = hidden;
                if hidden {
                    d.wake = None;
                } else {
                    self.scratch.tick();
                    d.resize();
                    d.publish(&self.scratch);
                }
                return;
            }
            WindowEvent::Moved(_) => d.publish(&self.scratch),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                d.resize();
                d.publish(&self.scratch)
            }
            WindowEvent::ModifiersChanged(m) => {
                d.modifiers = m.state();
                self.scratch
                    .modifier(d.modifiers.control_key() || d.modifiers.super_key());
            }
            WindowEvent::KeyboardInput { ref event, .. }
                if event.state.is_pressed() && !event.repeat =>
            {
                use iced_winit::winit::keyboard::{Key, NamedKey};
                if d.gpu.is_none() {
                    match event.logical_key {
                        Key::Named(NamedKey::F5) => d.recover(&mut self.scratch, true),
                        Key::Named(NamedKey::Escape) => self.scratch.stop_from_recovery(),
                        Key::Named(NamedKey::F8) => self.scratch.stop_signal(),
                        Key::Named(NamedKey::Pause) => self.scratch.pause_from_recovery(),
                        _ => return,
                    }
                    d.window.request_redraw();
                    return;
                }
                if !d.widgets.ime.composing
                    && d.zoom.handle(
                        &event.logical_key,
                        d.modifiers,
                        &d.view,
                        d.window.scale_factor() as f32,
                    )
                {
                    d.set_viewport(d.view.physical_size());
                    d.window.request_redraw();
                    return;
                }
                match event.logical_key {
                    Key::Named(NamedKey::F8) => self.scratch.stop_signal(),
                    Key::Named(NamedKey::F11) => {
                        let next = d
                            .window
                            .fullscreen()
                            .is_none()
                            .then_some(iced_winit::winit::window::Fullscreen::Borderless(None));
                        d.window.set_fullscreen(next);
                    }
                    Key::Named(NamedKey::Pause) => self.scratch.update(Input::Pause),
                    Key::Named(NamedKey::Escape) if !d.widgets.ime.composing => {
                        self.scratch.update(Input::Stop)
                    }
                    _ => (),
                }
            }
            _ => {}
        }
        if matches!(&event,WindowEvent::KeyboardInput{event,..} if event.repeat && matches!(event.logical_key,iced_winit::winit::keyboard::Key::Named(iced_winit::winit::keyboard::NamedKey::Enter)))
        {
            return;
        }
        if let Some(gpu) = &mut d.gpu
            && !gpu.fault.failed()
            && let Some(e) = conversion::window_event(event, d.view.scale_factor(), d.modifiers)
        {
            d.widgets.input(
                &mut self.scratch,
                &mut gpu.renderer,
                &d.view,
                &mut d.clipboard,
                e,
            );
            d.window.request_redraw();
        }
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let Some(d) = &mut self.desktop else { return };
        let now = Instant::now();
        let interval = d
            .visibility
            .poll(self.scratch.poll_interval(), d.gpu.is_none());
        if let Some(interval) = interval
            && (now >= d.next_poll || d.next_poll > now + interval)
        {
            d.next_poll = now + interval;
            self.scratch.tick();
            if d.visibility.drawable() {
                d.window.request_redraw();
            }
        }
        if !d.visibility.drawable() {
            d.wake = None;
        }
        if d.wake.is_some_and(|t| now >= t) {
            d.wake = None;
            d.window.request_redraw();
        }
        let poll = self.scratch.poll_interval().map(|_| d.next_poll);
        events.set_control_flow(
            d.wake
                .into_iter()
                .chain(poll)
                .min()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        );
    }
}

pub fn run() -> Result<()> {
    start(true)
}

pub fn run_scratch() -> Result<()> {
    start(false)
}
fn start(personal: bool) -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let path = if args.peek().is_some_and(|s| s == "--timing-log") {
        args.next();
        Some(
            args.next()
                .filter(|s| !s.trim().is_empty())
                .ok_or("Choose a new timing log path")?,
        )
    } else {
        None
    };
    let app = if personal {
        Scratch::profile(crate::profile::Profile::user(args)?)?
    } else {
        if args.next().is_some() {
            return Err("Unsupported scratch option".into());
        }
        Scratch::new()?
    };
    let log = path
        .map(|path| app.start_log(std::path::Path::new(&path)))
        .transpose()?;
    let result = launch(app);
    if let Some(log) = log {
        log.finish()?
    }
    result
}
fn launch(scratch: Scratch) -> Result<()> {
    let events = EventLoop::<accesskit_winit::Event>::with_user_event().build()?;
    let mut app = App {
        proxy: events.create_proxy(),
        scratch,
        desktop: None,
        error: None,
    };
    events.run_app(&mut app)?;
    if let Some(error) = app.error {
        return Err(error);
    }
    Ok(())
}
