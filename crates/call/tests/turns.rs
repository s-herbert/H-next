use h_call::{
    chat::{Stream, Terminal},
    lane::{Lane, Outcome},
    prompt::*,
    store::*,
};
use serde_json::{Value, json};
use std::process::Command;

fn block(id: u32, s: &str) -> Block {
    Block::new(
        id,
        "instructions",
        Kind::Instruction {
            role: Role::System,
            text: s.into(),
        },
    )
}
fn doc(text: &str, local: bool) -> Preset {
    Preset {
        local_only: local,
        blocks: vec![
            block(1, text),
            Block::new(
                2,
                "conversation",
                Kind::History {
                    welcome: String::new(),
                },
            ),
        ],
        ..Default::default()
    }
}
fn plan(revision: Id, local: bool) -> Plan {
    Plan {
        revision,
        route: Route {
            transport: Transport::Auto,
            websocket: false,
            provider: if local { "local" } else { "hosted" }.into(),
            protocol: "chat".into(),
            endpoint: if local {
                "http://127.0.0.1:8080/v1"
            } else {
                "https://example.invalid/v1"
            }
            .parse()
            .unwrap(),
            model: if local { "A" } else { "B" }.into(),
        },
        speaker: "speaker-1".into(),
        display: "Guide".into(),
    }
}
fn user(s: &str) -> Line<'_> {
    Line {
        role: Role::User,
        speaker: Some("participant"),
        name: "Me",
        text: s,
        stamp: 500,
    }
}
fn response(text: &str) -> h_call::chat::Response {
    Stream::complete(
        json!({"model":"actual","choices":[{"message":{"content":text},"finish_reason":"stop"}]})
            .to_string()
            .as_bytes(),
        |_, _| false,
    )
}
fn chunk(v: Value) -> String {
    format!("data: {v}\r\n\r\n")
}
fn start() -> String {
    chunk(
        json!({"model":"actual","choices":[{"delta":{"content":"Hé 🌊"}}],
        "usage":{"completion_tokens":10,"completion_tokens_details":{"reasoning_tokens":3}}}),
    )
}
fn stream(reason: &str) -> String {
    let a = json!({"choices":[{"delta":{"tool_calls":[
        {"index":1,"id":"second","function":{"name":"signal","arguments":"{\"base"}},
        {"index":0,"id":"first","function":{"name":"signal","arguments":"{\"baseFreq\":"}}]}}]});
    let b = json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"function":{"arguments":"130}"}},
        {"index":1,"function":{"arguments":"Freq\":140}"}}]},"finish_reason":reason}]});
    start() + &chunk(a) + &chunk(b) + "data: [DONE]\n\n"
}
fn valid(name: &str, args: &Value) -> bool {
    name == "signal" && args["baseFreq"].is_number() && args.as_object().unwrap().len() == 1
}
#[test]
fn fragmented_unicode_interleaved_calls_and_unsafe_terminals() {
    for (reason, expected) in [
        ("tool_calls", Terminal::Calls),
        ("length", Terminal::Length),
        ("stop", Terminal::Invalid),
        ("content_filter", Terminal::Refused),
        ("other", Terminal::Invalid),
    ] {
        let mut s = Stream::default();
        for b in stream(reason).bytes() {
            s.feed(&[b]);
        }
        let r = s.finish(valid);
        assert_eq!(r.text(), "Hé 🌊");
        assert_eq!(r.terminal(), expected);
        if expected == Terminal::Calls {
            assert_eq!(r.calls()[0].id, "first");
            assert_eq!(r.calls()[1].args["baseFreq"], 140);
        } else {
            assert!(r.calls().is_empty())
        }
    }
    let ok = stream("tool_calls");
    for data in [
        ok.replace("second", "first"),
        ok.replace("[DONE]", ""),
        ok.replace("140}", "140"),
        ok.replace("baseFreq", "unknown"),
    ] {
        let mut s = Stream::default();
        s.feed(data.as_bytes());
        assert!(s.finish(valid).calls().is_empty());
    }
    let call = json!({"id":"ok","function":{"name":"signal","arguments":"{\"baseFreq\":130}"}});
    for reason in ["length", "tool_calls"] {
        let value = json!({"choices":[{"message":{"content":"partial","tool_calls":[call]},"finish_reason":reason}]});
        let r = Stream::complete(value.to_string().as_bytes(), valid);
        assert_eq!(r.calls().len(), usize::from(reason == "tool_calls"));
    }
}

#[test]
fn switching_preserves_call_history_and_freezes_attempts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("profile.sqlite");
    let mut db = Store::create(&path)?;
    let call = db.new_call("main")?;
    let preset = db.new_preset("instructions")?;
    let a = plan(db.revise(preset, &doc("private", true))?, true);
    let b = plan(db.revise(preset, &doc("hosted", false))?, false);
    assert!(db.bind(call, &plan(a.revision, false)).is_err());
    db.bind(call, &a)?;
    db.append(call, user("one"))?;
    let live = Observations::default();
    let first = db.begin(call, Source::Selected, &live, 10)?;
    db.bind(call, &b)?;
    assert!(first.outbound(&b.route).is_err());
    assert_eq!(first.outbound(&a.route)?[0].text, "private");
    db.finish(&first, response("reply A"))?;
    let second_user = db.append(call, user("two"))?;
    let second = db.begin(call, Source::Selected, &live, 20)?;
    assert_eq!(
        second
            .outbound(&b.route)?
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>(),
        ["hosted", "one", "reply A", "two"]
    );
    db.finish(&second, response("reply B"))?;
    db.bind(call, &a)?;
    db.append(call, user("three"))?;
    let back = db.begin(call, Source::Selected, &live, 30)?;
    assert_eq!(back.outbound(&a.route)?[4].text, "reply B");
    db.finish(&back, response("next"))?;
    db.hide(second_user, true)?;
    let preview = db.preview(call, Source::Retry(first.reply), &live)?;
    let retry = db.begin(call, Source::Retry(first.reply), &live, 40)?;
    assert_eq!(preview, retry.outbound(&a.route)?);
    assert_eq!(preview.len(), 2);
    db.finish(&retry, response("new"))?;
    db.retire(preset)?;
    assert!(db.preview(call, Source::Selected, &live).is_err());
    drop(db);
    let db = Store::reopen(&path)?;
    for (reply, p) in [(first.reply, &a), (second.reply, &b), (back.reply, &a)] {
        let evidence = db.provenance(reply)?;
        assert_eq!(evidence[0].plan.revision, p.revision);
        assert_eq!(evidence[0].plan.speaker, "speaker-1");
        assert_eq!(evidence[0].plan.route, p.route);
        assert_eq!(evidence[0].model.as_deref(), Some("actual"));
    }
    assert_eq!(db.inspect(a.revision)?, doc("private", true));
    Ok(())
}

#[test]
fn groups_recursion_and_multilingual_completion() -> Result<()> {
    let text = "息 {{vid.status}}!";
    assert_eq!(
        complete(text, "息 {{vid".len(), "video.status").unwrap().0,
        "息 {{video.status}}!"
    );
    assert!(complete(text, 1, "video.status").is_none());
    let mut p = doc("{{video.status}} {{gone}}", false);
    let mut group = Block::new(3, "g", Kind::Group);
    group.enabled = false;
    p.blocks.push(group);
    p.move_block(1, Some(3), 2)?;
    let mut live = Observations::default();
    live.values.insert("video.status".into(), "paused".into());
    let h = [Part::plain(Role::User, "SeEd".into())];
    assert_eq!(p.assemble(&h, &live)?, h);
    p.move_block(1, None, 0)?;
    assert_eq!(p.assemble(&h, &live)?[0].text, "paused {{gone}}");
    for (id, keyword, content) in [(4, "other,seed", "alpha"), (5, "alpha", "beta")] {
        let mut b = block(id, content);
        b.condition = Some(Condition {
            keywords: keyword.into(),
            depth: 1,
            sticky: 2,
            cooldown: 1,
            prevent_recursion: false,
            exclude_recursion: false,
            recursion_depth: None,
        });
        p.blocks.push(b);
    }
    assert_eq!(p.assemble(&h, &live)?.last().unwrap().text, "beta");
    assert_eq!(p.assemble(&[], &live)?.len(), 1);
    Ok(())
}

#[test]
fn recover_in_a_new_process() -> Result<()> {
    const ENV: &str = "H_NEXT_SCRATCH_PARENT";
    if let Some(tmp) = std::env::var_os(ENV) {
        let mut db = Store::create(&std::path::PathBuf::from(tmp).join("created-only.sqlite"))?;
        let call = db.new_call("one")?;
        let preset = db.new_preset("setup")?;
        let p = plan(db.revise(preset, &doc("local", true))?, true);
        db.bind(call, &p)?;
        db.append(call, user("guide"))?;
        let first = db.begin_with_tools(
            call,
            Source::Selected,
            &Observations::default(),
            10,
            [("signal".into(), 7)].into(),
        )?;
        let mut s = Stream::default();
        s.feed(stream("tool_calls").as_bytes());
        let effects = db.finish(&first, s.finish(valid))?;
        let mut lane = Lane::new(1);
        lane.activate(7);
        lane.enqueue(first.turn as u64, 0, &effects, 100).unwrap();
        let a = lane.dispatch(0, |a| db.dispatch(a))?.unwrap();
        assert!(db.dispatch(a).is_err());
        db.settle(a, Outcome::Confirmed, Some("started"))?;
        assert!(lane.observe(a, true));
        lane.dispatch(10, |a| db.dispatch(a))?.unwrap();
        db.append(call, user("again"))?;
        let second = db.begin(call, Source::Selected, &Observations::default(), 20)?;
        let mut s = Stream::default();
        s.feed(start().as_bytes());
        db.checkpoint(&second, &s)?;
        std::process::exit(0);
    }
    let tmp = tempfile::tempdir()?;
    let status = Command::new(std::env::current_exe()?)
        .args(["--exact", "recover_in_a_new_process"])
        .env(ENV, tmp.path())
        .status()?;
    assert!(status.success());
    let path = tmp.path().join("created-only.sqlite");
    let db = Store::reopen(&path)?;
    assert!(Store::reopen(&path).is_err());
    let pairs = db.deck(1)?;
    let actions = db.effects(pairs[0].assistant)?;
    assert_eq!(actions[0].state, "confirmed");
    assert_eq!(actions[0].arguments["baseFreq"], 130);
    assert_eq!(actions[1].state, "unknown");
    let latest = pairs[1].assistant;
    let history = db.provenance(latest)?;
    assert_eq!(history[0].state, "interrupted");
    assert_eq!(history[0].usage.as_ref().unwrap()["completion_tokens"], 10);
    assert_eq!(db.message(latest)?.text, "Hé 🌊");
    assert!(db.effects(latest)?.is_empty());
    Ok(())
}

