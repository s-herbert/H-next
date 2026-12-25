use h_call::{
    audio::{Mixer, SECOND, Speech},
    chat::{Response, Stream},
    media::Deck,
    playback::*,
    prompt::*,
    speech::Alignment,
    store::*,
};
use serde_json::json;

fn setup(db: &mut Store) -> Result<(Id, Attempt)> {
    let call = db.new_call("session")?;
    let p = db.new_preset("test")?;
    let rev = db.revise(
        p,
        &Preset {
            blocks: vec![Block::new(
                1,
                "history",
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
                provider: "local".into(),
                protocol: "chat".into(),
                model: "A".into(),
                endpoint: "http://127.0.0.1".parse().unwrap(),
            },
            speaker: "a".into(),
            display: "Guide".into(),
        },
    )?;
    db.append_input(call, &draft("hello"), 1)?;
    Ok((
        call,
        db.begin_with_tools(
            call,
            Source::Selected,
            &Observations::default(),
            2,
            [("switch".into(), 7)].into(),
        )?,
    ))
}
fn draft(text: &str) -> DraftInput {
    DraftInput {
        text: text.into(),
        files: vec![],
    }
}
fn response(lines: &[&str]) -> Response {
    let calls = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let (name, args) = if line.is_empty() {
                ("switch", json!({}))
            } else {
                ("speak", json!({"text":line}))
            };
            json!({"id":i.to_string(),"function":{"name":name,"arguments":args.to_string()}})
        })
        .collect::<Vec<_>>();
    Stream::complete(json!({"model":"A","choices":[{"message":{"tool_calls":calls},"finish_reason":"tool_calls"}]}).to_string().as_bytes(),|name,args|match name{"speak"=>args["text"].is_string(),"switch"=>*args==json!({}),_=>false})
}
fn audio(word: &str) -> Recording {
    Recording {
        pcm: vec![0; 6400],
        alignment: vec![Alignment {
            characters: vec![word.into()],
            character_start_times_seconds: vec![0.],
            character_end_times_seconds: vec![0.1],
        }],
    }
}

#[test]
fn experience_freezes_without_expiry_or_catch_up() -> Result<()> {
    for voice in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("pause"))?;
        let (_, a) = setup(&mut db)?;
        let mut player = Playback::new(1, voice);
        player.activate(7);
        player.accept(
            &mut db,
            &a,
            response(&["Let me turn off the lights.", ""]),
            Mode::Ordered,
            5 * SECOND,
        )?;
        let mut movie = Deck::default();
        movie.play(0);
        let mut stopped = Deck::default();
        let mut mixer = Mixer::new(32000);
        mixer.pair.tune([120., 124.], 0.1, 1, 32000);
        player.tick(&mut db, 0)?;
        let begin = SECOND / 20;
        let piece = if voice {
            let piece = player.voice_job(0).unwrap().0;
            player.prepare(piece, &audio("Let"))?;
            player.position(&mut db, piece, 1600, begin)?;
            Some(piece)
        } else {
            None
        };
        player.pause(&mut db, begin, true)?;
        let progress = player.progress().unwrap().clone();
        assert_eq!(progress.displayed, "Let");
        movie.hold(begin, true);
        stopped.hold(begin, true);
        mixer.paused = true;
        let mut out = [[1., 1.]; 16];
        mixer.render(&mut out, begin, None);
        assert_eq!(out, [[0., 0.]; 16]);
        let resume = begin + 600 * SECOND;
        assert!(player.dispatch(&mut db, resume)?.is_none());
        assert_eq!(player.progress(), Some(&progress));
        if let Some(piece) = piece {
            assert!(!player.position(&mut db, piece, 3200, resume)?);
        }
        player.pause(&mut db, resume, false)?;
        assert!(player.dispatch(&mut db, resume)?.is_none());
        movie.hold(resume, false);
        stopped.hold(resume, false);
        assert_eq!(movie.position(resume + 10), begin + 10);
        assert_eq!(stopped.position(resume + 10), 0);
        movie.pause(resume + 10);
        if let Some(piece) = piece {
            assert!(player.position(&mut db, piece, 3200, resume + SECOND / 20)?);
        }
        let action = player.dispatch(&mut db, resume + 3 * SECOND)?.unwrap();
        assert!(player.observe(&mut db, resume + 3 * SECOND, action, true, "ok")?);
        assert!(player.dispatch(&mut db, resume + 4 * SECOND)?.is_none());
        assert!(player.idle());
    }
    Ok(())
}

#[test]
fn stop_voice_stop_turn_or_steer_after_confirmed_action() -> Result<()> {
    for control in ["voice", "turn", "steer"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("six");
        let mut db = Store::create(&path)?;
        let (call, a) = setup(&mut db)?;
        let mut player = Playback::new(1, true);
        player.activate(7);
        let line = "Relax into the chair.\n\nNow breathe.";
        player.accept(
            &mut db,
            &a,
            response(&[
                "Ready",
                "",
                "Relax into the chair.\n\nNow breathe.",
                "",
                "Unseen",
                "",
            ]),
            Mode::Ordered,
            60 * SECOND,
        )?;
        player.tick(&mut db, 0)?;
        let piece = player.voice_job(0).unwrap().0;
        player.prepare(piece, &audio("Ready"))?;
        player.position(&mut db, piece, 3200, SECOND)?;
        let first = player.dispatch(&mut db, SECOND)?.unwrap();
        let mut stale = first;
        stale.batch.session += 1;
        assert!(
            db.settle(stale, h_call::lane::Outcome::Confirmed, Some("stale"))
                .is_err()
        );
        let mut mixer = Mixer::new(32000);
        assert!(mixer.pair.tune([120., 125.], 0.15, 1, 32000));
        assert!(player.observe(&mut db, SECOND, first, true, "started")?);
        player.tick(&mut db, SECOND)?;
        let piece = player.voice_job(0).unwrap().0;
        let future = player.voice_job(1).unwrap().0;
        assert_eq!(player.voice_job(1).unwrap().1, "Now breathe.");
        assert!(!player.prepare(future, &audio("Now"))?);
        player.prepare(piece, &audio("Relax"))?;
        player.position(&mut db, piece, 1600, SECOND + SECOND / 20)?;
        assert_eq!(
            player.progress().unwrap().partial_word.as_deref(),
            Some("Relax")
        );
        if control == "voice" {
            player.stop_tts(a.turn, SECOND + SECOND / 20);
            assert!(player.dispatch(&mut db, SECOND + SECOND / 10)?.is_none());
            for t in [5, 10] {
                let action = player.dispatch(&mut db, t * SECOND)?.unwrap();
                player.observe(&mut db, t * SECOND, action, true, "ok")?;
                player.tick(&mut db, t * SECOND)?;
                assert!(player.voice_job(0).is_none());
            }
            assert_eq!(
                db.message(a.reply)?.text,
                format!("Ready\n\n{line}\n\nUnseen")
            );
        } else {
            let steer = (control == "steer").then(|| draft("wait"));
            let next = player.cut(&mut db, &a, &Stream::default(), "", steer.as_ref())?;
            let effects = db.effects(a.reply)?;
            assert_eq!(effects[1].state, "confirmed");
            assert!(effects[2..].iter().all(|e| e.state == "cancelled"));
            assert_eq!(
                effects[2]
                    .delivery
                    .as_ref()
                    .unwrap()
                    .partial_word
                    .as_deref(),
                Some("Relax")
            );
            if let Some(next) = next {
                assert_eq!(next.turn, a.turn);
                assert_ne!(next.request, a.request);
                assert_eq!(db.message(a.reply)?.text, "Ready\n\nRelax");
                let messages = next.chat_messages(a.route())?;
                assert_eq!(messages.last().unwrap()["content"], "wait");
                assert_eq!(messages[1]["tool_calls"].as_array().unwrap().len(), 6);
                assert!(
                    messages[4]["content"]
                        .as_str()
                        .unwrap()
                        .contains("partial_word")
                );
                assert!(
                    player
                        .cut(&mut db, &a, &Stream::default(), "", Some(&draft("late")))
                        .is_err()
                );
                player.accept(
                    &mut db,
                    &next,
                    response(&["Okay"]),
                    Mode::Ordered,
                    60 * SECOND,
                )?;
                player.tick(&mut db, 2 * SECOND)?;
                let p = player.voice_job(0).unwrap().0;
                player.prepare(p, &audio("Okay"))?;
                player.position(&mut db, p, 3200, 3 * SECOND)?;
                assert_eq!(db.message(a.reply)?.text, "Ready\n\nRelax\n\nOkay");
            } else {
                assert_eq!(db.message(a.reply)?.text, format!("Ready\n\n{line}"));
            }
        }
        assert!(!player.position(&mut db, piece, 3200, 12 * SECOND)?);
        assert!(!player.prepare(future, &audio("Now"))?);
        assert!(player.dispatch(&mut db, 13 * SECOND)?.is_none());
        assert!(mixer.pair.active());
        drop(db);
        let mut db = Store::reopen(&path)?;
        let message = db.message(a.reply)?;
        assert_eq!(message.text.contains("Unseen"), control == "voice");
        assert_eq!(
            db.search("Unseen", Some(call))?.is_empty(),
            control != "voice"
        );
        assert_eq!(db.effects(a.reply)?[4].arguments["text"], "Unseen");
        let next = db.begin(call, Source::Selected, &Observations::default(), 3)?;
        assert!(
            json!(next.chat_messages(a.route())?)
                .to_string()
                .contains("started")
        );
    }
    Ok(())
}

