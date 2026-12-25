//! Keep the model and speaker out of this measurement. Two cached silent
//! recordings have known 250 ms word boundaries. Track those samples through
//! the production stretcher, fake device, snapshot and submitted GPU frame.
//! This measures the software path, not a monitor or acoustic latency.
#[cfg(feature = "media")]
mod movie;
use super::*;
use crate::{
    output::Fake,
    secrets::Secret,
    window::probe::{Display, PERIOD_NS},
};
use h_call::{
    audio::SECOND,
    playback::Recording,
    speech::{Alignment, RATE},
};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

const COUNT: usize = 96;
// The first sentence break after the splitter's 60-word target.
// Only these two independent entries exist in the cache. A single
// recording would hide latency and drift at the interior request seam.
const CUT: usize = 62;
const WORD: u64 = RATE as u64 / 4;
const INTERIOR: u64 = RATE as u64 * 11 / 100;
const FRAMES: u64 = COUNT as u64 * WORD;
const DELAY: u64 = 25_000_000;
type Starts = BTreeMap<(u64, usize), u64>;

fn call() -> Result<(Scratch, Vec<usize>, Fake)> {
    let mut app = Scratch::new()?;
    let mut text = String::new();
    let mut starts = vec![];
    let mut tracks = [Alignment::default(), Alignment::default()];
    for i in 0..COUNT {
        let word = [
            "Steady", "in.", "One,", "two,", "three,", "four.", "Now", "out.",
        ][i % 8];
        if i != 0 {
            text.push(' ')
        }
        starts.push(text.len());
        text.push_str(word);
        let (track, local) = if i < CUT {
            (&mut tracks[0], i)
        } else {
            (&mut tracks[1], i - CUT)
        };
        let start = local as f64 / 4.;
        if local != 0 {
            track.characters.push(" ".into());
            track.character_start_times_seconds.push(start - 0.03);
            track.character_end_times_seconds.push(start);
        }
        // The first glyph takes half of every word regardless of spelling.
        // This distinguishes a measured sweep from a uniform byte animation.
        let at = |n: usize| {
            if n == 0 {
                start
            } else {
                start + 0.11 + 0.11 * ((n - 1) as f64) / (word.len() - 1) as f64
            }
        };
        for (n, c) in word.chars().enumerate() {
            track.characters.push(c.to_string());
            track.character_start_times_seconds.push(at(n));
            track.character_end_times_seconds.push(at(n + 1));
        }
    }
    let second = starts[CUT];
    let call = app.active.call;
    let id = app.db.run(move |h| {
        let cfg = crate::eleven::Settings {
            voice: "synthetic".into(),
            enabled: true,
            ..Default::default()
        };
        let prior = &text[..second - 1];
        let keys = [
            (cfg.synthesis(prior, None), CUT),
            (cfg.synthesis(&text[second..], Some(prior)), COUNT - CUT),
        ];
        h.set_voice(cfg, Secret::new("fixture".into()))?;
        h.mute();
        for ((key, count), track) in keys.into_iter().zip(tracks) {
            let record = Recording {
                pcm: vec![0; count * WORD as usize * 2],
                alignment: vec![track],
            };
            assert!(h.db.cache_speech(&key, &record, 2 * 1024 * 1024)?);
        }
        h.db.append(
            call,
            Line {
                role: Role::Assistant,
                text: &text,
                name: "Guide",
                speaker: Some("guide"),
                stamp: 10,
            },
        )
    })?;
    app.refresh(id)?;
    let fake = app
        .db
        .run(|h| Ok(h.fixture_speech("invalid://offline".into())))?;
    Ok((app, starts, fake))
}

