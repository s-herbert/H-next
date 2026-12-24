//! Exercise the speech clock with real variable-length stretch hops and
//! the production callback. All input is silent, no CPAL device is opened.
use super::*;
use h_call::{speech::RATE, stretch::Stretch};

#[test]
fn irregular_callbacks_preserve_the_source_clock_when_the_listener_changes_speed() -> Result<()> {
    for rate in [16_000, 24_000, 32_000, 44_100, 48_000, 96_000, 192_000] {
        let mut speech = Stretch::new(rate, Default::default());
        let frames = RATE as u64 * 2 + 137;
        speech.feed(&vec![0; frames as usize * 2]);
        let mut source = vec![0u64];
        let mut first = vec![false];
        let mut expected = 0u64;
        let mut hop = 0;
        loop {
            let (tempo, pitch) = [
                (1000, 1000),
                (800, 950),
                (1250, 1050),
                (500, 1400),
                (2000, 700),
            ][hop / 5 % 5];
            let Some(data) = speech.render(true, tempo, pitch) else {
                break;
            };
            hop += 1;
            for (i, sample) in data.iter().enumerate() {
                expected += RATE as u64 * tempo as u64;
                let source_at = (expected / (1000 * rate as u64)).min(frames);
                assert_eq!(sample.through, source_at);
                source.push(source_at);
                first.push(i == 0);
            }
        }
        assert_eq!(source.last(), Some(&frames));
        let gates = Gates::new();
        let (mut dev, mut callback) = Device::build(rate, 2, gates.clone(), 0);
        let epoch = dev.port(VOICE).epoch();
        gates.expect_voice(epoch);
        let mut samples = Vec::new();
        let mut rendered = vec![0u64];
        let (mut delivered, mut supplied) = (0usize, 0usize);
        let delay = rate as usize * 3 / 100;
        let mut gap = 0;
        let mut pause = 0;
        let mut worst = 0;
        let mut audible = vec![];
        let at = |n: usize| nanos(n as u64, rate);
        let mut final_clock = None;
        for cycle in 0..2000 {
            let n = rendered.len() - 1;
            let t = at(n);
            let held = (160_000_000..291_000_000).contains(&t);
            let muted = (1_200_000_000..1_300_000_000).contains(&t);
            gates.pause(held);
            gates.mute(muted);
            if !(590_000_000..935_000_000).contains(&t) {
                let port = dev.port(VOICE);
                while supplied + 1 < source.len() && supplied - delivered < rate as usize / 10 {
                    supplied += 1;
                    if first[supplied] {
                        port.begin_span();
                    }
                    assert!(port.send([0.; 2], source[supplied]));
                }
                if supplied + 1 == source.len() {
                    gates.queued_voice(epoch);
                }
            }
            let count = ([73, 352, 97, 402, 137, 601][cycle % 6] * rate as usize / 48_000).max(1);
            samples.resize(2 * count, 0f32);
            callback.write(&mut samples, 2, t, Some(at(n + delay)));
            let used = callback.input[VOICE].consumed;
            if held {
                assert_eq!(used, 0);
                pause += count;
            } else if (730_000_000..900_000_000).contains(&t) {
                assert_eq!(used, 0);
                gap += count;
            }
            assert!(used <= count && used <= supplied - delivered);
            let before = source[delivered];
            for i in 1..=count {
                rendered.push(source[delivered + i.min(used)]);
            }
            delivered += used;
            if before < source[delivered] {
                audible.push((before, source[delivered], !muted));
            }
            if delivered + 1 == source.len() && final_clock.is_none() {
                final_clock = Some(at(n + used + delay));
            }
            dev.poll(t)?;
            let voice = dev.port(VOICE);
            for look in [0, delay / 3, delay] {
                let expected = rendered[(n + look).saturating_sub(delay)];
                let observed = if look == 0 {
                    voice.position()
                } else {
                    voice.projected(at(n + look))
                };
                let err = observed.abs_diff(expected);
                worst = worst.max(err);
                assert!(
                    err <= 2,
                    "{rate} Hz at {t} + {look} frames expected {expected} got {observed}"
                );
            }
            if let Some(end) = final_clock {
                assert!(voice.end_ns().abs_diff(end) <= 1000);
                assert_eq!(voice.position() == frames, t >= end.saturating_sub(1000));
                if t > end {
                    break;
                }
            }
        }
        let voice = dev.port(VOICE);
        assert_eq!(voice.position(), frames);
        assert!(pause > rate as usize / 10 && gap > rate as usize / 10);
        assert!(audible.iter().any(|v| !v.2));
        for (start, end, heard) in audible {
            assert_eq!(voice.audible(start, end), heard);
        }
        eprintln!(
            "{rate} Hz · {hop} speed-dependent blocks, max position error {worst} source samples, {} paused and {} starved device frames",
            pause, gap
        );
    }
    Ok(())
}