#[test]
fn split_speech_steer_queue_and_mail_survive_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cuts");
    let mut db = Store::create(&path)?;
    let (call, a) = setup(&mut db)?;
    let mut slot = InputQueue::default();
    let input = DraftInput {
        text: "wait".into(),
        files: vec![("image/png".into(), vec![1, 2, 3])],
    };
    let token = slot.queue(a.turn, input.clone())?;
    let mut edited = slot.take(a.turn, token).unwrap();
    assert_eq!(edited, input);
    edited.text = "edited".into();
    let t = slot.queue(a.turn, edited.clone())?;
    assert!(slot.take(a.turn, token).is_none());
    assert!(slot.take(a.turn + 1, t).is_none());
    let promoted = slot.take(a.turn, t).unwrap();
    assert!(slot.take(a.turn, t).is_none());
    let mut s = Stream::default();
    let raw = r#"{"text":"Please \uD83C\uDF0A breathe\uD8"#;
    let delta = json!({"usage":{"total_tokens":42},"choices":[{"delta":{"tool_calls":[{"index":0,"id":"abc","function":{"name":"speak","arguments":raw}}]}}]});
    s.feed(format!("data: {delta}\n\n").as_bytes());
    assert_eq!(s.dialogue(), "Please 🌊 breathe");
    db.checkpoint(&a, &s)?;
    assert!(db.report(a.request, "job", "done")?);
    let mut player = Playback::new(3, false);
    let b = player
        .cut(&mut db, &a, &s, "Please", Some(&promoted))?
        .unwrap();
    let messages = b.chat_messages(a.route())?;
    let content = &messages.last().unwrap()["content"];
    assert_eq!(content[1]["text"], "edited");
    assert!(
        content[0]["image_url"]["url"]
            .as_str()
            .unwrap()
            .ends_with("AQID")
    );
    assert!(!json!(messages).to_string().contains("breathe"));
    player.cut(&mut db, &b, &s, "", None)?;
    assert!(!db.report(a.request, "job", "duplicate")?);
    assert!(db.report(b.request, "after", "stopped")?);
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert_eq!(db.message(a.reply)?.text, "Please\n\nPlease 🌊 breathe");
    let saved = db.provenance(a.reply)?;
    assert_eq!(saved[0].fragments[&0].arguments, raw);
    assert_eq!(saved[0].usage.as_ref().unwrap()["total_tokens"], 42);
    assert_eq!(saved[1].steer.as_deref(), Some("edited"));
    let portable = db.reader()?.export(call, Default::default())?;
    assert_eq!(portable.steers, 1);
    assert_eq!(portable.attachments, 1);
    assert!(!portable.jsonl.contains("edited"));
    assert!(portable.jsonl.contains("Please 🌊 breathe"));
    assert!(db.effects(a.reply)?.is_empty());
    let retry = db.begin(call, Source::Retry(a.reply), &Observations::default(), 4)?;
    assert!(db.reports(call, retry.reply)?.is_empty());
    assert_eq!(db.reports(call, a.reply)?.len(), 2);
    assert_eq!(saved[0].tasks, [("job".to_owned(), "done".to_owned())]);
    assert_eq!(saved[1].tasks, [("after".to_owned(), "stopped".to_owned())]);
    assert!(db.report(a.request, "late", "old branch only")?);
    assert_eq!(db.selected(call)?, Some(retry.reply));
    assert!(db.reports(call, retry.reply)?.is_empty());
    let other = db.new_call("other")?;
    assert!(db.reports(other, a.reply).is_err());
    db.hide(a.reply, true)?;
    assert!(db.reports(call, a.reply)?.is_empty());
    assert_eq!(db.provenance(a.reply)?[0].tasks[1].1, "old branch only");
    assert_eq!(db.selected(call)?, Some(retry.reply));
    Ok(())
}

#[test]
fn voice_fifo_skip_cache_and_mute() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("replay");
    let mut db = Store::create(&path)?;
    let (call, a) = setup(&mut db)?;
    let mut player = Playback::new(3, true);
    let key = Synthesis {
        provider: "fixture".into(),
        model: "A".into(),
        voice: "id".into(),
        parameters: json!({"speed":1}),
        transformed: "Replay".into(),
        continuity: json!({}),
    };
    let record = audio("Replay");
    db.cache_speech(&key, &record, 100_000)?;
    let mut ids = vec![];
    for _ in 0..3 {
        ids.push(db.append(
            call,
            Line {
                role: Role::Assistant,
                speaker: None,
                name: "Guide",
                text: "Replay",
                stamp: 1,
            },
        )?);
    }
    player.accept(&mut db, &a, response(&["Live"]), Mode::Ordered, 60 * SECOND)?;
    player.toggle(&mut db, ids[0])?;
    let old = player.toggle(&mut db, ids[1])?.unwrap();
    player.toggle(&mut db, ids[2])?;
    player.toggle(&mut db, ids[1])?;
    player.toggle(&mut db, ids[1])?;
    assert_eq!(
        player.queued().collect::<Vec<_>>(),
        [ids[0], ids[2], ids[1]]
    );
    assert!(!player.skip(&mut db)?);
    player.tick(&mut db, 0)?;
    let live = player.voice_job(0).unwrap().0;
    let mut mixer = Mixer::new(32000);
    mixer.muted = true;
    player.mute(true);
    let mut speech = Speech::new(live.clip, 32000);
    let mut out = [[1., 1.]; 2];
    let span = mixer
        .render(&mut out, 0, Some((&mut speech, &[0.2; 2], 1000)))
        .unwrap();
    assert_eq!(out, [[0., 0.]; 2]);
    assert_eq!(span.source, [0, 2]);
    player.prepare(live, &audio("Live"))?;
    player.position(&mut db, live, 3200, SECOND)?;
    let p = db.effects(a.reply)?[0].delivery.clone().unwrap();
    assert_eq!(p.displayed, "Live");
    assert!(p.voiced.is_empty());
    assert_eq!(player.replaying(), Some(ids[0]));
    player.tick(&mut db, SECOND)?;
    player.skip(&mut db)?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert_eq!(db.cached_speech(&key)?, Some(record.clone()));
    for mutation in 0..5 {
        let mut changed = key.clone();
        match mutation {
            0 => changed.voice.push('x'),
            1 => changed.transformed.push('x'),
            2 => changed.model.push('x'),
            3 => changed.provider.push('x'),
            _ => changed.parameters = json!({"speed":2}),
        }
        assert!(db.cached_speech(&changed)?.is_none());
    }
    assert_eq!(player.replaying(), Some(ids[2]));
    player.tick(&mut db, 2 * SECOND)?;
    let p = player.voice_job(0).unwrap().0;
    player.prepare(p, &db.cached_speech(&key)?.unwrap())?;
    player.position(&mut db, p, 3200, 3 * SECOND)?;
    player.tick(&mut db, 3 * SECOND)?;
    assert_eq!(player.replaying(), Some(ids[1]));
    assert!(!player.prepare(
        Piece {
            clip: old,
            index: 0
        },
        &record
    )?);
    player.skip(&mut db)?;
    assert!(player.idle());
    assert!(player.dispatch(&mut db, 10 * SECOND)?.is_none());
    db.clear_speech_cache()?;
    assert!(db.cached_speech(&key)?.is_none());
    Ok(())
}

