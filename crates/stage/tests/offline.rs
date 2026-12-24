//! Fully synthetic call. No profile, device stream, live service or window.
use h_call::{
    audio::*,
    lane::*,
    media::Deck,
    speech::{Alignment, RATE, Stitch},
};
use serde_json::{Value, json};

const TEXT: &str = "Breathe in slowly";
const TICK: u64 = SECOND / 100;
const SIGNAL: Intent = Intent {
    id: 1,
    activation: 42,
    scene: None,
};

fn scenario(seed: u64) -> Vec<Value> {
    let mut lane = Lane::new(1);
    lane.activate(42);
    let mut deck = Deck::default();
    deck.play(0);
    let mut m = Mixer::new(RATE);
    let mut history = Presentation::default();
    let mut trace = vec![];
    let mut words = Stitch::default();
    let syllables = TEXT
        .split_whitespace()
        .enumerate()
        .map(|(i, w)| Alignment {
            characters: vec![w.into(), String::new()],
            character_start_times_seconds: vec![i as f64, i as f64 + 1.],
            character_end_times_seconds: vec![i as f64 + 1., i as f64 + 1.],
        })
        .collect::<Vec<_>>();
    let mut stream = None;
    let mut consumed = 0;
    let mut input = std::collections::VecDeque::<f32>::with_capacity(8000);
    let mut rng = seed;
    let mut dispatches = 0;
    let mut ready = 0;
    let mut seen = vec![];
    let mut cue = None;
    for tick in 0..6000 {
        let now = tick * TICK;
        let command = match tick {
            0 | 1600 | 3200 => {
                lane.enqueue(
                    tick,
                    1,
                    if tick == 1600 { &[SIGNAL] } else { &[] },
                    now + 10 * SECOND,
                )
                .unwrap();
                Some("guide")
            }
            50 => {
                lane.enqueue(2, 0, &[SIGNAL], 10 * SECOND).unwrap();
                Some("silent reply")
            }
            100 => {
                deck.pause(now);
                Some("pause")
            }
            180 => {
                lane.seek(deck.seek(now, 12 * SECOND));
                assert!(!deck.eligible(now, 0, 0));
                Some("seek")
            }
            250 => {
                deck.play(now);
                Some("resume video")
            }
            1720 => {
                lane.stop(Failure::Stop);
                assert!(m.pair.active());
                history.reset();
                stream = None;
                Some("stop")
            }
            1780 => {
                assert!(m.pair.active());
                m.pair.fade(1600);
                Some("stop tones")
            }
            4500 => {
                assert!(!m.pair.active());
                lane = Lane::new(2);
                Some("restart")
            }
            _ => None,
        };
        lane.advance(now);
        if let Some(a) = lane.dispatch(now, |_| Ok::<_, ()>(())).unwrap() {
            assert_eq!(a.batch.turn, 2);
            assert!(now >= ready && ready > 3 * SECOND);
            assert!(m.pair.tune([130., 137.], 0.15, 1600, RATE));
            assert!(lane.observe(a, true));
            dispatches += 1;
        }
        let mut pcm = [[0.; 2]; 320];
        let mut span = None;
        if let Some(clip) = lane.current() {
            if stream.as_ref().is_none_or(|s: &Speech| s.clip != clip) {
                stream = Some(Speech::new(clip, RATE));
                consumed = 0;
                input.clear();
                words = Stitch::default();
            }
            if consumed < 96000 {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let produced = words.frames() as usize;
                // Irregular, little-endian fixture packets, 250 ms high water.
                // Starvation pauses delivery without throwing away buffered samples.
                if produced < 96000 && !(60..105).contains(&tick) {
                    let n = (200 + ((rng >> 32) % 300) as usize)
                        .min(8000 - input.len())
                        .min(96000 - produced);
                    if n > 0 {
                        let alignment = syllables
                            .get(produced / 32000)
                            .filter(|_| produced.is_multiple_of(32000));
                        let packet = [0, 8].repeat(n);
                        input.extend(words.packet(&packet, None, alignment).unwrap());
                        // Force a packet boundary at every next word, even when
                        // a PCM packet crosses that boundary.
                        if produced / 32000 != (produced + n - 1) / 32000 {
                            words
                                .packet(&[], None, syllables.get(produced / 32000 + 1))
                                .unwrap();
                        }
                        if words.frames() == 96000 {
                            words.seal().unwrap();
                        }
                    }
                }
                let count = input.len().min(pcm.len());
                let data = &input.make_contiguous()[..count];
                let s = m
                    .render(
                        &mut pcm,
                        now + 2 * TICK,
                        Some((stream.as_mut().unwrap(), data, 1000)),
                    )
                    .unwrap();
                input.drain(..count);
                consumed += count;
                assert!(history.push(s, now));
                if consumed == 96000 {
                    ready = s.end_ns();
                    assert!(lane.submitted(clip, ready));
                }
                span = Some(s);
            }
        }
        if span.is_none() {
            m.render(&mut pcm, now + 2 * TICK, None);
        }
        if tick == 1000 {
            assert!(pcm.iter().any(|f| f[0] != f[1]))
        }
        if tick == 1720 {
            assert!(pcm.iter().any(|f| f[0] != f[1]));
        }
        if tick == 1790 {
            assert!(pcm.iter().all(|f| *f == [0.; 2]))
        }
        if tick == 179 {
            assert_eq!(deck.position(now), SECOND)
        }
        let position = history.at(now);
        // The UI stalls for half a second. Resume at the current cue.
        if !(90..140).contains(&tick) {
            cue = position
                .and_then(|(_, frame)| words.cue(frame))
                .map(str::to_owned);
            if let Some(text) = &cue
                && seen.last() != Some(text)
            {
                seen.push(text.clone())
            }
        }
        trace.push(
            json!({"ns":now,"command":command,"video_ns":deck.position(now),
            "generation":deck.generation(),"span":span,"cue":cue,"position":position,
            "events":lane.events().collect::<Vec<_>>(),"signal":m.pair.active()}),
        );
    }
    assert_eq!(dispatches, 1);
    assert!(lane.idle() && !m.pair.active());
    assert_eq!(&seen[..3], ["Breathe", "in", "slowly"]);
    assert_eq!(&seen[seen.len() - 3..], ["Breathe", "in", "slowly"]);
    trace
}

