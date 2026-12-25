use super::*;
use crate::{
    output::{Fake, Gates},
    secrets::Secret,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use h_call::{chat::Stream, prompt::*, store::*};
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

fn setup(db: &mut Store) -> Result<Attempt> {
    let call = db.new_call("Offline")?;
    let preset = db.new_preset("Guide")?;
    let rev = db.revise(
        preset,
        &Preset {
            blocks: vec![Block::new(
                1,
                "History",
                Kind::History {
                    welcome: String::new(),
                },
            )],
            ..Default::default()
        },
    )?;
    db.bind(
        call,
        &Plan {
            revision: rev,
            route: Route {
                transport: Transport::Auto,
                websocket: false,
                provider: "script".into(),
                protocol: "chat".into(),
                model: "local".into(),
                endpoint: "http://127.0.0.1".parse().unwrap(),
            },
            speaker: "one".into(),
            display: "Guide".into(),
        },
    )?;
    db.append_input(
        call,
        &DraftInput {
            text: "Begin".into(),
            files: vec![],
        },
        1,
    )?;
    db.begin_with_tools(
        call,
        Source::Selected,
        &Observations::default(),
        2,
        [("start".into(), 7)].into(),
    )
}
fn packet(line: &str, at: usize) -> String {
    let n = line.chars().count();
    let start = (at..at + n).map(|i| i as f64 / 100.).collect::<Vec<_>>();
    let end = (at + 1..=at + n)
        .map(|i| i as f64 / 100.)
        .collect::<Vec<_>>();
    json!({"audio_base64":STANDARD.encode(vec![0;n*640]),
        "alignment":{"characters":line.chars().map(|c|c.to_string()).collect::<Vec<_>>(),"character_start_times_seconds":start,"character_end_times_seconds":end}}).to_string()
}
#[test]
fn speech_survives_stall_mute_pause_and_device_loss_then_replays_offline() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (resume, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        let mut request = vec![];
        while !String::from_utf8_lossy(&request).contains("\"text\":\"At headquarters, stop.\"") {
            let mut buf = [0; 512];
            let n = conn.read(&mut buf).unwrap();
            assert!(n > 0);
            request.extend_from_slice(&buf[..n]);
        }
        let one = packet("At headquarters, ", 0);
        let two = packet("stop.", 17);
        let n = one.len() + two.len() + 1;
        write!(conn,"HTTP/1.1 200 OK\r\nContent-type: application/x-ndjson\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n{one}\n").unwrap();
        rx.recv_timeout(Duration::from_secs(6)).unwrap();
        conn.write_all(two.as_bytes()).unwrap();
    });
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("call"))?;
    let a = setup(&mut db)?;
    let providers = Providers::new()?;
    let mut keys = Keys::new(None);
    keys.set(ELEVEN, Secret::new("offline".into()))?;
    let mut p = Playback::new(1, false);
    p.activate(7);
    let mut voice = Voice {
        test_route: Some(endpoint),
        ..Default::default()
    };
    voice.apply(
        &mut p,
        Settings {
            enabled: true,
            autoplay: true,
            voice: "test".into(),
            aliases: "HQ=headquarters".into(),
            ..Default::default()
        },
    )?;
    let mut output = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut output, 44100);
    let raw = json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
        {"id":"one","function":{"name":"speak","arguments":"{\"text\":\"At HQ, stop.\"}"}},
        {"id":"two","function":{"name":"start","arguments":"{}"}}
    ]}}]});
    p.accept(
        &mut db,
        &a,
        Stream::complete(raw.to_string().as_bytes(), |_, _| true),
        Mode::Ordered,
        SECOND * 10,
    )?;
    let mut sent = false;
    let mut held = false;
    let mut last = 0;
    let mut sample = [0.; 882];
    for i in 0..=500 {
        let now = fake.1;
        p.tick(&mut db, now)?;
        output.poll(now, true)?;
        assert_eq!(
            voice.tick(
                now,
                &mut p,
                Services {
                    db: &mut db,
                    providers: &providers,
                    output: &mut output,
                    keys: &keys
                }
            )?,
            None
        );
        if let Some(action) = p.dispatch(&mut db, now)? {
            assert!(sent && held);
            assert!(now >= last);
            assert!(p.observe(&mut db, now, action, true, "started")?);
            break;
        }
        if !sent && p.progress().is_some_and(|v| v.displayed == "At HQ,") {
            assert_eq!(p.cue().unwrap().text, "HQ,");
            p.mute(true);
            output.controls.mute(true);
            p.pause(&mut db, now, true)?;
            output.controls.pause(true);
            let before = p.progress().unwrap().clone();
            let cue = p.cue();
            let epoch = voice.epoch;
            fake.disconnect();
            assert!(output.poll(now, true).is_err());
            voice.route_lost(&output, &mut p);
            assert_ne!(voice.epoch, epoch);
            assert_eq!(voice.restart.unwrap().frame, 0);
            assert!(voice.active.as_ref().unwrap().job.is_some());
            assert_eq!(
                voice.tick(
                    now,
                    &mut p,
                    Services {
                        db: &mut db,
                        providers: &providers,
                        output: &mut output,
                        keys: &keys
                    }
                )?,
                None
            );
            assert_eq!(p.cue(), cue);
            assert_eq!(p.progress(), Some(&before));
            fake = Fake::attach(&mut output, 44100);
            fake.1 = now;
            for _ in 0..20 {
                fake.write(&mut sample, 20_000_000);
                assert_eq!(fake.voice_span().2, 0);
                output.poll(fake.1, true)?;
                assert!(p.dispatch(&mut db, fake.1)?.is_none());
                assert_eq!(p.progress().unwrap(), &before);
            }
            p.pause(&mut db, fake.1, false)?;
            output.controls.pause(false);
            held = true;
            for _ in 0..40 {
                fake.write(&mut sample, 20_000_000);
                output.poll(fake.1, true)?;
                assert_eq!(
                    voice.tick(
                        fake.1,
                        &mut p,
                        Services {
                            db: &mut db,
                            providers: &providers,
                            output: &mut output,
                            keys: &keys
                        }
                    )?,
                    None
                );
                assert!(p.dispatch(&mut db, fake.1)?.is_none());
            }
            assert_eq!(p.progress().unwrap().displayed, "At HQ,");
            resume.send(()).unwrap();
            sent = true;
        }
        fake.write(&mut sample, 20_000_000);
        output.poll(fake.1, true)?;
        last = output.device.as_mut().unwrap().port(VOICE).end_ns();
        thread::sleep(Duration::from_millis(1));
        assert!(i < 500, "delivery never settled");
    }
    server.join().unwrap();
    assert_eq!(db.message(a.reply)?.text, "At HQ, stop.");
    assert_eq!(
        db.effects(a.reply)?[0]
            .delivery
            .as_ref()
            .unwrap()
            .voiced
            .len(),
        1
    );
    let stored = db.effects(a.reply)?;
    keys.remove(ELEVEN)?;
    p.toggle_replay(&mut db, a.reply, ReplayMode::CacheOnly)?;
    let mut replay_lost = false;
    for _ in 0..200 {
        p.tick(&mut db, fake.1)?;
        output.poll(fake.1, true)?;
        assert_eq!(
            voice.tick(
                fake.1,
                &mut p,
                Services {
                    db: &mut db,
                    providers: &providers,
                    output: &mut output,
                    keys: &keys
                }
            )?,
            None
        );
        assert!(p.dispatch(&mut db, fake.1)?.is_none());
        if p.idle() {
            break;
        }
        if !replay_lost && p.cue().is_some() {
            let now = fake.1;
            fake.disconnect();
            assert!(output.poll(now, true).is_err());
            voice.route_lost(&output, &mut p);
            db.clear_speech_cache()?;
            assert_eq!(p.replaying(), Some(a.reply));
            assert_eq!(p.replay_mode(p.current().unwrap()), ReplayMode::CacheOnly);
            assert!(voice.active.as_ref().unwrap().cached);
            fake = Fake::attach(&mut output, 44100);
            fake.1 = now;
            replay_lost = true;
        }
        fake.write(&mut sample, 20_000_000);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(replay_lost);
    assert!(p.idle());
    assert_eq!(stored, db.effects(a.reply)?);
    Ok(())
}

