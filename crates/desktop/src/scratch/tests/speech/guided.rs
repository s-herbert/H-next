//! A whole call with a durable disposable profile, the shipped Binaurals
//! helper, actual video decode and a separately clocked silent output.
//! No window, real sound card, vault, microphone or external service.
use super::*;
use crate::{player::Command, profile::Profile, window::probe::Display};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const FIRST: &str = "I will start the low tone now.";
const GUIDE: &str =
    "Settle in at your own pace. Take as long as you need and let those last thoughts float away.";
const CUT: &str = "I cannot go on with this old plan.";
const UPDATE: &str = "Of course. I will stop the tone.";
const FINISH: &str = "We can rest here.";
const PAST: &str = "Still there?";

#[derive(Default)]
struct Log {
    voice_end: Option<u64>,
    pair_start: Option<u64>,
    pair_end: Option<u64>,
    stereo_frames: usize,
}
/// Run at 100 callbacks per second irrespective of window or SQLite activity.
struct Driver {
    stop: Arc<AtomicBool>,
    task: Option<thread::JoinHandle<Log>>,
}
impl Driver {
    fn start(mut output: Fake) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let exit = stop.clone();
        let task = thread::spawn(move || {
            let mut log = Log::default();
            let mut next = Instant::now();
            let mut block = [0.; 960];
            let mut audible = false;
            while !exit.load(Ordering::Acquire) {
                thread::sleep(next.saturating_duration_since(Instant::now()));
                next += Duration::from_millis(10);
                let time = output.1 + 20_000_000;
                output.write(&mut block, 20_000_000);
                let (_, to, n) = output.voice_span();
                if n > 0 && to == FIRST.len() as u64 * 640 {
                    log.voice_end
                        .get_or_insert(time + h_call::audio::nanos(n as u64, 48000));
                }
                // The source film has no sound and every fixture speech sample
                // is zero. Only the real stereo helper can move this bus.
                if let Some(i) = block.as_chunks::<2>().0.iter().position(|f| f[0] != f[1]) {
                    assert!(log.pair_end.is_none(), "replayed an effect");
                    log.pair_start
                        .get_or_insert(time + h_call::audio::nanos(i as u64, 48000));
                    log.stereo_frames += 1;
                    audible = true;
                } else if audible && !output.controls().has_pair() {
                    log.pair_end = Some(time);
                    audible = false;
                }
            }
            log
        });
        Self {
            stop,
            task: Some(task),
        }
    }
    fn finish(mut self) -> Log {
        self.stop.store(true, Ordering::Release);
        self.task.take().unwrap().join().unwrap()
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.task.take() {
            let _ = t.join();
        }
    }
}

fn run_server(
    model: TcpListener,
    tts: TcpListener,
) -> (thread::JoinHandle<()>, thread::JoinHandle<TcpListener>) {
    let model = thread::spawn(move || {
        for round in 0..2 {
            let mut c = accept(&model);
            let request = http_request(&mut c).unwrap();
            assert_eq!(request["model"], "guide");
            let tools = request["tools"].to_string();
            assert!(tools.contains("play_binaural") && tools.contains("stop_binaural"));
            let script = if round == 0 {
                vec![
                    ("speak", json!({"text":FIRST})),
                    ("play_binaural", json!({"preset":"theta"})),
                    ("speak", json!({"text":GUIDE})),
                    ("stop_binaural", json!({})),
                    ("speak", json!({"text":CUT})),
                ]
            } else {
                let messages = &request["messages"];
                let wire = messages.to_string();
                assert!(wire.contains("confirmed") && wire.contains("cancelled"));
                assert_eq!(
                    messages.as_array().unwrap().last().unwrap()["content"],
                    "Can we continue in silence?"
                );
                vec![
                    ("speak", json!({"text":UPDATE})),
                    ("stop_binaural", json!({})),
                    ("speak", json!({"text":FINISH})),
                ]
            };
            let calls=script.into_iter().enumerate().map(|(i,(name,args))|
                json!({"type":"function","id":format!("r{round}s{i}"),"function":{"name":name,"arguments":args.to_string()}})).collect::<Vec<_>>();
            respond(
                c,
                json!({"model":"guide","usage":{"total_tokens":round+100},
                "choices":[{"finish_reason":"tool_calls","message":{"tool_calls":calls}}]}),
            );
        }
    });
    let tts = thread::spawn(move || {
        for expected in [FIRST, GUIDE, UPDATE, FINISH, PAST] {
            let mut c = accept(&tts);
            let body = read_request(&mut c, "/voice", None).unwrap();
            assert_eq!(body["text"], expected);
            respond(c, line(expected));
        }
        tts
    });
    (model, tts)
}