fn setup(db: &mut Store) -> Result<(Id, Attempt, Delivery)> {
    let call = db.new_call("guide")?;
    let preset = db.new_preset("setup")?;
    let p = plan(db.revise(preset, &doc("local", true))?, true);
    db.bind(call, &p)?;
    db.append(call, user("lights"))?;
    let a = db.begin_with_tools(
        call,
        Source::Selected,
        &Observations::default(),
        10,
        [("lights_off".into(), 7)].into(),
    )?;
    let mut d = Delivery::new(99);
    d.activate(7);
    Ok((call, a, d))
}
fn lights(content: &str, ordered: bool) -> h_call::chat::Response {
    let mut stream = Stream::default();
    for (index, name, args) in if ordered {
        vec![
            (2, "speak", json!({"text":"Better?"})),
            (0, "speak", json!({"text":"Let me turn off the lights."})),
            (1, "lights_off", json!({})),
        ]
    } else {
        vec![(0, "lights_off", json!({}))]
    } {
        let call = json!({"index":index,"id":format!("call-{index}"),"type":"function","function":{"name":name,"arguments":args.to_string()}});
        let data = chunk(json!({"choices":[{"delta":{"tool_calls":[call]}}]}));
        for piece in data.as_bytes().chunks(3) {
            stream.feed(piece);
        }
    }
    stream.feed(
        chunk(json!({"choices":[{"delta":{"content":content},"finish_reason":"tool_calls"}]}))
            .as_bytes(),
    );
    stream.feed(b"data: [DONE]\n\n");
    stream.finish(|name, args| match name {
        "speak" => args["text"].is_string(),
        "lights_off" => args == &json!({}),
        _ => false,
    })
}

#[test]
fn ordered_speech_waits_through_pause_then_requires_confirmation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("scratch.db");
    let mut db = Store::create(&path)?;
    let (_, a, mut d) = setup(&mut db)?;
    d.accept(&mut db, &a, lights("", true), Mode::Ordered, 100)?;
    assert_eq!(db.message(a.reply)?.text, "");
    let (first, line) = d.speech().unwrap();
    assert_eq!(line, "Let me turn off the lights.");
    assert!(d.submitted(&mut db, first, 10)?);
    d.pause(&mut db, true, 9)?;
    assert!(d.dispatch(&mut db, 20)?.is_none());
    assert!(db.follow_up(&a)?.is_none());
    d.pause(&mut db, false, 21)?;
    assert!(d.dispatch(&mut db, 21)?.is_none());
    let action = d.dispatch(&mut db, 22)?.unwrap();
    assert_eq!(db.message(a.reply)?.text, "Let me turn off the lights.");
    assert!(d.speech().is_none());
    assert!(d.observe(&mut db, 22, action, true, "off")?);
    assert!(!d.observe(&mut db, 23, action, false, "late")?);
    let (second, line) = d.speech().unwrap();
    assert_eq!(line, "Better?");
    assert!(!d.submitted(&mut db, first, 24)?);
    d.submitted(&mut db, second, 30)?;
    d.tick(&mut db, 30)?;
    assert!(d.speech().is_none() && db.follow_up(&a)?.is_none());
    drop(db);
    let db = Store::reopen(&path)?;
    assert_eq!(
        db.message(a.reply)?.text,
        "Let me turn off the lights.\n\nBetter?"
    );
    let records = db.effects(a.reply)?;
    assert_eq!(
        records.iter().map(|e| e.state.as_str()).collect::<Vec<_>>(),
        ["presented", "confirmed", "presented"]
    );
    Ok(())
}

#[test]
fn interruption_failure_deadline_and_reload_withhold_the_question() -> Result<()> {
    use h_call::lane::Failure;
    for case in ["skip", "stop", "failed", "lost", "late", "reload", "paused"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("scratch.db");
        let mut db = Store::create(&path)?;
        let (_, a, mut d) = setup(&mut db)?;
        d.accept(&mut db, &a, lights("", true), Mode::Ordered, 100)?;
        let (first, _) = d.speech().unwrap();
        d.submitted(&mut db, first, 10)?;
        let expected = match case {
            "skip" => {
                assert!(d.omit(&mut db, first, Failure::Omitted)?);
                "skipped"
            }
            "stop" => {
                d.stop(&mut db)?;
                "cancelled"
            }
            "paused" => {
                d.pause(&mut db, true, 5)?;
                d.pause(&mut db, false, 120)?;
                assert!(d.dispatch(&mut db, 124)?.is_none());
                let action = d.dispatch(&mut db, 125)?.unwrap();
                d.pause(&mut db, true, 126)?;
                d.tick(&mut db, 300)?;
                assert!(!d.observe(&mut db, 301, action, true, "late")?);
                "confirmed"
            }
            "reload" => {
                d.revoke(&mut db, 7)?;
                d.activate(8);
                d.tick(&mut db, 11)?;
                "skipped"
            }
            _ => {
                let action = d.dispatch(&mut db, 10)?.unwrap();
                if case == "failed" {
                    assert!(d.observe(&mut db, 12, action, false, "offline")?);
                    "failed"
                } else {
                    if case == "lost" {
                        d.stop(&mut db)?;
                    }
                    assert!(!d.observe(&mut db, 101, action, true, "late")?);
                    "confirmed"
                }
            }
        };
        assert!(!d.submitted(&mut db, first, 130)?);
        assert!(
            d.dispatch(&mut db, 150)?.is_none() && d.speech().is_none(),
            "{case}"
        );
        assert!(!db.message(a.reply)?.text.contains("Better?"));
        assert_eq!(db.follow_up(&a)?.is_some(), case == "failed", "{case}");
        let before = db.effects(a.reply)?;
        assert_eq!(before[1].state, expected, "{case}");
        assert!(matches!(before[2].state.as_str(), "skipped" | "cancelled"));
        drop(db);
        assert_eq!(Store::reopen(&path)?.effects(a.reply)?, before);
    }
    Ok(())
}

#[test]
fn recovery_uses_original_route_and_only_voices_the_new_round() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scratch.db"))?;
    let (call, a, mut d) = setup(&mut db)?;
    let preset = db.new_preset("other")?;
    let b = plan(db.revise(preset, &doc("remote", false))?, false);
    db.bind(call, &b)?;
    let other = db.new_call("different")?;
    let elsewhere = db.append(other, user("new chat"))?;
    let mode = Mode::Deferred { speech: true };
    d.accept(&mut db, &a, lights("I'll try.", false), mode, 300)?;
    let (first, text) = d.speech().unwrap();
    assert_eq!(text, "I'll try.");
    d.submitted(&mut db, first, 50)?;
    let action = d.dispatch(&mut db, 50)?.unwrap();
    assert!(db.follow_up(&a)?.is_none());
    d.observe(&mut db, 60, action, false, "offline")?;
    let next = db.follow_up(&a)?.unwrap();
    assert!(db.follow_up(&a)?.is_none());
    assert!(next.outbound(&b.route).is_err());
    let messages = next.chat_messages(a.route())?;
    assert_eq!(messages[2]["tool_calls"][0]["id"], "call-0");
    assert_eq!(messages[3]["tool_call_id"], "call-0");
    assert!(messages[3]["content"].as_str().unwrap().contains("offline"));
    let mut s = Stream::default();
    s.feed(chunk(json!({"choices":[{"delta":{"content":"It"}}]})).as_bytes());
    db.checkpoint(&next, &s)?;
    assert_eq!(db.message(a.reply)?.text, "I'll try.\n\nIt");
    d.accept(&mut db, &next, response("It's offline."), mode, 300)?;
    assert_eq!(d.speech().unwrap().1, "It's offline.");
    assert_eq!(db.message(a.reply)?.text, "I'll try.");
    d.submitted(&mut db, d.current().unwrap(), 70)?;
    d.tick(&mut db, 70)?;
    assert_eq!(db.message(a.reply)?.text, "I'll try.\n\nIt's offline.");
    assert_eq!(db.selected(other)?, Some(elsewhere));
    assert_eq!(db.provenance(a.reply)?.len(), 2);
    db.append(call, user("again"))?;
    let third = db.begin(call, Source::Selected, &Observations::default(), 60)?;
    let history = third.chat_messages(&b.route)?;
    assert_eq!(history[3]["role"], "tool");
    assert_eq!(history[4]["content"], "It's offline.");
    db.finish(&third, response("okay"))?;
    db.hide(a.reply, true)?;
    let fourth = db.begin(call, Source::Selected, &Observations::default(), 70)?;
    let body = json!(fourth.chat_messages(&b.route)?).to_string();
    assert!(!body.contains("offline") && !body.contains("lights_off"));
    Ok(())
}

#[test]
fn stop_before_dispatch_is_terminal_in_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scratch.db"))?;
    let (call, a, mut d) = setup(&mut db)?;
    d.accept(
        &mut db,
        &a,
        lights("first", false),
        Mode::Deferred { speech: true },
        100,
    )?;
    d.stop(&mut db)?;
    assert!(db.follow_up(&a)?.is_none());
    assert_eq!(db.effects(a.reply)?[0].state, "cancelled");
    let next = db.begin(call, Source::Selected, &Observations::default(), 40)?;
    let body = json!(next.chat_messages(a.route())?).to_string();
    assert!(body.contains("cancelled") && !body.contains("queued"));
    Ok(())
}

