//! The real controller, provider adapter, ElevenLabs streaming path,
//! caption stage state, callback and journal. No device, profile or cloud.
#[cfg(feature = "media")]
mod guided;
use super::*;
use crate::{output::Fake, secrets::Secret};
use base64::{Engine, engine::general_purpose::STANDARD};
use h_call::voice_fx::Preset as Fx;
use serde_json::{Value, json};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    thread,
};

use super::fixture_connection as accept;

fn respond(mut socket: TcpStream, body: Value) {
    let data = body.to_string();
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{data}",data.len()).unwrap();
}

fn fixture() -> Result<(Scratch, Fake, TcpListener, thread::JoinHandle<()>)> {
    scripted(vec![
        ("speak", json!({"text":"All set for this.\n\nBreathe in."})),
        ("voice_fx", json!({"preset":"ethereal"})),
        ("speak", json!({"text":"Take your time."})),
        ("voice_fx", json!({"preset":"off"})),
    ])
}
fn scripted(
    script: Vec<(&'static str, Value)>,
) -> Result<(Scratch, Fake, TcpListener, thread::JoinHandle<()>)> {
    let (mut app, driver, speech, worker) = prepare_script(script)?;
    app.handle(Input::Compose("Guide me".into()))?;
    app.handle(Input::Send)?;
    Ok((app, driver, speech, worker))
}
fn prepare_script(
    script: Vec<(&'static str, Value)>,
) -> Result<(Scratch, Fake, TcpListener, thread::JoinHandle<()>)> {
    let mut app = Scratch::new()?;
    let model = TcpListener::bind("127.0.0.1:0")?;
    let speech = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/responses", model.local_addr()?);
    let voice = format!("http://{}/voice", speech.local_addr()?);
    let worker = thread::spawn(move || {
        let mut socket = accept(&model);
        let request = http_request(&mut socket).unwrap();
        assert!(request["tools"].to_string().contains("voice_fx"));
        let items=script.into_iter().enumerate().map(|(i,(name,args))|
            json!({"type":"function","id":format!("s{i}"),"function":{"name":name,"arguments":args.to_string()}})).collect::<Vec<_>>();
        respond(
            socket,
            json!({"model":"local","choices":[{"finish_reason":"tool_calls","message":{"tool_calls":items}}]}),
        );
    });
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Endpoint(endpoint))?;
    app.handle(Input::Speak)?;
    app.handle(Input::Prompt(prompts::Control::Allow(
        "core/voice_fx".into(),
        true,
    )))?;
    app.handle(Input::Save)?;
    use sound::Control::*;
    for setting in [
        Enabled(true),
        Auto(true),
        SetVoice("fixture".into()),
        Key(sound::Field(Secret::new("test".into()))),
        Level(10, 175),
        Cache(true),
        Save,
    ] {
        app.handle(Input::Sound(setting))?;
    }
    let driver = app.db.run(move |e| Ok(e.fixture_speech(voice)))?;
    Ok((app, driver, speech, worker))
}

fn line(text: &str) -> Value {
    let n = text.chars().count();
    json!({
        "audio_base64":STANDARD.encode(vec![0;n*1280]),
        "alignment":{
            "characters":text.chars().map(|c|c.to_string()).collect::<Vec<_>>(),
            "character_start_times_seconds":(0..n).map(|x|x as f64*0.02).collect::<Vec<_>>(),
            "character_end_times_seconds":(1..=n).map(|x|x as f64*0.02).collect::<Vec<_>>(),
        }
    })
}
struct Clock {
    start: Instant,
    origin: u64,
    driver: Fake,
}
impl Clock {
    fn new(driver: Fake) -> Self {
        Self {
            start: Instant::now(),
            origin: driver.1,
            driver,
        }
    }
    fn step(&mut self, app: &mut Scratch) -> Result<()> {
        let time = self.start.elapsed();
        assert!(
            time < Duration::from_secs(10),
            "{} {}",
            app.active.status,
            app.state.caption
        );
        while self.driver.1 <= self.origin + time.as_nanos() as u64 {
            let mut samples = [0.; 960];
            self.driver.write(&mut samples, 20_000_000);
            assert!(samples.iter().all(|x| *x == 0.));
        }
        app.poll()?;
        thread::sleep(Duration::from_millis(4));
        Ok(())
    }
}

#[test]
fn multi_utterance_voice_action_captions_stop_tts_then_cache_only_replay() -> Result<()> {
    let (mut app, driver, speech, worker) = fixture()?;
    let service = thread::spawn(move || {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..3 {
            let mut socket = accept(&speech);
            let data = read_request(&mut socket, "/voice", None).unwrap();
            let text = data["text"].as_str().unwrap();
            assert!(seen.insert(text.to_owned()));
            match text {
                "All set for this." | "Take your time." => assert!(data["previous_text"].is_null()),
                "Breathe in." => assert_eq!(data["previous_text"], "All set for this."),
                _ => panic!("unexpected utterance: {text:?}"),
            }
            respond(socket, line(text));
        }
        speech
    });
    let mut clock = Clock::new(driver);
    let id = app.active.deck[0].assistant;
    let mut paused = false;
    let mut heard_first = None;
    let mut stopped = None;
    let mut saw_final = false;
    while app.running() {
        clock.step(&mut app)?;
        if !paused && app.state.caption.as_ref() == "All" {
            assert!(
                app.state
                    .cue
                    .as_ref()
                    .is_some_and(|c| c.onsets.as_deref() == Some(&[0, 21845, 43690]))
            );
            paused = true;
            app.handle(Input::Pause)?;
            let held = app.state.cue.clone();
            for _ in 0..15 {
                clock.step(&mut app)?;
            }
            assert_eq!(held, app.state.cue);
            app.handle(Input::HoldDialogue)?;
            app.handle(Input::Pause)?;
            assert!(app.state.dialogue_held && !app.state.paused);
            let motion = app.state.motion;
            for _ in 0..30 {
                clock.step(&mut app)?;
            }
            assert!(app.state.motion > motion);
            assert_eq!(held, app.state.cue);
            assert_eq!(app.state.effect, Fx::Off);
            app.handle(Input::HoldDialogue)?;
        }
        if app.state.caption.contains("Breathe") && heard_first.is_none() {
            assert_eq!(app.state.effect, Fx::Off);
            heard_first = Some(Instant::now());
        }
        if app.state.effect == Fx::Ethereal
            && stopped.is_none()
            && app.state.caption.as_ref() == "Take"
        {
            assert!(heard_first.unwrap().elapsed() >= Duration::from_millis(180));
            assert!(
                app.active
                    .card
                    .answer
                    .contains("this.\n\nBreathe in.\n\nTake")
            );
            app.handle(Input::Sound(sound::Control::StopVoice))?;
            assert!(!app.state.speaking);
            stopped = Some(Instant::now());
        }
        if stopped.is_some() && app.state.caption.ends_with("time.") {
            saw_final = true;
            assert_eq!(app.state.effect, Fx::Ethereal);
        }
    }
    worker.join().unwrap();
    let server = service.join().unwrap();
    assert!(paused && saw_final && stopped.unwrap().elapsed() >= Duration::from_millis(500));
    assert_eq!(app.state.effect, Fx::Off);
    let notices = app.state.activity.clone();
    assert_eq!(notices.len(), 2);
    assert!(
        notices
            .iter()
            .all(|a| a.label == "voice_fx" && a.ok == Some(true))
    );
    assert_eq!(
        app.active.card.answer,
        "All set for this.\n\nBreathe in.\n\nTake your time."
    );
    let saved = app.db.run(move |h| h.db.effects(id))?;
    assert_eq!(
        saved.iter().map(|e| e.state.as_str()).collect::<Vec<_>>(),
        ["presented", "confirmed", "presented", "confirmed"]
    );
    assert_eq!(saved[0].delivery.as_ref().unwrap().voiced.len(), 6);
    assert!(saved[2].delivery.as_ref().unwrap().voiced.len() <= 1);
    assert!(saved[0].delivery.as_ref().unwrap().speech_cut.is_none());
    let cut = saved[2].delivery.as_ref().unwrap().speech_cut.unwrap();
    assert!(
        cut.estimated_output_end_ms
            .unwrap()
            .abs_diff(cut.requested_ms)
            < 1000
    );
    app.handle(Input::Sound(sound::Control::Mute))?;
    while app.active.card.probe.is_some() {
        clock.step(&mut app)?;
    }
    assert!(app.active.card.cached);
    app.handle(Input::CachedReplay(id))?;
    let mut reached_last = false;
    while app.running() {
        clock.step(&mut app)?;
        assert_eq!(app.state.effect, Fx::Off);
        if app.state.caption.contains("Take") {
            reached_last = true
        }
    }
    assert!(reached_last);
    assert!(
        server
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    );
    assert_eq!(saved, app.db.run(move |h| h.db.effects(id))?);
    // History playback must not reannounce earlier actions, even if a
    // previously displayed notice has aged out while we were listening.
    assert!(std::sync::Arc::ptr_eq(&notices, &app.state.activity));
    // Eviction after a successful probe must never turn a free play into
    // a synthesis request, even when a live credential is still available.
    while app.active.card.probe.is_some() {
        clock.step(&mut app)?;
    }
    assert!(app.active.card.cached);
    app.db.run(|h| h.db.clear_speech_cache())?;
    app.handle(Input::CachedReplay(id))?;
    while app.running() {
        clock.step(&mut app)?;
    }
    assert!(
        app.state.status.contains("no longer available"),
        "{}",
        app.state.status
    );
    assert!(
        server
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    );
    Ok(())
}

#[test]
fn loss_of_output_during_first_line_never_releases_a_later_effect() -> Result<()> {
    let (mut app, driver, speech, worker) = fixture()?;
    let service = thread::spawn(move || {
        for _ in 0..2 {
            let mut socket = accept(&speech);
            let data = read_request(&mut socket, "/voice", None).unwrap();
            respond(socket, line(data["text"].as_str().unwrap()));
        }
    });
    let id = app.active.deck[0].assistant;
    let mut clock = Clock::new(driver);
    while app.state.caption.is_empty() {
        clock.step(&mut app)?;
    }
    clock.driver.disconnect();
    drain(&mut app);
    service.join().unwrap();
    worker.join().unwrap();
    assert_eq!(app.state.effect, Fx::Off);
    let events = app.db.run(move |h| h.db.effects(id))?;
    assert!(events.iter().all(|e| e.state == "skipped"));
    assert!(!app.active.card.answer.contains("Take"));
    assert!(app.active.card.answer.starts_with("All"));
    Ok(())
}

#[test]
fn saved_voices_page_without_sending_dialogue_or_switching_and_test_is_ephemeral() -> Result<()> {
    use sound::Control::*;
    use std::io::{BufRead, BufReader};
    let mut app = Scratch::new()?;
    let server = TcpListener::bind("127.0.0.1:0")?;
    let prefix = format!("http://{}", server.local_addr()?);
    let fake = app.db.run(move |h| Ok(h.fixture_speech(prefix)))?;
    let mut clock = Clock::new(fake);
    let worker = thread::spawn(move || {
        let mut models = false;
        for _ in 0..3 {
            let mut stream = accept(&server);
            let mut request = String::new();
            let mut source = BufReader::new(&mut stream);
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(source.read_line(&mut request).unwrap(), 0);
                assert!(request.len() < 8192);
            }
            assert!(request.to_lowercase().contains("xi-api-key: lookup-only"));
            assert!(!request.contains("private draft"));
            let body = if request.starts_with("GET /v1/models ") {
                models = true;
                json!([{"model_id":"enabled","name":"Speech","can_do_text_to_speech":true},
                    {"model_id":"transcribe","can_do_text_to_speech":false}])
            } else {
                assert!(
                    request.starts_with("GET /v2/voices?") && request.contains("voice_type=saved")
                );
                if request.contains("next_page_token=") {
                    assert!(request.contains("next_page_token=a%26b%3Dc"));
                    json!({"voices":[{"name":"Ada","voice_id":"id1"},{"name":"Duplicate","voice_id":"id1"}]})
                } else {
                    json!({"has_more":true,"next_page_token":"a&b=c","voices":[
                        {"name":"Zoe","voice_id":"id2"},{"name":"Invalid","voice_id":"../unsafe"}]})
                }
            };
            respond(stream, body);
        }
        assert!(models);
        let mut stream = accept(&server);
        let req = read_request(&mut stream, "/", None).unwrap();
        assert_eq!(req["text"], "Hello!");
        assert_eq!(req["model_id"], "enabled");
        let body = serde_json::to_string_pretty(&line("Hello!")).unwrap();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    });
    app.handle(Input::Compose("private draft".into()))?;
    app.handle(Input::Sound(Open))?;
    assert!(!app.sound.looking_up());
    assert!(app.handle(Input::Sound(Lookup)).is_err());
    app.handle(Input::Sound(Key(sound::Field(Secret::new(
        "lookup-only".into(),
    )))))?;
    app.handle(Input::Sound(SetVoice("previous".into())))?;
    app.handle(Input::Sound(Lookup))?;
    while app.sound.looking_up() {
        clock.step(&mut app)?;
    }
    assert_eq!(app.sound.config.voice, "previous");
    let d = &app.sound.directory;
    assert!(d.note.is_empty(), "{}", d.note);
    assert_eq!(
        d.voices.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["id1", "id2"]
    );
    assert_eq!(d.models.len(), 1);
    assert_eq!(d.models[0].id, "enabled");
    for c in [
        Enabled(true),
        SetVoice("id1".into()),
        SetModel("enabled".into()),
        Streaming(false),
        Save,
    ] {
        app.handle(Input::Sound(c))?;
    }
    app.handle(Input::Sound(SetVoice("other".into())))?;
    assert!(app.handle(Input::Sound(Test)).is_err());
    app.handle(Input::Sound(SetVoice("id1".into())))?;
    app.handle(Input::Sound(Test))?;
    assert!(app.running() && app.state.checking_voice);
    assert_eq!(app.active.status, "Testing the saved voice");
    assert!(app.state.status.is_empty());
    let mut seen = false;
    while app.running() {
        clock.step(&mut app)?;
        seen |= app.state.caption.as_ref() == "Hello!";
    }
    worker.join().unwrap();
    assert!(seen);
    assert!(app.active.deck.is_empty() && app.state.replay.is_none());
    assert_eq!(app.active.status, "Voice test ended");
    assert!(app.db.selected(app.active.call)?.is_none());
    assert_eq!(app.active.composer.text(), "private draft");
    assert_eq!(app.db.run(|h| h.db.speech_usage())?.0, 1);
    app.handle(Input::Sound(Streaming(true)))?;
    app.handle(Input::Sound(Save))?;
    app.handle(Input::Sound(Test))?;
    let mut replayed = false;
    while app.running() {
        clock.step(&mut app)?;
        replayed |= app.state.caption.as_ref() == "Hello!";
    }
    assert!(replayed);
    assert_eq!(app.db.run(|h| h.db.speech_usage())?.0, 1);
    app.handle(Input::Sound(Test))?;
    app.handle(Input::Skip)?;
    assert!(!app.running());
    app.handle(Input::Sound(Forget))?;
    assert!(app.sound.directory.voices.is_empty());
    Ok(())
}

