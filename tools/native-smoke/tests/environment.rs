//! Dependency checks only. No app profile, window, input or output stream.

use iced_wgpu::core::{Color, Font, Pixels, Point, Rectangle, Size, text};
use iced_wgpu::{Engine, Renderer, graphics, wgpu};
use iced_winit::{conversion, winit};

#[test]
fn sqlite_trigram_search() -> rusqlite::Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch(
        "CREATE VIRTUAL TABLE sample USING fts5(body, tokenize='trigram');
         INSERT INTO sample VALUES ('captions'), ('audio');",
    )?;
    let hit: String = db.query_row(
        "SELECT body FROM sample WHERE sample MATCH 'ptio'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(hit, "captions");
    Ok(())
}

#[test]
fn winit_coordinates_match_iced() {
    let physical = winit::dpi::PhysicalPosition::new(60., 30.);
    let point: Point = conversion::cursor_position(physical, 1.5);
    assert_eq!(point, Point::new(40., 20.));
}

#[test]
fn audio_backend_is_available() {
    let hosts = cpal::available_hosts();
    println!("CPAL hosts: {hosts:?}");
    #[cfg(windows)]
    assert!(hosts.contains(&cpal::HostId::Wasapi));
    assert!(!hosts.is_empty());
}

#[test]
#[ignore = "requires a graphics adapter and system fonts"]
fn offscreen_text() {
    use text::Renderer as _;

    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .expect("wgpu adapter");
    let info = adapter.get_info();
    println!("wgpu: {} ({:?})", info.name, info.backend);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default())).expect("wgpu device");
    let engine = Engine::new(
        &adapter,
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        None,
        graphics::Shell::headless(),
    );
    let mut renderer = Renderer::new(engine, Font::DEFAULT, Pixels(20.));
    let viewport = graphics::Viewport::with_physical_size(Size::new(192, 48), 1.);
    let bounds = viewport.logical_size();
    renderer.fill_text(
        text::Text {
            content: "Caption 01".into(),
            bounds,
            size: Pixels(20.),
            line_height: text::LineHeight::default(),
            font: Font::DEFAULT,
            align_x: text::Alignment::Left,
            align_y: iced_wgpu::core::alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        },
        Point::ORIGIN,
        Color::WHITE,
        Rectangle::with_size(bounds),
    );
    let rgba = renderer.screenshot(&viewport, Color::BLACK);
    assert_eq!(rgba.len(), 192 * 48 * 4);
    let (pixels, _) = rgba.as_chunks::<4>();
    assert!(pixels.iter().any(|p| p[0] > 128), "no text pixels");
    assert!(pixels.contains(&[0, 0, 0, 255]), "no background");
}

#[cfg(feature = "media")]
#[test]
fn ffmpeg_runtime_matches_header_majors() {
    use ffmpeg_sys_next as ff;

    // SAFETY: these version queries take no pointers and require no initialization.
    let libraries = unsafe {
        [
            ("avutil", ff::avutil_version(), ff::LIBAVUTIL_VERSION_MAJOR),
            (
                "avcodec",
                ff::avcodec_version(),
                ff::LIBAVCODEC_VERSION_MAJOR,
            ),
            (
                "avformat",
                ff::avformat_version(),
                ff::LIBAVFORMAT_VERSION_MAJOR,
            ),
            (
                "swscale",
                ff::swscale_version(),
                ff::LIBSWSCALE_VERSION_MAJOR,
            ),
            (
                "swresample",
                ff::swresample_version(),
                ff::LIBSWRESAMPLE_VERSION_MAJOR,
            ),
        ]
    };
    for (name, runtime, header) in libraries {
        assert_eq!(runtime >> 16, header as u32, "{name} ABI mismatch");
    }
}