fn until(t: Instant) {
    if let Some(wait) = t.checked_duration_since(Instant::now()) {
        thread::sleep(wait)
    }
}
#[derive(Default)]
struct Measurements {
    audio: Starts,
    interior: Starts,
    callback: Vec<u64>,
    wake: Vec<u64>,
    over_period: usize,
    worst: (u64, u64, u64, Option<u64>),
    cycles: Vec<u64>,
    underruns: usize,
    clips: usize,
    startup: Vec<u64>,
}
// Diagnostic only. Query outside the path under measurement and never
// convert cycles to time. The callback period is measured on the wall.
#[cfg(windows)]
fn cycles() -> Option<u64> {
    use windows_sys::Win32::System::{
        Threading::GetCurrentThread, WindowsProgramming::QueryThreadCycleTime,
    };
    let mut result = 0;
    // SAFETY: use this thread's pseudo handle and a writable u64.
    (unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut result) } != 0).then_some(result)
}
#[cfg(not(windows))]
fn cycles() -> Option<u64> {
    None
}

fn playback(mut fake: Fake, start: Instant, run: Duration, done: &AtomicBool) -> Measurements {
    let mut data = Measurements::default();
    let mut last = (0u64, 0u64);
    let mut buffer = [0.; 960];
    let mut next = start;
    while !done.load(Ordering::Acquire) && start.elapsed() < run + Duration::from_secs(1) {
        until(next);
        let time = fake.1 + DELAY;
        let prior = cycles();
        let before = Instant::now();
        fake.write(&mut buffer, DELAY);
        let end = Instant::now();
        let charged = cycles().zip(prior).and_then(|(b, a)| b.checked_sub(a));
        let wake = before.saturating_duration_since(next).as_nanos() as u64;
        let cost = (end - before).as_nanos() as u64;
        data.callback.push(cost);
        data.wake.push(wake);
        data.cycles.extend(charged);
        if cost > data.worst.0 {
            data.worst = (cost, wake, (before - start).as_millis() as u64, charged);
        }
        if cost >= 10_000_000 {
            data.over_period += 1;
        }
        next += Duration::from_millis(10);
        assert!(buffer.iter().all(|v| *v == 0.));
        let (epoch, to, n) = fake.voice_span();
        if last.0 != epoch && last.1 > 0 {
            assert_eq!(
                last.1, FRAMES,
                "replay cut or device clock reset before the end"
            );
        }
        assert!(to <= FRAMES);
        let from = if last.0 == epoch { last.1 } else { 0 };
        if from > 0 && to < FRAMES && n < 480 {
            data.underruns += 1
        }
        if from == 0 && to > 0 {
            let ready = fake
                .ready_time(epoch)
                .expect("source start must have usable PCM and timing");
            data.startup
                .push(time.checked_sub(ready).expect("negative warmup"));
            data.clips += 1
        }
        for i in from.div_ceil(WORD)..to.div_ceil(WORD) {
            let offset = (i * WORD - from) * n as u64 * SECOND / (to - from) / 48_000;
            assert!(
                data.audio
                    .insert((epoch, i as usize), time + offset)
                    .is_none()
            );
        }
        let word = (from.saturating_sub(INTERIOR)).div_ceil(WORD);
        let at = word * WORD + INTERIOR;
        if (from..to).contains(&at) {
            let offset = (at - from) * n as u64 * SECOND / (to - from) / 48_000;
            assert!(
                data.interior
                    .insert((epoch, word as usize), time + offset)
                    .is_none()
            );
        }
        last = (epoch, to);
    }
    data
}
#[cfg(windows)]
fn footprint() {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: size,
        ..Default::default()
    };
    // The extended structure has the base counters at its start, and
    // belongs to this call. The pseudo handle needs no cleanup.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut memory).cast(), size) } != 0
    {
        eprintln!(
            "Test process · private {} MiB, working set {} MiB, peak working set {} MiB",
            memory.PrivateUsage >> 20,
            memory.WorkingSetSize >> 20,
            memory.PeakWorkingSetSize >> 20
        );
    }
}
fn stats(values: &mut [u64], what: &str) {
    if values.is_empty() {
        return;
    }
    values.sort_unstable();
    let micros = |p: usize| values[((p * values.len()) / 100).min(values.len() - 1)] / 1000;
    eprintln!(
        "{what} · n {}  p50 {} μs  p95 {} μs  p99 {} μs  max {} μs",
        values.len(),
        micros(50),
        micros(95),
        micros(99),
        micros(100)
    );
}
/// Keep only the two draws around the first frame of each word. Aggregate
/// GPU and callback maxima alone cannot explain which work delayed a cue.
#[derive(Clone, Copy, Default)]
struct Draw {
    target: u64,
    presented: u64,
    prepare: u64,
    widgets: u64,
    submit: u64,
    wait: u64,
    cycles: Option<u64>,
}
impl Draw {
    fn report(self, label: &str, reference: u64) {
        let offset = |at: u64| (at as i64 - reference as i64) / 1000;
        let cycles = self
            .cycles
            .map_or_else(String::new, |c| format!(", thread cycles {c}"));
        eprintln!(
            "{label} (µs) · target {:+}, presentation {:+}, prepare {}, widgets {}, submit {}, wait after submit {}{cycles}",
            offset(self.target),
            offset(self.presented),
            self.prepare / 1000,
            self.widgets / 1000,
            self.submit / 1000,
            self.wait / 1000
        );
    }
}