#[test]
#[ignore = "real installed helper with loopback voice and simulated output"]
fn speech_to_stereo_stop_either_side_of_callback_commit() -> Result<()> {
    use crate::plugins::{Review, fixture};
    use plugins::Control::*;
    const DELAY: u64 = 20_000_000;
    const TEXT: &str = "I will start now.";
    for scenario in [
        "stop before",
        "stop after",
        "steer after",
        "timeout",
        #[cfg(windows)]
        "timeout with failed write",
    ] {
        let mut app = Scratch::new()?;
        let root = app.db.run(|h| Ok(h.plugins.root.clone()))?;
        let package = Review::read(fixture())?.install(&root)?;
        app.db
            .run(move |h| h.plugins.register(&mut h.db, package))?;
        app.handle(Input::Plugin(Open))?;
        app.handle(Input::Plugin(Enable("binaural".into())))?;
        let until = Instant::now() + Duration::from_secs(10);
        while app.state.plugin.manifest.is_none() {
            assert!(Instant::now() < until);
            app.tick();
            thread::sleep(Duration::from_millis(4));
        }
        app.handle(Input::Plugin(Close))?;
        let model = TcpListener::bind("127.0.0.1:0")?;
        let speech = TcpListener::bind("127.0.0.1:0")?;
        let voice = format!("http://{}/voice", speech.local_addr()?);
        app.handle(Input::Model("local".into()))?;
        app.handle(Input::Endpoint(format!(
            "http://{}/responses",
            model.local_addr()?
        )))?;
        app.handle(Input::Speak)?;
        app.handle(Input::Prompt(prompts::Control::Allow(
            "binaural/play_binaural".into(),
            true,
        )))?;
        app.handle(Input::Save)?;
        let server = thread::spawn(move || {
            let mut socket = accept(&model);
            let body = http_request(&mut socket).unwrap();
            assert!(body["tools"].to_string().contains("play_binaural"));
            let items=[
                ("speak",json!({"text":TEXT})),
                ("play_binaural",json!({"preset":"theta"})),
                ("speak",json!({"text":"Take your time."})),
            ].into_iter().enumerate().map(|(i,(name,args))|
                json!({"type":"function","id":format!("s{i}"),"function":{"name":name,"arguments":args.to_string()}})).collect::<Vec<_>>();
            respond(
                socket,
                json!({"model":"local","choices":[{"finish_reason":"tool_calls","message":{"tool_calls":items}}]}),
            );
            let mut socket = accept(&speech);
            assert_eq!(
                read_request(&mut socket, "/voice", None).unwrap()["text"],
                TEXT
            );
            respond(socket, line(TEXT));
            (speech, model)
        });
        for setting in [
            sound::Control::Enabled(true),
            sound::Control::Auto(true),
            sound::Control::SetVoice("fixture".into()),
            sound::Control::Key(sound::Field(Secret::new("test".into()))),
            sound::Control::Save,
        ] {
            app.handle(Input::Sound(setting))?;
        }
        let mut fake = app.db.run(move |e| Ok(e.fixture_speech(voice)))?;
        let controls = fake.controls();
        let origin = fake.1;
        let started = Instant::now();
        app.handle(Input::Compose("Start".into()))?;
        app.handle(Input::Send)?;
        let reply = app.active.deck[0].assistant;
        let mut end = None;
        let mut block = [0.; 960];
        while !controls.pending_pair() {
            assert!(
                Instant::now() < until,
                "{} {:?}",
                app.active.status,
                app.state.plugin.problem
            );
            let time = origin + started.elapsed().as_nanos() as u64;
            while end.is_none() && fake.1 <= time {
                let stamp = fake.1 + DELAY;
                fake.write(&mut block, DELAY);
                let (_, through, consumed) = fake.voice_span();
                assert!(block.iter().all(|v| *v == 0.));
                if through == TEXT.len() as u64 * 640 {
                    end = Some(stamp + h_call::audio::nanos(consumed as u64, 48_000));
                }
            }
            app.tick();
            thread::sleep(Duration::from_millis(2));
        }
        let end = end.expect("action cannot be submitted until the last speech frame");
        let now = origin + started.elapsed().as_nanos() as u64;
        assert!(now >= end);
        let (speech, model) = server.join().unwrap();
        assert_eq!(controls.pair_samples(), 0);
        fake.1 = now;
        if scenario.starts_with("timeout") {
            // Hold the callback between submission and acknowledgment.
            // The lane's external deadline still expires under Pause.
            app.db.run(move |h| {
                h.pause()?;
                let fail = scenario == "timeout with failed write";
                #[cfg(windows)]
                let lock = fail
                    .then(|| crate::block_writes(&root.parent().unwrap().join("scratch.sqlite")))
                    .transpose()?;
                let deadline = h.elapse_while_paused(Duration::from_secs(1_800));
                let resume = h.pause();
                assert_eq!(deadline.is_err(), fail);
                assert_eq!(resume.is_err(), fail);
                fake.write(&mut block, DELAY);
                assert!(!fake.controls().has_pair());
                assert!(block.iter().all(|v| *v == 0.));
                #[cfg(windows)]
                drop(lock);
                Ok(())
            })?;
        } else if scenario == "stop before" {
            app.handle(Input::Stop)?;
            fake.write(&mut block, DELAY);
            assert!(!controls.pending_pair());
            assert!(block.iter().all(|v| *v == 0.));
            assert!(!controls.has_pair());
        } else if scenario == "steer after" {
            app.handle(Input::Compose("A little quieter".into()))?;
            app.handle(Input::Send)?;
            let call = app.active.call;
            let active = app.state.active;
            let ticket = app.state.ticket;
            assert!(ticket.is_some());
            // Force the callback to accept the tune between controller
            // ticks. The very next model request must know it succeeded.
            app.state = app.db.run(move |h| {
                fake.write(&mut block, DELAY);
                assert!(fake.controls().has_pair());
                h.enter(
                    call,
                    Source::Selected,
                    active,
                    ticket,
                    DraftInput::default(),
                )
            })?;
            let mut socket = accept(&model);
            let body = http_request(&mut socket)?;
            let results = body["messages"].as_array().unwrap();
            let result = results
                .iter()
                .find(|item| item["tool_call_id"] == "s1")
                .unwrap();
            let receipt: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
            assert_eq!(receipt["status"], "confirmed");
            app.handle(Input::Stop)?;
        } else {
            // A short pause must leave a valid submission in place.
            app.db.run(|h| {
                h.pause()?;
                h.pause()
            })?;
            assert!(controls.pending_pair());
            fake.write(&mut block, DELAY);
            let onset = block
                .as_chunks::<2>()
                .0
                .iter()
                .position(|x| x[0] != 0. || x[1] != 0.)
                .unwrap();
            let first = now + DELAY + h_call::audio::nanos(onset as u64, 48_000);
            assert!(first >= end);
            eprintln!(
                "Last speech frame to first stereo signal with local helper · {} μs",
                (first - end) / 1000
            );
            app.handle(Input::Stop)?;
            fake.write(&mut block, DELAY);
            assert!(controls.has_pair() && block.iter().any(|v| *v != 0.));
        }
        let saved = app.db.run(move |h| h.db.effects(reply))?;
        assert_eq!(saved[0].state, "presented");
        assert_eq!(
            saved[1].state,
            if scenario == "stop before" || scenario.starts_with("timeout") {
                "cancelled"
            } else {
                "confirmed"
            }
        );
        assert_ne!(saved[2].state, "presented");
        drop(speech);
    }
    Ok(())
}