#[test]
fn late_word_timestamps_bound_the_device_queue_without_skipping_a_frame() -> Result<()> {
    for (hz, start) in [(44_100, 0), (48_000, 0), (44_100, 3200)] {
        let mut out = Output::new(Gates::new(), Instant::now());
        let mut driver = Fake::attach(&mut out, hz);
        let mut pump = Pump::new(
            hz,
            Mix::default(),
            Start {
                frame: start,
                pause_ns: 0,
            },
        )?;
        let record = Recording {
            pcm: vec![0; 64_000],
            alignment: vec![],
        };
        let mut block = vec![0f32; hz as usize / 50];
        let mut presented = 0;
        for limit in [0u64, 3200, 12_800, 32_000] {
            let allowed = limit.saturating_sub(start);
            for n in 0..=300 {
                let port = out.device.as_mut().unwrap().port(VOICE);
                pump.fill(port, Mix::default(), &record, limit == 32_000, limit)?;
                driver.write(&mut block, 10_000_000);
                if allowed == 0 {
                    assert_eq!(driver.voice_span().2, 0);
                }
                out.poll(driver.1, true)?;
                let now = out.device.as_mut().unwrap().port(VOICE).position();
                assert!(
                    (presented..=allowed).contains(&now),
                    "jump {now} vs {allowed}"
                );
                presented = now;
                if n >= 40 && now == allowed {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(presented, allowed);
            assert_eq!(pump.source_frame(presented), limit.max(start));
        }
        assert!(
            out.device
                .as_mut()
                .unwrap()
                .port(VOICE)
                .audible(0, 32_000 - start)
        );
    }
    Ok(())
}

#[test]
fn repeated_utterances_share_one_request_but_keep_their_own_display_ranges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("spoken"))?;
    let a = setup(&mut db)?;
    let providers = Providers::new()?;
    let mut keys = Keys::new(None);
    keys.set(ELEVEN, Secret::new("offline".into()))?;
    let mut p = Playback::new(1, false);
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut voice = Voice {
        test_route: Some(format!("http://{}", listener.local_addr()?)),
        ..Default::default()
    };
    voice.apply(
        &mut p,
        Settings {
            voice: "fixture".into(),
            model: "eleven_v3".into(),
            autoplay: true,
            enabled: true,
            cache: false,
            aliases: "HQ=headquarters".into(),
            break_ms: 30,
            ..Default::default()
        },
    )?;
    let mut output = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut output, 48000);
    let line = "At HQ, stand still.\n\nAt headquarters, stand still.";
    let request = json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
        {"id":"line","function":{"name":"speak","arguments":json!({"text":line}).to_string()}}
    ]}}]});
    p.accept(
        &mut db,
        &a,
        Stream::complete(request.to_string().as_bytes(), |_, _| true),
        Mode::Ordered,
        10 * SECOND,
    )?;
    p.tick(&mut db, 0)?;
    assert!(p.voice_job(1).is_some());
    assert_eq!(
        voice.tick(
            0,
            &mut p,
            Services {
                db: &mut db,
                providers: &providers,
                output: &mut output,
                keys: &keys
            }
        )?,
        None
    );
    assert!(voice.next.is_none() && voice.repeat.is_some());
    let (mut conn, _) = listener.accept()?;
    conn.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut buf = [0; 4096];
    let mut req = Vec::new();
    while !String::from_utf8_lossy(&req).contains("\"text\":\"At headquarters, stand still.\"") {
        let n = conn.read(&mut buf)?;
        assert_ne!(n, 0);
        req.extend(&buf[..n]);
    }
    let response = packet("At headquarters, stand still.", 0);
    write!(
        conn,
        "HTTP/1.1 200 OK\r\nContent-type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )?;
    drop(conn);
    keys.remove(ELEVEN)?;
    let mut shown = vec![];
    let mut reopened = false;
    for _ in 0..500 {
        let now = fake.1;
        p.tick(&mut db, now)?;
        output.poll(now, true)?;
        assert_eq!(
            voice.tick(
                now,
                &mut p,
                Services {
                    db: &mut db,
                    providers: &providers,
                    output: &mut output,
                    keys: &keys
                }
            )?,
            None
        );
        if let Some(cue) = p.cue() {
            let word = &cue.text[cue.accent_from..];
            assert!(line[cue.at..].starts_with(word));
            if shown.last().map(String::as_str) != Some(word) {
                shown.push(word.to_owned());
            }
        }
        if p.idle() {
            break;
        }
        if !reopened && voice.joined.is_some() {
            // The alias has its own caption map, but both occurrences
            // must keep sharing the only recording, even across a loss.
            fake.disconnect();
            assert!(output.poll(now, true).is_err());
            voice.route_lost(&output, &mut p);
            assert!(voice.repeat.is_some() && voice.joined.is_none());
            fake = Fake::attach(&mut output, 48000);
            fake.1 = now;
            reopened = true;
        }
        fake.write(&mut [0.; 960], 20_000_000);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(reopened);
    assert!(p.idle());
    assert_eq!(db.message(a.reply)?.text, line);
    assert!(
        shown.contains(&"HQ,".into()) && shown.contains(&"headquarters,".into()),
        "{shown:?}"
    );
    assert_eq!(db.speech_usage()?, (0, 0));
    let effect = db.effects(a.reply)?.remove(0);
    let delivery = effect.delivery.unwrap();
    assert_eq!(delivery.voiced.len(), 8);
    assert_eq!(&line[delivery.voiced[5].clone()], "headquarters,");
    Ok(())
}

const FIRST_LINE: &str = "Done now. Stay close.";
fn cached_paragraphs(db: &mut Store, break_ms: u32) -> Result<(Attempt, Playback, Voice, String)> {
    use h_call::speech::Alignment;
    let a = setup(db)?;
    let mut p = Playback::new(20, true);
    p.activate(7);
    let mut voice = Voice::default();
    voice.apply(
        &mut p,
        Settings {
            enabled: true,
            autoplay: true,
            voice: "offline".into(),
            break_ms,
            ..Default::default()
        },
    )?;
    let first = FIRST_LINE;
    let next = "And exhale.";
    let text = format!("{first}\n\n{next}");
    // Each word lasts 100 ms. Only the first sentence is negative, so
    // stale PCM or restarting the entire request is visible at the output.
    for (line, prior, levels) in [
        (first, None, vec![-8192i16, -8192, 8192, 8192]),
        (next, Some(first), vec![4096, 4096]),
    ] {
        let n = levels.len();
        db.cache_speech(
            &voice.settings.synthesis(line, prior),
            &Recording {
                pcm: levels
                    .into_iter()
                    .flat_map(|s| s.to_le_bytes().repeat(3200))
                    .collect(),
                alignment: vec![Alignment {
                    characters: line.split_inclusive(' ').map(str::to_owned).collect(),
                    character_start_times_seconds: (0..n).map(|i| i as f64 / 10.).collect(),
                    character_end_times_seconds: (1..=n).map(|i| i as f64 / 10.).collect(),
                }],
            },
            BUDGET,
        )?;
    }
    let request = json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
        {"id":"a","function":{"name":"speak","arguments":json!({"text":text}).to_string()}},
        {"id":"b","function":{"name":"start","arguments":"{}"}}
    ]}}]});
    p.accept(
        db,
        &a,
        Stream::complete(request.to_string().as_bytes(), |_, _| true),
        Mode::Ordered,
        10 * SECOND,
    )?;
    Ok((a, p, voice, text))
}

