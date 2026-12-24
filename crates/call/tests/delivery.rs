use h_call::{audio::*, lane::*};

const SIGNAL: Intent = Intent {
    id: 1,
    activation: 7,
    scene: None,
};
fn dispatch(l: &mut Lane, time: u64) -> Option<Action> {
    l.dispatch(time, |_| Ok::<_, ()>(())).unwrap()
}

#[test]
fn stop_or_reload_around_the_last_block() {
    for seed in 0..512u64 {
        let mut lane = Lane::new(seed);
        lane.activate(7);
        lane.enqueue(1, 1, &[], 500).unwrap();
        lane.enqueue(2, 0, &[SIGNAL], 500).unwrap();
        let c = lane.current().unwrap();
        assert!(lane.submitted(c, 100));
        assert!(!lane.submitted(c, 80));
        let mut x = seed;
        let mut cancelled = false;
        let mut effects = 0;
        let mut wait = None;
        for t in 88..=112 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            match x >> 60 {
                0 => {
                    lane.stop(Failure::Stop);
                    cancelled = true;
                }
                1 => {
                    lane.revoke(7);
                    lane.activate(8);
                    cancelled = true;
                }
                2 => {
                    lane.stop(Failure::RouteLost);
                    cancelled = true;
                }
                3 => {
                    if let Some(a) = wait.take() {
                        assert_eq!(lane.observe(a, true), !cancelled);
                    }
                }
                _ => {}
            }
            if let Some(a) = dispatch(&mut lane, t) {
                assert!(t >= 100 && !cancelled, "seed {seed}");
                effects += 1;
                wait = Some(a);
            }
        }
        lane.advance(500);
        assert!(lane.idle() && effects <= 1, "seed {seed}");
        if let Some(a) = wait {
            assert!(!lane.observe(a, true))
        }
        assert_eq!(
            lane.events()
                .filter(|e| matches!(e, Event::Settled(..)))
                .count(),
            1
        );
    }
}

#[test]
fn future_omission_settles_siblings_without_poisoning_next_turn() {
    let mut l = Lane::new(10);
    l.activate(7);
    let batch = l
        .enqueue(1, 2, &[SIGNAL, Intent { id: 2, ..SIGNAL }], 100)
        .unwrap();
    let current = l.current().unwrap();
    assert!(l.omit(Clip { batch, index: 1 }, Failure::Speech));
    assert_eq!(
        l.events()
            .filter(|e| matches!(e, Event::Settled(_, Outcome::Skipped(Failure::Speech))))
            .count(),
        2
    );
    l.enqueue(2, 0, &[SIGNAL], 100).unwrap();
    assert_eq!(l.current(), Some(current));
    assert!(l.submitted(current, 80));
    assert!(dispatch(&mut l, 79).is_none());
    assert!(l.dispatch(80, |_| Err("disk")).is_err());
    let a = dispatch(&mut l, 81).unwrap();
    assert_eq!(a.batch.turn, 2);
    assert!(dispatch(&mut l, 82).is_none());
    l.advance(100);
    assert!(l.idle() && !l.observe(a, true));
    assert!(
        l.events()
            .any(|e| e == Event::Settled(a, Outcome::Unknown(Failure::Deadline)))
    );
}

#[test]
fn seek_only_revokes_scene_and_restart_never_adopts_old_reports() {
    let mut lane = Lane::new(1);
    lane.activate(7);
    assert_eq!(
        lane.enqueue(1, 1, &[SIGNAL, SIGNAL], 200),
        Err(Rejected::Duplicate)
    );
    lane.enqueue(
        1,
        1,
        &[
            Intent {
                scene: Some(0),
                ..SIGNAL
            },
            Intent { id: 2, ..SIGNAL },
        ],
        200,
    )
    .unwrap();
    let clip = lane.current().unwrap();
    lane.seek(1);
    assert!(lane.submitted(clip, 120));
    let a = dispatch(&mut lane, 120).unwrap();
    assert_eq!(a.id, 2);
    assert!(lane.observe(a, true));
    assert!(!lane.observe(a, true));
    let mut restarted = Lane::new(2);
    restarted.enqueue(1, 1, &[], 400).unwrap();
    assert!(!restarted.submitted(clip, 1));
    assert!(restarted.submitted(restarted.current().unwrap(), 200));
    assert!(dispatch(&mut restarted, 201).is_none() && restarted.idle());
}

fn speech() -> Speech {
    Speech::new(
        Clip {
            batch: Batch {
                session: 1,
                turn: 1,
                sequence: 0,
            },
            index: 0,
        },
        24000,
    )
}

#[test]
fn stall_and_silence_have_different_source_positions() {
    let mut m = Mixer::new(48000);
    let mut s = speech();
    let mut clock = Presentation::default();
    for i in 0..100 {
        let now = i * 10_000_000;
        let pcm = if (20..40).contains(&i) {
            &[][..]
        } else {
            &[0.; 480][..]
        };
        let span = m
            .render(&mut [[0.; 2]; 480], now, Some((&mut s, pcm, 1250)))
            .unwrap();
        assert!(clock.push(span, now));
        let source = clock.at(now + 10_000_000).unwrap().1;
        match i {
            19..=39 => assert_eq!(source, 6000),
            59 => assert_eq!(source, 12000),
            99 => assert_eq!(source, 24000),
            _ => {}
        }
    }
    assert_eq!(clock.at(50 * SECOND), Some((s.clip, 24000)));
    clock.reset();
    assert!(clock.at(0).is_none());
}

#[test]
fn fractional_mapping_and_partial_buffer_do_not_count_padding() {
    let mut m = Mixer::new(44100);
    let mut s = speech();
    let mut out = [[0.; 2]; 256];
    for i in 0..441 {
        let span = m
            .render(
                &mut out,
                nanos(i * 256, 44100),
                Some((&mut s, &[0.; 100], 1000)),
            )
            .unwrap();
        assert_eq!(span.gap_frames, 156);
        if i == 440 {
            assert_eq!(span.source[1], 24000)
        }
    }
}

#[test]
fn stereo_samples_and_release() {
    let mut m = Mixer::new(48000);
    assert!(!m.pair.tune([130., f64::NAN], 0.2, 1, 48000));
    assert!(m.pair.tune([130., 137.], 0.2, 1, 48000));
    let mut pcm = vec![[0.; 2]; 48000];
    m.render(&mut pcm, 0, None);
    for (i, hz) in [130, 137].into_iter().enumerate() {
        assert_eq!(
            pcm.windows(2)
                .filter(|p| p[0][i] <= 0. && p[1][i] > 0.)
                .count(),
            hz
        );
    }
    assert!(m.pair.tune([160., 164.], 0.1, 72000, 48000));
    m.render(&mut pcm, SECOND, None);
    m.pair.fade(19200);
    m.render(&mut pcm, SECOND * 2, None);
    assert!(!m.pair.active());
    assert!(pcm[19200..].iter().all(|f| *f == [0.; 2]));
}

#[test]
fn gaps_and_multibyte_cues() {
    let mut captions = Captions::default();
    let text = "息 in …";
    let word = Word {
        onsets: None,
        start: 3,
        end: 9,
        range: 0..3,
        estimated: false,
    };
    assert!(!captions.append(
        text,
        Word {
            onsets: None,
            range: 0..1,
            ..word.clone()
        }
    ));
    assert!(captions.append(text, word.clone()));
    assert_eq!(captions.cue(4), Some(&word));
    assert!(captions.cue(9).is_none());
}