#[test]
fn separate_raw_paragraph_break_starts_speech_before_next_token() -> Result<()> {
    let mut app = Scratch::new()?;
    let model = TcpListener::bind("127.0.0.1:0")?;
    let speech = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/responses", model.local_addr()?);
    let voice = format!("http://{}/voice", speech.local_addr()?);
    app.handle(Input::Endpoint(endpoint))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Local)?;
    for setting in [
        sound::Control::Enabled(true),
        sound::Control::Auto(true),
        sound::Control::SetVoice("fixture".into()),
        sound::Control::Key(sound::Field(Secret::new("test".into()))),
        sound::Control::Save,
    ] {
        app.handle(Input::Sound(setting))?;
    }
    let driver = app.db.run(move |e| Ok(e.fixture_speech(voice)))?;
    let mut clock = Clock::new(driver);
    app.handle(Input::Compose("Go".into()))?;
    app.handle(Input::Send)?;
    let mut socket = accept(&model);
    http_request(&mut socket)?;
    let text = "Here are four words.";
    let delta = json!({"model":"local","choices":[{"delta":{"content":text}}]});
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\n"
    )?;
    socket.flush()?;
    speech.set_nonblocking(true)?;
    for _ in 0..20 {
        clock.step(&mut app)?;
    }
    assert_eq!(
        speech.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    for blank in ["\r\n", "  \r\n"] {
        let delta = json!({"model":"local","choices":[{"delta":{"content":blank}}]});
        write!(socket, "data: {delta}\n\n")?;
        socket.flush()?;
        for _ in 0..4 {
            clock.step(&mut app)?;
        }
    }
    let mut conn = loop {
        match speech.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    clock.start.elapsed() < Duration::from_secs(3),
                    "missing paragraph preview request"
                );
                clock.step(&mut app)?;
            }
            Err(e) => return Err(e.into()),
        }
    };
    conn.set_nonblocking(false)?;
    conn.set_read_timeout(Some(Duration::from_secs(3)))?;
    assert_eq!(read_request(&mut conn, "/voice", None)?["text"], text);
    respond(conn, line(text));
    while app.state.caption.as_ref() != text {
        clock.step(&mut app)?;
    }
    assert!(app.running());
    let delta = json!({"model":"local","choices":[{"delta":{},"finish_reason":"stop"}]});
    write!(socket, "data: {delta}\n\ndata: [DONE]\n\n")?;
    drop(socket);
    while app.running() {
        clock.step(&mut app)?;
    }
    assert_eq!(app.active.card.answer, format!("{text}\r\n  \r\n"));
    assert_eq!(
        speech.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    Ok(())
}