#[test]
fn responses_require_matching_completion_for_every_transport() {
    let item = json!({"type":"function_call","status":"completed","name":"switch","call_id":"call","id":"item","arguments":"{}"});
    let complete = json!({"id":"r","status":"completed","output":[item]});
    let ok = |name: &str, args: &serde_json::Value| name == "switch" && *args == json!({});
    assert_eq!(
        Stream::responses_json(complete.to_string().as_bytes(), ok)
            .calls()
            .len(),
        1
    );
    for case in [
        "truncated",
        "refusal",
        "reasoning",
        "duplicate",
        "incomplete",
        "item status",
        "error",
    ] {
        let mut v = complete.clone();
        match case {
            "truncated" => v["output"][0]["arguments"] = json!("{"),
            "duplicate" => v["output"] = json!([item, item]),
            "refusal" => {
                v["output"] = json!([{"type":"message","role":"assistant","content":[{"type":"refusal"}]},item])
            }
            "reasoning" => v["output"] = json!([{"type":"reasoning"},item]),
            "incomplete" => v["status"] = json!("incomplete"),
            "item status" => v["output"][0]["status"] = json!("incomplete"),
            _ => v["error"] = json!({"message":"failed"}),
        }
        assert!(
            Stream::responses_json(v.to_string().as_bytes(), ok)
                .calls()
                .is_empty(),
            "{case}"
        );
    }
    for sse in [false, true] {
        for id in ["r", "wrong", "disconnect"] {
            let mut stream = Stream::responses();
            let mut frames = vec![json!({"type":"response.created","response":{"id":id}})];
            if id != "disconnect" {
                frames.push(json!({"type":"response.completed","response":complete}));
            }
            for frame in frames {
                if sse {
                    for bytes in format!("data: {frame}\n\n").as_bytes().chunks(3) {
                        stream.feed(bytes);
                    }
                } else {
                    stream.response_frame(frame.to_string().as_bytes());
                }
            }
            assert_eq!(stream.finish(ok).calls().len(), usize::from(id == "r"));
        }
    }
}

#[test]
fn late_result_is_bound_to_dispatch_even_after_restart_and_never_resumes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pending");
    let mut db = Store::create(&path)?;
    let (_, a) = setup(&mut db)?;
    let mut p = Playback::new(9, false);
    p.activate(7);
    p.accept(
        &mut db,
        &a,
        response(&["", "later"]),
        Mode::Ordered,
        60 * SECOND,
    )?;
    let action = p.dispatch(&mut db, 0)?.unwrap();
    p.cut(&mut db, &a, &Stream::default(), "", None)?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert_eq!(db.effects(a.reply)?[0].state, "unknown");
    let mut wrong = action;
    wrong.batch.session += 1;
    assert!(!db.confirm_late(wrong, true, "wrong")?);
    assert!(db.confirm_late(action, true, "actual")?);
    assert!(!db.confirm_late(action, false, "duplicate")?);
    assert!(db.late_usage(a.turn, a.request, &json!({"total_tokens":38}))?);
    assert!(!db.late_usage(a.turn, a.request, &json!({"total_tokens":0}))?);
    let effects = db.effects(a.reply)?;
    assert_eq!(effects[0].state, "confirmed");
    assert_eq!(effects[1].state, "cancelled");
    assert!(db.follow_up(&a)?.is_none());
    assert!(db.message(a.reply)?.text.is_empty());
    Ok(())
}

#[test]
fn late_tool_only_success_never_restarts_the_loop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("timeout"))?;
    let (_, a) = setup(&mut db)?;
    let mut p = Playback::new(10, false);
    p.activate(7);
    p.accept(&mut db, &a, response(&[""]), Mode::Ordered, SECOND)?;
    let action = p.dispatch(&mut db, 0)?.unwrap();
    p.pause(&mut db, 1, true)?;
    assert!(!p.observe(&mut db, SECOND + 5, action, true, "confirmed late")?);
    assert_eq!(db.effects(a.reply)?[0].state, "confirmed");
    p.pause(&mut db, SECOND + 10, false)?;
    assert!(db.follow_up(&a)?.is_none());
    Ok(())
}

#[test]
fn cache_hit_missing_voice_and_stale_completion_release_the_right_batch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("voice"))?;
    let (call, a) = setup(&mut db)?;
    let mut p = Playback::new(10, true);
    p.activate(7);
    p.accept(
        &mut db,
        &a,
        response(&["Ready", "", "Later"]),
        Mode::Ordered,
        60 * SECOND,
    )?;
    p.tick(&mut db, 0)?;
    let job = p.voice_job(0).unwrap().0;
    let key = Synthesis {
        provider: "elevenlabs".into(),
        model: "test".into(),
        voice: "fixture".into(),
        parameters: json!({}),
        transformed: "Ready".into(),
        continuity: json!({}),
    };
    assert!(p.load_voice(&db, job, &key)?.is_none());
    p.mute(true);
    assert!(p.synthesized(&mut db, job, &key, &audio("Ready"), 30_000)?);
    p.position(&mut db, job, 3200, SECOND)?;
    let action = p.dispatch(&mut db, SECOND)?.unwrap();
    p.observe(&mut db, SECOND, action, true, "ok")?;
    p.tick(&mut db, SECOND)?;
    let later = p.voice_job(0).unwrap().0;
    assert!(p.failed(&mut db, later, h_call::lane::Failure::RouteLost)?);
    assert!(p.idle());
    assert_eq!(db.message(a.reply)?.text, "Ready");
    p.toggle(&mut db, a.reply)?;
    p.tick(&mut db, SECOND * 2)?;
    let replay = p.voice_job(0).unwrap().0;
    assert_eq!(p.load_voice(&db, replay, &key)?, Some(audio("Ready")));
    assert!(!p.failed(&mut db, later, h_call::lane::Failure::Speech)?);
    p.skip(&mut db)?;
    assert!(!p.synthesized(&mut db, replay, &key, &audio("stale"), 30_000)?);
    assert_eq!(db.cached_speech(&key)?, Some(audio("Ready")));
    let b = db.begin_with_tools(
        call,
        Source::Selected,
        &Observations::default(),
        4,
        [("switch".into(), 7)].into(),
    )?;
    p.accept(
        &mut db,
        &b,
        response(&["Ready", ""]),
        Mode::Ordered,
        60 * SECOND,
    )?;
    p.tick(&mut db, SECOND * 3)?;
    let failed = p.voice_job(0).unwrap().0;
    assert!(p.failed(&mut db, failed, h_call::lane::Failure::Speech)?);
    assert!(p.dispatch(&mut db, SECOND * 4)?.is_none());
    assert!(p.idle());
    assert_eq!(db.effects(b.reply)?[1].state, "skipped");
    Ok(())
}