#[test]
fn truncated_arguments_never_widen_the_action() {
    for args in [
        None,
        Some(""),
        Some("{\"track\":"),
        Some("{\"track\":2,\"track\":3}"),
        Some("{\"x\":[{\"a\":1,\"a\":2}]}"),
        Some("{}"),
    ] {
        for reason in ["length", "tool_calls"] {
            let call = json!({"id":"cut","function":{"name":"stop_audio","arguments":args}});
            let row = json!({"choices":[{"message":{"tool_calls":[call]},"finish_reason":reason}]});
            let response = Stream::complete(row.to_string().as_bytes(), |_, _| true);
            assert_eq!(
                response.calls().len(),
                usize::from(args == Some("{}") && reason == "tool_calls"),
                "{args:?} {reason}"
            );
        }
    }
}

#[test]
fn triggers_follow_visible_branch_on_retry_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("branches.db");
    let mut db = Store::create(&path)?;
    let one = db.new_call("one")?;
    let two = db.new_call("two")?;
    let preset = db.new_preset("common")?;
    let mut p = doc("base", true);
    let mut rule = block(3, "conditional");
    rule.condition = Some(Condition {
        keywords: "signal".into(),
        depth: 5,
        sticky: 3,
        cooldown: 1,
        prevent_recursion: false,
        exclude_recursion: false,
        recursion_depth: None,
    });
    p.blocks.push(rule);
    let setup = plan(db.revise(preset, &p)?, true);
    let live = Observations::default();
    db.bind(one, &setup)?;
    db.bind(two, &setup)?;
    let active = |parts: &[Part]| parts.iter().any(|p| p.text == "conditional");
    let seed = db.append(one, user("signal"))?;
    let a = db.begin(one, Source::Selected, &live, 1)?;
    assert!(active(a.outbound(a.route())?));
    db.finish(&a, response("yes"))?;
    db.append(two, user("unrelated"))?;
    let b = db.begin_with_tools(
        two,
        Source::Selected,
        &live,
        2,
        [("lights_off".into(), 7)].into(),
    )?;
    assert!(!active(b.outbound(b.route())?));
    let mut d = Delivery::new(2);
    d.activate(7);
    d.accept(
        &mut db,
        &b,
        lights("test", false),
        Mode::Deferred { speech: false },
        100,
    )?;
    assert!(d.dispatch(&mut db, 0)?.is_none());
    d.submitted(&mut db, d.current().unwrap(), 0)?;
    let action = d.dispatch(&mut db, 0)?.unwrap();
    d.observe(&mut db, 1, action, true, "signal")?;
    db.append(two, user("again"))?;
    assert!(!active(&db.preview(two, Source::Selected, &live)?));
    assert!(active(&db.preview(one, Source::Retry(a.reply), &live)?));
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert!(active(&db.preview(one, Source::Retry(a.reply), &live)?));
    assert!(!active(&db.preview(two, Source::Retry(b.reply), &live)?));
    db.hide(seed, true)?;
    db.append(one, user("new"))?;
    assert!(!active(&db.preview(one, Source::Selected, &live)?));
    Ok(())
}

#[test]
fn ordered_mixed_content_invalid_speech_and_lost_owner_fail_as_a_unit() -> Result<()> {
    for args in [
        json!({"text":"  "}),
        json!({"text":"yes","other":true}),
        json!({}),
        json!({"text":5}),
        json!({"text":"valid"}),
    ] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("scratch.db"))?;
        let (_, a, mut d) = setup(&mut db)?;
        let data = json!({"choices":[{"message":{"tool_calls":[
            {"id":"a","function":{"name":"lights_off","arguments":"{}"}},
            {"id":"b","function":{"name":"speak","arguments":args.to_string()}}
        ]},"finish_reason":"tool_calls"}]});
        let mixed = args["text"] == "valid";
        let r = if mixed {
            lights("also text", true)
        } else {
            Stream::complete(data.to_string().as_bytes(), |_, _| true)
        };
        assert!(d.accept(&mut db, &a, r, Mode::Ordered, 100)?.is_none());
        assert!(db.effects(a.reply)?.is_empty());
        assert!(d.dispatch(&mut db, 1)?.is_none() && d.speech().is_none());
    }
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scratch.db"))?;
    let (_, a, mut d) = setup(&mut db)?;
    d.revoke(&mut db, 7)?;
    d.activate(8);
    assert!(
        d.accept(&mut db, &a, lights("", true), Mode::Ordered, 100)
            .is_err()
    );
    assert!(db.effects(a.reply)?.iter().all(|e| e.state == "skipped"));
    assert!(d.speech().is_none());
    Ok(())
}

#[test]
fn tool_only_follow_ups_are_bounded_and_cannot_be_reused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scratch.db"))?;
    let (_, mut a, mut d) = setup(&mut db)?;
    for i in 0..4 {
        d.accept(&mut db, &a, lights("", false), Mode::Ordered, 100)?;
        let action = d.dispatch(&mut db, i)?.unwrap();
        d.observe(&mut db, i, action, true, "off")?;
        let next = db.follow_up(&a)?;
        assert!(db.follow_up(&a)?.is_none());
        if i == 3 {
            assert!(next.is_none());
            break;
        }
        a = next.unwrap();
    }
    assert_eq!(db.provenance(a.reply)?.len(), 4);
    Ok(())
}

#[test]
fn stop_beats_a_late_terminal_and_a_pending_follow_up() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scratch.db"))?;
    let (call, a, mut d) = setup(&mut db)?;
    let mut partial = Stream::default();
    partial.feed(start().as_bytes());
    d.interrupt(&mut db, &a, &partial)?;
    assert!(
        d.accept(&mut db, &a, lights("", true), Mode::Ordered, 100)
            .is_err()
    );
    assert_eq!(db.message(a.reply)?.text, "Hé 🌊");
    assert_eq!(db.provenance(a.reply)?[0].state, "interrupted");
    assert!(db.effects(a.reply)?.is_empty());
    assert!(d.dispatch(&mut db, 1)?.is_none());
    db.append(call, user("again"))?;
    let b = db.begin_with_tools(
        call,
        Source::Selected,
        &Observations::default(),
        20,
        [("lights_off".into(), 7)].into(),
    )?;
    d.accept(&mut db, &b, lights("", false), Mode::Ordered, 100)?;
    let work = d.dispatch(&mut db, 2)?.unwrap();
    d.observe(&mut db, 3, work, true, "off")?;
    d.interrupt(&mut db, &b, &Stream::default())?;
    assert!(db.follow_up(&b)?.is_none());
    assert_eq!(db.effects(b.reply)?[0].state, "confirmed");
    Ok(())
}

#[test]
fn attachments_expire_by_visible_user_turns_and_are_frozen_on_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("attachments.db"))?;
    let call = db.new_call("main")?;
    let preset = db.new_preset("setup")?;
    let a = plan(db.revise(preset, &doc("local", true))?, true);
    let b = plan(db.revise(preset, &doc("remote", false))?, false);
    db.bind(call, &a)?;
    let first = db.append(call, user("take a look"))?;
    let image = db.attach(first, "image/png", b"abc")?;
    let live = Observations {
        attachment_expiry: 1,
        ..Default::default()
    };
    let original = db.begin(call, Source::Selected, &live, 1)?;
    db.finish(&original, response("okay"))?;
    let hidden = db.append(call, user("invisible"))?;
    db.attach(hidden, "image/jpeg", b"private")?;
    db.hide(hidden, true)?;
    db.append(call, user("still visible"))?;
    let second = db.begin(call, Source::Selected, &live, 2)?;
    let preview = db.preview(call, Source::Retry(second.reply), &live)?;
    assert_eq!(preview, second.outbound(&a.route)?);
    assert_eq!(preview[1].attachments, [image]);
    let video = db.attach(first, "video/mp4", b"def")?;
    db.bind(call, &b)?;
    assert!(second.chat_messages(&b.route).is_err());
    let messages = second.chat_messages(&a.route)?;
    assert_eq!(
        messages[1]["content"],
        json!([
        {"type":"image_url","image_url":{"url":"data:image/png;base64,YWJj"}},
        {"type":"text","text":"take a look"}])
    );
    assert_eq!(messages.len(), 4);
    db.finish(&second, response("yes"))?;
    db.append(call, user("expired"))?;
    let current = db.preview(call, Source::Selected, &live)?;
    assert!(current.iter().all(|p| p.attachments.is_empty()));
    let forever = db.preview(call, Source::Selected, &Observations::default())?;
    assert_eq!(forever[1].attachments, [image, video]);
    let retry = db.begin(call, Source::Retry(second.reply), &live, 3)?;
    assert_eq!(
        retry.chat_messages(&b.route)?[1]["content"][1]["video_url"]["url"],
        "data:video/mp4;base64,ZGVm"
    );
    Ok(())
}