/// A plain-text provider can fail while the first paragraph is
/// playing. Retain the voiced prefix, tagged cut and the newly flushed
/// suffix separately, even before the next 500 ms checkpoint.
#[test]
fn provider_loss_during_spoken_preview_keeps_the_cut_separate_from_the_flush() -> Result<()> {
    failed_preview(false)
}

#[cfg(windows)]
#[test]
fn stop_while_the_failed_preview_is_saving_keeps_the_measured_speech() -> Result<()> {
    failed_preview(true)
}

fn failed_preview(stop_while_saving: bool) -> Result<()> {
    use sound::Control::*;
    let temp = tempfile::tempdir()?;
    let profile = crate::profile::Profile::parse(temp.path(), std::iter::empty(), false)?;
    let mut app = if stop_while_saving {
        Scratch::profile(profile.clone())?
    } else {
        Scratch::new()?
    };
    let model = TcpListener::bind("127.0.0.1:0")?;
    let speech = TcpListener::bind("127.0.0.1:0")?;
    let dest = format!("http://{}/voice", speech.local_addr()?);
    app.handle(Input::Endpoint(format!(
        "http://{}/responses",
        model.local_addr()?
    )))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Local)?;
    for setting in [
        Enabled(true),
        Auto(true),
        SetVoice("fixture".into()),
        Key(sound::Field(Secret::new("test".into()))),
        Save,
    ] {
        app.handle(Input::Sound(setting))?;
    }
    let mut clock = Clock::new(app.db.run(move |e| Ok(e.fixture_speech(dest)))?);
    app.handle(Input::Compose("Go".into()))?;
    app.handle(Input::Send)?;
    let id = app.active.deck[0].assistant;
    let mut socket = accept(&model);
    http_request(&mut socket)?;
    let text = "Now keep breathing steadily and let the sound pass.";
    let raw = format!("**Now** {}\n\nStill coming", &text[4..]);
    let delta = json!({"model":"local","usage":{"completion_tokens":17},"choices":[{"delta":{"content":raw}}]});
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\n"
    )?;
    socket.flush()?;
    let mut conn = accept(&speech);
    let spoken = read_request(&mut conn, "/voice", None)?["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(spoken, text);
    respond(conn, line(&spoken));
    while !app.state.caption.contains("breathing") {
        clock.step(&mut app)?;
    }
    #[cfg(windows)]
    let lock = stop_while_saving
        .then(|| crate::block_writes(&profile.path.join("call.sqlite")))
        .transpose()?;
    let failed = json!({"error":{"code":"provider_failure","message":"sample error"}});
    write!(socket, "data: {failed}\n\ndata: [DONE]\n\n")?;
    drop(socket);
    #[cfg(windows)]
    if let Some(lock) = lock {
        while !app.state.saving {
            clock.step(&mut app)?;
        }
        assert!(app.running());
        app.handle(Input::Stop)?;
        assert!(!app.running() && app.state.saving);
        drop(lock);
    }
    while app.running() || app.state.saving {
        clock.step(&mut app)?;
    }
    assert_eq!(app.active.card.answer, raw);
    let receipt = app.db.run(move |e| {
        assert!(e.db.effects(id)?.is_empty());
        Ok(e.db.provenance(id)?.remove(0))
    })?;
    assert_eq!(receipt.usage.unwrap()["completion_tokens"], 17);
    assert_eq!(receipt.generated, raw);
    let p = receipt.delivery.expect("lost spoken preview");
    assert!(p.interrupted && p.speech_cut.is_some());
    assert_eq!(p.displayed, raw);
    assert!(
        p.flushed_from
            .is_some_and(|n| n < raw.find("pass").unwrap())
    );
    assert_eq!(&raw[p.voiced[0].clone()], "Now");
    assert!(p.voiced.iter().all(|w| w.end <= p.flushed_from.unwrap()));
    let epoch = clock.driver.voice_span().0;
    for _ in 0..8 {
        clock.driver.write(&mut [0.; 960], 20_000_000);
        assert_eq!(
            clock.driver.voice_span().2,
            0,
            "late speech after failure on {epoch}"
        );
    }
    Ok(())
}

