//! Numerical samples from the production callback. No device or wall clock.
use super::*;

fn fixture(rate: u32) -> (Arc<Gates>, Device, Fake) {
    let gates = Gates::new();
    gates.volume(VOICE, 1000);
    gates.volume(VIDEO, 1000);
    let (device, callback) = Device::build(rate, 2, gates.clone(), 0);
    (gates, device, Fake(callback, 0))
}

fn render(fake: &mut Fake, count: usize) -> Vec<[f32; 2]> {
    let mut samples = vec![[0.; 2]; count];
    let mut cursor = 0;
    for size in [73, 619, 403, 127, 281].into_iter().cycle() {
        let end = count.min(cursor + size);
        fake.write(samples[cursor..end].as_flattened_mut(), 0);
        if end == count {
            break;
        }
        cursor = end;
    }
    samples
}

fn close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.00002,
        "{actual} vs {expected}"
    );
}

#[test]
fn pause_uses_twenty_ms_of_device_time_and_no_source_frames() -> Result<()> {
    for rate in [16_000, 44_100, 48_000, 96_000, 192_000] {
        let (gates, mut dev, mut fake) = fixture(rate);
        let fade = rate as usize / 50;
        for i in 1..=fade * 3 {
            // The first sample after the hold differs from the last
            // before it. A fade must never preview the queued suffix.
            let sign = if i <= fade { 1. } else { -1. };
            assert!(dev.port(VOICE).send([0.4 * sign, 0.], i as u64));
            assert!(dev.port(VIDEO).send([0., 0.3 * sign], i as u64));
        }
        let start = render(&mut fake, fade);
        gates.pause(true);
        let held = render(&mut fake, fade + 100);
        dev.poll(fake.1 + 1000)?;
        for bus in [VOICE, VIDEO] {
            assert_eq!(dev.port(bus).position(), fade as u64);
            assert_eq!(fake.0.input[bus].queue.slots(), 2 * fade);
            assert_eq!(fake.0.input[bus].consumed, 0);
        }
        assert!(!dev.port(VOICE).audible(0, fade as u64 + 1));
        assert!(held[fade..].iter().all(|&v| v == [0.; 2]));
        gates.pause(false);
        let resumed = render(&mut fake, fade);
        for i in 0..fade {
            let t = (i + 1) as f32 / fade as f32;
            for (channel, gain) in [0.4, 0.3].into_iter().enumerate() {
                close(start[i][channel], gain * t);
                close(held[i][channel], gain * (1. - t));
                close(resumed[i][channel], -gain * t);
            }
        }
        dev.poll(fake.1 + 1000)?;
        for bus in [VOICE, VIDEO] {
            assert_eq!(dev.port(bus).position(), (2 * fade) as u64);
            assert_eq!(fake.0.input[bus].queue.slots(), fade);
        }
    }
    Ok(())
}

#[test]
fn fast_reversal_and_replacement_start_at_the_current_level() -> Result<()> {
    let (gates, mut dev, mut fake) = fixture(48_000);
    let epoch = gates.epoch(VOICE);
    for i in 1..=1440 {
        assert!(dev.port(VOICE).send([0.5; 2], i));
        assert!(dev.port(VIDEO).send([0.; 2], i));
    }
    render(&mut fake, 960);
    gates.hold(VOICE, true);
    close(render(&mut fake, 240)[239][0], 0.375);
    assert_eq!(fake.voice_span().1, 960);
    assert_eq!(fake.0.input[VIDEO].through, 1200);
    gates.hold(VOICE, false);
    let resumed = render(&mut fake, 240);
    close(resumed[0][0], 0.375 + 0.125 / 960.);
    close(resumed[239][0], 0.40625);
    assert_eq!(fake.voice_span().1, 1200);
    assert!(gates.stop_if(VOICE, epoch));
    gates.end_tail();
    let end = gates.voice_end_ns.load(Acquire);
    let stopped = render(&mut fake, 480);
    close(stopped[0][0], 0.40625 * 959. / 960.);
    close(stopped[479][0], 0.203125);
    assert_eq!(gates.voice_end_ns.load(Acquire), end);
    assert_eq!(fake.voice_span(), (epoch + 1, 0, 0));
    dev.poll(fake.1)?;
    assert_eq!(dev.port(VOICE).position(), 0);
    assert!(!dev.port(VOICE).audible(0, 1));
    for i in 1..=960 {
        assert!(dev.port(VOICE).send([-0.25; 2], i));
    }
    assert!(!gates.stop_if(VOICE, epoch));
    let replacement = render(&mut fake, 960);
    close(replacement[0][0], 0.203125 - 0.453125 / 960.);
    close(replacement[959][0], -0.25);
    gates.cut(VOICE);
    let tail = render(&mut fake, 480);
    close(tail[479][0], -0.125);
    // A second cancellation while the release is in flight cannot
    // restart it or claim any of the retired speech as delivered.
    gates.cut(VOICE);
    let tail = render(&mut fake, 960);
    assert!(tail[479..].iter().all(|&v| v == [0.; 2]));
    assert_eq!(fake.voice_span(), (epoch + 3, 0, 0));
    Ok(())
}