#[test]
#[ignore = "offscreen Windows timing with a fake device"]
fn sustained_caption_presentation() -> Result<()> {
    let seconds = std::env::var("H_NEXT_TIMING_SECS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(3u64)
        .clamp(3, 3600);
    let run = Duration::from_secs(seconds);
    #[cfg(feature = "media")]
    let mut movie = movie::Movie::generate()?;
    #[cfg(feature = "media")]
    let (width, height) = movie.viewport();
    #[cfg(not(feature = "media"))]
    let (width, height) = (1920, 1080);
    let mut screen = Display::new(width, height);
    let (mut app, words, mut fake) = call()?;

    let mut displayed = BTreeMap::new();
    let mut previous = Draw::default();
    let mut slowest = (0, Draw::default());
    let mut accents = Starts::new();
    let mut last_seen = BTreeMap::new();
    let mut frames = vec![];
    let mut missed = 0usize;
    let mut restarts = 0;
    let mut stall = None;
    #[cfg(feature = "media")]
    movie.begin(&mut app)?;
    let mut report = 60;
    let done = AtomicBool::new(false);
    let start = Instant::now();
    // Align callback timestamps to the engine. Profile and movie setup may
    // take measurable time even when the fake device has not started yet.
    let origin = app.db.display_target();
    fake.1 = origin;
    let mut data = thread::scope(|scope| -> Result<_> {
        let task = scope.spawn(|| playback(fake, start, run, &done));
        struct Finish<'a>(&'a AtomicBool);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release)
            }
        }
        let _finish = Finish(&done);
        let mut next = start;
        while start.elapsed() < run {
            until(next);
            let now = Instant::now();
            if now >= next + Duration::from_nanos(PERIOD_NS) {
                missed += 1;
                next = now;
            }
            next += Duration::from_nanos(PERIOD_NS);
            app.poll()?;
            if !app.running() {
                if restarts > 0 {
                    assert!(app.state.status.is_empty(), "{}", app.state.status);
                }
                let (tempo, pitch) = [(1000, 1000), (800, 950), (1250, 1050)][restarts % 3];
                app.handle(Input::Sound(sound::Control::Level(2, tempo)))?;
                app.handle(Input::Sound(sound::Control::Level(3, pitch)))?;
                app.handle(Input::Replay)?;
                restarts += 1;
            }
            let sampled = app.db.display_target();
            app.refresh_stage();
            #[cfg(feature = "media")]
            movie.sample(&mut app, start);
            let prepare = now.elapsed().as_nanos() as u64;
            let before = cycles();
            let (widgets, submit, elapsed) = screen.paint_timed(&app);
            let charged = cycles().zip(before).and_then(|(b, a)| b.checked_sub(a));
            let elapsed = elapsed.as_nanos() as u64;
            frames.push(elapsed);
            #[cfg(feature = "media")]
            app.submitted();
            let present = origin + start.elapsed().as_nanos() as u64 + PERIOD_NS / 2;
            let draw = Draw {
                target: sampled,
                presented: present,
                prepare,
                widgets,
                submit: submit - widgets,
                wait: elapsed - submit,
                cycles: charged,
            };
            if elapsed > slowest.0 {
                slowest = (elapsed, draw);
            }
            if let Some(cue) = app.state.cue.as_ref() {
                let key = (app.state.voice_epoch, words.binary_search(&cue.at).unwrap());
                displayed.entry(key).or_insert((previous, draw));
                last_seen.insert(key, (sampled, cue.fraction));
                let onset = cue
                    .onsets
                    .as_deref()
                    .expect("cache lost its grapheme timing")[1];
                assert_eq!(onset, 32767);
                if cue.fraction >= f32::from(onset) / 65535. {
                    accents.entry(key).or_insert(present);
                }
            }
            previous = draw;
            if stall.is_none() && start.elapsed() > run / 2 {
                // Freeze immediately AFTER a sample. Previously this sleep
                // took the place of an already-due draw, so an onset in
                // the preceding refresh period appeared to be a normal miss.
                // Keep the exact gap in display targets. No extra grace.
                thread::sleep(Duration::from_millis(500));
                stall = Some(sampled..app.db.display_target());
            }
            if start.elapsed().as_secs() >= report {
                eprintln!(
                    "Elapsed {report}s · {} GPU frames, {} cues, {restarts} starts",
                    frames.len(),
                    displayed.len()
                );
                #[cfg(windows)]
                footprint();
                report += 60;
            }
        }
        done.store(true, Ordering::Release);
        Ok(task.join().unwrap())
    })?;
    #[cfg(feature = "media")]
    movie.finish(&mut app)?;
    if app.running() {
        app.handle(Input::Skip)?;
    }
    assert!(!app.running());
    assert!(data.clips >= 1);
    let mut errors = vec![];
    let mut steady = vec![];
    let mut joins = vec![];
    let stall = stall.expect("test hold");
    let tail = origin + seconds * SECOND - 2 * PERIOD_NS;
    let mut missing = [0usize; 3];
    for (key, t) in &data.audio {
        if !displayed.contains_key(key) {
            let bucket = if stall.contains(t) {
                1
            } else if *t >= tail {
                2
            } else {
                0
            };
            missing[bucket] += 1;
        }
    }
    let mut first = vec![];
    let mut last = vec![];
    let mut worst_draw = None;
    let mut max_error = 0;
    for (key, &(prior, draw)) in &displayed {
        let Some(&target) = data.audio.get(key) else {
            panic!("visible word without matching audio stamp: {key:?}")
        };
        let e = draw.presented as i64 - target as i64;
        if target < origin + 60 * SECOND {
            first.push(e)
        }
        if target + 60 * SECOND >= origin + seconds * SECOND {
            last.push(e)
        }
        if !stall.contains(&target) && target < tail {
            if e.unsigned_abs() > max_error {
                max_error = e.unsigned_abs();
                worst_draw = Some((*key, target, prior, draw));
            }
            steady.push(e.unsigned_abs());
            if key.1 == CUT {
                joins.push(e.unsigned_abs());
            }
        }
        errors.push(e);
    }
    assert!(errors.len() >= 5);
    let median = |v: &mut Vec<i64>| {
        v.sort_unstable();
        v[v.len() / 2] / 1000
    };
    errors.sort_unstable_by_key(|e| e.abs());
    let p95 = errors[errors.len() * 95 / 100].abs() / 1000;
    eprintln!(
        "Caption estimate · {} of {} cues, p95 absolute {p95} μs, first/last minute median {} / {} μs, worst signed {} μs",
        errors.len(),
        data.audio.len(),
        median(&mut first),
        median(&mut last),
        errors.last().unwrap() / 1000
    );
    eprintln!(
        "{} starts, {} short steady buffers, {missed} missed render periods including one 500 ms UI hold",
        data.clips, data.underruns
    );
    eprintln!(
        "Undisplayed starts · ordinary {}, during injected UI hold {}, last two periods or buffered past test end {}",
        missing[0], missing[1], missing[2]
    );
    stats(
        &mut data.startup,
        "Usable cached PCM to estimated first output (incl. 25 ms device)",
    );
    stats(&mut steady, "Absolute cue error outside hold and end");
    slowest.1.report("Slowest draw vs test start", origin);
    if let Some((key, time, prior, draw)) = worst_draw {
        eprintln!(
            "Largest ordinary cue error · {key:?} at {} µs",
            (time - origin) / 1000
        );
        if prior.presented != 0 {
            prior.report("Previous draw vs cue", time);
        }
        draw.report("First visible draw vs cue", time);
        // The fake device schedules one 10 ms block at a time. Report
        // the actual wakeup and processing cost for the relevant block.
        let block = time.saturating_sub(origin + DELAY) / 10_000_000;
        if let Some((&wake, &cost)) = data
            .wake
            .get(block as usize)
            .zip(data.callback.get(block as usize))
        {
            eprintln!(
                "Onset callback · late {} µs, elapsed {} µs",
                wake / 1000,
                cost / 1000
            );
        }
    }
    stats(
        &mut joins,
        "First cue of a joined recording outside hold and end",
    );
    let mut inside = vec![];
    let mut absent = 0;
    eprintln!(
        "Injected hold between projected draws · {}..{} µs",
        (stall.start - origin) / 1000,
        (stall.end - origin) / 1000
    );
    for (key, expected) in &data.interior {
        if !accents.contains_key(key) {
            let seen = last_seen.get(key).map(|(t, f)| ((t - origin) / 1000, f));
            eprintln!(
                "Unobserved second grapheme {key:?} · target {} µs, final projected sample (µs, fraction) {seen:?}, hold {}, tail {}",
                (expected - origin) / 1000,
                stall.contains(expected),
                *expected >= tail
            );
        }
        if !stall.contains(expected) && *expected < tail {
            if let Some(actual) = accents.get(key) {
                inside.push(expected.abs_diff(*actual))
            } else {
                absent += 1
            }
        }
    }
    eprintln!("Unseen interior accents outside hold and end · {absent}");
    stats(
        &mut inside,
        "Second grapheme absolute error outside hold and end",
    );
    stats(&mut data.wake, "Simulated device thread late start");
    stats(&mut data.callback, "Callback elapsed");
    let (max, wake, at, cycles) = data.worst;
    eprintln!(
        "Callbacks over 10 ms period · {}. Slowest at {} ms elapsed {} µs, started {} µs late",
        data.over_period,
        at,
        max / 1000,
        wake / 1000
    );
    if let Some(slow_cycles) = cycles {
        data.cycles.sort_unstable();
        let c = &data.cycles;
        eprintln!(
            "Test thread cycles · p50 {} p99 {} max {}, at slowest callback {slow_cycles}",
            c[c.len() / 2],
            c[c.len() * 99 / 100],
            c.last().unwrap()
        );
    }
    stats(&mut frames, "Render incl. GPU wait");
    if seconds >= 120 {
        assert!(p95 < 40_000, "check scheduling and any background GPU load");
        assert!(joins.len() >= data.clips.saturating_sub(2));
        assert!(
            joins[joins.len() * 95 / 100] < 40_000_000,
            "check handoff between recordings"
        );
        assert_eq!(missing[0], 0, "missed cues during ordinary playback");
        assert_eq!(absent, 0, "missed measured character onsets");
        assert!(
            inside[inside.len() * 95 / 100] < 40_000_000,
            "check highlight timing"
        );
        assert_eq!(data.underruns, 0, "check steady-state buffers");
        assert!(data.callback[data.callback.len() * 99 / 100] < 2_500_000);
        assert!(
            first[first.len() / 2].abs_diff(last[last.len() / 2]) <= 10_000_000,
            "check long-run cue drift"
        );
    }
    Ok(())
}