/// The last word ends at 200 ms. There are 300 ms of real tail after
/// it, then 110 ms of device latency. The UI predicts the next 30 ms.
/// No one of those boundaries may grant a tool on its own.
#[test]
fn final_callback_waits_for_seal_tail_presentation_and_a_live_owner() -> Result<()> {
    use sound::Control::*;
    const DELAY: u64 = 110_000_000;
    const LINE: &str = "Stay slow.";
    fn chunk(w: &mut TcpStream, v: Value) -> std::io::Result<()> {
        let line = format!("{v}\n");
        write!(w, "{:x}\r\n{line}\r\n", line.len())?;
        w.flush()
    }
    for stop in [false, true] {
        let mut app = Scratch::new()?;
        let model = TcpListener::bind("127.0.0.1:0")?;
        let speech = TcpListener::bind("127.0.0.1:0")?;
        let dest = format!("http://{}/voice", speech.local_addr()?);
        app.handle(Input::Endpoint(format!(
            "http://{}/responses",
            model.local_addr()?
        )))?;
        app.handle(Input::Model("local".into()))?;
        app.handle(Input::Speak)?;
        app.handle(Input::Prompt(prompts::Control::Allow(
            "core/voice_fx".into(),
            true,
        )))?;
        app.handle(Input::Save)?;
        for cfg in [
            Enabled(true),
            Auto(true),
            SetVoice("fixture".into()),
            Key(sound::Field(Secret::new("local".into()))),
            Save,
        ] {
            app.handle(Input::Sound(cfg))?;
        }
        let mut fake = app.db.run(move |h| Ok(h.fixture_speech(dest)))?;
        app.handle(Input::Compose("Hello".into()))?;
        app.handle(Input::Send)?;
        let reply = app.state.reply.unwrap();
        let mut conn = accept(&model);
        http_request(&mut conn)?;
        respond(
            conn,
            json!({"model":"local","choices":[{"finish_reason":"tool_calls","message":{"tool_calls":[
                {"id":"first","type":"function","function":{"name":"speak","arguments":json!({"text":LINE}).to_string()}},
                {"id":"next","type":"function","function":{"name":"voice_fx","arguments":"{\"preset\":\"ethereal\"}"}}
            ]}}]}),
        );
        let mut socket = accept(&speech);
        assert_eq!(read_request(&mut socket, "/voice", None)?["text"], LINE);
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )?;
        // Split the little-endian stream at odd offsets. Separate labels
        // from samples and hold the terminal record until both words enter.
        for bytes in [501, 2054, 3969, 8192, 17284] {
            chunk(
                &mut socket,
                json!({"audio_base64":STANDARD.encode(vec![0;bytes])}),
            )?;
        }
        let mut after = line(LINE)["alignment"].take();
        let mut before = json!({});
        for key in [
            "characters",
            "character_start_times_seconds",
            "character_end_times_seconds",
        ] {
            before[key] = Value::Array(after[key].as_array_mut().unwrap().drain(..4).collect());
        }
        fake.1 = app.db.display_target();
        app.display_feedback(30_000_000);
        let mut first = None;
        let mut complete = None;
        let mut sealed = false;
        let mut second = false;
        let mut paused = None;
        let start = Instant::now();
        let mut end = None;
        let mut sent_first = false;
        while app.running() {
            assert!(
                start.elapsed() < Duration::from_secs(6),
                "{:?} {} {:?} {:?}",
                app.state.caption,
                app.state.status,
                fake.voice_span(),
                end
            );
            let now = app.db.display_target() - 30_000_000;
            while fake.1 <= now {
                let stamp = fake.1 + DELAY;
                let mut out = [0.; 960];
                fake.write(&mut out, DELAY);
                assert!(out.iter().all(|x| *x == 0.));
                let (_, through, n) = fake.voice_span();
                if !sent_first {
                    assert_eq!(through, 0);
                }
                if !second {
                    assert!(through <= 2560);
                }
                if !sealed {
                    assert!(through <= 6400);
                }
                if through == 16_000 && end.is_none() {
                    end = Some(stamp + h_call::audio::nanos(n as u64, 48000));
                    app.handle(Input::Pause)?;
                    paused = Some(app.state.cue.clone());
                }
            }
            app.poll()?;
            app.refresh_stage();
            if !sent_first && start.elapsed() > Duration::from_millis(75) {
                assert!(app.state.cue.is_none());
                chunk(&mut socket, json!({"alignment":before}))?;
                sent_first = true;
            }
            if !second
                && app.state.caption.as_ref() == "Stay"
                && now - *first.get_or_insert(now) > 135_000_000
            {
                assert!(app.state.voice_gap);
                chunk(&mut socket, json!({"alignment":after}))?;
                second = true;
            }
            if !sealed
                && app.state.caption.as_ref() == LINE
                && now - *complete.get_or_insert(now) > 80_000_000
            {
                write!(socket, "0\r\n\r\n")?;
                sealed = true;
            }
            if let Some(cue) = &paused {
                assert!(app.state.paused);
                assert_eq!(cue, &app.state.cue);
                assert_eq!(app.state.effect, Fx::Off);
                if now >= end.unwrap() + 75_000_000 {
                    app.handle(if stop { Input::Stop } else { Input::Pause })?;
                    paused = None;
                }
            } else if end.is_none_or(|t| now < t) || stop {
                assert_eq!(app.state.effect, Fx::Off);
            }
            thread::sleep(Duration::from_millis(2))
        }
        let entries = app.db.run(move |h| h.db.effects(reply))?;
        assert!(end.unwrap() > complete.unwrap() + 220_000_000);
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[1].state,
            if stop { "cancelled" } else { "confirmed" }
        );
        assert_eq!(app.state.effect, if stop { Fx::Off } else { Fx::Ethereal });
        assert_eq!(app.active.card.answer, LINE);
    }
    Ok(())
}

