use super::*;
use std::time::{Duration, Instant};
fn wait_for(app: &mut Scratch, condition: impl Fn(&Scratch) -> bool) {
    let start = Instant::now();
    while !condition(app) {
        app.tick();
        assert!(
            start.elapsed() < Duration::from_secs(4),
            "{} {:?}",
            app.active.status,
            app.state.media.decks[0].error
        );
        std::thread::sleep(Duration::from_millis(4));
    }
}
fn video(path: &Path) -> Result<()> {
    let mut data = b"YUV4MPEG2 W32 H18 F1:1 Ip A1:1 C420jpeg\n".to_vec();
    for t in 0..8 {
        data.extend(b"FRAME\n");
        for y in 0..18 {
            data.extend([38 + y * 8 + t; 32]);
        }
        data.extend([148; 16 * 9]);
        data.extend([113; 16 * 9]);
    }
    std::fs::write(path, data)?;
    Ok(())
}
#[test]
fn submitted_source_only_and_invalidate_tap_on_seek_or_switch() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("movie.y4m");
    video(&path)?;
    let mut app = Scratch::new()?;
    app.dropped(path);
    wait_for(&mut app, |v| v.state.media.picture.is_some());
    app.media_control(Control::Apply(Command::Pause))?;
    assert!(app.media_control(Control::Capture).is_err());
    assert!(app.video_controls().is_some());
    app.submitted();
    assert!(app.media.submitted.is_some());
    app.media_control(Control::Scrub(VIDEO, Command::Offset(-310)))?;
    assert_eq!(app.offset_bar().1, -310);
    assert_eq!(app.state.media.decks[VIDEO].offset, 0);
    app.media_control(Control::OpenPlayer(LISTENING))?;
    app.submitted();
    assert!(app.media_control(Control::Capture).is_err());
    app.media_control(Control::Tab(VIDEO))?;
    app.media_control(Control::Release(VIDEO))?;
    assert_eq!(app.offset_bar().1, 0);
    app.media_control(Control::Scrub(VIDEO, Command::Offset(270)))?;
    app.media_control(Control::Release(VIDEO))?;
    assert_eq!(app.state.media.decks[VIDEO].offset, 270);
    app.submitted();
    app.media_control(Control::Revoke)?;
    assert!(app.state.media.grant.is_none());
    app.settings(crate::scratch::settings::Control::Toggle)?;
    app.submitted();
    assert!(app.media_control(Control::Capture).is_err());
    app.settings(crate::scratch::settings::Control::Toggle)?;
    app.submitted();
    app.media_control(Control::Capture)?;
    wait_for(&mut app, |v| v.media.attached.is_some());
    app.media_control(Control::Apply(Command::Seek(4_000_000)))?;
    assert!(app.handle(Input::Send).is_err());
    assert!(app.active.deck.is_empty());
    app.media_control(Control::Unshare)?;
    wait_for(&mut app, |v| {
        v.state
            .media
            .picture
            .as_ref()
            .is_some_and(|p| p.pts_us == 4_000_000)
    });
    app.submitted();
    app.media_control(Control::Capture)?;
    wait_for(&mut app, |v| v.media.attached.is_some());
    app.handle(Input::Send)?;
    let id = app.active.deck[0].user.unwrap();
    assert_eq!(app.db.run(move |h| h.db.attachments(id))?.len(), 1);
    app.handle(Input::Stop)?;
    app.media_control(Control::Capture)?;
    app.handle(Input::NewCall)?;
    assert!(app.media.attached.is_none());
    assert!(!app.media.working());
    assert!(app.state.media.picture.is_none());
    assert!(app.state.media.decks[0].labels.is_empty());
    Ok(())
}
fn silence(path: &Path) -> Result<()> {
    // Two seconds of silent 8 kHz mono PCM.
    let mut wav = b"RIFF".to_vec();
    wav.extend(32_036u32.to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(8_000u32.to_le_bytes());
    wav.extend(16_000u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(32_000u32.to_le_bytes());
    wav.resize(32_044, 0);
    std::fs::write(path, wav)?;
    Ok(())
}
#[test]
fn stage_controls_target_their_source_and_commit_one_seek_on_release() -> Result<()> {
    use Control::*;
    let root = tempfile::tempdir()?;
    let path = root.path().join("silence.wav");
    silence(&path)?;
    let mut app = Scratch::new()?;
    assert!(app.video_controls().is_none());
    assert!(app.listening_controls().is_none());
    assert!(app.listening_seek().is_none());
    let _output = app.db.run(|h| Ok(h.fake_output()))?;
    app.media_control(At(LISTENING, Command::Load(vec![path.clone(), path], true)))?;
    wait_for(&mut app, |a| a.listening_seek().is_some());
    app.media_control(At(LISTENING, Command::Pause))?;
    assert!(app.listening_controls().is_some());
    app.media_control(Playlist)?;
    assert!(app.playlist_open());
    app.media_control(OpenPlayer(2))?;
    assert!(!app.playlist_open());
    app.media_control(Panel)?;
    app.media_control(At(LISTENING, Command::Mute(true)))?;
    assert_eq!(app.media.slot, 2);
    assert!(app.state.media.decks[LISTENING].muted);
    assert!(!app.state.media.decks[2].muted);
    app.media_control(Scrub(LISTENING, Command::Seek(500_000)))?;
    assert_eq!(app.position(LISTENING), 500_000);
    assert_eq!(app.state.media.decks[LISTENING].position, 0);
    app.cancel_media_drag();
    app.media_control(Release(LISTENING))?;
    assert_eq!(app.position(LISTENING), 0);
    app.media_control(Scrub(LISTENING, Command::Seek(900_000)))?;
    app.media_control(Release(LISTENING))?;
    let music = &app.state.media.decks[LISTENING];
    assert_eq!(music.position, 900_000);
    assert!(!music.running);
    assert_eq!(app.state.media.decks[2].position, 0);
    // A source change on the controller can precede the next UI poll.
    let pending = Listening(music.labels.clone(), music.index, Command::Remove(1));
    app.media_control(Scrub(LISTENING, Command::Seek(1_500_000)))?;
    let call = app.active.call;
    app.db
        .run(move |h| h.media(call, LISTENING, Command::Next))?;
    app.media_control(Release(LISTENING))?;
    app.media_control(pending)?;
    let next = &app.db.snapshot().media.decks[LISTENING];
    assert_eq!(next.labels.len(), 2);
    assert_eq!(next.index, 1);
    assert_eq!(next.position, 0);
    app.media_control(At(LISTENING, Command::Clear))?;
    assert!(app.listening_controls().is_none());
    assert!(app.listening_seek().is_none());
    Ok(())
}
#[test]
fn playlist_requires_review_skips_remote_entries_and_never_follows_nested_lists() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("list.m3u8");
    std::fs::write(
        &path,
        "#EXTM3U\n./A.wav\nhttps://example.invalid/b.mp4\nmore.m3u8\n B.wav\n",
    )?;
    let Ready::Playlist(list) = read(path, true)? else {
        panic!()
    };
    assert_eq!(list.ignored, 2);
    assert_eq!(list.files.len(), 2);
    assert_eq!(list.files[1], folder.path().join("B.wav"));
    Ok(())
}

#[test]
#[ignore = "offscreen GPU, synthetic files, fake sound output, no OS window"]
fn offscreen_player_controls() -> Result<()> {
    use crate::window::probe::Display;
    use Control::*;
    use h_call::store::{Line, Role};
    use iced_wgpu::core::{Event, Point, Size, mouse};
    let root = tempfile::tempdir()?;
    let film = root.path().join("Window light.y4m");
    video(&film)?;
    let mut tracks = vec![];
    for name in [
        "Daybreak",
        "Drift",
        "Quiet afternoon",
        "Breeze",
        "Evening walk",
        "Nightfall",
        "Rest",
        "Blue hour",
        "Shoreline",
        "Interlude",
        "Waterline",
        "Coda",
    ] {
        let path = root.path().join(format!("{name}.wav"));
        silence(&path)?;
        tracks.push(path);
    }
    for (width, height) in [(820u32, 560u32), (1280, 760)] {
        let mut display = Display::new(width, height);
        let mut app = Scratch::new()?;
        let w = width as f32;
        let h = height as f32;
        app.viewport(Size::new(w, h));
        let call = app.active.call;
        let reply = app.db.run(move |h| {
            let line = |role, text| Line {
                role,
                text,
                name: "Companion",
                speaker: None,
                stamp: 1,
            };
            h.db.append(call, line(Role::User, "I need a moment."))?;
            h.db.append(call, line(Role::Assistant, "I'm here."))?;
            h.db.append(call, line(Role::User, "Can we slow down?"))?;
            h.db.append(call, line(Role::Assistant, "Of course. Take a minute."))
        })?;
        app.refresh(reply)?;
        app.handle(Input::Compose("I can hear it now.".into()))?;
        let _output = app.db.run(|h| Ok(h.fake_output()))?;
        app.media_control(At(LISTENING, Command::Load(tracks.clone(), true)))?;
        wait_for(&mut app, |a| a.listening_seek().is_some());
        app.media_control(At(LISTENING, Command::Pause))?;
        let paint = |display: &mut Display, app: &mut Scratch, label: &str| {
            let name = format!("ui-player-{width}-{label}");
            let rgba = display.frame(app, Instant::now(), &name);
            if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
                let file =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/{name}.png"));
                image::save_buffer(file, &rgba, width, height, image::ColorType::Rgba8).unwrap();
            }
            rgba
        };
        app.chrome.welcome();
        paint(&mut display, &mut app, "audio");
        app.media_control(Playlist)?;
        paint(&mut display, &mut app, "songs");
        app.media_control(Playlist)?;
        app.dropped(film.clone());
        wait_for(&mut app, |a| a.state.media.picture.is_some());
        app.media_control(At(VIDEO, Command::Pause))?;
        let video_at = app.position(VIDEO);
        let pointer = |x, y| {
            Event::Mouse(mouse::Event::CursorMoved {
                position: Point::new(x, y),
            })
        };
        let press = || Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = || Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        app.chrome.welcome();
        let stage = paint(&mut display, &mut app, "stage");
        // The title reveals on hover and pins on click. The clock
        // changes its own readout without changing playback.
        display.input(&mut app, pointer(48., h - 46.));
        assert!(app.playlist_open() && !app.media.playlist);
        display.input(&mut app, pointer(w / 2., h / 2.));
        assert!(!app.playlist_open());
        for event in [
            pointer(206., h - 46.),
            press(),
            release(),
            pointer(48., h - 46.),
            press(),
            release(),
            pointer(w / 2., h / 2.),
        ] {
            display.input(&mut app, event);
        }
        assert!(app.playlist_open());
        assert!(app.media.remaining[LISTENING] && app.media.playlist);
        let playlist = paint(&mut display, &mut app, "playlist");
        assert!(playlist != stage);
        display.input(&mut app, pointer(66., h - 126.));
        for _ in 0..3 {
            display.input(
                &mut app,
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0., y: 6. },
                }),
            );
        }
        assert_eq!(app.media.playlist_scroll, usize::from(height == 560));
        assert_eq!(app.shown(), Some(reply));
        // The last entry is at the top, outside the initial set of rows.
        // Removing it through the scrolled view must leave track 1 pinned.
        let top = h - 46. - (h * 0.38 / 21.).floor().min(11.) * 21.;
        for event in [
            pointer(58., top),
            press(),
            pointer(0., 0.),
            release(),
            pointer(58., top),
            press(),
            pointer(298., top),
            Event::Window(iced_wgpu::core::window::Event::Unfocused),
            release(),
        ] {
            display.input(&mut app, event);
        }
        assert_eq!(app.state.media.decks[LISTENING].labels.len(), tracks.len());
        for event in [pointer(58., top), press(), pointer(298., top), release()] {
            display.input(&mut app, event);
        }
        let music = &app.state.media.decks[LISTENING];
        assert_eq!(music.index, 0);
        assert_eq!(music.labels.len(), tracks.len() - 1);
        assert_eq!(music.labels.last().unwrap(), "Waterline.wav");
        // Drag the second upcoming song onto the title. The current
        // item stays pinned and the visible queue plays upwards.
        for event in [
            pointer(58., h - 88.),
            press(),
            pointer(58., h - 46.),
            release(),
        ] {
            display.input(&mut app, event);
        }
        let music = &app.state.media.decks[LISTENING];
        assert_eq!(music.index, 0);
        assert_eq!(music.labels[1], "Quiet afternoon.wav");
        assert_eq!(music.labels[2], "Drift.wav");
        app.escape();
        assert!(!app.playlist_open());
        assert_eq!(app.media.playlist_scroll, 0);
        // The two-pixel resting line has a taller target. Keep the gesture
        // even when the cursor leaves it and crosses other controls.
        for event in [pointer(w / 4., h - 7.), press(), pointer(w * 0.75, h - 86.)] {
            display.input(&mut app, event);
        }
        assert_eq!(app.position(LISTENING), 1_500_000);
        assert_eq!(app.state.media.decks[LISTENING].position, 0);
        display.input(&mut app, release());
        assert_eq!(app.state.media.decks[LISTENING].position, 1_500_000);
        assert_eq!(app.position(VIDEO), video_at);
        display.input(&mut app, pointer(w / 2., h / 2.));
        let sought = paint(&mut display, &mut app, "seek");
        let bottom = &sought[((height - 1) * width * 4) as usize..];
        let head = width as usize * 2;
        assert!(bottom[head + 1] > 190 && bottom[head + 2] > 170);
        // Hover volume, then move the slider outside its hit region and
        // back. Neither video nor the selected conversation should move.
        for event in [
            pointer(138., h - 24.),
            pointer(163., h - 24.),
            press(),
            pointer(285., h - 24.),
            pointer(186., h - 24.),
            release(),
        ] {
            display.input(&mut app, event);
        }
        assert_eq!(app.state.media.decks[LISTENING].volume, 500);
        assert_eq!(app.position(VIDEO), video_at);
        assert_eq!(app.shown(), Some(reply));
        app.media_control(OpenPlayer(VIDEO))?;
        let video = paint(&mut display, &mut app, "video");
        app.submitted();
        assert!(app.media.submitted.is_some());
        app.media_control(Tab(LISTENING))?;
        let music = paint(&mut display, &mut app, "listening");
        assert!(video != music && video != stage && music != stage);
        app.submitted();
        assert!(app.media.submitted.is_none());
        assert!(app.state.media.grant.is_none() && app.media.attached.is_none());
        app.handle(Input::ReturnToStage)?;
        assert_eq!(app.shown(), Some(reply));
        assert_eq!(app.composed(), "I can hear it now.");
        // On the narrowest stage the listening deck occupies part of
        // the composer row. Both the live and next model must still fit.
        app.handle(Input::Pause)?;
        app.handle(Input::Send)?;
        app.handle(Input::Compose("One more thing".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Script(true))?;
        assert_eq!(app.state.steer_target.as_ref(), "script / A");
        assert_eq!(app.active.plan.route.model, "B");
        assert!(app.queued());
        paint(&mut display, &mut app, "steer");
        app.handle(Input::Stop)?;
        assert_eq!(app.composed(), "One more thing");
    }
    Ok(())
}