#[test]
fn crash_mid_caption_recovers_only_checkpointed_words_once() -> Result<()> {
    for ordered in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("caption");
        let mut db = Store::create(&path)?;
        let (call, a) = setup(&mut db)?;
        let mut player = Playback::new(1, false);
        player.activate(7);
        if ordered {
            player.accept(
                &mut db,
                &a,
                response(&["Visible unseen", "", "later"]),
                Mode::Ordered,
                60 * SECOND,
            )?;
        } else {
            let r=Stream::complete(json!({"choices":[{"finish_reason":"stop","message":{"content":"Visible unseen"}}]}).to_string().as_bytes(),|_,_|false);
            player.accept(
                &mut db,
                &a,
                r,
                Mode::Deferred { speech: false },
                60 * SECOND,
            )?;
        }
        player.tick(&mut db, 0)?;
        assert_eq!(player.progress().unwrap().displayed, "Visible");
        drop(player);
        drop(db);
        for _ in 0..2 {
            let db = Store::reopen(&path)?;
            assert_eq!(db.message(a.reply)?.text, "Visible");
            assert_eq!(db.search("Visible", Some(call))?, [a.reply]);
            assert!(db.search("unseen", Some(call))?.is_empty());
            if ordered {
                let steps = db.effects(a.reply)?;
                assert!(steps[0].delivery.as_ref().unwrap().interrupted);
                assert!(steps.iter().all(|step| step.state == "skipped"));
            }
        }
    }
    Ok(())
}

#[test]
fn first_plain_paragraph_plays_while_streaming_and_seals_once() -> Result<()> {
    for early_finish in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("call"))?;
        let (_, a) = setup(&mut db)?;
        let mut player = Playback::new(5, true);
        let mut s = Stream::default();
        s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"One two three four.\\n\\nWait\"}}]}\n\n");
        player.preview_text(&a, &s)?;
        player.tick(&mut db, 0)?;
        let (job, text) = player.voice_job(0).unwrap();
        assert_eq!(text, "One two three four.");
        let mut first = audio("One");
        first.alignment[0] = Alignment {
            characters: ["One ", "two ", "three ", "four."]
                .map(String::from)
                .to_vec(),
            character_start_times_seconds: vec![0., 0.025, 0.05, 0.075],
            character_end_times_seconds: vec![0.025, 0.05, 0.075, 0.1],
        };
        player.prepare(job, &first)?;
        player.position(&mut db, job, if early_finish { 3200 } else { 1600 }, SECOND)?;
        if early_finish {
            let last = player.cue().unwrap();
            assert!(last.text.ends_with("four."));
            assert_eq!(player.project(30_000_000, Some(90_000)), Some(last));
        }
        assert!(player.dispatch(&mut db, SECOND)?.is_none());
        s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\".\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
        player.accept(
            &mut db,
            &a,
            s.finish(|_, _| false),
            Mode::Deferred { speech: true },
            10 * SECOND,
        )?;
        player.tick(&mut db, SECOND * 2)?;
        if !early_finish {
            assert_eq!(player.piece(), Some(job));
            player.position(&mut db, job, 3200, SECOND * 2)?;
        }
        let (tail, text) = player.voice_job(0).unwrap();
        assert_eq!(text, "Wait.");
        let prior = player.cue().unwrap();
        assert!(prior.text.ends_with("four."));
        let mut recorded = audio("Wait.");
        recorded.alignment[0].character_start_times_seconds[0] = 0.05;
        player.prepare(tail, &recorded)?;
        assert_eq!(player.cue(), Some(prior.clone()));
        assert_eq!(player.project(1, Some(1601)).unwrap().text, "Wait.");
        player.position(&mut db, tail, 1600, SECOND * 2 + 1)?;
        let gap = player.cue().unwrap();
        assert_eq!(gap.text, prior.text);
        assert!((gap.past_end - prior.past_end - 0.05).abs() < 0.0001);
        player.pause(&mut db, SECOND * 2 + 2, true)?;
        assert_eq!(player.project(30_000_000, Some(3200)), Some(gap));
        player.pause(&mut db, SECOND * 2 + 3, false)?;
        player.position(&mut db, tail, 1601, SECOND * 2 + 4)?;
        assert_eq!(player.cue().unwrap().text, "Wait.");
        player.position(&mut db, tail, 3200, SECOND * 3)?;
        assert!(player.cue().is_none());
        assert!(player.idle());
        assert_eq!(db.message(a.reply)?.text, "One two three four.\n\nWait.");
    }
    Ok(())
}

#[test]
fn failed_streamed_speech_and_deliberate_stop_tts_have_different_authority() -> Result<()> {
    for fail in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("preview"))?;
        let (_, a) = setup(&mut db)?;
        let mut p = Playback::new(5, true);
        p.activate(7);
        let mut stream = Stream::default();
        stream.feed(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"I will switch it.\\n\\nWait\"}}]}\n\n",
        );
        p.preview_text(&a, &stream)?;
        let piece = p.piece().unwrap();
        if fail {
            p.failed(&mut db, piece, h_call::lane::Failure::Speech)?;
        } else {
            p.stop_tts(a.turn, 0)
        }
        stream.feed(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"one\",\"function\":{\"name\":\"switch\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n");
        let r = stream.finish(|name, args| name == "switch" && args == &json!({}));
        p.accept(
            &mut db,
            &a,
            r,
            Mode::Deferred { speech: false },
            30 * SECOND,
        )?;
        p.tick(&mut db, 0)?;
        let action = p.dispatch(&mut db, 10 * SECOND)?;
        assert_eq!(action.is_none(), fail);
        if let Some(task) = action {
            p.observe(&mut db, 10 * SECOND, task, true, "done")?;
        }
        assert_eq!(
            db.effects(a.reply)?[0].state,
            if fail { "skipped" } else { "confirmed" }
        );
        assert!(db.message(a.reply)?.text.ends_with("Wait"));
        assert!(p.idle());
    }
    Ok(())
}