#[test]
fn stopping_wet_speech_releases_the_last_output_and_forgets_all_delayed_returns() {
    let (gates, mut dev, mut fake) = fixture(48_000);
    gates.set_effect(Preset::Dreamy);
    let epoch = gates.epoch(VOICE);
    for i in 1..=1920 {
        // An impulse immediately before Stop would otherwise return
        // through both the short double and the 480 ms echo.
        let x = if i == 1440 { 0.5 } else { 0. };
        assert!(dev.port(VOICE).send([x; 2], i));
    }
    let last = render(&mut fake, 1440)[1439];
    assert!(gates.ringing() && last[0] > 0.1);
    assert!(gates.stop_if(VOICE, epoch));
    gates.end_tail();
    let release = render(&mut fake, 960);
    for (index, frame) in release.iter().enumerate() {
        for channel in 0..2 {
            close(frame[channel], last[channel] * (959 - index) as f32 / 960.);
        }
    }
    assert!(!gates.ringing());
    assert!(render(&mut fake, 36_000).iter().all(|&v| v == [0.; 2]));
    assert_eq!(fake.voice_span(), (epoch + 1, 0, 0));
}

#[test]
fn natural_ends_fade_inside_the_recording_and_keep_short_clips() -> Result<()> {
    for rate in [44_100, 48_000] {
        let fade = rate as usize / 50;
        for length in [1, 17, fade / 3, fade, 3 * fade + 71] {
            let (gates, mut dev, mut fake) = fixture(rate);
            for i in 1..=length {
                assert!(dev.port(VOICE).send([0.5, 0.], i as u64));
                assert!(dev.port(VIDEO).send([0., -0.5], i as u64));
            }
            gates.queued_voice(gates.epoch(VOICE));
            gates.queued_media(VIDEO, gates.epoch(VIDEO));
            let out = render(&mut fake, length + 193);
            assert!(out[..length].iter().any(|v| v[0] > 0.));
            assert!(out[length..].iter().all(|&v| v == [0.; 2]), "{length}");
            for frame in &out {
                close(frame[0], -frame[1]);
            }
            if length > 2 * fade {
                for i in 0..fade {
                    let gain = (fade - 1 - i) as f32 / fade as f32;
                    close(out[length - fade + i][0], 0.5 * gain);
                }
            } else if length >= fade / 3 {
                assert!(out[length / 2][0] > 0.48);
            }
            dev.poll(fake.1)?;
            for bus in [VOICE, VIDEO] {
                assert_eq!(dev.port(bus).position(), length as u64);
                assert!(dev.port(bus).end_ns().abs_diff(nanos(length as u64, rate)) < 1000);
            }
        }
    }
    Ok(())
}

#[test]
fn prepared_successor_reverses_the_end_fade_without_restarting_the_bus() {
    let (gates, mut dev, mut fake) = fixture(48_000);
    let epoch = gates.epoch(VOICE);
    let voice = dev.port(VOICE);
    for i in 1..=1920 {
        assert!(voice.send([0.5; 2], i));
    }
    gates.queued_voice(epoch);
    close(render(&mut fake, 1440)[1439][0], 0.25);
    gates.extend_voice(epoch);
    voice.begin_span();
    for i in 1921..=3840 {
        assert!(voice.send([0.5; 2], i));
    }
    gates.queued_voice(epoch);
    let out = render(&mut fake, 2400);
    close(out[0][0], 0.25 + 0.25 / 960.);
    close(out[479][0], 0.375);
    close(out[480][0], 0.375 + 0.25 / 960.);
    close(out[959][0], 0.5);
    close(out[2399][0], 0.);
    assert_eq!(fake.voice_span().1, 3840);
}

#[test]
fn carrier_fades_over_four_hundred_ms_while_automation_and_clock_hold() -> Result<()> {
    for rate in [44_100, 48_000, 192_000] {
        let (gates, mut dev, mut fake) = fixture(rate);
        let duration = rate as usize * 2 / 5;
        let mut reference = Pair::default();
        let hz = [131., 137.];
        // Interrupt a running tune. Its remaining automation must be
        // exactly the same after any length of hold.
        dev.tune(hz, 0.1, 500, None)?;
        assert!(reference.tune(hz, 0.1, rate / 2, rate));
        let intro = rate as usize / 5;
        render(&mut fake, intro);
        for _ in 0..intro {
            reference.mix(&mut [0.; 2], rate);
        }
        gates.pause(true);
        let mut fade = render(&mut fake, duration / 4);
        gates.hold_pair(true);
        gates.pause(false);
        fade.extend(render(&mut fake, duration * 3 / 4));
        assert!(render(&mut fake, 1000).iter().all(|&v| v == [0.; 2]));
        assert_eq!(gates.pair_samples(), intro as u64);
        assert!(gates.has_pair());
        gates.hold_pair(false);
        let resumed = render(&mut fake, duration);
        for (holding, samples) in [(true, fade), (false, resumed)] {
            for (i, frame) in samples.into_iter().enumerate() {
                let mut stereo = [0.; 2];
                let t = (i + 1) as f32 / duration as f32;
                let gain = if holding {
                    reference.coast(&mut stereo, rate);
                    1. - t
                } else {
                    reference.mix(&mut stereo, rate);
                    t
                };
                for c in 0..2 {
                    close(frame[c], gain * stereo[c]);
                }
            }
        }
        assert_eq!(gates.pair_samples(), (intro + duration) as u64);
        gates.hold_pair(true);
        let partial = render(&mut fake, 500);
        let last = partial[499];
        assert!(last.iter().any(|v| v.abs() > 0.001));
        gates.revoke_pair();
        let n = rate as usize / 200;
        let mut release = render(&mut fake, n / 2);
        gates.revoke_pair();
        release.extend(render(&mut fake, n + 10));
        for (i, frame) in release.iter().enumerate() {
            for channel in 0..2 {
                close(
                    frame[channel],
                    last[channel] * (n.saturating_sub(i + 1) as f32 / n as f32),
                );
            }
        }
        assert!(!gates.has_pair() && !gates.pair_held());
        assert_eq!(gates.pair_samples(), (intro + duration) as u64);
    }
    Ok(())
}