#[test]
fn adjacent_spoken_steps_prepare_in_parallel_but_stay_behind_delivery_and_actions() -> Result<()> {
    for stop in [false, true] {
        let (mut app, driver, speech, worker) = scripted(vec![
            ("speak", json!({"text":"Hold here."})),
            ("speak", json!({"text":"Next."})),
            ("voice_fx", json!({"preset":"ethereal"})),
            ("speak", json!({"text":"After."})),
        ])?;
        let mut clock = Clock::new(driver);
        let id = app.active.deck[0].assistant;
        let mut sockets = std::collections::HashMap::new();
        speech.set_nonblocking(true)?;
        while sockets.len() < 2 {
            clock.step(&mut app)?;
            match speech.accept() {
                Ok((mut conn, _)) => {
                    conn.set_nonblocking(false)?;
                    conn.set_read_timeout(Some(Duration::from_secs(2)))?;
                    let v = read_request(&mut conn, "/voice", None)?;
                    assert!(v["previous_text"].is_null());
                    assert!(
                        sockets
                            .insert(v["text"].as_str().unwrap().to_owned(), conn)
                            .is_none()
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e.into()),
            }
        }
        respond(sockets.remove("Next.").unwrap(), line("Next."));
        for _ in 0..12 {
            clock.step(&mut app)?;
            assert!(app.state.caption.is_empty() && app.state.cue.is_none());
            assert_eq!(app.state.effect, Fx::Off);
            assert!(speech.accept().is_err());
        }
        respond(sockets.remove("Hold here.").unwrap(), line("Hold here."));
        let mut first = false;
        let mut second = false;
        let mut third = false;
        while app.running() {
            clock.step(&mut app)?;
            if !first && app.state.caption.starts_with("Hold") {
                first = true;
                if stop {
                    app.handle(Input::Stop)?;
                }
            }
            if app.state.caption.starts_with("Next") {
                assert!(first && !stop);
                second = true;
            }
            if let Ok((mut conn, _)) = speech.accept() {
                assert!(second && !third);
                assert_eq!(app.state.effect, Fx::Ethereal);
                conn.set_nonblocking(false)?;
                conn.set_read_timeout(Some(Duration::from_secs(2)))?;
                assert_eq!(read_request(&mut conn, "/voice", None)?["text"], "After.");
                respond(conn, line("After."));
                third = true;
            }
        }
        worker.join().unwrap();
        let effects = app.db.run(move |h| h.db.effects(id))?;
        assert!(first);
        if stop {
            assert!(!second && !third);
            assert_eq!(app.active.card.answer, "Hold here.");
            assert_eq!(app.state.effect, Fx::Off);
            assert!(effects[1..].iter().all(|e| e.state == "cancelled"));
        } else {
            assert!(second && third);
            assert_eq!(app.active.card.answer, "Hold here.\n\nNext.\n\nAfter.");
            assert_eq!(effects[2].state, "confirmed");
        }
    }
    Ok(())
}

#[test]
fn ordered_reply_waits_for_voiced_replay_before_dispatch_and_urgent_stop_only_cuts_the_turn()
-> Result<()> {
    for stop in [true, false] {
        let (mut app, driver, speech, model) = prepare_script(vec![
            ("voice_fx", json!({"preset":"ethereal"})),
            ("speak", json!({"text":"Live now."})),
        ])?;
        let (prior, _) = prior_replies(&mut app)?;
        app.handle(Input::Page(-1))?;
        app.handle(Input::Replay)?;
        let mut socket = accept(&speech);
        let req = read_request(&mut socket, "/voice", None)?;
        assert_eq!(req["text"], "Yesterday we had plenty of time.");
        respond(socket, line(req["text"].as_str().unwrap()));
        let mut clock = Clock::new(driver);
        while app.state.caption.is_empty() {
            clock.step(&mut app)?;
        }
        let epoch = app.state.voice_epoch;
        app.handle(Input::Page(1))?;
        app.handle(Input::Compose("Guide me".into()))?;
        app.handle(Input::Send)?;
        let id = app.state.reply.unwrap();
        model.join().unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let steps = app.db.run(move |h| h.db.effects(id))?;
            if !steps.is_empty() {
                assert!(steps.iter().all(|s| s.state == "proposed"));
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        app.poll()?;
        assert_eq!(app.state.effect, Fx::Off);
        assert_eq!(app.state.replay, Some(prior));
        assert!(app.active.card.answer.is_empty());
        assert!(speech.accept().is_err());
        if stop {
            app.db.stops().turn();
            while app.db.snapshot().active.is_some() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
            app.poll()?;
            assert_eq!(app.state.replay, Some(prior));
            assert_eq!(app.state.voice_epoch, epoch);
            assert!(
                app.db
                    .run(move |h| h.db.effects(id))?
                    .iter()
                    .all(|s| s.state == "cancelled")
            );
        }
        let mut last = false;
        let mut sent = false;
        while app.running() {
            clock.step(&mut app)?;
            if app.state.replay.is_some() {
                assert_eq!(app.state.effect, Fx::Off);
                last |= app.state.caption.ends_with("time.");
                assert!(app.active.card.answer.is_empty());
            }
            if let Ok((mut socket, _)) = speech.accept() {
                assert!(last && !stop && !sent);
                socket.set_nonblocking(false)?;
                assert_eq!(
                    read_request(&mut socket, "/voice", None)?["text"],
                    "Live now."
                );
                respond(socket, line("Live now."));
                sent = true;
            }
        }
        assert!(last);
        assert_eq!(sent, !stop);
        assert_eq!(
            app.db.message(id)?.text,
            if stop { "" } else { "Live now." }
        );
        assert_eq!(app.state.effect, if stop { Fx::Off } else { Fx::Ethereal });
    }
    Ok(())
}

#[test]
fn manual_repeats_keep_only_the_latest_confirmed_mix_on_the_selected_branch() -> Result<()> {
    use crate::tools::VOICE_FX;
    let (mut app, _driver, _speech, worker) = prepare_script(vec![
        ("voice_fx", json!({"preset":"dreamy_stereo_echoes"})),
        ("voice_fx", json!({"preset":"ethereal"})),
        ("voice_fx", json!({"preset":"off"})),
        ("speak", json!({"text":"Okay."})),
    ])?;
    app.handle(Input::Sound(sound::Control::Auto(false)))?;
    app.handle(Input::Sound(sound::Control::Save))?;
    app.handle(Input::Compose("Guide me".into()))?;
    app.handle(Input::Send)?;
    let call = app.active.call;
    let source = app.active.deck[0].assistant;
    drain(&mut app);
    worker.join().unwrap();
    assert_eq!(app.state.effect, Fx::Off);
    app.db.run(move |h| {
        let entry = |text| Line {
            role: Role::Assistant,
            text,
            name: "Fixture",
            speaker: None,
            stamp: 1,
        };
        let later = h.db.append(call, entry("After that"))?;
        let actions = h.repeats(call, later)?;
        assert_eq!(actions.len(), 1);
        let preset = &actions[0];
        assert_eq!((preset.source, preset.owner), (source, Some(VOICE_FX)));
        assert_eq!(preset.args["preset"], "ethereal");
        let id = preset.id;
        assert!(h.repeat(call, source, VOICE_FX, id).is_err());
        h.repeat(call, later, VOICE_FX, id)?;
        h.db.hide(source, true)?;
        assert!(h.repeats(call, later)?.is_empty());
        assert!(h.repeat(call, later, VOICE_FX, id).is_err());
        h.db.hide(source, false)?;
        h.block_action("core/voice_fx".into(), true)?;
        assert_eq!(h.repeats(call, later)?[0].owner, None);
        assert!(h.repeat(call, later, VOICE_FX, id).is_err());
        h.block_action("core/voice_fx".into(), false)?;
        let other = h.db.alternative(source, entry("No such action"), false)?;
        assert!(h.repeats(call, other)?.is_empty());
        assert!(h.repeat(call, later, VOICE_FX, id).is_err());
        Ok(())
    })?;
    assert_eq!(app.db.snapshot().effect, Fx::Ethereal);
    Ok(())
}

/// A cache hit at button press is not a grant to buy audio later.
/// Answer generation, queue promotion, dequeue and requeue all cross
/// different controller paths; a binding on the current clip is insufficient.
#[test]
fn offline_replays_keep_their_policy_when_queued_behind_live_speech() -> Result<()> {
    use sound::Control::*;
    let (mut app, driver, server, model) =
        prepare_script(vec![("speak", json!({"text":"Ready when you are."}))])?;
    app.handle(Input::Sound(Auto(false)))?;
    app.handle(Input::Sound(Save))?;
    server.set_nonblocking(true)?;
    let mut clock = Clock::new(driver);
    let (a, b) = prior_replies(&mut app)?;
    let cache = |app: &mut Scratch| -> Result<()> {
        let cfg = app.sound.config.clone();
        app.db.run(move |e| {
            for id in [a, b] {
                let text = e.db.message(id)?.text;
                let fixture = line(&text);
                let record = h_call::playback::Recording {
                    pcm: vec![0; text.chars().count() * 1280],
                    alignment: vec![serde_json::from_value(fixture["alignment"].clone()).unwrap()],
                };
                assert!(e.db.cache_speech(&cfg.synthesis(&text, None), &record, 256 * 1024)?);
            }
            Ok(())
        })
    };
    cache(&mut app)?;
    app.handle(Input::Compose("Let's go".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    model.join().unwrap();
    let live = app.state.reply.unwrap();
    for (delta, id) in [(-1, b), (-1, a)] {
        app.handle(Input::Page(delta))?;
        while app.active.card.probe.is_some() {
            clock.step(&mut app)?;
        }
        assert!(app.active.card.cached);
        app.handle(Input::CachedReplay(id))?;
    }
    assert_eq!(app.state.waiting, [b, a]);
    app.handle(Input::Page(1))?;
    app.handle(Input::Replay)?;
    assert_eq!(app.state.waiting, [a]);
    app.handle(Input::CachedReplay(b))?;
    assert_eq!(app.state.waiting, [a, b]);
    // Simulate eviction between the original check and the next run.
    app.db.run(|e| e.db.clear_speech_cache())?;
    app.handle(Input::Pause)?;
    while app.running() {
        clock.step(&mut app)?;
        assert!(
            server
                .accept()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock),
            "evicted entry made a speech request"
        );
    }
    assert_eq!(app.db.message(live)?.text, "Ready when you are.");
    assert!(
        app.state.status.contains("no longer available"),
        "{}",
        app.state.status
    );
    // The saved voice ID and settings also allow an explicit offline
    // replay after disconnecting the key. Live autoplay stays disabled.
    cache(&mut app)?;
    app.handle(Input::Sound(Forget))?;
    assert!(!app.state.voice_enabled);
    while app.active.card.probe.is_some() {
        clock.step(&mut app)?;
    }
    assert!(app.active.card.cached);
    app.handle(Input::CachedReplay(b))?;
    let mut played = false;
    while app.running() {
        clock.step(&mut app)?;
        played |= app.state.cue.as_ref().is_some_and(|c| c.source.is_some());
        assert!(!app.state.voice_enabled);
    }
    assert!(played);
    assert!(
        server
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    );
    Ok(())
}

/// The room changed its default device during a spoken instruction. The
/// transport may repeat this sentence, but neither the earlier action nor
/// the already paid voice request can run again, even with the cache off.
#[test]
fn restart_only_the_interrupted_sentence_and_continue_the_same_turn() -> Result<()> {
    let (mut app, driver, speech, worker) = prepare_script(vec![
        ("voice_fx", json!({"preset":"ethereal"})),
        (
            "speak",
            json!({"text":"All set. Stay with me for a moment."}),
        ),
        ("voice_fx", json!({"preset":"off"})),
        ("speak", json!({"text":"Here we are."})),
    ])?;
    for setting in [sound::Control::Cache(false), sound::Control::Save] {
        app.handle(Input::Sound(setting))?;
    }
    let logdir = tempfile::tempdir()?;
    let path = logdir.path().join("handoff.jsonl");
    let log = app.start_log(&path)?;
    let service = thread::spawn(move || {
        for expected in ["All set. Stay with me for a moment.", "Here we are."] {
            let mut socket = accept(&speech);
            let data = read_request(&mut socket, "/voice", None).unwrap();
            assert_eq!(data["text"], expected);
            respond(socket, line(expected));
        }
        speech.set_nonblocking(true).unwrap();
        speech
    });
    app.handle(Input::Compose("Guide me".into()))?;
    app.handle(Input::Send)?;
    let reply = app.active.deck[0].assistant;
    let mut clock = Clock::new(driver);
    while !app.state.caption.contains("with") {
        assert!(app.running(), "{}", app.active.status);
        clock.step(&mut app)?;
    }
    let turn = app.state.active;
    let old_epoch = app.state.voice_epoch;
    assert_eq!(app.state.effect, Fx::Ethereal);
    app.handle(Input::Pause)?;
    let prefix = app.state.caption.clone();
    clock.driver.disconnect();
    while app.state.voice_epoch == old_epoch {
        clock.step(&mut app)?;
    }
    assert_eq!(app.state.active, turn);
    let driver = app.db.run(|e| e.restore_output(48_000))?;
    let mut fresh = Clock::new(driver);
    for _ in 0..15 {
        fresh.step(&mut app)?;
    }
    assert_eq!(app.state.caption, prefix);
    assert!(app.state.paused);
    assert_eq!(app.state.effect, Fx::Ethereal);
    let resumed_epoch = app.state.voice_epoch;
    assert_ne!(resumed_epoch, old_epoch);
    app.handle(Input::Pause)?;
    let mut repeated = false;
    while app.running() {
        fresh.step(&mut app)?;
        if app.state.effect == Fx::Ethereal {
            assert!(app.state.caption.starts_with(prefix.as_ref()));
            if let Some(cue) = &app.state.cue {
                let word = &cue.text[cue.accent_from..];
                assert_ne!(word, "All");
                repeated |= word == "Stay";
            }
        } else {
            assert!(repeated, "Action overtook the repeated sentence");
        }
    }
    worker.join().unwrap();
    let server = service.join().unwrap();
    assert!(
        server
            .accept()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    );
    assert!(repeated);
    assert_eq!(
        app.active.card.answer,
        "All set. Stay with me for a moment.\n\nHere we are."
    );
    let saved = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(
        saved.iter().map(|e| e.state.as_str()).collect::<Vec<_>>(),
        ["confirmed", "presented", "confirmed", "presented"]
    );
    let delivery = saved[1].delivery.as_ref().unwrap();
    assert_eq!(delivery.voiced.len(), 8);
    assert!(delivery.voiced.windows(2).all(|p| p[0].end <= p[1].start));
    log.finish()?;
    let rows = std::fs::read_to_string(path)?;
    let events = rows
        .lines()
        .map(|v| serde_json::from_str::<Value>(v).unwrap())
        .collect::<Vec<_>>();
    let count = |name: &str| events.iter().filter(|e| e["event"] == name).count();
    assert_eq!(count("request"), 1);
    assert_eq!(count("dispatch"), 2);
    assert_eq!(count("output_lost"), 1);
    assert_eq!(count("output_restored"), 1);
    assert_eq!(count("speech_failed"), 0);
    Ok(())
}

#[test]
fn missing_replacement_device_skips_dependencies_only_after_the_retries() -> Result<()> {
    const LINE: &str = "All set. Stay with me for a few more moments.";
    for control in ["exhaust", "stop voice", "stop turn"] {
        let (mut app, driver, speech, worker) = scripted(vec![
            ("voice_fx", json!({"preset":"ethereal"})),
            ("speak", json!({"text":LINE})),
            ("voice_fx", json!({"preset":"off"})),
        ])?;
        let reply = app.active.deck[0].assistant;
        let mut clock = Clock::new(driver);
        let mut socket = accept(&speech);
        assert_eq!(read_request(&mut socket, "/voice", None)?["text"], LINE);
        respond(socket, line(LINE));
        speech.set_nonblocking(true)?;
        while !app.state.caption.contains("Stay") {
            assert!(app.running(), "{}", app.active.status);
            clock.step(&mut app)?;
        }
        let epoch = app.state.voice_epoch;
        clock.driver.disconnect();
        while app.state.voice_epoch == epoch {
            clock.step(&mut app)?;
        }
        // With no replacement injected, every reopen fails locally.
        // Before exhaustion the same paused line still owns its action.
        let held = app.state.caption.clone();
        assert!(LINE.starts_with(held.as_ref()) && held.len() < LINE.len());
        let proposals = app.db.run(move |h| h.db.effects(reply))?;
        assert_eq!(proposals[0].state, "confirmed");
        assert!(proposals[1..].iter().all(|e| e.state == "proposed"));
        assert_eq!(app.state.effect, Fx::Ethereal);
        match control {
            "stop voice" => app.handle(Input::Sound(sound::Control::StopVoice))?,
            "stop turn" => app.handle(Input::Stop)?,
            _ => (),
        }
        while app.running() {
            clock.step(&mut app)?;
            if control == "exhaust" && app.state.speaking {
                assert_eq!(app.state.caption, held);
                assert_eq!(app.state.effect, Fx::Ethereal);
            }
        }
        worker.join().unwrap();
        assert!(
            speech
                .accept()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        );
        let saved = app.db.run(move |h| h.db.effects(reply))?;
        assert_eq!(saved[0].state, "confirmed");
        match control {
            "stop voice" => {
                assert_eq!(app.active.card.answer, LINE);
                assert_eq!(saved[1].state, "presented");
                assert_eq!(saved[2].state, "confirmed");
                assert_eq!(app.state.effect, Fx::Off);
            }
            "stop turn" => {
                assert_eq!(app.active.card.answer, LINE);
                assert_eq!(saved[2].state, "cancelled");
                assert_eq!(app.state.effect, Fx::Ethereal);
            }
            _ => {
                assert_eq!(app.active.card.answer, held.as_ref());
                assert!(
                    saved[1..]
                        .iter()
                        .all(|e| e.state == "skipped" && e.result.as_deref() == Some("RouteLost"))
                );
                assert_eq!(app.state.effect, Fx::Ethereal);
            }
        }
    }
    Ok(())
}

// Both controls must be reachable even at minimum width. A stopped voice
// keeps the turn alive. A stopped turn never releases the next action.
#[test]
#[ignore = "offscreen GPU, loopback ElevenLabs fixture, simulated audio output"]
fn voice_and_turn_stop_buttons_are_independent() -> Result<()> {
    stop_buttons(false)?;
    stop_buttons(true)
}

fn stop_buttons(drawer: bool) -> Result<()> {
    use super::ui::{click, frame};
    let mut display = crate::window::probe::Display::new(820, 560);
    let (mut app, driver, speech, worker) = scripted(vec![
        ("speak", json!({"text":"First."})),
        ("voice_fx", json!({"preset":"ethereal"})),
        (
            "speak",
            json!({"text":"Now just take another moment and breathe."}),
        ),
        ("voice_fx", json!({"preset":"off"})),
    ])?;
    let service = thread::spawn(move || {
        for _ in 0..2 {
            let mut socket = accept(&speech);
            let data = read_request(&mut socket, "/voice", None).unwrap();
            respond(socket, line(data["text"].as_str().unwrap()));
        }
    });
    let mut clock = Clock::new(driver);
    while app.state.effect != Fx::Ethereal || !app.state.caption.contains("Now") {
        clock.step(&mut app)?;
    }
    app.handle(Input::Pause)?;
    worker.join().unwrap();
    service.join().unwrap();
    assert!(app.state.speaking && app.state.active.is_some());
    assert_eq!(app.state.activity.len(), 1);
    app.chrome.welcome();
    frame(&mut display, &mut app, Instant::now(), 820, "live-voice");
    if drawer {
        let cue = app.state.cue.clone();
        app.handle(Input::Section(settings::Page::Setup(prompts::Tab::Stack)))?;
        frame(&mut display, &mut app, Instant::now(), 820, "live-prompts");
        assert_eq!(app.state.cue, cue);
        assert!(app.can_stop_voice());
        click(&mut display, &mut app, 624., 80.);
        assert_eq!(
            app.workspace_page(),
            Some(settings::Page::Setup(prompts::Tab::Stack))
        );
    } else {
        click(&mut display, &mut app, 551., 38.);
    }
    assert!(!app.state.speaking && app.state.active.is_some());
    assert!(app.state.paused);
    if drawer {
        frame(
            &mut display,
            &mut app,
            Instant::now(),
            820,
            "drawer-voice-stopped",
        );
        click(&mut display, &mut app, 624., 80.);
        assert!(app.state.active.is_some());
        click(&mut display, &mut app, 520., 80.);
    } else {
        frame(&mut display, &mut app, Instant::now(), 820, "voice-stopped");
        click(&mut display, &mut app, 551., 38.);
        assert!(app.state.active.is_some());
        click(&mut display, &mut app, 460., 38.);
    }
    assert!(app.state.active.is_none());
    assert_eq!(app.state.activity.len(), 1);
    assert_eq!(app.state.effect, Fx::Ethereal);
    Ok(())
}