/// Exercise the connection between generated tool order and a simulated
/// device clock. The SDK packet and final device block both end mid-buffer.
#[test]
fn aligned_speech_gates_a_durable_action_through_starvation_and_recovery() -> Result<()> {
    use h_call::{
        audio::{Mixer, Presentation, SECOND, Speech},
        speech::{Alignment, RATE, Stitch},
    };
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("clock.db");
    let mut db = Store::create(&path)?;
    let (_, a, mut d) = setup(&mut db)?;
    d.accept(&mut db, &a, lights("", true), Mode::Ordered, 5 * SECOND)?;
    let (clip, text) = d.speech().unwrap();
    let mut alignment = Alignment::default();
    let mut n = 0.;
    for c in text.chars() {
        alignment.characters.push(c.to_string());
        alignment.character_start_times_seconds.push(n);
        n += 0.01;
        alignment.character_end_times_seconds.push(n);
    }
    let mut track = Stitch::default();
    let frames = text.chars().count() * 320 + 53;
    let mut pcm = track.packet(&[1], None, Some(&alignment)).unwrap();
    pcm.extend(track.packet(&vec![0; frames * 2 - 1], None, None).unwrap());
    track.seal().unwrap();
    let mut history = Presentation::default();
    let mut mixer = Mixer::new(RATE);
    let mut speech = Speech::new(clip, RATE);
    let mut at = 0usize;
    let tick = SECOND / 100;
    let mut now = 0;
    let mut seen = vec![];
    let end = loop {
        assert!(d.dispatch(&mut db, now)?.is_none());
        let available = if (6 * tick..16 * tick).contains(&now) {
            &[][..]
        } else {
            &pcm[at..]
        };
        let span = mixer
            .render(
                &mut [[0.; 2]; 320],
                now + 2 * tick,
                Some((&mut speech, available, 1000)),
            )
            .unwrap();
        assert!(history.push(span, now));
        at += 320 - span.gap_frames as usize;
        if let Some((_, pos)) = history.at(now)
            && let Some(word) = track.cue(pos)
            && seen.last() != Some(&word)
        {
            seen.push(word);
        }
        if at == frames {
            assert_eq!(span.gap_frames, 267);
            assert_eq!(span.source[1], track.frames());
            break span.end_ns();
        }
        now += tick;
    };
    assert_eq!(seen, ["Let", "me", "turn", "off", "the", "lights."]);
    assert_eq!(end, h_call::audio::nanos(frames as u64, RATE) + 12 * tick);
    let uncertainty = 2_000_000;
    d.submitted(&mut db, clip, end + uncertainty)?;
    assert!(d.dispatch(&mut db, end + uncertainty - 1)?.is_none());
    let action = d.dispatch(&mut db, end + uncertainty)?.unwrap();
    assert!(d.speech().is_none());
    d.observe(&mut db, end + tick, action, false, "switch offline")?;
    assert!(d.speech().is_none());
    let follow = db.follow_up(&a)?.unwrap();
    let input = follow.chat_messages(a.route())?;
    assert_eq!(input[3]["tool_call_id"], "call-0");
    assert!(
        input[4]["content"]
            .as_str()
            .unwrap()
            .contains("switch offline")
    );
    assert!(input[5]["content"].as_str().unwrap().contains("skipped"));
    let fix = json!({"choices":[{"message":{"tool_calls":[{
        "id":"correction","function":{"name":"speak","arguments":json!({"text":"The switch is offline."}).to_string()}
    }]},"finish_reason":"tool_calls"}]});
    let r = Stream::complete(fix.to_string().as_bytes(), |name, args| {
        name == "speak" && args["text"].is_string()
    });
    d.accept(&mut db, &follow, r, Mode::Ordered, 4 * SECOND)?;
    let (next, line) = d.speech().unwrap();
    assert_eq!(line, "The switch is offline.");
    d.submitted(&mut db, next, SECOND)?;
    d.tick(&mut db, SECOND)?;
    drop(db);
    let db = Store::reopen(&path)?;
    assert_eq!(
        db.message(a.reply)?.text,
        "Let me turn off the lights.\n\nThe switch is offline."
    );
    assert!(db.search("Better", None)?.is_empty());
    Ok(())
}

#[test]
fn preview_preserves_consecutive_speakers_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("group.db");
    let mut db = Store::create(&path)?;
    let call = db.new_call("same model")?;
    let preset = db.new_preset("instructions")?;
    let plan = plan(db.revise(preset, &doc("guide", true))?, true);
    db.bind(call, &plan)?;
    let mut ids = vec![];
    for (i, speaker) in ["a", "b", "a", "c", "human", "c", "human", "guest"]
        .into_iter()
        .enumerate()
    {
        ids.push(db.append(
            call,
            Line {
                role: if speaker.len() == 1 {
                    Role::Assistant
                } else {
                    Role::User
                },
                speaker: Some(speaker),
                name: "Alex",
                text: &i.to_string(),
                stamp: 1,
            },
        )?);
    }
    drop(db);
    let mut db = Store::reopen(&path)?;
    let parts = db.preview(call, Source::Selected, &Observations::default())?;
    assert_eq!(parts.len(), 9);
    for (part, id) in parts[1..].iter().zip(ids) {
        let original = db.message(id)?;
        assert_eq!(part.original, Some(id));
        assert_eq!(part.speaker, original.speaker);
        assert_eq!(part.name, Some(original.name));
        assert_eq!(part.role, original.role);
    }
    let a = db.begin(call, Source::Selected, &Observations::default(), 2)?;
    assert_eq!(a.outbound(&plan.route)?, parts);
    Ok(())
}

#[test]
fn pins_updates_detach_and_route_variants_preserve_original_swipes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("versions");
    let mut db = Store::create(&path)?;
    let first = db.new_preset("A")?;
    let second = db.new_preset("B")?;
    let mut one = doc("default", false);
    let instruction = &mut one.blocks[0];
    instruction.options.variants.push(Variant {
        provider: "local".into(),
        model: "A".into(),
        text: "local-secret".into(),
        local_only: true,
    });
    instruction.options.character = true;
    let old = db.publish_prompt(&mut one, 1)?;
    let mut two = one.clone();
    two.move_block(1, None, 1)?;
    let first_pin = db.revise(second, &two)?;
    let call = db.new_call("switch")?;
    let mut route = plan(first_pin, true);
    db.bind(call, &route)?;
    db.append(call, user("hi"))?;
    let a = db.begin(call, Source::Selected, &Observations::default(), 1)?;
    assert_eq!(
        a.outbound(&route.route)?.last().unwrap().text,
        "local-secret"
    );
    db.finish(&a, response("original"))?;
    let mut detached = two.clone();
    detached.blocks[1].options.pin = None;
    one.blocks[0].kind = Kind::Instruction {
        role: Role::System,
        text: "new".into(),
    };
    assert!(db.revise(first, &one).is_err());
    let latest = db.publish_prompt(&mut one, 1)?;
    db.revise(first, &one)?;
    assert_eq!(db.available_updates(&two)?, [(1, latest)]);
    assert!(db.available_updates(&detached)?.is_empty());
    assert!(db.publish_prompt(&mut two, 1).is_err());
    let updated = db.adopt_updates(&two, Some(1))?;
    assert_eq!(updated, db.adopt_updates(&two, None)?);
    assert_eq!(updated.blocks[1].options.pin, Some(latest));
    assert!(updated.blocks[1].options.character);
    assert_eq!(two.blocks[1].options.pin, Some(old));
    let rev = db.revise(second, &updated)?;
    route = plan(rev, false);
    db.bind(call, &route)?;
    assert_eq!(updated.for_route(&route.route)?.1, [1]);
    let retry = db.begin(call, Source::Retry(a.reply), &Observations::default(), 2)?;
    let remote = retry.chat_messages(&route.route)?;
    assert_eq!(remote.last().unwrap()["content"], "new");
    assert!(!json!(remote).to_string().contains("local-secret"));
    db.finish(&retry, response("latest"))?;
    let mut mismatch = route.clone();
    mismatch.route.provider = "local".into();
    mismatch.route.model = "A".into();
    assert!(db.bind(call, &mismatch).is_err());
    assert!(retry.chat_messages(&mismatch.route).is_err());
    let duplicate = one.blocks[0].options.variants[0].clone();
    one.blocks[0].options.variants.push(duplicate);
    assert!(one.validate().is_err());
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert_eq!(
        db.selected_prompts(a.reply)?.unwrap(),
        [
            AppliedPrompt {
                block: 2,
                variant: None
            },
            AppliedPrompt {
                block: 1,
                variant: Some(0)
            }
        ]
    );
    assert_eq!(
        db.selected_prompts(retry.reply)?.unwrap(),
        [
            AppliedPrompt {
                block: 2,
                variant: None
            },
            AppliedPrompt {
                block: 1,
                variant: None
            }
        ]
    );
    assert_eq!(db.inspect(db.provenance(a.reply)?[0].plan.revision)?, two);
    assert_eq!(
        db.inspect(db.provenance(retry.reply)?[0].plan.revision)?,
        updated
    );
    assert_eq!(db.revisions(second)?, [first_pin, rev]);
    let restored = db.revise(second, &db.inspect(first_pin)?)?;
    assert_eq!(db.inspect(restored)?, two);
    Ok(())
}

#[test]
fn shared_updates_keep_the_donors_local_rule_on_defaults_and_variants() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("shared");
    let mut db = Store::create(&path)?;
    let mut donor = doc("public", false);
    donor.blocks[0].options.variants.push(Variant {
        provider: "hosted".into(),
        model: "B".into(),
        text: "public variant".into(),
        local_only: false,
    });
    let old = db.publish_prompt(&mut donor, 1)?;
    let recipient = donor.clone();
    let call = db.new_call("call")?;
    let preset = db.new_preset("recipient")?;
    let hosted = plan(db.revise(preset, &recipient)?, false);
    db.bind(call, &hosted)?;

    donor.local_only = true;
    donor.blocks[0].kind = block(1, "private").kind;
    donor.blocks[0].options.variants[0].text = "private variant".into();
    let latest = db.publish_prompt(&mut donor, 1)?;
    let source = db.new_preset("donor")?;
    db.revise(source, &donor)?;
    drop(db);

    let mut db = Store::reopen(&path)?;
    let shared = db.pinned(latest)?;
    assert!(shared.options.local_only);
    assert!(shared.options.variants[0].local_only);
    assert_eq!(shared.options.variants[0].text, "private variant");
    assert!(!db.pinned(old)?.options.variants[0].local_only);
    let mut adopted = db.adopt_updates(&recipient, None)?;
    assert_eq!(adopted, db.adopt_updates(&recipient, Some(1))?);
    assert!(!adopted.local_only);
    assert_eq!(adopted.blocks[0].options, shared.options);
    // The exact hosted target and a fallback must both be blocked. Failed
    // one-click adoption preserves the original revision and live binding.
    assert!(matches!(
        db.revise_and_bind(call, preset, &adopted, &hosted),
        Err(Error::Invalid(s)) if s.contains("local-only")
    ));
    let mut fallback = hosted.route.clone();
    fallback.model = "other".into();
    assert!(adopted.for_route(&fallback).is_err());
    assert_eq!(db.revisions(preset)?, [hosted.revision]);
    let bound = db.setup(call)?.unwrap().plan;
    assert_eq!(bound.revision, hosted.revision);
    assert_eq!(bound.route, hosted.route);
    let local = plan(hosted.revision, true);
    db.revise_and_bind(call, preset, &adopted, &local)?;
    adopted.blocks[0].name = "Republished".into();
    let next = db.publish_prompt(&mut adopted, 1)?;
    let mut linked = doc("", false);
    linked.blocks[0] = db.pinned(next)?;
    assert!(linked.for_route(&hosted.route).is_err());
    assert!(linked.for_route(&fallback).is_err());
    assert!(linked.for_route(&local.route).is_ok());
    Ok(())
}