#[test]
fn reopening_resamples_only_the_interrupted_sentence_and_keeps_its_successor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("reopen"))?;
    let providers = Providers::new()?;
    let keys = Keys::new(None);
    let (a, mut p, mut voice, text) = cached_paragraphs(&mut db, 0)?;
    let mut output = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut output, 48000);
    let mut block = vec![0.; 960];
    let mut recovered = false;
    let mut resumed = vec![];
    let mut consumed = 0;
    let mut end = None;
    for _ in 0..500 {
        let now = fake.1;
        p.tick(&mut db, now)?;
        output.poll(now, true)?;
        assert_eq!(
            voice.tick(
                now,
                &mut p,
                Services {
                    db: &mut db,
                    providers: &providers,
                    output: &mut output,
                    keys: &keys
                }
            )?,
            None
        );
        if let Some(action) = p.dispatch(&mut db, now)? {
            assert!(recovered && now >= end.unwrap());
            assert!(p.observe(&mut db, now, action, true, "done")?);
            break;
        }
        if !recovered
            && voice.joined.is_some()
            && p.progress().is_some_and(|r| r.displayed == FIRST_LINE)
        {
            assert!(voice.next.is_some());
            let prior = p.progress().cloned();
            let epoch = voice.epoch;
            fake.disconnect();
            assert!(output.poll(now, true).is_err());
            voice.route_lost(&output, &mut p);
            assert_eq!(voice.restart.unwrap().frame, 6400);
            assert_ne!(voice.epoch, epoch);
            assert!(voice.joined.is_none() && voice.next.is_some());
            assert_eq!(p.progress(), prior.as_ref());
            assert!(p.dispatch(&mut db, now)?.is_none());
            fake = Fake::attach(&mut output, 44100);
            fake.1 = now;
            block.resize(882, 0.);
            recovered = true;
            continue;
        }
        if recovered && let Some(cue) = p.cue() {
            let word = &cue.text[cue.accent_from..];
            if !resumed.is_empty() || word == "Stay" {
                if resumed.last().map(String::as_str) != Some(word) {
                    resumed.push(word.to_owned());
                }
                if word == "Stay" {
                    assert_eq!(voice.source_frame(0), 6400);
                    assert_eq!(voice.device_frame(cue.source.unwrap().0), 0);
                } else if word == "And" {
                    assert_eq!(voice.device_frame(cue.source.unwrap().0), 6400);
                }
            }
        }
        fake.write(&mut block, 20_000_000);
        if recovered {
            assert!(block.iter().all(|&s| s >= 0.));
            let (_, through, count) = fake.voice_span();
            consumed += count;
            if through == 12800 {
                end.get_or_insert(fake.1 + 20_000_000);
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(resumed, ["Stay", "close.", "And", "exhale."]);
    assert_eq!(consumed, 44100 * 4 / 10);
    let saved = db.effects(a.reply)?;
    assert_eq!(saved[1].state, "confirmed");
    let progress = saved[0].delivery.as_ref().unwrap();
    assert_eq!(progress.displayed, text);
    assert_eq!(progress.voiced, h_call::captions::tokens(&text));
    assert!(progress.speech_cut.is_none());
    Ok(())
}

#[test]
fn a_held_paragraph_pause_keeps_only_unconsumed_time_through_repeated_reopens() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("paragraph"))?;
    let providers = Providers::new()?;
    let keys = Keys::new(None);
    let (_, mut p, mut voice, _) = cached_paragraphs(&mut db, 1200)?;
    let mut output = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut output, 48000);
    let tick = |now,
                voice: &mut Voice,
                p: &mut Playback,
                db: &mut Store,
                out: &mut Output|
     -> Result<()> {
        p.tick(db, now)?;
        out.poll(now, true)?;
        assert_eq!(
            voice.tick(
                now,
                p,
                Services {
                    db,
                    output: out,
                    providers: &providers,
                    keys: &keys
                },
            )?,
            None
        );
        assert!(p.dispatch(db, now)?.is_none());
        Ok(())
    };
    let mut consumed = 0;
    for _ in 0..300 {
        tick(fake.1, &mut voice, &mut p, &mut db, &mut output)?;
        fake.write(&mut [0.; 960], 0);
        if p.piece().is_some_and(|piece| piece.index == 1) {
            let (_, through, frames) = fake.voice_span();
            assert_eq!(through, 12800);
            consumed += frames;
            if consumed == 380 * 48 {
                break;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(consumed, 380 * 48);
    let now = fake.1;
    p.pause(&mut db, now, true)?;
    output.controls.pause(true);
    let cue = p.cue();
    fake.disconnect();
    assert!(output.poll(now, true).is_err());
    voice.route_lost(&output, &mut p);
    assert_eq!(voice.restart.unwrap().pause_ns, 820_000_000);

    // A replacement can fail before its first callback. Playback is
    // held, so no speech has been queued for this attempt.
    let abandoned = Fake::attach(&mut output, 32000);
    abandoned.disconnect();
    assert!(output.poll(now, true).is_err());
    voice.route_lost(&output, &mut p);
    assert_eq!(voice.restart.unwrap().pause_ns, 820_000_000);

    let mut fresh = Fake::attach(&mut output, 44100);
    fresh.1 = now;
    for _ in 0..10 {
        tick(fresh.1, &mut voice, &mut p, &mut db, &mut output)?;
        fresh.write(&mut [0.; 882], 0);
        assert_eq!(fresh.voice_span().2, 0);
        assert_eq!(p.cue(), cue);
    }
    let now = fresh.1;
    p.pause(&mut db, now, false)?;
    output.controls.pause(false);
    tick(now, &mut voice, &mut p, &mut db, &mut output)?;
    // Prepared silence can also be lost before the callback consumes it.
    assert!(voice.pump.as_ref().unwrap().written > 0);
    fresh.disconnect();
    assert!(output.poll(now, true).is_err());
    voice.route_lost(&output, &mut p);
    assert_eq!(voice.restart.unwrap().pause_ns, 820_000_000);

    let mut last = Fake::attach(&mut output, 44100);
    last.1 = now;
    let mut silence = 0;
    for _ in 0..250 {
        tick(last.1, &mut voice, &mut p, &mut db, &mut output)?;
        last.write(&mut [0.; 882], 0);
        let (_, through, frames) = last.voice_span();
        if through > 0 {
            break;
        }
        assert_eq!(p.cue(), cue);
        silence += frames;
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(silence, 82 * 441);
    assert!(last.voice_span().1 > 0);
    // Lose the device immediately after the first spoken samples, before
    // the controller has polled their report. No pause can replay.
    last.disconnect();
    assert!(output.poll(last.1, true).is_err());
    voice.route_lost(&output, &mut p);
    assert_eq!(voice.restart.unwrap().pause_ns, 0);
    Ok(())
}

#[test]
fn old_entries_and_prefetch_do_not_inflate_remaining_silence() -> Result<()> {
    let mut pump = Pump::new(
        48000,
        Mix::default(),
        Start {
            frame: 0,
            pause_ns: 50_000_000,
        },
    )?;
    pump.written = 1200;
    assert_eq!(pump.remaining_pause_ns(5000, 0), 50_000_000);
    pump.written = 3000;
    assert_eq!(pump.remaining_pause_ns(4200, 2400), 25_000_000);
    assert_eq!(pump.remaining_pause_ns(2600, 2400), 0);
    Ok(())
}

#[test]
fn a_ready_interior_split_crosses_one_callback_without_a_pause_or_early_action() -> Result<()> {
    use h_call::speech::Alignment;
    let providers = Providers::new()?;
    let keys = Keys::new(None);
    for control in [
        "play",
        "mute",
        "pause",
        "stop",
        "stop gap",
        "stop tts gap",
        "paragraph",
    ] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("join"))?;
        let a = setup(&mut db)?;
        let mut voice = Voice::default();
        let mut p = Playback::new(54, true);
        p.activate(7);
        voice.apply(
            &mut p,
            Settings {
                enabled: true,
                autoplay: true,
                voice: "fixture".into(),
                break_ms: 1200,
                ..Default::default()
            },
        )?;
        let mut output = Output::new(Gates::new(), Instant::now());
        let mut fake = Fake::attach(&mut output, 48000);
        let first = format!("{}now.", "me ".repeat(59));
        let next = "Step back.";
        let divider = if control == "paragraph" { "\n\n" } else { " " };
        let text = format!("{first}{divider}{next}");
        let mut samples = 0;
        let mut gap_frames = 0;
        let raw = json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
            {"id":"one","function":{"name":"speak","arguments":json!({"text":text}).to_string()}},
            {"id":"two","function":{"name":"start","arguments":"{}"}}
        ]}}]});
        p.accept(
            &mut db,
            &a,
            Stream::complete(raw.to_string().as_bytes(), |_, _| true),
            Mode::Ordered,
            SECOND * 10,
        )?;
        p.tick(&mut db, 0)?;
        assert_eq!(p.voice_job(0).unwrap().1, first);
        assert_eq!(p.voice_job(1).unwrap().1, next);
        let first_words = first
            .split_inclusive(' ')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut end = (1..=60).map(|i| i as f64 * 0.01).collect::<Vec<_>>();
        end[59] = 0.605;
        let head = Alignment {
            characters: first_words,
            character_start_times_seconds: (0..60).map(|i| i as f64 * 0.01).collect(),
            character_end_times_seconds: end,
        };
        let tail = Alignment {
            characters: vec!["Step ".into(), "back.".into()],
            character_start_times_seconds: vec![0., 0.1],
            character_end_times_seconds: vec![0.1, 0.2],
        };
        const FIRST: usize = 19360; // 605 ms, in the middle of a 10 ms buffer
        for (line, prior, count, timing) in [
            (first.as_str(), None, FIRST, head),
            (next, Some(first.as_str()), 6400, tail),
        ] {
            db.cache_speech(
                &voice.settings.synthesis(line, prior),
                &Recording {
                    pcm: vec![0; count * 2],
                    alignment: vec![timing],
                },
                BUDGET,
            )?;
        }
        let mut through = 0;
        let mut prepared_early = false;
        let mut epoch = None;
        let mut boundary = false;
        let mut tail_visible = false;
        let mut projected_across = false;
        let mut finished = None;
        let mut altered = false;
        for _ in 0..250 {
            let now = fake.1;
            p.tick(&mut db, now)?;
            output.poll(now, true)?;
            assert_eq!(
                voice.tick(
                    now,
                    &mut p,
                    Services {
                        db: &mut db,
                        providers: &providers,
                        keys: &keys,
                        output: &mut output
                    }
                )?,
                None
            );
            if let Some((_, next)) = &voice.joined
                && voice.pump.as_ref().unwrap().converted < FIRST as u64
            {
                assert!(next.sent > 0);
                assert_eq!(next.written, 0, "successor overtook the first recording");
                prepared_early = true;
            }
            if voice.joined.is_some() && voice.device_frame(0) == 0 && p.cue().is_some() {
                let port = output.device.as_mut().unwrap().port(VOICE);
                let before = p.progress().cloned();
                let lead = 30_000_000;
                let projected = port.projected(now + lead);
                let cue = p.project(lead, Some(projected)).unwrap();
                let result = p.successor(0, Some(FIRST as u64), |frame| port.deadline(frame));
                // Prepared data alone is insufficient, even during a
                // paragraph break. Only device-submitted stamps predict.
                if projected > FIRST as u64 {
                    assert_eq!(cue.at, first.len() + divider.len());
                    assert_eq!(cue.source, Some((FIRST as u64, FIRST as u64 + 3200)));
                    let (at, candidate) = result.unwrap();
                    assert_eq!(candidate.at, cue.at);
                    assert!(at > now && at <= now + lead);
                    assert!(p.cue().is_none_or(|c| c.at < first.len()));
                    assert_eq!(p.progress(), before.as_ref());
                    projected_across = true;
                } else {
                    assert!(cue.at < first.len());
                    if port.deadline(FIRST as u64 + 1).is_none() {
                        assert!(result.is_none());
                    }
                }
            }
            if let Some(cue) = p.cue().filter(|c| c.at > first.len()) {
                assert!(boundary, "successor revealed before any of its frames");
                assert_eq!(voice.device_frame(0), FIRST as u64);
                if cue.at == first.len() + divider.len() {
                    assert_eq!(cue.source, Some((0, 3200)));
                    tail_visible = true;
                }
            }
            if let Some(action) = p.dispatch(&mut db, now)? {
                assert!(tail_visible && now >= finished.unwrap());
                assert!(p.observe(&mut db, now, action, true, "ok")?);
                break;
            }
            if !altered
                && voice
                    .joined
                    .as_ref()
                    .is_some_and(|(_, pump)| control == "paragraph" || pump.converted > 0)
            {
                altered = true;
                if control.starts_with("stop") {
                    if control.ends_with("gap") {
                        fake.disconnect();
                        assert!(output.poll(now, true).is_err());
                        voice.route_lost(&output, &mut p);
                        assert!(voice.restart.is_some());
                    }
                    voice.interrupt(&output, &mut p);
                    assert!(voice.active.is_none() && voice.next.is_none());
                    assert!(voice.restart.is_none() && voice.joined.is_none());
                    if control == "stop tts gap" {
                        let held = p.cue();
                        p.stop_tts(a.turn, now);
                        assert!(p.piece().is_none());
                        assert_eq!(p.cue().unwrap().at, held.unwrap().at);
                        assert!(p.dispatch(&mut db, now)?.is_none());
                    } else {
                        p.cut(&mut db, &a, &Stream::default(), "", None)?;
                    }
                    if control.ends_with("gap") {
                        fake = Fake::attach(&mut output, 48000);
                        fake.1 = now;
                        assert_eq!(
                            voice.tick(
                                now,
                                &mut p,
                                Services {
                                    db: &mut db,
                                    providers: &providers,
                                    keys: &keys,
                                    output: &mut output
                                }
                            )?,
                            None
                        );
                    }
                    fake.write(&mut [0.; 960], 20_000_000);
                    assert_eq!(fake.voice_span().2, 0);
                    if control == "stop tts gap" {
                        let later = now + 5 * SECOND;
                        let action = p.dispatch(&mut db, later)?.unwrap();
                        assert!(p.observe(&mut db, later, action, true, "ok")?);
                        assert!(p.dispatch(&mut db, later)?.is_none());
                    } else {
                        assert!(db.effects(a.reply)?.iter().all(|e| e.state == "cancelled"));
                    }
                    assert_eq!(db.message(a.reply)?.text, text);
                    break;
                }
                if control == "pause" {
                    p.pause(&mut db, now, true)?;
                    output.controls.pause(true);
                    let held = p.progress().cloned();
                    for _ in 0..5 {
                        fake.write(&mut [0.; 960], 20_000_000);
                        assert_eq!(fake.voice_span().2, 0);
                        output.poll(fake.1, true)?;
                        assert!(p.dispatch(&mut db, fake.1)?.is_none());
                        assert_eq!(p.progress(), held.as_ref());
                    }
                    p.pause(&mut db, fake.1, false)?;
                    output.controls.pause(false);
                }
            }
            if control == "mute" {
                let muted = through == 19200;
                output.controls.mute(muted);
                p.mute(muted);
            }
            fake.write(&mut [0.; 960], 20_000_000);
            let (lease, pos, consumed) = fake.voice_span();
            if finished.is_none() && (through > 0 || consumed > 0) {
                assert_eq!(*epoch.get_or_insert(lease), lease);
                samples += consumed;
                if pos == FIRST as u64 {
                    assert_eq!(
                        control, "paragraph",
                        "stalled at split after {through} frames, consumed {consumed} device frames"
                    );
                    gap_frames += 1;
                }
                if pos == FIRST as u64 + 6400 {
                    assert_eq!(consumed, 240);
                    finished = Some(fake.1 + 15_000_000);
                } else {
                    assert_eq!(
                        consumed, 480,
                        "short buffer after {through} frames in {control}"
                    );
                }
                if through == 19200 {
                    assert_eq!(
                        pos,
                        if control == "paragraph" { 19360 } else { 19520 },
                        "wrong position in shared callback"
                    );
                    boundary = true;
                }
                through = pos;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(prepared_early, "worker started too late for {control}");
        assert!(altered);
        if !control.starts_with("stop") {
            assert!(boundary && tail_visible);
            if control != "paragraph" {
                assert!(projected_across);
            }
            let gap = if control == "paragraph" { 1200 } else { 0 };
            assert_eq!(gap_frames, gap / 10);
            assert_eq!(samples, (805 + gap) * 48);
            let saved = db.effects(a.reply)?;
            assert_eq!(saved[1].state, "confirmed");
            let receipt = saved[0].delivery.as_ref().unwrap();
            assert_eq!(receipt.displayed, text);
            let reported = receipt
                .voiced
                .iter()
                .map(|r| &text[r.clone()])
                .collect::<Vec<_>>();
            assert!(reported.contains(&"back."));
            assert_eq!(reported.contains(&"Step"), control != "mute");
            assert_eq!(reported.contains(&"now."), control != "mute");
        }
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn adjacent_prefetch_survives_a_failed_presentation_write_without_resynthesis() -> Result<()> {
    let providers = Providers::new()?;
    for second in ["Exhale.", "Inhale."] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("speech.sqlite");
        let mut db = Store::create(&path)?;
        let a = setup(&mut db)?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let mut keys = Keys::new(None);
        keys.set(ELEVEN, Secret::new("offline".into()))?;
        let mut voice = Voice {
            test_route: Some(format!("http://{}", listener.local_addr()?)),
            ..Default::default()
        };
        let mut p = Playback::new(12, true);
        p.activate(7);
        voice.apply(
            &mut p,
            Settings {
                enabled: true,
                autoplay: true,
                voice: "fixture".into(),
                cache: false,
                ..Default::default()
            },
        )?;
        let raw = json!({"choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
            {"id":"one","function":{"name":"speak","arguments":json!({"text":"Inhale."}).to_string()}},
            {"id":"two","function":{"name":"speak","arguments":json!({"text":second}).to_string()}},
            {"id":"three","function":{"name":"start","arguments":"{}"}}
        ]}}]});
        p.accept_live(
            &mut db,
            &a,
            Stream::complete(raw.to_string().as_bytes(), |_, _| true),
            Mode::Ordered,
            0,
        )?;
        p.tick(&mut db, 0)?;
        let next = p.voice_job(1).unwrap().0;
        let mut output = Output::new(Gates::new(), Instant::now());
        let mut driver = Fake::attach(&mut output, 48_000);
        let mut tick = |p: &mut Playback, db: &mut Store, keys: &Keys, now| {
            output.poll(now, true)?;
            voice.tick(
                now,
                p,
                Services {
                    db,
                    providers: &providers,
                    output: &mut output,
                    keys,
                },
            )
        };
        assert_eq!(tick(&mut p, &mut db, &keys, 0)?, None);
        // Serve each distinct synthesis once, then make a duplicate request
        // impossible. The repeated line must reuse its earlier recording.
        let mut expected = std::collections::BTreeSet::from(["Inhale.", second]);
        listener.set_nonblocking(true)?;
        let until = Instant::now() + Duration::from_secs(5);
        while !expected.is_empty() {
            let (mut conn, _) = match listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < until, "missing prefetch: {expected:?}");
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            conn.set_nonblocking(false)?;
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut request = vec![];
            let body = loop {
                let mut buf = [0; 1024];
                let n = conn.read(&mut buf)?;
                assert_ne!(n, 0);
                request.extend_from_slice(&buf[..n]);
                if let Some(i) = request.windows(4).position(|b| b == b"\r\n\r\n")
                    && let Ok(body) = serde_json::from_slice::<serde_json::Value>(&request[i + 4..])
                {
                    break body;
                }
            };
            let text = body["text"].as_str().unwrap();
            assert!(expected.remove(text));
            let data = packet(text, 0);
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
                data.len()
            )?;
        }
        keys.remove(ELEVEN)?;
        let lock = crate::block_writes(&path)?;
        loop {
            assert!(Instant::now() < until, "first presentation never finished");
            driver.write(&mut [0.; 960], 0);
            match tick(&mut p, &mut db, &keys, driver.1) {
                Err(Error::Database(_)) => break,
                result => assert_eq!(result?, None),
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert!(p.piece().is_none());
        // The host continues audio ticks while the required write backs off.
        for _ in 0..25 {
            driver.write(&mut [0.; 960], 0);
            assert_eq!(driver.voice_span().2, 0);
            assert_eq!(tick(&mut p, &mut db, &keys, driver.1)?, None);
        }
        if second == "Inhale." {
            // The retry can succeed during a hold, before the second clip
            // becomes playable. Its shared PCM must survive that gap too.
            assert!(p.pause(&mut db, driver.1, true).is_err());
            assert!(p.paused());
        }
        drop(lock);
        if p.paused() {
            p.tick(&mut db, driver.1)?;
            assert!(p.piece().is_none());
            assert_eq!(tick(&mut p, &mut db, &keys, driver.1)?, None);
            p.pause(&mut db, driver.1, false)?;
        }
        p.tick(&mut db, driver.1)?;
        assert_eq!(p.piece(), Some(next));
        assert_eq!(db.message(a.reply)?.text, "Inhale.");
        loop {
            assert!(Instant::now() < until, "second presentation never finished");
            driver.write(&mut [0.; 960], 0);
            assert_eq!(tick(&mut p, &mut db, &keys, driver.1)?, None);
            if let Some(action) = p.dispatch(&mut db, driver.1)? {
                assert!(p.observe(&mut db, driver.1, action, true, "ok")?);
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert!(p.idle());
        assert_eq!(db.message(a.reply)?.text, format!("Inhale.\n\n{second}"));
        assert_eq!(db.speech_usage()?, (0, 0));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_temporarily_unreadable_recording_cannot_start_synthesis_or_skip_actions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("speech.sqlite");
    let mut db = Store::create(&path)?;
    let providers = Providers::new()?;
    let keys = Keys::new(None);
    let (a, mut p, mut voice, _) = cached_paragraphs(&mut db, 0)?;
    // Larger than the page cache, below the default WAL checkpoint.
    // Accessing the blob must go to disk even with a warm index.
    let recording = Recording {
        pcm: vec![0; 3 * 1024 * 1024],
        alignment: vec![],
    };
    assert!(db.cache_speech(
        &voice.settings.synthesis(FIRST_LINE, None),
        &recording,
        BUDGET
    )?);
    let mut output = Output::new(Gates::new(), Instant::now());
    let _driver = Fake::attach(&mut output, 48000);
    p.tick(&mut db, 0)?;
    let piece = p.piece().unwrap();
    let lock = crate::block_writes(&path)?;
    let tick = |voice: &mut Voice, p: &mut Playback, db: &mut Store, output: &mut Output, now| {
        voice.tick(
            now,
            p,
            Services {
                db,
                providers: &providers,
                output,
                keys: &keys,
            },
        )
    };
    assert!(matches!(
        tick(&mut voice, &mut p, &mut db, &mut output, 0),
        Err(Error::Database(_))
    ));
    assert_eq!(p.piece(), Some(piece));
    assert!(tick(&mut voice, &mut p, &mut db, &mut output, SECOND / 8)?.is_none());
    assert!(voice.active.is_none());
    drop(lock);
    assert!(tick(&mut voice, &mut p, &mut db, &mut output, SECOND / 4)?.is_none());
    assert!(
        voice
            .active
            .is_some_and(|v| v.cached && v.record.pcm.len() == recording.pcm.len())
    );
    assert_eq!(p.piece(), Some(piece));
    assert!(p.dispatch(&mut db, SECOND / 2)?.is_none());
    assert!(db.effects(a.reply)?.iter().all(|a| a.state == "proposed"));
    Ok(())
}