#[test]
fn a_partial_tone_fade_reverses_without_a_phase_or_gain_jump() -> Result<()> {
    let (gates, mut dev, mut fake) = fixture(48_000);
    let mut reference = Pair::default();
    let hz = [130., 137.];
    dev.tune(hz, 0.1, 0, None)?;
    assert!(reference.tune(hz, 0.1, 0, 48_000));
    for (held, frames, from, target) in [
        (false, 193, 1., 1.),
        (true, 4800, 1., 0.),
        (false, 9600, 0.75, 1.),
        (true, 19_200, 0.875, 0.),
    ] {
        gates.pause(held);
        for (index, actual) in render(&mut fake, frames).into_iter().enumerate() {
            let mut expected = [0.; 2];
            reference.mix(&mut expected, 48_000);
            let gain = from + (target - from) * (index + 1) as f32 / 19_200.;
            for c in 0..2 {
                close(actual[c], gain * expected[c]);
            }
        }
    }
    assert_eq!(gates.pair_samples(), 9793);
    assert_eq!(render(&mut fake, 1), [[0.; 2]]);
    Ok(())
}

#[test]
fn urgent_signal_cut_does_not_cut_other_sources_or_keep_the_tone_running() -> Result<()> {
    let (gates, mut dev, mut fake) = fixture(48_000);
    for i in 1..=3000 {
        assert!(dev.port(VIDEO).send([0.2, -0.2], i));
    }
    dev.tune([125., 140.], 0.2, 0, None)?;
    let last = render(&mut fake, 1249)[1248];
    assert!((last[0] - 0.2).abs() > 0.1);
    gates.revoke_pair();
    let cut = render(&mut fake, 480);
    for (i, frame) in cut.iter().enumerate() {
        let amount = 240usize.saturating_sub(i + 1) as f32 / 240.;
        close(frame[0], 0.2 + (last[0] - 0.2) * amount);
        close(frame[1], -0.2 + (last[1] + 0.2) * amount);
    }
    assert_eq!(gates.pair_samples(), 1249);
    assert_eq!(fake.0.input[VIDEO].through, 1729);
    assert!(!gates.has_pair());
    Ok(())
}

#[test]
fn summed_sources_have_headroom_without_stereo_shift_or_added_frames() {
    for rate in [16_000, 44_100, 48_000, 192_000] {
        let (gates, mut dev, mut fake) = fixture(rate);
        let n = rate as usize / 50;
        for i in 1..=n * 2 {
            assert!(dev.port(VOICE).send([0.7, -0.35], i as u64));
            assert!(dev.port(VIDEO).send([0.9, -0.45], i as u64));
        }
        let out = render(&mut fake, n * 2);
        close(out[0][0], 1.6 / n as f32);
        for [left, right] in &out {
            assert!(*left > 0. && *left <= 0.89);
            close(*left, -2. * right);
        }
        assert!(out[n][0] > 0.8);
        assert_eq!(fake.0.input[VOICE].through, (2 * n) as u64);
        assert_eq!(fake.0.input[VIDEO].through, (2 * n) as u64);
        assert!(gates.peak(VOICE) >= 699 && gates.peak(VIDEO) >= 899);
    }
}

#[test]
fn stereo_peak_release_is_predictable_and_keeps_ordinary_levels_linear() {
    let mut guard = PeakLimiter::new(48_000);
    assert_eq!(guard.process([0.75, -0.7]), [0.75, -0.7]);
    assert_eq!(guard.process([f32::NAN, 0.]), [0.; 2]);
    let loud = guard.process([3., -6.]);
    assert!(loud[1] >= -0.89 && loud[1] < -0.8);
    close(loud[0], -0.5 * loud[1]);
    let mut level = loud[0] / 6.;
    for index in 0..5400 {
        let frame = guard.process([0.5, 0.25]);
        close(frame[0], frame[1] * 2.);
        if index < 480 {
            close(frame[0], level);
        } else {
            assert!((0.0..0.00011).contains(&(frame[0] - level)));
        }
        level = frame[0];
    }
    assert_eq!(level, 0.5);
}