#[test]
fn context_status_and_xml_are_resolved_without_mutating_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("prompt"))?;
    let main = db.new_call("call")?;
    let p = db.new_preset("setup")?;
    let mut doc = doc("{{user}} {{unknown}}", false);
    doc.blocks[0].options.xml = "who".into();
    doc.blocks[1].options.xml = "last-user".into();
    doc.variables.insert("user".into(), "preset".into());
    doc.blocks
        .insert(1, Block::new(3, "Incoming", Kind::CharacterMarker));
    let route = plan(db.revise(p, &doc)?, true);
    db.bind(main, &route)?;
    db.append(main, user("first"))?;
    let anchor = db.append(
        main,
        Line {
            role: Role::Assistant,
            name: "Guide",
            speaker: Some("a"),
            text: "launch",
            stamp: 1,
        },
    )?;
    let child = db.launch(anchor, "Quiet")?;
    db.transition(child, QuestState::Paused, None)?;
    let last = db.append(main, user("latest"))?;
    let mut live = Observations::default();
    live.values.insert("user".into(), "live".into());
    let preview = db.preview(main, Source::Selected, &live)?;
    assert_eq!(preview[0].text, "<who>\npreset {{unknown}}\n</who>");
    assert_eq!(preview[1].text, "first");
    assert_eq!(
        preview[3].text,
        "<sidequest-status>\n[Sidequest: Quiet InProgress]\n</sidequest-status>"
    );
    assert_eq!(preview[4].text, "<last-user>latest</last-user>");
    assert_eq!(db.message(last)?.text, "latest");
    db.transition(child, QuestState::Ended, Some("returned"))?;
    let a = db.begin(main, Source::Selected, &live, 3)?;
    let request = a.outbound(&route.route)?;
    assert_eq!(
        request[3].text,
        "<sidequest-status>\n[Sidequest: Quiet Ended]\nreturned\n</sidequest-status>"
    );
    assert_eq!(request.len(), 5);
    doc.blocks[0].options.xml = "invalid tag".into();
    assert!(db.revise(p, &doc).is_err());
    Ok(())
}

#[test]
fn a_full_history_window_still_requires_sidequest_entry_review() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("review"))?;
    let main = db.new_call("main")?;
    let mut prompts = doc("guide", true);
    prompts.blocks[1].options.limit = 1;
    let preset = db.new_preset("setup")?;
    let setup = plan(db.revise(preset, &prompts)?, true);
    db.bind(main, &setup)?;
    let anchor = db.append(
        main,
        Line {
            role: Role::Assistant,
            ..user("launch")
        },
    )?;
    let child = db.launch(anchor, "trip")?;
    let draft = DraftInput {
        text: "hello".into(),
        ..Default::default()
    };
    db.save_composer(child, &draft.text)?;
    let live = Observations::default();
    let preview = |db: &Store| {
        db.preview_including(
            child,
            None,
            &prompts,
            &live,
            Some((draft.text.clone(), 0, 1)),
        )
    };
    assert!(matches!(preview(&db), Err(Error::Invalid(s)) if s.contains("entry summary")));
    let result = db.accept_turn(
        child,
        AcceptedInput::Composer(&draft),
        &live,
        1,
        Offered::default(),
        |_| -> Result<()> { panic!("unreviewed entry reached provider encoding") },
    );
    assert!(matches!(result, Err(Error::Invalid(s)) if s.contains("entry summary")));
    assert_eq!(db.selected(child)?, None);
    assert_eq!(db.call_state(child)?.draft, draft.text);

    db.inherit(child, Inheritance::Full)?;
    let full = preview(&db)?;
    assert_eq!(full.len(), 2);
    assert_eq!(full[1].text, draft.text);
    db.inherit(child, Inheritance::Summary)?;
    db.save_entry(child, "reviewed")?;
    assert_eq!(preview(&db)?, full);
    let (attempt, ()) = db.accept_turn(
        child,
        AcceptedInput::Composer(&draft),
        &live,
        1,
        Offered::default(),
        |_| Ok(()),
    )?;
    let sent = attempt.outbound(&setup.route)?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].text, draft.text);
    Ok(())
}

#[test]
fn observed_time_and_sidequest_plan_are_branch_local_and_retry_stable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("scoped.db"))?;
    let main = db.new_call("main")?;
    let mut prompts = doc("idle={{idle}} / quest={{idle_sq}} / {{greeting}}", true);
    let mut child_prompt = block(3, "{{sq.name}} {{sq.phases}} {{sq.totalMsgs}} {{sq.phase}}");
    child_prompt.require.push("in-sidequest".into());
    prompts.blocks.push(child_prompt);
    let preset = db.new_preset("tests")?;
    let setup = plan(db.revise(preset, &prompts)?, true);
    db.bind(main, &setup)?;
    let live = Observations::default();
    db.append(main, user("hello"))?;
    let first = db.begin(main, Source::Selected, &live, 2000)?;
    db.finish(&first, response("Okay."))?;
    db.activity(first.request, 120_000)?;
    let plan = QuestPlan {
        phases: Some(3),
        total: Some(12),
    };
    let child = db.launch_planned(first.reply, "Morning", plan)?;
    assert_eq!(db.quest(child)?.unwrap().plan, plan);
    db.save_entry(child, "short")?;
    db.append(
        child,
        Line {
            stamp: 180_000,
            ..user("there")
        },
    )?;
    let parts = db.preview(child, Source::Selected, &live)?;
    assert_eq!(parts.last().unwrap().text, "Morning 3 12 {{sq.phase}}");
    db.transition(child, QuestState::Paused, None)?;
    let mut values = db.call_state(main)?;
    values.variables.insert("greeting".into(), "hi".into());
    db.save_call_state(main, &values)?;
    db.append(
        main,
        Line {
            stamp: 240_000,
            ..user("now")
        },
    )?;
    let a = db.begin(main, Source::Selected, &live, 240_001)?;
    db.finish(&a, response("done"))?;
    let assembled = a.outbound(&setup.route)?;
    assert_eq!(assembled[0].text, "idle=2 minutes / quest=a minute / hi");
    db.append(
        main,
        Line {
            stamp: 250_000,
            ..user("future")
        },
    )?;
    assert_eq!(db.preview(main, Source::Retry(a.reply), &live)?, assembled);
    db.hide(first.reply, true)?;
    let parts = db.preview(main, Source::Retry(a.reply), &live)?;
    assert_eq!(parts[0].text, "idle=3 minutes / quest= / hi");
    prompts.blocks[1].options.hidden_ranges = "0-0".into();
    let parts = db.draft_preview(main, db.selected(main)?, &prompts, &live)?;
    assert!(parts.iter().all(|p| p.text != "hello"));
    prompts.blocks[1].options.limit = 1;
    prompts.blocks[1].options.hidden_ranges.clear();
    let parts = db.draft_preview(main, db.selected(main)?, &prompts, &live)?;
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].text, "future");
    Ok(())
}

#[test]
fn continuation_items_are_scoped_to_one_live_turn_including_images() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("chain.db");
    let mut db = Store::create(&path)?;
    let call = db.new_call("main")?;
    let preset = db.new_preset("test")?;
    let mut current = plan(db.revise(preset, &doc("local", true))?, true);
    current.route.protocol = "responses".into();
    db.bind(call, &current)?;
    let id = db.append(call, user("look here"))?;
    db.attach(id, "image/png", b"abc")?;
    let mut a = db.begin_with_tools(
        call,
        Source::Selected,
        &Observations::default(),
        1,
        [("lights_off".into(), 7)].into(),
    )?;
    assert_eq!(
        a.responses_input(a.route())?[1]["content"],
        json!([
            {"type":"input_image","image_url":"data:image/png;base64,YWJj"},
            {"type":"input_text","text":"look here"}
        ])
    );
    let mut delivery = Delivery::new(123);
    delivery.activate(7);
    let raw = json!({"status":"completed","id":"ok","output":[
        {"type":"reasoning","id":"r1","encrypted_content":"private-data","summary":[]},
        {"type":"function_call","call_id":"c1","arguments":"{}","name":"lights_off"}
    ]});
    let mut r = Stream::responses_json(raw.to_string().as_bytes(), |_, _| true);
    assert_eq!(r.terminal(), Terminal::Calls);
    assert!(!format!("{r:?}").contains("private-data"));
    a.remember(&mut r);
    delivery.accept(&mut db, &a, r, Mode::Ordered, 100)?;
    let act = delivery.dispatch(&mut db, 2)?.unwrap();
    delivery.observe(&mut db, 3, act, true, "ok")?;
    let next = db.follow_up(&a)?.unwrap();
    let data = next.responses_input(next.route())?;
    assert_eq!(data[2], raw["output"][0]);
    assert_eq!(data[3]["call_id"], "c1");
    assert_eq!(data[4]["type"], "function_call_output");
    assert!(!format!("{next:?}").contains("private-data"));
    let mut other = current.route.clone();
    other.model = "elsewhere".into();
    assert!(next.responses_input(&other).is_err());
    db.finish(&next, response("done"))?;
    db.append(call, user("next"))?;
    let fresh = db.begin(call, Source::Selected, &Observations::default(), 4)?;
    assert!(
        !json!(fresh.responses_input(&current.route)?)
            .to_string()
            .contains("private-data")
    );
    db.finish(&fresh, response("next"))?;
    db.attach(id, "video/mp4", b"not-supported")?;
    let fresh = db.begin(call, Source::Selected, &Observations::default(), 5)?;
    assert!(fresh.responses_input(fresh.route()).is_err());
    drop(db);
    assert!(
        !std::fs::read(path)?
            .windows(b"private-data".len())
            .any(|b| b == b"private-data")
    );
    Ok(())
}

