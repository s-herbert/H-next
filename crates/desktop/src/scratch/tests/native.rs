//! Use loopback HTTP and memory-only profiles to check the actual transport,
//! chosen headers, continuations, ordered actions and response ledger.
use super::*;
use connections::{Control::*, Field::*};
use h_call::generation::ChatProfile;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
};

fn read(listener: &TcpListener, path: &str, method: &str) -> (TcpStream, Value) {
    read_version(listener, path, method, "2026-10-21")
}
fn read_version(
    listener: &TcpListener,
    path: &str,
    method: &str,
    expected: &str,
) -> (TcpStream, Value) {
    listener.set_nonblocking(true).unwrap();
    let end = Instant::now() + Duration::from_secs(6);
    let (mut c, _) = loop {
        match listener.accept() {
            Ok(v) => break v,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => panic!("Expected test request {path}: {e}"),
        }
    };
    c.set_nonblocking(false).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut reader = BufReader::new(&mut c);
    let mut lines = reader.by_ref().lines();
    let mut len = None;
    let mut auth = 0;
    let mut version = None;
    assert!(
        lines
            .next()
            .unwrap()
            .unwrap()
            .starts_with(&format!("POST {path} "))
    );
    for line in lines {
        let line = line.unwrap().to_lowercase();
        if line.is_empty() {
            break;
        }
        let (k, v) = line.split_once(": ").unwrap();
        match k {
            "content-length" => len = Some(v.parse::<usize>().unwrap()),
            "x-goog-api-key" | "x-api-key" | "authorization" => {
                auth += 1;
                assert_eq!(method, k);
                assert_eq!(
                    v,
                    if k == "authorization" {
                        "bearer fixture-secret"
                    } else {
                        "fixture-secret"
                    }
                );
            }
            "anthropic-version" => version = Some(v.to_owned()),
            _ => (),
        }
    }
    assert_eq!(auth, 1);
    if method == "x-api-key" {
        assert_eq!(version.as_deref(), Some(expected))
    }
    let mut bytes = vec![0; len.unwrap()];
    reader.read_exact(&mut bytes).unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!body.to_string().contains("fixture-secret"));
    (c, body)
}
fn respond(mut c: TcpStream, mime: &str, content: String) {
    write!(c,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",content.len()).unwrap()
}
fn start(backend: &'static str, url: String) -> Result<Scratch> {
    with_chat(backend, url, ChatProfile::Standard)
}
fn with_chat(backend: &'static str, url: String, profile: ChatProfile) -> Result<Scratch> {
    let mut app = Scratch::new()?;
    for change in [
        Set(Provider, "local-api".into()),
        Protocol(backend),
        Set(
            Presence,
            if backend == "gemini" {
                "-0.1".into()
            } else {
                String::new()
            },
        ),
        Set(
            Frequency,
            if backend == "gemini" {
                "1.8".into()
            } else {
                String::new()
            },
        ),
        Profile(profile),
        TextOnly(profile == ChatProfile::DeepSeek),
        Thinking(profile.thinking_control().then_some(true)),
        SingleSystem(true),
        PromptCache(true),
        Set(Destination, url),
        Set(Model, "fixture".into()),
        Set(Tokens, "512".into()),
        Set(InputRate, "2".into()),
        Set(OutputRate, "4".into()),
        Key(sound::Field(crate::secrets::Secret::new(
            "fixture-secret".into(),
        ))),
        Save,
        Apply(0),
    ] {
        app.connection(change)?
    }
    app.handle(Input::Edit(iced_widget::text_editor::Action::SelectAll))?;
    app.handle(Input::Edit(iced_widget::text_editor::Action::Edit(
        iced_widget::text_editor::Edit::Paste(
            if backend == "anthropic" {
                format!("Effect {{{{tts.effect}}}} {}", "long ".repeat(1700))
            } else {
                "Effect {{tts.effect}}".to_owned()
            }
            .into(),
        ),
    )))?;
    app.handle(Input::Prompt(prompts::Control::Allow(
        "core/voice_fx".into(),
        true,
    )))?;
    app.handle(Input::Save)?;
    app.active.files.push(("image/png".into(), vec![0, 1, 2]));
    app.handle(Input::Compose("Ready".into()))?;
    app.handle(Input::Send)?;
    // Change providers from the UI immediately. Both requests must go to
    // the original adapter, even after the first tool takes effect.
    app.handle(Input::Script(true))?;
    drain(&mut app);
    Ok(app)
}
fn check(mut app: Scratch, protocol: &str) -> Result<()> {
    let id = app.active.deck[0].assistant;
    assert_eq!(
        app.active.card.answer, "Ready now.",
        "{}",
        app.active.status
    );
    let records = app.db.run(move |h| h.db.provenance(id))?;
    assert_eq!(records.len(), 2);
    assert!(
        records
            .iter()
            .all(|r| r.plan.route.protocol == protocol && r.charge.is_some() && r.state == "calls")
    );
    assert!(!format!("{records:?}").contains("secret-opaque"));
    let effects = app.db.run(move |h| h.db.effects(id))?;
    assert_eq!(effects[0].state, "confirmed");
    assert_eq!(effects.last().unwrap().state, "presented");
    assert_eq!(app.active.plan.route.provider, "script");
    let call = app.active.call;
    let other = app.db.run(move |h| {
        let attempt =
            h.db.begin(call, Source::Selected, &Default::default(), 23)?;
        let wire = attempt.chat_messages(attempt.route())?;
        h.db.finish(&attempt, h_call::chat::Stream::default().abort(true))?;
        Ok(wire)
    })?;
    let raw = Value::Array(other).to_string();
    assert!(raw.contains("voice_fx") && raw.contains("speak"));
    assert!(!raw.contains("secret-opaque"));
    app.handle(Input::Stop)?;
    Ok(())
}

#[test]
fn messages_http_preserves_signed_blocks_and_refreshes_the_effect() -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/v1/messages", listener.local_addr()?);
    let worker = std::thread::spawn(move || {
        let (c, b) = read(&listener, "/v1/messages", "x-api-key");
        assert!(
            b["system"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("Effect off ")
        );
        assert_eq!(
            b["messages"][0]["content"][1]["cache_control"]["type"],
            "ephemeral"
        );
        assert!(
            b["messages"][0]["content"][0]
                .get("cache_control")
                .is_none()
        );
        assert_eq!(b["messages"][0]["content"][0]["source"]["data"], "AAEC");
        assert_eq!(b["tool_choice"]["type"], "any");
        assert!(b["tools"][0]["input_schema"].is_object());
        assert_eq!(b["max_tokens"], 512);
        let events = [
            json!({"type":"message_start","message":{"type":"message","role":"assistant","id":"m","model":"returned","usage":{"input_tokens":40},"content":[]}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"fixture"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"secret-opaque"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","name":"voice_fx","id":"fx1","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"preset\":\"ethereal\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":13}}),
            json!({"type":"message_stop"}),
        ];
        respond(
            c,
            "text/event-stream",
            events.iter().map(|e| format!("data: {e}\n\n")).collect(),
        );
        let (c, second) = read(&listener, "/v1/messages", "x-api-key");
        assert!(
            second["system"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("Effect ethereal ")
        );
        assert_eq!(second.to_string().matches("cache_control").count(), 2);
        assert_eq!(
            second["messages"][2]["content"][0]["cache_control"]["type"],
            "ephemeral"
        );
        let sequence = &second["messages"];
        assert_eq!(sequence[1]["content"][0]["signature"], "secret-opaque");
        assert_eq!(sequence[1]["content"][1]["input"]["preset"], "ethereal");
        assert_eq!(sequence[2]["content"][0]["tool_use_id"], "fx1");
        assert_eq!(sequence[2]["content"][0]["is_error"], false);
        respond(c,"application/json",json!({"type":"message","role":"assistant","content":[{"type":"tool_use","name":"speak","id":"s2","input":{"text":"Ready now."}}],"usage":{"input_tokens":70,"output_tokens":20},"stop_reason":"tool_use"}).to_string());
    });
    let app = start("anthropic", url)?;
    worker.join().unwrap();
    check(app, "anthropic")
}

#[test]
fn generate_content_echoes_only_the_original_parts_and_excludes_implicit_ids() -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let path = "/v1beta/models/fixture:streamGenerateContent";
    let url = format!("http://{}{path}", listener.local_addr()?);
    let worker = std::thread::spawn(move || {
        let path = format!("{path}?alt=sse");
        let (c, b) = read(&listener, &path, "x-goog-api-key");
        assert_eq!(b["systemInstruction"]["parts"][0]["text"], "Effect off");
        assert!(b.get("stream").is_none() && b.get("safetySettings").is_none());
        assert_eq!(b["contents"][0]["parts"][0]["inlineData"]["data"], "AAEC");
        assert_eq!(b["toolConfig"]["functionCallingConfig"]["mode"], "ANY");
        assert!(b["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"].is_object());
        assert_eq!(b["generationConfig"]["maxOutputTokens"], 512);
        assert_eq!(b["generationConfig"]["presencePenalty"], -0.1);
        assert_eq!(b["generationConfig"]["frequencyPenalty"], 1.8);
        assert!(b.get("presence_penalty").is_none());
        let reply = json!({"responseId":"r","modelVersion":"returned","usageMetadata":{"promptTokenCount":40,"thoughtsTokenCount":30,"candidatesTokenCount":13},"candidates":[{"finishReason":"STOP","content":{"role":"model","parts":[
            {"thought":true,"text":"fixture"},
            {"functionCall":{"name":"voice_fx","args":{"preset":"ethereal"}},"thoughtSignature":"secret-opaque"},
            {"functionCall":{"name":"voice_fx","id":"last","args":{"preset":"dreamy_stereo_echoes"}}}
        ]}}]});
        respond(c, "text/event-stream", format!("data: {reply}\n\n"));
        let (c, b) = read(&listener, &path, "x-goog-api-key");
        assert_eq!(
            b["systemInstruction"]["parts"][0]["text"],
            "Effect dreamy_stereo_echoes"
        );
        let sequence = &b["contents"];
        assert_eq!(sequence[1]["parts"][1]["thoughtSignature"], "secret-opaque");
        assert_eq!(
            sequence[1]["parts"][1]["functionCall"]["args"]["preset"],
            "ethereal"
        );
        assert!(sequence[1]["parts"][1]["functionCall"].get("id").is_none());
        assert_eq!(
            sequence[2]["parts"][0]["functionResponse"]["name"],
            "voice_fx"
        );
        assert!(
            sequence[2]["parts"][0]["functionResponse"]
                .get("id")
                .is_none()
        );
        assert_eq!(sequence[2]["parts"][1]["functionResponse"]["id"], "last");
        assert_eq!(
            sequence[2]["parts"][1]["functionResponse"]["response"]["status"],
            "confirmed"
        );
        assert!(!b.to_string().contains("_local"));
        let reply = json!({"modelVersion":"returned","usageMetadata":{"promptTokenCount":40,"candidatesTokenCount":20},"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"speak","args":{"text":"Ready now."}}}]},"finishReason":"STOP"}]});
        respond(c, "application/json", reply.to_string());
    });
    let app = start("gemini", url)?;
    worker.join().unwrap();
    check(app, "gemini")
}

#[test]
fn chat_compatibility_applies_to_the_whole_tool_loop_and_only_that_loop() -> Result<()> {
    for profile in [
        ChatProfile::Glm,
        ChatProfile::KimiPositional,
        ChatProfile::DeepSeek,
        ChatProfile::Automatic,
    ] {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}/chat", listener.local_addr()?);
        let worker = std::thread::spawn(move || {
            for i in 0..2 {
                let (c, b) = read(&listener, "/chat", "authorization");
                if profile != ChatProfile::Automatic {
                    assert_eq!(b["tool_choice"], "auto");
                } else {
                    assert!(b.get("tool_choice").is_none());
                }
                if profile == ChatProfile::Glm {
                    assert_eq!(b["tool_stream"], true);
                } else {
                    assert!(b.get("tool_stream").is_none());
                }
                if profile.thinking_control() {
                    assert_eq!(b["thinking"]["type"], "enabled");
                } else {
                    assert!(b.get("thinking").is_none());
                }
                if profile == ChatProfile::DeepSeek {
                    assert!(b.to_string().contains("[image attachment omitted]"));
                    assert!(!b.to_string().contains("data:image"));
                } else {
                    assert!(b.to_string().contains("data:image/png;base64,AAEC"));
                }
                let m = b["messages"].as_array().unwrap();
                assert_eq!(m.iter().filter(|p| p["role"] == "system").count(), 1);
                let top = m[0]["content"].as_str().unwrap();
                assert!(top.contains("Effect ") && top.contains("All dialogue goes in speak"));
                let (name, args) = if i == 0 {
                    assert!(!b.to_string().contains("secret-opaque"));
                    ("voice_fx", r#"{"preset":"ethereal"}"#)
                } else {
                    let id = if profile == ChatProfile::KimiPositional {
                        "voice_fx:0"
                    } else {
                        "original"
                    };
                    let a = &m[m.len() - 2];
                    assert_eq!(a["reasoning_content"], "secret-opaque");
                    assert_eq!(a["tool_calls"][0]["id"], id);
                    assert_eq!(m.last().unwrap()["tool_call_id"], id);
                    assert!(
                        m.last().unwrap()["content"]
                            .as_str()
                            .unwrap()
                            .contains("confirmed")
                    );
                    ("speak", r#"{"text":"Ready now."}"#)
                };
                let frame = json!({"model":"fixture","choices":[{"delta":{"tool_calls":[{"index":0,"id":"original","type":"function",
                    "function":{"name":name,"arguments":args}}],"reasoning_content":"secret-opaque"},"finish_reason":"tool_calls"}],
                    "usage":{"prompt_tokens":12,"completion_tokens":7}});
                respond(
                    c,
                    "text/event-stream",
                    format!("data: {frame}\n\ndata: [DONE]\n\n"),
                );
            }
        });
        let mut app = with_chat("chat", url, profile)?;
        worker.join().unwrap();
        let id = app.active.deck[0].assistant;
        assert!(
            app.db
                .run(move |h| h.db.effects(id))?
                .iter()
                .all(|x| x.external_id == "original")
        );
        assert!(
            app.db.run(move |h| h.db.provenance(id))?.iter().all(|r| r
                .generation
                .as_ref()
                .unwrap()
                .chat
                == profile)
        );
        app.connection(Edit(0))?;
        check(app, "chat")?;
    }
    Ok(())
}

#[test]
fn compatible_messages_models_keep_manual_thinking_and_sampling_separate() -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/v1/messages", listener.local_addr()?);
    let worker = std::thread::spawn(move || {
        for round in 0..2 {
            let (c, b) = read_version(&listener, "/v1/messages", "x-api-key", "2023-06-01");
            assert!(b.get("output_config").is_none());
            assert!(b.get("presence_penalty").is_none());
            if round == 0 {
                assert_eq!(
                    b["thinking"],
                    json!({"type":"enabled","budget_tokens":1024})
                );
                assert!(b.get("tool_choice").is_none() && b.get("top_k").is_none());
                assert!(b["system"].to_string().contains("ordered tool calls"));
            } else {
                assert_eq!(b["top_k"], 42);
                assert!(b.get("thinking").is_none());
                assert_eq!(b["tool_choice"]["type"], "any");
            }
            let reply = json!({"id":format!("m{round}"),"role":"assistant","type":"message","model":"fixture","stop_reason":"tool_use","usage":{"input_tokens":40,"output_tokens":13},"content":[{"type":"tool_use","id":"speech","name":"speak","input":{"text":"Okay"}}]});
            respond(c, "application/json", reply.to_string());
        }
    });
    let mut app = Scratch::new()?;
    for a in [
        Set(Provider, "local-api".into()),
        Protocol("anthropic"),
        Legacy(true),
        Set(Destination, url),
        Set(Model, "fixture".into()),
        Transport(h_call::prompt::Transport::HttpJson),
        Set(Presence, "1.2".into()),
        Set(Tokens, "2048".into()),
    ] {
        app.connection(a)?;
    }
    for v in ["1000", "2048"] {
        app.connection(Set(Budget, v.into()))?;
        assert!(app.connection(Save).is_err());
    }
    app.connection(Set(Budget, "1024".into()))?;
    for (field, v) in [
        (TopK, "42"),
        (Effort, "high"),
        (Temperature, "0.6"),
        (TopP, "0.5"),
    ] {
        app.connection(Set(field, v.into()))?;
        assert!(app.connection(Save).is_err());
        app.connection(Set(field, String::new()))?;
    }
    app.connection(Key(sound::Field(crate::secrets::Secret::new(
        "fixture-secret".into(),
    ))))?;
    for pass in 0..2 {
        if pass == 1 {
            app.connection(Edit(0))?;
            app.connection(Set(Budget, String::new()))?;
            app.connection(Set(TopK, "42".into()))?;
        }
        app.connection(Save)?;
        app.connection(Apply(0))?;
        app.handle(Input::Compose("Ready".into()))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        assert_eq!(app.active.card.answer, "Okay");
    }
    worker.join().unwrap();
    Ok(())
}