#[test]
fn minute_replays_exactly() {
    let trace = scenario(417);
    assert!(trace == scenario(417), "seed 417 replay diverged");
    if std::env::var_os("H_NEXT_SAVE_TRACE").is_some() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::create_dir_all(&dir).unwrap();
        let rows = trace
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(dir.join("offline-417.jsonl"), rows).unwrap();
    }
}

#[cfg(feature = "media")]
#[test]
#[ignore = "requires native FFmpeg and GPU"]
fn video_seek_and_caption_pixels() {
    use iced_wgpu::{
        Engine, Renderer,
        core::{Color, Font, Pixels, Size},
        graphics, wgpu,
    };
    use std::io::Write;
    let trace = scenario(417);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("call.y4m");
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(b"YUV4MPEG2 W64 H36 F1:1 Ip A1:1 C420jpeg\n")
        .unwrap();
    for second in 0..72 {
        file.write_all(b"FRAME\n").unwrap();
        file.write_all(&[32 + second * 2; 2304]).unwrap();
        file.write_all(&[128; 1152]).unwrap();
    }
    drop(file);
    let worker = std::thread::spawn(move || {
        [1, 12, 1].map(|s| h_stage::video::read_fixture(&path, s).unwrap())
    });
    let [first, seek, back] = worker.join().unwrap();
    assert_eq!(
        seek.pts_seconds as u64,
        trace[200]["video_ns"].as_u64().unwrap() / SECOND
    );
    assert_eq!(first.pts_seconds, back.pts_seconds);

    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let engine = Engine::new(
        &adapter,
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        None,
        graphics::Shell::headless(),
    );
    let mut renderer = Renderer::new(engine, Font::DEFAULT, Pixels(22.));
    let view = graphics::Viewport::with_physical_size(Size::new(384, 216), 1.);
    let mut draw = |picture, time, cue: &str| {
        h_stage::draw(&mut renderer, view.logical_size(), picture, time, cue);
        renderer.screenshot(&view, Color::BLACK)
    };
    let before = draw(first, 0., "");
    let after = draw(seek.clone(), 0., "");
    let moving = draw(seek.clone(), 2., "");
    let highlighted = draw(seek, 2., trace[200]["cue"].as_str().unwrap());
    assert!(
        draw(back, 0., "") == before,
        "returning to the same video frame left stale pixels"
    );
    assert!(after[0] > before[0]);
    assert!(moving != after, "mist remained still");
    assert!(
        highlighted
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 220)
            .count()
            > 30
    );
    assert!(!moving.as_chunks::<4>().0.iter().any(|p| p[0] > 220));
}