#[test]
fn continuation_samples_only_the_original_owners_and_never_rewrites_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("case.db"))?;
    let c = db.new_call("live")?;
    let p = db.new_preset("guide")?;
    let mut recipe = doc(
        "{{tts.effect}} {{plugin.status}} {{user}} {{mode}} {{fixed}} {{late}}",
        true,
    );
    recipe.blocks[0].options.xml = "scene".into();
    recipe.variables.insert("fixed".into(), "preset".into());
    recipe.blocks.push(block(3, "{{tts.effect}}"));
    let mut state = db.call_state(c)?;
    state.variables.insert("mode".into(), "call".into());
    db.save_call_state(c, &state)?;
    let frozen = plan(db.revise(p, &recipe)?, true);
    db.bind(c, &frozen)?;
    db.append(c, user("I still see {{tts.effect}}"))?;
    let live = |fx: &str, owner| {
        let mut l = Observations::default();
        for (k, v, id) in [
            ("tts.effect", fx, 0),
            ("plugin.status", fx, owner),
            ("mode", fx, 0),
            ("fixed", fx, 0),
        ] {
            l.values.insert(k.into(), v.into());
            l.sampled.insert(k.into(), id);
        }
        l.values.insert("user".into(), fx.into());
        l
    };
    let a = db.begin_with_tools(
        c,
        Source::Selected,
        &live("off", 7),
        10,
        [("lights_off".into(), 7)].into(),
    )?;
    let mut d = Delivery::new(99);
    d.activate(7);
    d.accept(&mut db, &a, lights("", false), Mode::Ordered, 100)?;
    let act = d.dispatch(&mut db, 1)?.unwrap();
    d.observe(&mut db, 2, act, true, "confirmed")?;
    let changed = plan(db.revise(p, &doc("switched", false))?, false);
    db.bind(c, &changed)?;
    state.variables.insert("mode".into(), "changed".into());
    db.save_call_state(c, &state)?;
    let mut b = db.follow_up(&a)?.unwrap();
    let mut more = live("dreamy", 7);
    more.sampled.insert("late".into(), 0);
    more.values.insert("late".into(), "not accepted".into());
    b.refresh_live(&more)?;
    let msg = b.chat_messages(&frozen.route)?;
    assert_eq!(
        msg[0]["content"],
        "<scene>\ndreamy dreamy off call preset {{late}}\n</scene>"
    );
    assert_eq!(msg[1]["content"], "I still see {{tts.effect}}");
    assert_eq!(msg[2]["content"], "dreamy");
    assert!(msg[4]["content"].as_str().unwrap().contains("confirmed"));
    b.refresh_live(&live("new", 8))?;
    assert_eq!(
        b.chat_messages(&frozen.route)?[0]["content"],
        "<scene>\nnew {{plugin.status}} off call preset {{late}}\n</scene>"
    );
    assert!(b.chat_messages(&changed.route).is_err());
    assert_eq!(a.chat_messages(&frozen.route)?[2]["content"], "off");
    Ok(())
}

#[test]
fn history_cannot_disappear_on_send_edit_preview_or_retry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("present"))?;
    let call = db.new_call("a")?;
    let p = db.new_preset("test")?;
    let base = doc("start", false);
    let plan = plan(db.revise(p, &base)?, false);
    db.bind(call, &plan)?;
    let live = Observations::default();
    for i in 0..6 {
        let mut draft = base.clone();
        match i {
            0 => {
                draft.blocks.pop();
            }
            1 => {
                let mut duplicate = base.blocks[1].clone();
                duplicate.id = 3;
                draft.blocks.push(duplicate);
            }
            2 => draft.blocks[1].enabled = false,
            3 => draft.blocks[1].exclude.push("on".into()),
            4 => draft.blocks[1].require.push("off".into()),
            _ => {
                draft.blocks.push(Block::new(3, "group", Kind::Group));
                draft.blocks[1].group = Some(3);
            }
        }
        assert!(db.revise(p, &draft).is_err());
        assert!(db.revise_and_bind(call, p, &draft, &plan).is_err());
        assert!(
            db.preview_including(call, None, &draft, &live, Some(("next".into(), 0, 1)))
                .is_err()
        );
    }
    assert_eq!(db.revisions(p)?, [plan.revision]);
    let old = db.append(call, user("first"))?;
    let reply = db.begin(call, Source::Selected, &live, 2)?;
    db.finish(&reply, response("heard"))?;
    let mut omit = base.clone();
    omit.blocks[1].options.limit = 1;
    omit.blocks[1].options.hidden_ranges = "0".into();
    let restricted = db.revise_and_bind(call, p, &omit, &plan)?;
    let current = db.selected(call)?;
    assert!(
        db.preview_including(call, current, &omit, &live, Some(("".into(), 1, 3)))
            .is_err()
    );
    assert!(db.preview(call, Source::Retry(reply.reply), &live).is_err());
    let request = DraftInput {
        text: String::new(),
        files: vec![("image/png".into(), vec![1, 2])],
    };
    for input in [
        AcceptedInput::New(&request),
        AcceptedInput::Edit(old, "changed"),
        AcceptedInput::Existing(Source::Retry(reply.reply)),
    ] {
        assert!(
            db.accept_turn(
                call,
                input,
                &live,
                3,
                Offered::default(),
                |_| -> Result<()> { panic!("missing input reached provider encoding") }
            )
            .is_err()
        );
        assert_eq!(db.selected(call)?, current);
    }
    omit.blocks[1].options.hidden_ranges.clear();
    db.revise_and_bind(call, p, &omit, &restricted)?;
    let a = db.begin(call, Source::Retry(reply.reply), &live, 4)?;
    assert_eq!(a.outbound(a.route())?.last().unwrap().original, Some(old));
    Ok(())
}

#[test]
fn interpolation_is_literal_linear_and_bounded_across_the_stack() -> Result<()> {
    let values = [("v".to_owned(), "{{other}}".to_owned())].into();
    let input = "{{missing }} {{outer {{v}} 🌊 {{ n\n end }} {{v}}{{v}} {{";
    assert_eq!(
        variable_names(input).collect::<Vec<_>>(),
        ["missing", "v", "v", "v"]
    );
    assert_eq!(
        interpolate(input, &values)?,
        "{{missing }} {{outer {{other}} 🌊 {{ n\n end }} {{other}}{{other}} {{"
    );
    assert_eq!(
        interpolate("{{{v}}} {{ \n v\n }}", &values)?,
        "{{{other}}} {{other}}"
    );
    let noisy = "{{".repeat(100_000) + "v}}";
    assert_eq!(variable_names(&noisy).count(), 1);
    assert!(interpolate(&noisy, &values)?.ends_with("{{other}}"));
    let mut live = Observations::default();
    live.values.insert("repeat".into(), "y".repeat(1024 * 1024));
    let mut p = doc(&"{{repeat}}".repeat(9), false);
    p.blocks.push(block(3, &"{{repeat}}".repeat(9)));
    assert!(p.assemble(&[], &live).is_err());
    Ok(())
}

#[test]
fn checkpoint_indexes_only_revealed_changes_and_keeps_usage() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("witness");
    let mut db = Store::create(&path)?;
    let call = db.new_call("one")?;
    let preset = db.new_preset("stack")?;
    let plan = plan(db.revise(preset, &doc("one", false))?, true);
    db.bind(call, &plan)?;
    db.append(call, user("Start"))?;
    let a = db.begin(call, Source::Selected, &Observations::default(), 2)?;
    let witness = rusqlite::Connection::open(&path)?;
    witness.execute_batch("CREATE TABLE sample(visible TEXT); CREATE TRIGGER record_visible AFTER UPDATE OF body ON message BEGIN INSERT INTO sample VALUES(NEW.body); END;")?;
    let mut stream = Stream::default();
    let delta = json!({"choices":[{"delta":{"content":"hello world hidden"}}]});
    stream.feed(chunk(delta).as_bytes());
    db.checkpoint_visible(&a, &stream, "hello")?;
    stream.feed(chunk(json!({"usage":{"total_tokens":22},"choices":[]})).as_bytes());
    db.checkpoint_visible(&a, &stream, "hello")?;
    db.checkpoint_visible(&a, &stream, "hello world")?;
    let saved = db.provenance(a.reply)?;
    assert_eq!(saved[0].generated, "hello world hidden");
    assert_eq!(saved[0].usage.as_ref().unwrap()["total_tokens"], 22);
    assert!(db.search("hidden", None)?.is_empty());
    let rows = || -> rusqlite::Result<Vec<String>> {
        witness
            .prepare("SELECT visible FROM sample ORDER BY rowid")?
            .query_map([], |r| r.get(0))?
            .collect()
    };
    assert_eq!(rows()?, ["hello", "hello world"]);
    db.finish(&a, stream.abort(false))?;
    assert_eq!(rows()?, ["hello", "hello world", "hello world hidden"]);
    assert_eq!(db.search("hidden", None)?.len(), 1);
    Ok(())
}