fn through(
    app: &mut Scratch,
    display: &mut Display,
    until: impl Fn(&Scratch) -> bool,
) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(7);
    loop {
        app.poll()?;
        app.refresh_stage();
        display.paint(app);
        app.submitted();
        if until(app) {
            return Ok(());
        }
        assert!(
            Instant::now() < end,
            "stalled: {} / {:?} / {} / {:?} / {:?}",
            app.state.status,
            app.state.plugin.problem,
            app.state.caption,
            app.state.active,
            app.state.replay
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn guided_session_with_a_frozen_window_hold_seek_steer_replay_and_restart() -> Result<()> {
    use crate::plugins::{Review, fixture};
    use plugins::Control as Plugin;
    let dir = tempfile::tempdir()?;
    let profile = Profile::parse(dir.path(), std::iter::empty(), false)?;
    let mut display = Display::new(980, 690);
    let mut app = Scratch::profile(profile.clone())?;
    let file = dir.path().join("timing.jsonl");
    let timing = app.start_log(&file)?;
    let root = app.db.run(|h| Ok(h.plugins.root.clone()))?;
    let package = Review::read(fixture())?.install(&root)?;
    app.db
        .run(move |h| h.plugins.register(&mut h.db, package))?;
    app.handle(Input::Plugin(Plugin::Open))?;
    app.handle(Input::Plugin(Plugin::Enable("binaural".into())))?;
    through(&mut app, &mut display, |a| {
        a.state.plugin.manifest.is_some()
    })?;
    let owner = app.state.plugin.activation;
    app.handle(Input::Plugin(Plugin::Close))?;
    let model = TcpListener::bind("127.0.0.1:0")?;
    let tts = TcpListener::bind("127.0.0.1:0")?;
    let voice = format!("http://{}/voice", tts.local_addr()?);
    app.handle(Input::Model("guide".into()))?;
    app.handle(Input::Endpoint(format!(
        "http://{}/responses",
        model.local_addr()?
    )))?;
    app.handle(Input::Speak)?;
    for tool in ["play_binaural", "stop_binaural"] {
        app.handle(Input::Prompt(prompts::Control::Allow(
            format!("binaural/{tool}"),
            true,
        )))?;
    }
    app.handle(Input::Save)?;
    for setting in [
        sound::Control::Enabled(true),
        sound::Control::Auto(true),
        sound::Control::SetVoice("fixture".into()),
        sound::Control::Key(sound::Field(Secret::new("test".into()))),
        sound::Control::Cache(true),
        sound::Control::Save,
    ] {
        app.handle(Input::Sound(setting))?;
    }
    let (_, prior) = prior_replies(&mut app)?;
    let (model, tts) = run_server(model, tts);
    let movie = dir.path().join("loop.y4m");
    let mut bytes = b"YUV4MPEG2 W32 H18 F20:1 Ip A1:1 C420jpeg\n".to_vec();
    for index in 0..360 {
        bytes.extend(b"FRAME\n");
        bytes.extend([30 + (index % 200) as u8; 32 * 18]);
        bytes.extend([128; 32 * 18 / 2]);
    }
    std::fs::write(&movie, bytes)?;
    let driver = app.db.run(move |h| Ok(h.fixture_speech(voice)))?;
    let gates = driver.controls();
    let output = Driver::start(driver);
    app.dropped(movie);
    through(&mut app, &mut display, |a| a.state.media.picture.is_some())?;
    app.handle(Input::Compose("I am ready.".into()))?;
    app.handle(Input::Send)?;
    let reply = app.state.reply.unwrap();
    let initial = app.state.active.unwrap();
    through(&mut app, &mut display, |a| {
        a.state.caption.starts_with("I will")
    })?;
    assert!(!app.state.plugin.audible);
    // Simulate an unresponsive window across the last word and tone onset.
    thread::sleep(Duration::from_millis(550));
    through(&mut app, &mut display, |a| {
        a.state.plugin.audible && a.state.caption.starts_with("Settle")
    })?;
    assert!(app.active.card.answer.starts_with(FIRST));
    assert!(gates.pair_samples() > 0);
    app.handle(Input::Pause)?;
    thread::sleep(Duration::from_millis(55));
    app.poll()?;
    let held = (
        app.state.caption.clone(),
        gates.pair_samples(),
        app.state.media.decks[0].position,
    );
    thread::sleep(Duration::from_millis(180));
    app.poll()?;
    assert_eq!(
        (
            app.state.caption.clone(),
            gates.pair_samples(),
            app.state.media.decks[0].position
        ),
        held
    );
    let old_epoch = app.state.media.epoch;
    app.handle(Input::Media(media::Control::Apply(Command::Seek(
        6_000_000,
    ))))?;
    assert_ne!(app.state.media.epoch, old_epoch);
    assert!(app.state.paused && app.state.media.picture.is_none());
    app.handle(Input::Pause)?;
    through(&mut app, &mut display, |a| {
        a.state
            .media
            .picture
            .as_ref()
            .is_some_and(|p| p.pts_us >= 6_000_000)
    })?;
    app.handle(Input::Script(true))?; // Only for the next turn.
    app.handle(Input::Page(-1))?;
    app.handle(Input::Replay)?;
    app.handle(Input::Page(1))?;
    assert_eq!(app.state.waiting, [prior]);
    app.handle(Input::Compose("Can we continue in silence?".into()))?;
    app.handle(Input::Send)?;
    assert!(app.queued());
    app.handle(Input::Send)?;
    let next = app.state.active.unwrap();
    assert_eq!(initial.0, next.0);
    assert_ne!(initial.1, next.1);
    assert_eq!(app.state.reply, Some(reply));
    let steps = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(steps[1].state, "confirmed");
    let delivered = steps[2].delivery.as_ref().unwrap();
    assert!(delivered.interrupted && delivered.displayed.starts_with("Settle"));
    assert!(!delivered.displayed.contains("float away"));
    assert!(steps[3..5].iter().all(|e| e.state == "cancelled"));
    through(&mut app, &mut display, |a| {
        a.state.caption.starts_with("Of course")
    })?;
    assert!(gates.has_pair());
    through(&mut app, &mut display, |a| a.state.replay == Some(prior))?;
    through(&mut app, &mut display, |a| !a.running())?;
    assert!(!gates.has_pair());
    model.join().unwrap();
    let speech = tts.join().unwrap();
    assert!(speech.accept().is_err());
    let msg = app.db.message(reply)?.text;
    assert!(msg.starts_with(FIRST) && msg.contains(UPDATE) && msg.ends_with(FINISH));
    assert!(!msg.contains(CUT) && !msg.contains("float away"));
    assert_eq!(app.active.card.answer, msg);
    let steps = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(steps.len(), 8);
    assert_eq!(steps[6].state, "confirmed");
    let versions = app.db.run(move |h| h.db.provenance(reply))?;
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().all(|q| q.model.as_deref() == Some("guide")));
    assert_eq!(versions[1].usage.as_ref().unwrap()["total_tokens"], 101);
    app.handle(Input::Plugin(Plugin::Disable(owner)))?;
    let log = output.finish();
    let gap = log
        .pair_start
        .unwrap()
        .checked_sub(log.voice_end.unwrap())
        .expect("early tone");
    assert!(log.pair_end.is_some() && log.stereo_frames > 10);
    eprintln!(
        "Guided call · estimated speech end to first stereo change {} µs, {} non-silent blocks",
        gap / 1000,
        log.stereo_frames
    );
    drop(app);
    timing.finish()?;
    let raw = std::fs::read_to_string(file)?;
    for private in [
        FIRST,
        GUIDE,
        CUT,
        UPDATE,
        FINISH,
        PAST,
        "127.0.0.1",
        "voice_fx",
        "play_binaural",
        "secret",
        "authorization",
        "guide",
        "base64",
        "fixture",
    ] {
        assert!(!raw.contains(private));
    }
    let rows: Vec<Value> = raw
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for event in [
        "start",
        "request",
        "terminal",
        "voice",
        "ready",
        "sealed",
        "span",
        "draw",
        "dispatch",
        "observation",
        "steer",
        "hold",
        "end",
    ] {
        assert!(
            rows.iter().any(|row| row["event"] == event),
            "missing {event}"
        );
    }
    let summary = &rows.last().unwrap()["timing"];
    assert_eq!(summary["dropped"], 0);
    assert_eq!(summary["capped"], false);
    assert!(summary["measured"].as_u64().unwrap() > 2, "{summary}");
    for row in rows.iter().filter(|r| r["event"] == "observation") {
        assert_eq!(
            rows.iter()
                .filter(|d| d["event"] == "dispatch"
                    && row["token"] == d["token"]
                    && d["ns"].as_u64() <= row["ns"].as_u64())
                .count(),
            1
        );
    }
    let mut reopened = Scratch::profile(profile)?;
    assert_eq!(reopened.active.card.answer, msg);
    assert_eq!(reopened.active.plan.route.model, "B");
    assert_eq!(reopened.state.plugin.activation, 0);
    assert!(!reopened.state.voice_enabled);
    assert!(!reopened.state.media.decks[0].running);
    reopened.handle(Input::Compose("Next turn without plugins.".into()))?;
    reopened.handle(Input::Send)?;
    drain(&mut reopened);
    assert!(reopened.active.card.label.contains("script / B"));
    assert_eq!(reopened.db.message(reply)?.text, msg);
    Ok(())
}