#[test]
fn stop_withholds_a_possible_rejection_and_late_usage_uses_the_original_prices() -> Result<()> {
    use h_call::generation::{Charge, Prices, Settings};
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("billing");
    let mut db = Store::create(&file)?;
    let (call, initial) = setup(&mut db)?;
    db.finish(&initial, Stream::default().abort(true))?;
    let prices = Prices {
        input: 2.,
        output: 8.,
        cache_read: Some(1.),
        cache_write: None,
    };
    let (a, ()) = db.accept_turn(
        call,
        AcceptedInput::New(&draft("another")),
        &Observations::default(),
        4,
        Offered {
            generation: Settings {
                prices: Some(prices),
                reject: vec!["please try again".into()],
                ..Default::default()
            },
            ..Default::default()
        },
        |_| Ok(()),
    )?;
    let mut s = Stream::default();
    s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"Please TR\"}}]}\n\n");
    let mut p = Playback::new(1, false);
    p.cut(&mut db, &a, &s, "", None)?;
    assert!(db.message(a.reply)?.text.is_empty());
    drop(db);
    let mut db = Store::reopen(&file)?;
    let counts = json!({"prompt_tokens":80,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":10});
    assert!(!db.late_usage(initial.turn, a.request, &counts)?);
    assert!(db.late_usage(a.turn, a.request, &counts)?);
    assert!(!db.late_usage(a.turn, a.request, &json!({"cost":0.}))?);
    let row = db.provenance(a.reply)?.pop().unwrap();
    assert_eq!(row.usage.as_ref(), Some(&counts));
    assert_eq!(
        row.charge,
        Some(Charge::CalculatedUsd {
            value: 0.0002,
            prices
        })
    );
    assert_eq!(row.state, "interrupted");
    assert_eq!(row.generated, "Please TR");
    Ok(())
}

#[test]
fn a_final_usage_receipt_replaces_its_checkpoint_price_even_when_no_longer_known() -> Result<()> {
    use h_call::generation::{Prices, Settings};
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("revised-bill");
    let mut db = Store::create(&file)?;
    let (call, initial) = setup(&mut db)?;
    db.finish(&initial, Stream::default().abort(true))?;
    let (a, ()) = db.accept_turn(
        call,
        AcceptedInput::New(&draft("another")),
        &Observations::default(),
        4,
        Offered {
            generation: Settings {
                prices: Some(Prices {
                    input: 2.,
                    output: 8.,
                    cache_read: None,
                    cache_write: None,
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        |_| Ok(()),
    )?;
    let mut stream = Stream::default();
    let interim = json!({"choices":[{"delta":{"content":"Here."}}],"usage":{"prompt_tokens":80,"completion_tokens":1}});
    stream.feed(format!("data: {interim}\n\n").as_bytes());
    db.checkpoint(&a, &stream)?;
    assert!(db.provenance(a.reply)?[0].charge.is_some());
    let counts = json!({"prompt_tokens":80,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":40}});
    let end = json!({"choices":[{"delta":{},"finish_reason":"stop"}],"usage":counts});
    stream.feed(format!("data: {end}\n\ndata: [DONE]\n\n").as_bytes());
    db.finish(&a, stream.finish(|_, _| false))?;
    drop(db);
    let db = Store::reopen(&file)?;
    let final_bill = db.provenance(a.reply)?.pop().unwrap();
    assert_eq!(final_bill.usage, Some(counts));
    assert_eq!(final_bill.charge, None);
    Ok(())
}

#[test]
fn speech_without_initial_alignment_never_runs_ahead_or_waits_forever_after_seal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("no-timestamps"))?;
    let (_, a) = setup(&mut db)?;
    let mut p = Playback::new(3, true);
    p.activate(7);
    p.accept(
        &mut db,
        &a,
        response(&["Hold on", ""]),
        Mode::Ordered,
        10 * SECOND,
    )?;
    p.tick(&mut db, 0)?;
    let (piece, text) = p.voice_job(0).unwrap();
    let mapped = h_call::captions::Pronunciation::default().apply(text);
    p.extend(piece, 32000, mapped.align(&[], 32000, false), false)?;
    assert_eq!(p.timed_through(piece), 0);
    let part = Alignment {
        characters: vec!["Hold".into()],
        character_start_times_seconds: vec![0.1],
        character_end_times_seconds: vec![0.5],
    };
    p.extend(
        piece,
        32000,
        mapped.align(std::slice::from_ref(&part), 32000, false),
        false,
    )?;
    assert_eq!(p.timed_through(piece), 16_000);
    // Device progress covers the first onset. A projected cue cannot
    // deliver text, unlock actions or cross a held/cancelled boundary.
    assert!(p.successor(1, Some(3100), |_| None).is_none());
    let (delay, cue) = p
        .successor(1, Some(3100), |needed| {
            assert_eq!(needed, 3201);
            Some(4_000_000)
        })
        .unwrap();
    assert_eq!(delay, 4_000_000);
    assert_eq!(cue.text, "Hold");
    assert!(p.cue().is_none());
    assert!(p.progress().unwrap().displayed.is_empty());
    p.pause(&mut db, 10, true)?;
    assert!(
        p.successor(1, Some(3100), |_| panic!("must be held"))
            .is_none()
    );
    p.pause(&mut db, 20, false)?;
    assert!(p.position(&mut db, piece, 16_000, SECOND)?);
    assert_eq!(p.progress().unwrap().displayed, "Hold");
    assert!(p.dispatch(&mut db, 2 * SECOND)?.is_none());
    p.extend(piece, 32000, mapped.align(&[part], 32000, true), true)?;
    assert_eq!(p.timed_through(piece), 32_000);
    p.position(&mut db, piece, 24_000, 3 * SECOND)?;
    assert_eq!(p.progress().unwrap().displayed, "Hold on");
    assert!(p.cue().unwrap().estimated);
    assert_eq!(p.progress().unwrap().voiced.len(), 1);
    assert!(p.dispatch(&mut db, 3 * SECOND)?.is_none());
    p.position(&mut db, piece, 32_000, 4 * SECOND)?;
    assert!(p.dispatch(&mut db, 4 * SECOND)?.is_some());
    Ok(())
}

#[test]
fn only_adjacent_speech_in_one_ordered_batch_may_prefetch() -> Result<()> {
    for cancel in [false, true] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("adjacent"))?;
        let (_, a) = setup(&mut db)?;
        let mut p = Playback::new(2, true);
        p.activate(7);
        p.accept(
            &mut db,
            &a,
            response(&["One two three four.\n\nTail.", "Then.", "", "After."]),
            Mode::Ordered,
            10 * SECOND,
        )?;
        p.tick(&mut db, 0)?;
        let first = p.piece().unwrap();
        let (tail, text) = p.voice_job(1).unwrap();
        assert_eq!(text, "Tail.");
        assert!(p.contiguous(tail));
        assert!(p.paragraph_break(tail));
        let finish = |p: &mut Playback, db: &mut Store, piece, now| -> Result<()> {
            let audio = audio(p.voice_job(0).unwrap().1);
            assert!(p.prepare(piece, &audio)?);
            assert!(p.position(db, piece, 3200, now)?);
            p.tick(db, now)
        };
        finish(&mut p, &mut db, first, SECOND)?;
        assert_eq!(p.piece(), Some(tail));
        let (next, text) = p.voice_job(1).unwrap();
        assert_eq!(text, "Then.");
        assert_ne!(next.clip, tail.clip);
        assert!(!p.contiguous(next));
        assert!(p.voice_job(2).is_none());
        assert!(!p.prepare(next, &audio("Then."))?);
        p.pause(&mut db, SECOND, true)?;
        assert!(p.voice_job(1).is_none());
        p.pause(&mut db, SECOND * 2, false)?;
        assert_eq!(p.voice_job(1).unwrap().0, next);
        if cancel {
            p.cut(&mut db, &a, &Stream::default(), "", None)?;
            assert!(p.voice_job(1).is_none());
            assert!(!p.prepare(next, &audio("Then."))?);
            assert!(p.idle());
            continue;
        }
        finish(&mut p, &mut db, tail, SECOND * 3)?;
        assert_eq!(p.piece(), Some(next));
        assert!(
            p.voice_job(1).is_none(),
            "cannot look past a pending action"
        );
        assert_eq!(db.message(a.reply)?.text, "One two three four.\n\nTail.");
        finish(&mut p, &mut db, next, SECOND * 4)?;
        assert!(p.voice_job(0).is_none());
        let action = p.dispatch(&mut db, SECOND * 4)?.unwrap();
        p.observe(&mut db, SECOND * 5, action, true, "done")?;
        p.tick(&mut db, SECOND * 5)?;
        assert_eq!(p.voice_job(0).unwrap().1, "After.");
    }
    Ok(())
}

#[test]
fn cache_status_requires_the_whole_current_reply_and_matching_continuity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("cache-status"))?;
    let (call, _) = setup(&mut db)?;
    let reply = db.append(
        call,
        Line {
            role: Role::Assistant,
            speaker: None,
            name: "Guide",
            text: "Close your eyes now.\n\nRest.",
            stamp: 5,
        },
    )?;
    let reader = db.reader()?;
    let key = |text: &str, prev: Option<&str>| Synthesis {
        provider: "fixture".into(),
        voice: "guide".into(),
        model: "model".into(),
        parameters: json!({}),
        transformed: text.into(),
        continuity: json!(prev),
    };
    let cached = || reader.replay_cached(reply, Default::default(), key);
    let first = "Close your eyes now.";
    db.cache_speech(&key(first, None), &audio(first), 50_000)?;
    assert!(!cached()?);
    db.cache_speech(&key("Rest.", None), &audio("Rest."), 50_000)?;
    assert!(!cached()?);
    db.cache_speech(&key("Rest.", Some(first)), &audio("Rest."), 50_000)?;
    assert!(cached()?);
    assert!(
        !reader.replay_cached(reply, Default::default(), |text, prior| Synthesis {
            voice: "changed".into(),
            ..key(text, prior)
        })?
    );
    db.edit(reply, "Rest here.")?;
    assert!(!cached()?);
    db.edit(reply, "Rest.")?;
    assert!(cached()?);
    assert!(matches!(
        reader.replay_cached(
            reply,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            key
        ),
        Err(Error::Cancelled)
    ));
    Ok(())
}

#[test]
fn live_watchdog_accepts_a_long_meditation_but_not_a_stuck_output() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("meditation"))?;
    let (call, a) = setup(&mut db)?;
    let long = "Breathe. ".repeat(2000);
    let prior = db.append(
        call,
        Line {
            role: Role::Assistant,
            speaker: None,
            name: "Guide",
            text: &long,
            stamp: 3,
        },
    )?;
    let mut player = Playback::new(2, false);
    player.activate(7);
    player.toggle(&mut db, prior)?;
    player.accept_live(&mut db, &a, response(&[&long, ""]), Mode::Ordered, 0)?;
    for minute in 0..=33 {
        let now = minute * 60 * SECOND;
        assert!(player.dispatch(&mut db, now)?.is_none());
        if minute == 16 {
            assert_eq!(player.replaying(), Some(prior));
        }
        if minute == 18 {
            assert!(player.replaying().is_none());
        }
    }
    let action = player.dispatch(&mut db, 35 * 60 * SECOND)?.unwrap();
    assert_eq!(db.message(a.reply)?.text, long);
    // A dispatched action keeps its own deadline even under a hold.
    player.pause(&mut db, 35 * 60 * SECOND, true)?;
    player.tick(&mut db, 51 * 60 * SECOND)?;
    assert!(player.idle());
    assert_eq!(db.effects(a.reply)?[1].state, "unknown");
    assert!(!player.observe(&mut db, 52 * 60 * SECOND, action, true, "late")?);

    for stalled in [false, true] {
        let mut db = Store::create(&dir.path().join(if stalled { "starved" } else { "voiced" }))?;
        let (_, a) = setup(&mut db)?;
        let mut player = Playback::new(4, true);
        player.activate(7);
        let mut lines = vec!["Stay."; 10];
        lines.push("");
        player.accept_live(&mut db, &a, response(&lines), Mode::Ordered, 0)?;
        for step in 0..10 {
            let now = step * 100 * SECOND;
            player.tick(&mut db, now)?;
            if let Some(piece) = player.piece() {
                if !stalled || step == 0 {
                    player.extend(piece, 3_200_000, vec![], true)?;
                }
                // A queued, silent or repeatedly reported identical
                // position with no new samples consumed proves no progress.
                let frame = if stalled { 0 } else { 3_200_000 };
                assert_eq!(
                    player.position(&mut db, piece, frame, now + 100 * SECOND)?,
                    !stalled
                );
            } else {
                assert!(stalled);
            }
        }
        let result = player.dispatch(&mut db, 1000 * SECOND)?;
        assert_eq!(result.is_none(), stalled);
        if stalled {
            assert!(player.idle());
            assert!(db.effects(a.reply)?.iter().all(|x| x.state == "skipped"));
        }
    }
    Ok(())
}