#[test]
fn openrouter_fixes_one_route_and_keeps_details_only_inside_the_tool_loop() -> Result<()> {
    use h_call::generation::{
        Settings,
        router::{ENDPOINT, Routing},
    };
    for streaming in [true, false] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("gateway.sqlite");
        let mut db = Store::create(&path)?;
        let call = db.new_call("guide")?;
        let preset = db.new_preset("guide")?;
        let mut p = plan(db.revise(preset, &doc("help", false))?, false);
        p.route.provider = "openrouter".into();
        p.route.protocol = "openrouter".into();
        p.route.model = "fixture/model".into();
        assert!(p.route.check(false).is_err());
        p.route.endpoint = ENDPOINT.parse().unwrap();
        assert!(p.route.check(true).is_err());
        db.bind(call, &p)?;
        let start = |db: &mut Store| {
            db.accept_turn(
                call,
                AcceptedInput::Existing(Source::Selected),
                &Observations::default(),
                1,
                Offered {
                    owners: [("lights_off".into(), 7)].into(),
                    generation: Settings {
                        router: Some(Routing {
                            providers: vec!["fixture/east".into()],
                            zdr: true,
                            capabilities: None,
                        }),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                |_| Ok(()),
            )
        };
        db.append(call, user("now"))?;
        let (mut a, _) = start(&mut db)?;
        let details = json!([
            {"type":"reasoning.text","text":"test-private","index":0,"signature":null},
            {"type":"reasoning.encrypted","data":"opaque-private","id":"1","index":1}
        ]);
        let calls =
            json!([{"index":0,"id":"c1","function":{"name":"lights_off","arguments":"{}"}}]);
        let usage = json!({"prompt_tokens":2,"completion_tokens":5,"cost":0.0015});
        let mut r = if streaming {
            let mut stream = Stream::openrouter();
            for row in [
                json!({"model":"fixture/model-v1","provider":"East","choices":[{"delta":{"reasoning_details":[details[0]]}}]}),
                json!({"choices":[{"delta":{"reasoning_details":[details[1]],"tool_calls":calls},"finish_reason":"tool_calls"}]}),
                json!({"choices":[],"usage":usage}),
            ] {
                stream.feed(format!("data: {row}\n\n").as_bytes());
            }
            stream.feed(b"data: [DONE]\n\n");
            stream.finish(|_, _| true)
        } else {
            let row = json!({"model":"fixture/model-v1","provider":"East","choices":[{"message":{"tool_calls":calls,"reasoning_details":details},"finish_reason":"tool_calls"}],"usage":usage});
            Stream::openrouter_json(row.to_string().as_bytes(), |_, _| true)
        };
        assert_eq!(r.terminal(), Terminal::Calls);
        assert!(!format!("{r:?}").contains("-private"));
        a.remember(&mut r);
        let mut lane = Delivery::new(55);
        lane.activate(7);
        lane.accept(&mut db, &a, r, Mode::Ordered, 77)?;
        let action = lane.dispatch(&mut db, 2)?.unwrap();
        lane.observe(&mut db, 3, action, true, "done")?;
        let next = db.follow_up(&a)?.unwrap();
        assert_eq!(next.generation(), a.generation());
        let wire = next.chat_messages(&p.route)?;
        assert_eq!(wire[2]["reasoning_details"], details);
        assert_eq!(wire[3]["tool_call_id"], "c1");
        let mut other = p.route.clone();
        other.model = "fixture/new".into();
        assert!(next.chat_messages(&other).is_err());
        db.finish(&next, response("done"))?;
        drop(db);
        let mut db = Store::reopen(&path)?;
        let history = db.provenance(a.reply)?;
        assert_eq!(history[0].provider.as_deref(), Some("East"));
        assert_eq!(history[0].model.as_deref(), Some("fixture/model-v1"));
        assert_eq!(history[0].usage.as_ref(), Some(&usage));
        assert_eq!(history[0].generation.as_ref(), Some(a.generation()));
        assert!(!format!("{history:?}").contains("-private"));
        db.append(call, user("again"))?;
        let (later, _) = start(&mut db)?;
        assert!(
            !json!(later.chat_messages(&p.route)?)
                .to_string()
                .contains("-private")
        );
        assert!(
            !std::fs::read(path)?
                .windows(8)
                .any(|bytes| bytes == b"-private")
        );
    }
    Ok(())
}

#[test]
fn summary_transmission_respects_source_limits_hidden_ranges_and_anchor_visibility() -> Result<()> {
    use SummarySource::*;
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("profile.sqlite"))?;
    let parent = db.new_call("Parent")?;
    let preset = db.new_preset("Guide")?;
    let mut p = doc("never in transcript", true);
    p.blocks[1].options.limit = 4;
    p.blocks[1].options.hidden_ranges = "1".into();
    let revision = db.revise(preset, &p)?;
    db.bind(parent, &plan(revision, true))?;
    db.append(parent, user("outside limit"))?;
    db.append(parent, user("visible"))?;
    let reply = |text| Line {
        role: Role::Assistant,
        ..user(text)
    };
    let earlier = db.append(parent, reply("hidden by range"))?;
    let old = db.launch(earlier, "old")?;
    db.transition(old, QuestState::Ended, Some("also hidden by range"))?;
    let hidden = db.append(parent, user("hidden explicitly"))?;
    db.hide(hidden, true)?;
    let anchor = db.append(parent, reply("launch"))?;
    let label = |items: Vec<ContextItem>| {
        items
            .into_iter()
            .map(|i| match i {
                ContextItem::Line(m) => m.text,
                ContextItem::Entry { summary, .. } | ContextItem::Checkpoint { summary, .. } => {
                    summary
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        label(db.summary_source(parent, Launch(anchor))?),
        ["visible", "launch"]
    );
    let child = db.launch(anchor, "now")?;
    assert!(db.summary_source(parent, Launch(anchor)).is_err());
    db.transition(child, QuestState::Paused, Some("own return"))?;
    db.append(parent, user("future"))?;
    assert_eq!(
        label(db.summary_source(child, Entry)?),
        ["visible", "launch"]
    );
    db.save_entry(child, "inherited")?;
    db.append(child, user("first"))?;
    db.append(child, reply("private"))?;
    db.append(child, user("third"))?;
    assert_eq!(label(db.summary_source(child, Return)?), ["first", "third"]);
    assert!(db.summary_source(parent, Return).is_err());
    assert!(db.summary_source(child, Launch(earlier)).is_err());
    db.retire(preset)?;
    assert!(db.summary_source(child, Entry).is_err());
    Ok(())
}

#[test]
fn reviewed_summary_costs_remain_separate_from_chat_and_recovery_never_restarts_one() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("profile.sqlite");
    let mut db = Store::create(&path)?;
    let parent = db.new_call("one")?;
    let preset = db.new_preset("Summary preset")?;
    let rev = db.revise(preset, &doc("local only", true))?;
    let plan = plan(rev, true);
    db.bind(parent, &plan)?;
    let anchor = db.append(
        parent,
        Line {
            role: Role::Assistant,
            ..user("here")
        },
    )?;
    let settings = h_call::generation::Settings {
        prices: Some(h_call::generation::Prices {
            input: 1.,
            output: 3.,
            cache_read: None,
            cache_write: None,
        }),
        ..Default::default()
    };
    let launch = SummarySource::Launch(anchor);
    let id = db.begin_summary(parent, launch, &plan, &settings, 50)?;
    let response = Stream::complete(
        json!({"model":"actual","usage":{"prompt_tokens":100,"completion_tokens":200},
          "choices":[{"message":{"content":"not yet reviewed"},"finish_reason":"stop"}]})
        .to_string()
        .as_bytes(),
        |_, _| false,
    );
    db.finish_summary(id, &response)?;
    assert!(db.finish_summary(id, &response).is_err());
    let interrupted = db.begin_summary(parent, launch, &plan, &settings, 100)?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    let receipts = db.summary_receipts(parent, None)?;
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].id, interrupted);
    assert_eq!(receipts[0].state, "interrupted");
    assert!(receipts[0].charge.is_none() && receipts[0].usage.is_none());
    assert_eq!(receipts[1].state, "complete");
    assert_eq!(receipts[1].model.as_deref(), Some("actual"));
    assert_eq!(receipts[1].route.model, "A");
    assert!(
        matches!(receipts[1].charge,Some(h_call::generation::Charge::CalculatedUsd{value,..}) if (value-0.0007).abs()<0.00000001)
    );
    assert_eq!(db.summary_receipts(parent, Some(interrupted))?.len(), 1);
    assert!(db.quest_at(anchor)?.is_none());
    assert_eq!(db.selected(parent)?, Some(anchor));
    assert!(db.provenance(anchor)?.is_empty());
    db.delete(anchor, false)?;
    assert!(
        db.summary_receipts(parent, None)?
            .iter()
            .all(|r| r.anchor.is_none())
    );
    Ok(())
}

#[test]
fn ollama_consolidation_is_only_a_wire_choice_for_the_accepted_turn() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("profile.sqlite"))?;
    let call = db.new_call("Local")?;
    let preset = db.new_preset("Character")?;
    let mut setup = doc("first", true);
    setup.blocks.push(block(9, "last"));
    let revision = db.revise(preset, &setup)?;
    let plan = plan(revision, true);
    db.bind(call, &plan)?;
    let input = DraftInput {
        text: "one".into(),
        ..Default::default()
    };
    let mut offer = Offered::default();
    offer.generation.single_system = true;
    let (a, ()) = db.accept_turn(
        call,
        AcceptedInput::New(&input),
        &Observations::default(),
        1,
        offer,
        |_| Ok(()),
    )?;
    let wire = a.chat_messages(a.route())?;
    assert_eq!(wire.len(), 2);
    assert_eq!(wire[0]["role"], "system");
    assert_eq!(wire[0]["content"], "first\n\nlast");
    assert_eq!(wire[1]["content"], "one");
    db.finish(&a, response("reply"))?;
    let (b, ()) = db.accept_turn(
        call,
        AcceptedInput::New(&input),
        &Observations::default(),
        2,
        Offered::default(),
        |_| Ok(()),
    )?;
    let wire = b.chat_messages(b.route())?;
    assert_eq!(wire.first().unwrap()["content"], "first");
    assert_eq!(wire.last().unwrap()["content"], "last");
    assert_eq!(db.inspect(revision)?, setup);
    assert!(
        db.provenance(a.reply)?[0]
            .generation
            .as_ref()
            .unwrap()
            .single_system
    );
    Ok(())
}

