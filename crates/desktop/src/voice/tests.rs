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
fn speech_survives_stall_mute_and_pause_then_replays_offline() -> Result<()> {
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
            for _ in 0..20 {
                fake.write(&mut sample, 20_000_000);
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
    p.toggle(&mut db, a.reply)?;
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
        fake.write(&mut sample, 20_000_000);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(p.idle());
    assert_eq!(stored, db.effects(a.reply)?);
    Ok(())
}

#[test]
fn late_word_timestamps_bound_the_device_queue_without_skipping_a_frame() -> Result<()> {
    for hz in [44_100, 48_000] {
        let mut out = Output::new(Gates::new(), Instant::now());
        let mut driver = Fake::attach(&mut out, hz);
        let mut pump = Pump::new(hz, Mix::default(), 0)?;
        let record = Recording {
            pcm: vec![0; 64_000],
            alignment: vec![],
        };
        let mut block = vec![0f32; hz as usize / 50];
        let mut presented = 0;
        for limit in [0, 3200, 12_800, 32_000] {
            for n in 0..=300 {
                let port = out.device.as_mut().unwrap().port(VOICE);
                pump.fill(port, Mix::default(), &record, limit == 32_000, limit)?;
                driver.write(&mut block, 10_000_000);
                out.poll(driver.1, true)?;
                let now = out.device.as_mut().unwrap().port(VOICE).position();
                assert!((presented..=limit).contains(&now), "jump {now} vs {limit}");
                presented = now;
                if n >= 40 && now == limit {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(presented, limit);
        }
        assert!(out.device.as_mut().unwrap().port(VOICE).audible(0, 32_000));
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
        fake.write(&mut [0.; 960], 20_000_000);
        thread::sleep(Duration::from_millis(1));
    }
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

#[test]
fn a_ready_interior_split_crosses_one_callback_without_a_pause_or_early_action() -> Result<()> {
    use h_call::speech::Alignment;
    let providers = Providers::new()?;
    let keys = Keys::new(None);
    for control in ["play", "mute", "pause", "stop", "paragraph"] {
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
            if voice.joined.is_some() && voice.base() == 0 {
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
                assert_eq!(voice.base(), FIRST as u64);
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
                if control == "stop" {
                    voice.interrupt(&output, &mut p);
                    p.cut(&mut db, &a, &Stream::default(), "", None)?;
                    fake.write(&mut [0.; 960], 20_000_000);
                    assert_eq!(fake.voice_span().2, 0);
                    assert!(db.effects(a.reply)?.iter().all(|e| e.state == "cancelled"));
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
                    assert_eq!(control, "paragraph");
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
        assert!(altered);
        if control != "stop" {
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