#[test]
fn long_stream_without_blank_lines_starts_at_a_sentence_and_matches_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("sentence-start"))?;
    let (_, a) = setup(&mut db)?;
    let mut player = Playback::new(91, true);
    let first = format!("{}now.", "Breathe ".repeat(59));
    let second = "[quietly] Take your time.";
    let mut s = Stream::default();
    for part in [first.as_str(), " [quietly] Take your time"] {
        let event = json!({"choices":[{"delta":{"content":part}}]});
        s.feed(format!("data: {event}\n\n").as_bytes());
    }
    player.preview_text(&a, &s)?;
    let (head, spoken) = player.voice_job(0).unwrap();
    assert_eq!(spoken, first);
    assert!(player.voice_job(1).is_none());
    player.prepare(head, &audio("Breathe"))?;
    player.position(&mut db, head, 3200, SECOND)?;
    assert_eq!(player.progress().unwrap().displayed, first);
    assert!(player.voice_job(0).is_none());
    s.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\".\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
    player.accept(
        &mut db,
        &a,
        s.finish(|_, _| false),
        Mode::Deferred { speech: true },
        30 * SECOND,
    )?;
    player.tick(&mut db, SECOND * 2)?;
    let (tail, spoken) = player.voice_job(0).unwrap();
    assert_eq!(spoken, second);
    assert!(player.contiguous(tail));
    assert!(!player.paragraph_break(tail));
    player.prepare(tail, &audio("Take"))?;
    player.position(&mut db, tail, 3200, SECOND * 3)?;
    assert_eq!(db.message(a.reply)?.text, format!("{first} {second}"));
    player.toggle(&mut db, a.reply)?;
    player.tick(&mut db, SECOND * 4)?;
    assert_eq!(player.voice_job(0).unwrap().1, first);
    assert_eq!(player.voice_job(1).unwrap().1, second);
    Ok(())
}