#[test]
fn text_only_uses_labels_for_history_draft_and_steer_then_images_return_on_switch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("labels.db");
    let mut db = Store::create(&path)?;
    let call = db.new_call("labels")?;
    let p = db.new_preset("test")?;
    let revision = db.revise(p, &doc("Look", false))?;
    let local = plan(revision, true);
    let hosted = plan(revision, false);
    let live = Observations::default();
    db.bind(call, &local)?;
    let first = db.append(call, user("See this?"))?;
    db.attach(first, "image/png", b"abc")?;
    let initial = db.begin(call, Source::Selected, &live, 1)?;
    db.finish(&initial, response("I see the image."))?;
    db.bind(call, &hosted)?;
    let options = Offered {
        generation: h_call::generation::Settings {
            text_only: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let file = DraftInput {
        text: String::new(),
        files: vec![("video/mp4".into(), b"def".to_vec())],
    };
    let (second, before) =
        db.accept_turn(call, AcceptedInput::New(&file), &live, 2, options, |a| {
            a.chat_messages(&hosted.route)
        })?;
    let before = json!(before).to_string();
    assert!(before.contains("[image attachment omitted]") && before.contains("See this?"));
    assert!(before.contains("[video attachment omitted]") && !before.contains("base64"));
    second.check_steer(&file, false)?;
    let mut player = h_call::playback::Playback::new(20, false);
    let steered = player
        .cut(&mut db, &second, &Stream::default(), "", Some(&file))?
        .unwrap();
    let wire = json!(steered.chat_messages(&hosted.route)?).to_string();
    assert!(!wire.contains("base64") && wire.matches("[video attachment omitted]").count() == 2);
    db.finish(&steered, response("OK"))?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    db.bind(call, &local)?;
    db.append(call, user("Back"))?;
    let next = db.begin(call, Source::Selected, &live, 3)?;
    let later = json!(next.chat_messages(&local.route)?).to_string();
    assert!(later.contains("image/png;base64,YWJj"));
    assert_eq!(later.matches("video/mp4;base64,ZGVm").count(), 2);
    assert!(!later.contains("attachment omitted"));
    assert!(
        db.provenance(second.reply)?[0]
            .generation
            .as_ref()
            .unwrap()
            .text_only
    );
    Ok(())
}

#[test]
fn full_inheritance_cannot_revive_expired_parent_media_or_import_the_draft() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("family.sqlite");
    let mut db = Store::create(&path)?;
    let parent = db.new_call("parent")?;
    let preset = db.new_preset("guide")?;
    let p = plan(db.revise(preset, &doc("session", true))?, true);
    db.bind(parent, &p)?;
    let mut state = CallState {
        draft: "private".into(),
        variables: [("name".into(), "never copied".into())].into(),
        tags: ["parent".into()].into(),
        expiry: 1,
    };
    db.save_call_state(parent, &state)?;
    let first = db.append(parent, user("old"))?;
    let old = db.attach(first, "image/png", b"secret")?;
    let later = db.append(parent, user("newer"))?;
    let newer = db.attach(later, "image/png", b"public")?;
    let anchor = db.append(
        parent,
        Line {
            role: Role::Assistant,
            ..user("begin")
        },
    )?;
    let initial = QuestPlan {
        phases: Some(2),
        total: Some(10),
    };
    assert!(
        db.commit_entry(
            EntryTarget::Launch {
                parent: 1234,
                anchor
            },
            "call",
            initial,
            None
        )
        .is_err()
    );
    assert_eq!(db.quest_at(anchor)?, None);
    let child = db.commit_entry(
        EntryTarget::Launch { parent, anchor },
        "Initial",
        initial,
        None,
    )?;
    assert_eq!(
        db.call_state(child)?,
        CallState {
            expiry: 1,
            ..Default::default()
        }
    );
    assert_eq!(db.setup(child)?.unwrap().plan.revision, p.revision);
    let first_child = db.append(child, user("local"))?;
    let own = db.attach(first_child, "image/png", b"mine")?;
    let files = |db: &Store| -> Result<Vec<Id>> {
        Ok(db
            .preview(child, Source::Selected, &Observations::default())?
            .into_iter()
            .flat_map(|p| p.attachments)
            .collect())
    };
    assert_eq!(files(&db)?, [newer, own]);
    // The child asks to keep attachments indefinitely. The parent still
    // limits its own sensitive files, including on the first existing child.
    db.save_call_state(child, &Default::default())?;
    assert_eq!(files(&db)?, [newer, own]);
    state.expiry = 0;
    db.save_call_state(parent, &state)?;
    assert_eq!(files(&db)?, [old, newer, own]);
    state.expiry = 1;
    db.save_call_state(parent, &state)?;
    db.append(child, user("two"))?;
    db.append(child, user("three"))?;
    assert_eq!(files(&db)?, [own]);
    let target = EntryTarget::Child(child);
    db.commit_entry(target, "Updated", QuestPlan::default(), Some("summary"))?;
    state.expiry = 0;
    db.save_call_state(parent, &state)?;
    assert_eq!(files(&db)?, [own]);
    state.expiry = 1;
    db.save_call_state(parent, &state)?;
    let witness = rusqlite::Connection::open(&path)?;
    witness.execute_batch("CREATE TRIGGER fail_final BEFORE UPDATE OF full_history ON sidequest BEGIN SELECT RAISE(ABORT, 'write interrupted'); END;")?;
    assert!(db.commit_entry(target, "Partial", initial, None).is_err());
    assert_eq!(db.quest(child)?.unwrap().name, "Updated");
    assert_eq!(db.quest(child)?.unwrap().plan, QuestPlan::default());
    witness.execute_batch("DROP TRIGGER fail_final")?;
    db.commit_entry(target, "Full", initial, None)?;
    drop(witness);
    drop(db);
    let db = Store::reopen(&path)?;
    assert_eq!(db.entry(child)?.summary.as_deref(), Some("summary"));
    assert_eq!(db.entry(child)?.mode, Inheritance::Full);
    assert_eq!(files(&db)?, [own]);
    Ok(())
}

#[test]
fn send_and_edit_measure_idle_at_the_pending_input_on_the_actual_branch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("user-input"))?;
    let call = db.new_call("test")?;
    let p = db.new_preset("one")?;
    let config = doc("waited {{idle}}", false);
    let original = plan(db.revise(p, &config)?, false);
    db.bind(call, &original)?;
    let live = Observations::default();
    let draft = DraftInput {
        text: "idle={{idle}}".into(),
        ..Default::default()
    };
    let parent = db.append(call, user("first"))?;
    let first = 500 + 60_000;
    assert_eq!(
        db.resolve_user_text(call, Some(parent), &config, &draft.text, &live, first)?,
        "idle=a minute"
    );
    let (attempt, _) = db.accept_turn(
        call,
        AcceptedInput::Composer(&draft),
        &live,
        first,
        Offered::default(),
        |_| Ok(()),
    )?;
    let user_id = db.message(attempt.reply)?.parent.unwrap();
    assert_eq!(db.message(user_id)?.text, "idle=a minute");
    assert_eq!(
        attempt.outbound(&original.route)?[0].text,
        "waited a minute"
    );
    db.append(
        call,
        Line {
            stamp: first + 30_000,
            ..user("more recent")
        },
    )?;
    let (edit, _) = db.accept_turn(
        call,
        AcceptedInput::Edit(user_id, &draft.text),
        &live,
        first + 60_000,
        Offered::default(),
        |_| Ok(()),
    )?;
    let edited = db.message(db.message(edit.reply)?.parent.unwrap())?;
    assert_eq!(edited.parent, Some(parent));
    assert_eq!(edited.text, "idle=2 minutes");
    assert_eq!(edit.outbound(&original.route)?[0].text, "waited 2 minutes");
    assert_eq!(db.message(user_id)?.text, "idle=a minute");
    Ok(())
}

#[test]
fn steering_plain_speech_preserves_signed_order_but_never_sends_the_unseen_suffix() -> Result<()> {
    for protocol in ["anthropic", "gemini"] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::create(&dir.path().join("steer.sqlite"))?;
        let call = db.new_call("fixture")?;
        let key = db.new_preset("test")?;
        let mut binding = plan(db.revise(key, &doc("you", false))?, false);
        binding.route.protocol = protocol.into();
        db.bind(call, &binding)?;
        db.append(call, user("start"))?;
        let mut a = db.begin_with_tools(
            call,
            Source::Selected,
            &Observations::default(),
            1,
            [("start".into(), 7)].into(),
        )?;
        let mut delivery = Delivery::new(11);
        delivery.activate(7);
        let mut response = match protocol {
            "anthropic" => Stream::anthropic_json(json!({
                "type":"message", "id":"m", "role":"assistant", "stop_reason":"tool_use",
                "content":[
                    {"type":"thinking","thinking":"test thought","signature":"fixture-signature"},
                    {"type":"text","text":"One "},
                    {"type":"text","text":"🌒. Hidden suffix."},
                    {"type":"tool_use","name":"start","input":{},"id":"a"},
                    {"type":"text","text":"Another hidden line."}
                ]
            }).to_string().as_bytes(), |name,_|name=="start"),
            _ => Stream::gemini_json(json!({"candidates":[{"index":0,"finishReason":"STOP",
                "content":{"role":"model","parts":[
                    {"thought":true,"text":"test thought"},
                    {"text":"One "},
                    {"text":"🌒. Hidden suffix."},
                    {"functionCall":{"name":"start","args":{}}, "thoughtSignature":"fixture-signature"},
                    {"text":"Another hidden line.", "thoughtSignature":"last-signature"}
                ]}}]}).to_string().as_bytes(), |name,_|name=="start"),
        };
        assert_eq!(response.terminal(), Terminal::Calls);
        a.remember(&mut response);
        delivery.accept(&mut db, &a, response, Mode::Deferred { speech: true }, 1000)?;
        delivery.tick(&mut db, 1)?;
        let b = delivery
            .cut(
                &mut db,
                &a,
                &Stream::default(),
                delivery.current(),
                Progress {
                    displayed: "One 🌒.".into(),
                    ..Default::default()
                },
                Some(&DraftInput {
                    text: "hold on".into(),
                    files: vec![],
                }),
            )?
            .unwrap();
        let wire = match protocol {
            "anthropic" => b.anthropic_input(b.route())?,
            _ => b.gemini_input(b.route())?,
        }
        .to_string();
        for keep in [
            "One ",
            "🌒.",
            "cancelled",
            "hold on",
            "fixture-signature",
            "test thought",
        ] {
            assert!(wire.contains(keep), "{protocol} missing {keep}");
        }
        assert!(!wire.contains("Hidden") && !wire.contains("hidden"));
        if protocol == "gemini" {
            assert!(wire.contains("last-signature"));
        }
        assert_eq!(db.message(a.reply)?.text, "One 🌒.");
        assert_eq!(db.effects(a.reply)?[0].state, "cancelled");
    }
    Ok(())
}