#[test]
fn terminal_while_held_keeps_only_the_checkpointed_leading_caption_on_crash() -> Result<()> {
    for ordered in [false, true] {
        for streaming in [false, true] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("handoff");
            let mut db = Store::create(&path)?;
            let (call, a) = setup(&mut db)?;
            let mut p = Playback::new(12, false);
            p.activate(7);
            let mut stream = Stream::default();
            let part = if ordered {
                json!({"tool_calls":[{"index":0,"id":"0","function":{"name":"speak","arguments":r#"{"text":"Keep me"#}}]})
            } else {
                json!({"content":"Keep me"})
            };
            stream.feed(format!("data: {}\n\n", json!({"choices":[{"delta":part}]})).as_bytes());
            let mut clock = CaptionClock::default();
            assert!(!clock.advance("Keep me", 0));
            assert_eq!(clock.shown("Keep me"), "Keep");
            db.checkpoint_visible(&a, &stream, clock.shown("Keep me"))?;
            p.pause(&mut db, 1, true)?;
            if !streaming {
                let (reply, mode) = if ordered {
                    (
                        response(&["Keep me hidden", "", "Unreached"]),
                        Mode::Ordered,
                    )
                } else {
                    let plain=Stream::complete(json!({"choices":[{"finish_reason":"stop","message":{"content":"Keep me hidden"}}]}).to_string().as_bytes(),|_,_|false);
                    (plain, Mode::Deferred { speech: false })
                };
                let batch = p.accept(&mut db, &a, reply, mode, 60 * SECOND)?.unwrap();
                p.adopt(batch, clock, "Keep me");
                // Simulate a crash directly at admission, before the first tick.
            }
            drop((p, db));
            for _ in 0..2 {
                let db = Store::reopen(&path)?;
                assert_eq!(
                    db.message(a.reply)?.text,
                    "Keep",
                    "ordered={ordered} streaming={streaming}"
                );
                assert_eq!(db.search("Keep", Some(call))?, [a.reply]);
                assert!(db.search("hidden", Some(call))?.is_empty());
                let saved = db.provenance(a.reply)?.remove(0);
                let effects = db.effects(a.reply)?;
                let progress = if ordered && !streaming {
                    assert!(saved.delivery.is_none());
                    assert!(effects.iter().all(|e| e.state == "skipped"));
                    assert!(effects[2].delivery.is_none());
                    effects[0].delivery.as_ref()
                } else {
                    assert!(effects.is_empty());
                    saved.delivery.as_ref()
                }
                .expect("An interrupted delivery must stay identifiable after restart");
                assert!(progress.interrupted);
                assert_eq!(progress.displayed, "Keep");
            }
        }
    }
    Ok(())
}

#[test]
fn a_missed_prefix_save_does_not_break_voice_and_the_final_commit_still_gates_tools() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("delivery");
    let mut db = Store::create(&path)?;
    let (_, a) = setup(&mut db)?;
    let fault = rusqlite::Connection::open(&path)?;
    let mut p = Playback::new(1, true);
    p.activate(7);
    p.accept_live(
        &mut db,
        &a,
        response(&["Hello there.", "", "Ready?"]),
        Mode::Ordered,
        0,
    )?;
    p.tick(&mut db, 0)?;
    let piece = p.piece().unwrap();
    p.prepare(piece, &audio("Hello"))?;
    fault.execute_batch("CREATE TRIGGER miss BEFORE UPDATE OF delivery ON effect BEGIN SELECT RAISE(ABORT,'miss'); END")?;
    assert!(p.position(&mut db, piece, 1600, SECOND / 20)?);
    assert!(p.take_warning().is_some());
    assert_eq!(p.progress().unwrap().displayed, "Hello");
    assert_eq!(p.piece(), Some(piece));
    assert!(p.dispatch(&mut db, SECOND / 16)?.is_none());
    // Presentation itself is mandatory. No action can pass it, nor can
    // retrying the transaction release a second presentation or dispatch.
    assert!(p.position(&mut db, piece, 3200, SECOND / 10).is_err());
    assert!(p.dispatch(&mut db, SECOND / 8).is_err());
    assert!(
        db.effects(a.reply)?
            .iter()
            .all(|step| step.state == "proposed")
    );
    fault.execute_batch("DROP TRIGGER miss; CREATE TRIGGER no_dispatch BEFORE UPDATE OF state ON effect WHEN new.state='dispatched' BEGIN SELECT RAISE(ABORT,'miss'); END")?;
    assert!(p.dispatch(&mut db, SECOND / 4).is_err());
    assert_eq!(db.message(a.reply)?.text, "Hello there.");
    assert_eq!(db.effects(a.reply)?[1].state, "proposed");
    fault.execute_batch("DROP TRIGGER no_dispatch;")?;
    let action = p.dispatch(&mut db, SECOND / 2)?.unwrap();
    assert!(p.dispatch(&mut db, SECOND / 2)?.is_none());
    fault.execute_batch("CREATE TRIGGER no_result BEFORE UPDATE ON effect WHEN new.state='confirmed' BEGIN SELECT RAISE(ABORT,'miss'); END;")?;
    assert!(p.observe(&mut db, SECOND, action, true, "Done").is_err());
    assert!(p.dispatch(&mut db, 2 * SECOND)?.is_none());
    assert!(p.piece().is_none());
    fault.execute_batch("DROP TRIGGER no_result")?;
    assert!(p.observe(&mut db, 3 * SECOND, action, true, "Done")?);
    p.tick(&mut db, 3 * SECOND)?;
    assert!(p.piece().is_some());
    assert_eq!(db.message(a.reply)?.text, "Hello there.");
    assert_eq!(db.effects(a.reply)?[1].state, "confirmed");
    Ok(())
}

#[test]
fn route_failure_during_a_storage_outage_keeps_the_last_caption_once() -> Result<()> {
    for ordered in [true, false] {
        for stop in [false, true] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("route");
            let mut db = Store::create(&path)?;
            let (_, a) = setup(&mut db)?;
            let reply = a.reply;
            let mut p = Playback::new(1, true);
            p.activate(7);
            let (response, mode) = if ordered {
                (response(&["Hello there.", "", "Ready?"]), Mode::Ordered)
            } else {
                let raw = json!({"choices":[{"message":{"content":"Hello there.","tool_calls":[
                    {"id":"one","function":{"name":"switch","arguments":"{}"}}
                ]},"finish_reason":"tool_calls"}]});
                (
                    Stream::complete(raw.to_string().as_bytes(), |_, _| true),
                    Mode::Deferred { speech: true },
                )
            };
            p.accept_live(&mut db, &a, response, mode, 0)?;
            p.tick(&mut db, 0)?;
            let piece = p.piece().unwrap();
            p.prepare(piece, &audio("Hello"))?;
            let fault = rusqlite::Connection::open(&path)?;
            fault.execute_batch(
                "CREATE TRIGGER no_effect BEFORE UPDATE ON effect BEGIN SELECT RAISE(ABORT,'miss'); END;
                 CREATE TRIGGER no_delivery BEFORE UPDATE OF delivery ON request BEGIN SELECT RAISE(ABORT,'miss'); END",
            )?;
            assert!(p.position(&mut db, piece, 1600, SECOND / 20)?);
            assert!(p.take_warning().is_some());
            assert_eq!(p.progress().unwrap().displayed, "Hello");
            assert!(
                p.failed(&mut db, piece, h_call::lane::Failure::RouteLost)
                    .is_err()
            );
            assert!(p.piece().is_none());
            let mut cut = stop.then(|| p.end_turn(a, Stream::default(), "Hello", None));
            if let Some(cut) = &mut cut {
                assert!(cut.save(&mut db).is_err());
                assert_eq!(cut.visible(""), "Hello");
            }
            fault.execute_batch("DROP TRIGGER no_effect; DROP TRIGGER no_delivery")?;
            if let Some(cut) = &mut cut {
                cut.save(&mut db)?;
            }
            p.tick(&mut db, SECOND)?;
            assert!(p.dispatch(&mut db, SECOND)?.is_none());
            assert!(p.idle());
            assert_eq!(db.message(reply)?.text, "Hello");
            drop(fault);
            drop(db);
            let db = Store::reopen(&path)?;
            assert_eq!(db.message(reply)?.text, "Hello");
            let effects = db.effects(reply)?;
            assert!(!effects.is_empty());
            assert!(
                effects
                    .iter()
                    .all(|e| e.state == "skipped" && e.result.as_deref() == Some("RouteLost"))
            );
            if ordered {
                let delivery = effects[0].delivery.as_ref().unwrap();
                assert!(delivery.interrupted);
                assert_eq!(delivery.displayed, "Hello");
            }
        }
    }
    Ok(())
}

fn detached_presentation(
    db: &mut Store,
    fault: &rusqlite::Connection,
) -> Result<(Playback, PendingStop)> {
    let (_, a) = setup(db)?;
    let mut p = Playback::new(3, false);
    p.activate(7);
    p.accept_live(db, &a, response(&["Here.", "Later.", ""]), Mode::Ordered, 0)?;
    p.tick(db, 0)?;
    fault.execute_batch(
        "CREATE TRIGGER no_save BEFORE UPDATE ON effect BEGIN SELECT RAISE(ABORT,'miss'); END",
    )?;
    assert!(p.tick(db, SECOND).is_err());
    let mut stop = p.end_turn(a, Stream::default(), "Here.", None);
    assert_eq!(stop.visible(""), "Here.");
    assert!(stop.save(db).is_err());
    assert!(p.idle());
    assert!(p.dispatch(db, 2 * SECOND)?.is_none());
    fault.execute_batch("DROP TRIGGER no_save")?;
    Ok((p, stop))
}

#[test]
fn a_deleted_reply_releases_its_detached_presentation_on_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("deleted");
    let mut db = Store::create(&path)?;
    let fault = rusqlite::Connection::open(&path)?;
    let (mut p, mut stop) = detached_presentation(&mut db, &fault)?;
    let reply = stop.reply();
    let call = db.message(reply)?.conversation;
    db.delete(reply, true)?;
    stop.save(&mut db)?;
    assert!(db.deck(call)?.is_empty());
    assert!(p.dispatch(&mut db, 3 * SECOND)?.is_none());
    Ok(())
}

#[test]
fn stop_detaches_unsaved_presentation_without_flushing_the_next_line() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cut");
    let mut db = Store::create(&path)?;
    let fault = rusqlite::Connection::open(&path)?;
    let (mut p, mut stop) = detached_presentation(&mut db, &fault)?;
    let reply = stop.reply();
    fault.execute_batch("CREATE TRIGGER no_stop BEFORE UPDATE OF stopped ON turn BEGIN SELECT RAISE(ABORT,'miss'); END")?;
    assert!(stop.save(&mut db).is_err());
    assert_eq!(db.message(reply)?.text, "Here.");
    fault.execute_batch("DROP TRIGGER no_stop")?;
    stop.save(&mut db)?;
    assert!(p.dispatch(&mut db, 3 * SECOND)?.is_none());
    drop(fault);
    drop(db);
    let db = Store::reopen(&path)?;
    assert_eq!(db.message(reply)?.text, "Here.");
    assert_eq!(
        db.effects(reply)?
            .iter()
            .map(|e| e.state.as_str())
            .collect::<Vec<_>>(),
        ["presented", "cancelled", "cancelled"]
    );
    Ok(())
}

#[test]
fn steering_at_a_failed_line_boundary_never_applies_the_old_caption_to_the_next_clip() -> Result<()>
{
    for rollback in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("boundary");
        let mut db = Store::create(&path)?;
        let (_, a) = setup(&mut db)?;
        let reply = a.reply;
        let fault = rusqlite::Connection::open(&path)?;
        let mut p = Playback::new(3, false);
        p.activate(7);
        p.accept_live(
            &mut db,
            &a,
            response(&["Here.", "Later.", ""]),
            Mode::Ordered,
            0,
        )?;
        p.tick(&mut db, 0)?;
        fault.execute_batch(
            "CREATE TRIGGER no_save BEFORE UPDATE ON effect BEGIN SELECT RAISE(ABORT,'miss'); END",
        )?;
        assert!(p.tick(&mut db, SECOND).is_err());
        fault.execute_batch("DROP TRIGGER no_save")?;
        if rollback {
            fault.execute_batch("CREATE TRIGGER no_steer BEFORE INSERT ON request BEGIN SELECT RAISE(ABORT,'miss'); END")?;
        }
        let stream = Stream::default();
        let next = p.cut(&mut db, &a, &stream, "Here.", Some(&draft("wait")));
        if rollback {
            assert!(next.is_err());
            p.end_turn(a, stream, "Here.", None).save(&mut db)?;
        } else {
            assert_eq!(next?.unwrap().prior_dialogue(), "Here.");
        }
        assert_eq!(db.message(reply)?.text, "Here.");
        assert_eq!(
            db.effects(reply)?
                .iter()
                .map(|e| e.state.as_str())
                .collect::<Vec<_>>(),
            ["presented", "cancelled", "cancelled"]
        );
        assert!(p.idle());
    }
    Ok(())
}

#[test]
fn admission_can_retry_the_same_unconsumed_terminal_once_the_writer_recovers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("preserve");
    let mut db = Store::create(&path)?;
    let (_, a) = setup(&mut db)?;
    let fault = rusqlite::Connection::open(&path)?;
    let mut p = Playback::new(1, false);
    p.activate(7);
    let mut data = response(&["Almost.", ""]);
    fault.execute_batch("CREATE TRIGGER fail_batch BEFORE INSERT ON effect WHEN new.owner=7 BEGIN SELECT RAISE(ABORT,'miss'); END")?;
    assert!(
        p.accept_live(&mut db, &a, &mut data, Mode::Ordered, 0)
            .is_err()
    );
    assert!(p.idle());
    assert!(db.effects(a.reply)?.is_empty());
    assert_eq!(db.provenance(a.reply)?[0].state, "running");
    assert_eq!(data.calls().len(), 2);
    fault.execute_batch("DROP TRIGGER fail_batch")?;
    p.accept_live(&mut db, &a, &mut data, Mode::Ordered, SECOND)?;
    p.tick(&mut db, SECOND)?;
    assert!(p.dispatch(&mut db, 2 * SECOND)?.is_some());
    assert!(p.dispatch(&mut db, 3 * SECOND)?.is_none());
    assert_eq!(db.effects(a.reply)?.len(), 2);
    Ok(())
}

#[test]
fn a_steer_must_have_readable_history_before_it_can_consume_a_ticket() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("steer");
    let mut db = Store::create(&path)?;
    let (call, a) = setup(&mut db)?;
    let mut slot = InputQueue::default();
    let raw = DraftInput {
        text: "Wait {{user}}".into(),
        files: vec![("image/png".into(), vec![1, 2, 3])],
    };
    slot.queue(a.turn, raw.clone())?;
    db.stage_queue(call, slot.pending().unwrap())?;
    db.save_composer(call, "later")?;
    let fault = rusqlite::Connection::open(&path)?;
    // Force the round-trip check inside continued() to reject a request
    // even though both the INSERT and the queue consumption succeeded.
    fault.execute_batch("CREATE TRIGGER bad AFTER INSERT ON request WHEN new.steer IS NOT NULL BEGIN UPDATE request SET steer=NULL WHERE id=new.id; END")?;
    let mut p = Playback::new(3, false);
    let mut next = raw.clone();
    next.text = "Wait Lee".into();
    assert!(matches!(
        p.cut(&mut db, &a, &Stream::default(), "", Some(&next)),
        Err(Error::Invalid("missing steer context"))
    ));
    let reply = a.reply;
    p.end_turn(a, Stream::default(), "", None).save(&mut db)?;
    assert_eq!(db.provenance(reply)?.len(), 1);
    assert_eq!(db.call_state(call)?.draft, "Wait {{user}} later");
    assert_eq!(db.composer_files(call)?, raw.files);
    Ok(())
}

#[test]
fn a_failed_skip_write_rolls_back_terminal_and_never_reserves_a_tool() -> Result<()> {
    for ordered in [false, true] {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("retry");
        let mut db = Store::create(&file)?;
        let (_, a) = setup(&mut db)?;
        let mut player = Playback::new(2, true);
        let (mut result, mode) = if ordered {
            // No activation. The entire ordered response will be rejected.
            (response(&["Hello.", ""]), Mode::Ordered)
        } else {
            // The provisional voice failed before the terminal calls arrived.
            player.activate(7);
            let mut stream = Stream::default();
            stream.feed(b"data: {\"choices\":[{\"delta\":{\"content\":\"I will switch it.\\n\\nWait\"}}]}\n\n");
            player.preview_text(&a, &stream)?;
            let piece = player.piece().unwrap();
            player.failed(&mut db, piece, h_call::lane::Failure::Speech)?;
            stream.feed(b"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"one\",\"function\":{\"name\":\"switch\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n");
            (
                stream.finish(|name, _| name == "switch"),
                Mode::Deferred { speech: false },
            )
        };
        let fault = rusqlite::Connection::open(&file)?;
        fault.execute_batch("CREATE TRIGGER no_skip BEFORE UPDATE OF state ON effect WHEN new.state='skipped' BEGIN SELECT RAISE(ABORT,'miss'); END")?;
        assert!(matches!(
            player.accept_live(&mut db, &a, &mut result, mode, 0),
            Err(Error::Database(_))
        ));
        assert!(db.effects(a.reply)?.is_empty());
        assert_eq!(db.attribution(a.reply)?.unwrap().state, "running");
        fault.execute_batch("DROP TRIGGER no_skip")?;
        let retry = player.accept_live(&mut db, &a, &mut result, mode, 0);
        if ordered {
            assert!(matches!(retry, Err(Error::PermissionExpired)));
        } else {
            assert!(retry?.is_some());
        }
        player.tick(&mut db, 0)?;
        assert!(player.dispatch(&mut db, 30 * SECOND)?.is_none());
        let stored = db.effects(a.reply)?;
        assert_eq!(stored.len(), if ordered { 2 } else { 1 });
        assert!(stored.iter().all(|e| e.state == "skipped"));
        assert!(player.idle());
    }
    Ok(())
}
