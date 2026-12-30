mod continuity;
mod endurance;
mod native;
mod recovery;
mod speech;
mod ui;
use super::*;
use iced_widget::text_editor::{Action, Edit};
use std::time::Duration;

fn inspect(app: &mut Scratch) -> Result<()> {
    app.handle(Input::Inspect)?;
    wait_report(app)
}
fn wait_report(app: &mut Scratch) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.inspection.is_some() {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    Ok(())
}

fn open_map(app: &mut Scratch) -> Result<()> {
    app.toggle_map();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.map.as_ref().is_some_and(map::View::loading) {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(matches!(app.map, Some(map::View::Ready(_))));
    Ok(())
}

fn find_and_wait(app: &mut Scratch, direction: isize) -> Result<()> {
    app.handle(Input::Find(direction))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.finder.pending() {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    Ok(())
}

fn drain(app: &mut Scratch) {
    let timeout = Instant::now() + Duration::from_secs(5);
    while app.running() {
        app.tick();
        assert!(Instant::now() < timeout, "script never finished");
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[test]
fn setup_switch_branch_and_stop() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Endpoint(
        "http://127.0.0.1.example.invalid/chat".into(),
    ))?;
    assert!(app.handle(Input::Local).is_err());
    assert_eq!(app.active.plan.route.provider, "script");
    app.handle(Input::Endpoint(
        "http://127.0.0.1:1234/v1/chat/completions".into(),
    ))?;
    app.handle(Input::Local)?;
    app.handle(Input::Script(false))?;
    let original = app.active.draft.content.text();
    app.handle(Input::Edit(Action::SelectAll))?;
    let long = "A long line 🌊\n".repeat(450) + "{{us";
    app.handle(Input::Edit(Action::Edit(Edit::Paste(long.clone().into()))))?;
    app.handle(Input::Complete)?;
    assert!(app.active.draft.content.text().ends_with("{{user}}"));
    app.handle(Input::Undo)?;
    assert_eq!(app.active.draft.content.text(), long);
    app.handle(Input::Undo)?;
    assert_eq!(app.active.draft.content.text(), original);
    app.handle(Input::Redo)?;
    app.handle(Input::Redo)?;
    app.handle(Input::Reorder)?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.ends_with("You"));
    app.handle(Input::Save)?;
    let saved = app.active.plan.revision;
    app.handle(Input::Edit(Action::Edit(Edit::Insert('!'))))?;
    let draft = app.active.draft.content.text();
    app.handle(Input::Setup)?;
    app.handle(Input::Compose("first".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Script(true))?;
    drain(&mut app);
    assert!(app.active.card.label.contains("script / A"));
    assert!(app.active.card.label.contains(&format!("revision {saved}")));
    app.handle(Input::Compose("second".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    assert!(app.active.card.label.contains("script / B"));
    assert_eq!(app.active.card.user, "second");
    let tip = app.db.selected(app.active.call)?;
    app.handle(Input::Page(-1))?;
    assert_eq!(app.active.card.user, "first");
    assert_ne!(app.db.selected(app.active.call)?, tip);
    assert_eq!(
        app.db.selected(app.active.call)?,
        Some(app.active.deck[0].assistant)
    );
    app.handle(Input::Retry)?;
    app.handle(Input::Stop)?;
    assert!(app.active.card.label.contains("interrupted"));
    app.handle(Input::Swipe(-1))?;
    assert_eq!(app.active.card.user, "first");
    assert_eq!(app.active.deck.len(), 2);
    app.handle(Input::Setup)?;
    assert_eq!(app.active.draft.content.text(), draft);
    Ok(())
}

/// A synthetic loopback endpoint, owned by this test. The old worker must
/// disconnect on Stop even though the form now points to another provider.
#[test]
fn stop_closes_original_http_stream_and_preserves_partial_reply() -> Result<()> {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let mut app = Scratch::new()?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    socket.set_nonblocking(true)?;
    let url = format!("http://{}/v1/chat/completions", socket.local_addr()?);
    let server = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut conn = loop {
            match socket.accept() {
                Ok((conn, _)) => break conn,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => return Err(e),
            }
        };
        conn.set_nonblocking(false)?;
        conn.set_read_timeout(Some(Duration::from_secs(4)))?;
        let mut bytes = vec![];
        let mut block = [0u8; 1024];
        let body = loop {
            let n = conn.read(&mut block)?;
            assert!(n > 0 && bytes.len() < 65536);
            bytes.extend_from_slice(&block[..n]);
            if let Some(offset) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..offset]).to_lowercase();
                assert!(headers.starts_with("post /v1/chat/completions "));
                assert!(!headers.contains("authorization:"));
                let length: usize = headers
                    .lines()
                    .find_map(|h| h.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                if bytes.len() >= offset + 4 + length {
                    break bytes.split_off(offset + 4);
                }
            }
        };
        let delta = serde_json::json!({"model":"local-actual","choices":[{"delta":{"content":"Still speaking"}}]});
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\n"
        )?;
        conn.flush()?;
        match conn.read(&mut block) {
            Ok(0) => {}
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
            other => panic!("expected client disconnect, got {other:?}"),
        }
        Ok(body)
    });
    app.handle(Input::Endpoint(url))?;
    app.handle(Input::Model("local-requested".into()))?;
    app.handle(Input::Local)?;
    app.handle(Input::Compose("hello".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Script(true))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.active.card.answer != "Still speaking" {
        app.poll()?;
        assert!(
            app.running() && Instant::now() < deadline,
            "{}",
            app.active.status
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    app.handle(Input::Stop)?;
    let request: serde_json::Value = serde_json::from_slice(&server.join().unwrap()?).unwrap();
    assert_eq!(request["model"], "local-requested");
    assert_eq!(request["messages"][1]["content"], "hello");
    assert_eq!(app.active.card.answer, "Still speaking");
    assert!(
        app.active.card.label.contains("local-actual")
            && app.active.card.label.contains("interrupted")
    );
    assert_eq!(app.active.plan.route.model, "B");
    Ok(())
}

#[test]
fn switch_while_streaming_and_find_old_branch_without_crossing_calls() -> Result<()> {
    let mut app = Scratch::new()?;
    let first = app.active.call;
    app.handle(Input::Compose("first question".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Compose("unfinished draft".into()))?;
    app.handle(Input::NewCall)?;
    assert!(app.active.composer.content.is_empty() && app.active.deck.is_empty());
    assert_ne!(app.active.call, first);
    drain(&mut app);
    assert!(app.active.card.answer.is_empty());
    app.handle(Input::Query("first question".into()))?;
    find_and_wait(&mut app, 1)?;
    assert_eq!(app.active.status, "No matches");
    app.handle(Input::Script(true))?;
    app.handle(Input::Switch)?;
    assert_eq!(app.active.call, first);
    assert_eq!(app.active.plan.route.model, "A");
    assert_eq!(app.active.composer.text(), "unfinished draft");
    assert!(app.active.card.label.contains("interrupted"));
    assert!(!app.active.card.answer.contains("Take your time."));
    let original = app.active.deck[0].assistant;
    app.handle(Input::Compose("older continuation".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    let old = app.active.deck[1].assistant;
    app.handle(Input::Query("first question".into()))?;
    find_and_wait(&mut app, 1)?;
    assert_eq!(app.active.index, 0);
    assert_eq!(app.active.deck.len(), 2);
    assert_eq!(app.db.selected(first)?, Some(original));
    app.handle(Input::Compose("different continuation".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    let branch = app.active.deck[1].assistant;
    assert_ne!(branch, old);
    let user = app.active.deck[1].user.unwrap();
    assert_eq!(app.db.message(user)?.parent, Some(original));
    app.handle(Input::Query("older continuation".into()))?;
    find_and_wait(&mut app, 1)?;
    assert_eq!(app.active.card.user, "older continuation");
    assert_eq!(app.db.selected(first)?, Some(old));
    app.handle(Input::Page(-1))?;
    app.handle(Input::Page(1))?;
    assert_eq!(app.db.selected(first)?, Some(old));
    app.handle(Input::Switch)?;
    assert_eq!(app.active.plan.route.model, "B");
    assert!(app.active.deck.is_empty());
    Ok(())
}

#[test]
fn owner_drains_and_dispatches_once_without_window_polling() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("first".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Compose("next".into()))?;
    app.handle(Input::Send)?;
    let stale = app.state.active;
    let ticket = app.state.ticket;
    assert!(ticket.is_some());
    app.handle(Input::Script(true))?;
    assert_eq!(app.state.steer_target.as_ref(), "script / A");
    assert_eq!(app.active.plan.route.model, "B");
    let call = app.active.call;
    // The window never runs tick or acknowledges frames.
    std::thread::sleep(Duration::from_millis(650));
    assert!(!app.db.snapshot().caption.is_empty());
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.db.snapshot().active == stale {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        app.db
            .run(move |h| h.enter(call, Source::Selected, stale, ticket, DraftInput::default()))
            .is_err()
    );
    drain(&mut app);
    assert_eq!(app.active.deck.len(), 2);
    assert_eq!(app.active.card.user, "next");
    assert!(app.active.card.label.contains("script / B"));
    assert_eq!(app.active.card.answer, "What would you like to talk about?");
    app.handle(Input::Page(-1))?;
    app.handle(Input::Replay)?;
    assert_eq!(app.state.replay, Some(app.active.deck[0].assistant));
    app.handle(Input::Page(1))?;
    app.handle(Input::Replay)?;
    app.handle(Input::Skip)?;
    assert_eq!(app.state.replay, Some(app.active.deck[1].assistant));
    app.handle(Input::Skip)?;
    assert!(!app.running());
    Ok(())
}

#[test]
fn pause_across_terminal_recall_and_steer_in_same_turn() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("first".into()))?;
    app.handle(Input::Send)?;
    let initial = app.state.active.unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.state.caption.is_empty() {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.handle(Input::Pause)?;
    let shown = app.state.caption.clone();
    std::thread::sleep(Duration::from_millis(700));
    app.poll()?;
    assert!(app.state.paused);
    assert!(std::sync::Arc::ptr_eq(&app.state.caption, &shown));
    app.handle(Input::Compose("wait".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Recall)?;
    assert_eq!(app.active.composer.text(), "wait");
    app.handle(Input::Compose("wait longer".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Script(true))?;
    app.handle(Input::Send)?;
    assert_eq!(app.state.active.unwrap().0, initial.0);
    assert_ne!(app.state.active.unwrap().1, initial.1);
    assert_eq!(app.active.deck.len(), 1);
    assert_eq!(app.active.card.answer, shown.as_ref());
    app.handle(Input::Pause)?;
    drain(&mut app);
    assert_eq!(
        app.active.card.answer,
        format!("{shown}\n\nI'm here. Take your time.")
    );
    inspect(&mut app)?;
    assert!(app.active.preview.contains("wait longer"));
    assert!(app.active.preview.contains("cancelled"));
    assert!(app.active.preview.contains("presented"));
    Ok(())
}

fn response_events(i: usize) -> Vec<serde_json::Value> {
    use serde_json::json;
    let id = format!("reply-{i}");
    let item = json!({"type":"function_call","id":"item","call_id":format!("speech-{i}"),"name":"speak","arguments":"{\"text\":\"Hello 🌊\"}","status":"completed"});
    vec![
        json!({"type":"response.created","response":{"id":id,"model":"local"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":"item","call_id":format!("speech-{i}"),"name":"speak","arguments":""}}),
        json!({"type":"response.function_call_arguments.delta","output_index":0,"item_id":"item","delta":"{\"text\":\"Hello "}),
        json!({"type":"response.completed","response":{"id":id,"model":"local","usage":{"total_tokens":12},"status":"completed","output":[item]}}),
    ]
}
fn http_request(conn: &mut std::net::TcpStream) -> std::io::Result<serde_json::Value> {
    read_request(conn, "/responses", None)
}
fn read_request(
    conn: &mut std::net::TcpStream,
    path: &str,
    key: Option<&str>,
) -> std::io::Result<serde_json::Value> {
    use std::io::{BufRead, BufReader, Read};
    let mut stream = BufReader::new(conn);
    let mut lines = stream.by_ref().lines();
    assert!(lines.next().unwrap()?.starts_with(&format!("POST {path} ")));
    let mut auth = None;
    let mut n = None;
    for line in lines {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("authorization: bearer ") {
            auth = Some(value.to_owned());
        }
        if let Some(size) = line.to_lowercase().strip_prefix("content-length: ") {
            n = Some(size.parse::<usize>().unwrap());
        }
    }
    assert_eq!(key, auth.as_deref());
    let mut body = vec![0; n.unwrap()];
    stream.read_exact(&mut body)?;
    Ok(serde_json::from_slice(&body)?)
}
#[test]
fn persistent_responses_socket_and_http_have_identical_speech_and_history() -> Result<()> {
    use std::{io::Write, net::TcpListener};
    use tokio_tungstenite::tungstenite::{Message, accept};
    for transport in [Transport::Auto, Transport::HttpStream, Transport::HttpJson] {
        let mut app = Scratch::new()?;
        let socket = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}/responses", socket.local_addr()?);
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut conn, _) = socket.accept()?;
            conn.set_read_timeout(Some(Duration::from_secs(6)))?;
            let mut ws = if transport == Transport::Auto {
                Some(accept(conn.try_clone()?).unwrap())
            } else {
                None
            };
            for i in 0..2 {
                let events = response_events(i);
                let body: serde_json::Value = if let Some(ws) = &mut ws {
                    let body = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
                    for event in events {
                        ws.send(Message::Text(event.to_string().into())).unwrap();
                    }
                    body
                } else {
                    let body = http_request(&mut conn)?;
                    let (ty, data) = if transport == Transport::HttpStream {
                        (
                            "text/event-stream",
                            events
                                .iter()
                                .map(|e| format!("event: {}\r\ndata: {e}\r\n\r\n", e["type"]))
                                .collect::<String>(),
                        )
                    } else {
                        (
                            "application/json",
                            events.last().unwrap()["response"].to_string(),
                        )
                    };
                    write!(
                        conn,
                        "HTTP/1.1 200 OK\r\nContent-Type: {ty}\r\nContent-Length: {}\r\n\r\n{data}",
                        data.len()
                    )?;
                    conn.flush()?;
                    body
                };
                assert_eq!(body["store"], false);
                assert_eq!(body["tools"][0]["name"], "speak");
                if transport == Transport::Auto {
                    assert_eq!(body["type"], "response.create");
                    assert!(body.get("stream").is_none());
                } else {
                    assert_eq!(body["stream"], transport == Transport::HttpStream);
                }
                if i == 1 {
                    assert_eq!(body["input"][2]["type"], "function_call");
                    assert_eq!(body["input"][3]["type"], "function_call_output");
                    assert_eq!(body["input"][3]["call_id"], "speech-0");
                    assert_eq!(body["input"][4]["content"], "next");
                }
            }
            Ok(())
        });
        app.handle(Input::Endpoint(url))?;
        app.handle(Input::Model("local".into()))?;
        app.handle(Input::Responses(transport))?;
        for input in ["first", "next"] {
            app.handle(Input::Compose(input.into()))?;
            app.handle(Input::Send)?;
            drain(&mut app);
            assert_eq!(
                app.active.card.answer, "Hello 🌊",
                "{:?} {}",
                transport, app.active.status
            );
            let id = app.active.deck.last().unwrap().assistant;
            let (provenance, steps) = app
                .db
                .run(move |h| Ok((h.db.provenance(id)?, h.db.effects(id)?)))?;
            assert_eq!(steps[0].state, "presented");
            assert_eq!(provenance[0].usage.as_ref().unwrap()["total_tokens"], 12);
        }
        server.join().unwrap()?;
    }
    Ok(())
}

#[test]
fn interrupted_socket_is_retired_before_steer() -> Result<()> {
    use std::net::TcpListener;
    use tokio_tungstenite::tungstenite::{Message, accept};
    let mut app = Scratch::new()?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/responses", socket.local_addr()?);
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for i in 0..2 {
            let (conn, _) = socket.accept()?;
            conn.set_read_timeout(Some(Duration::from_secs(6)))?;
            let mut ws = accept(conn).unwrap();
            let msg: serde_json::Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            if i == 1 {
                assert_eq!(
                    msg["input"].as_array().unwrap().last().unwrap()["content"],
                    "redirect"
                );
            }
            for e in response_events(i)
                .into_iter()
                .take(if i == 0 { 3 } else { 4 })
            {
                ws.send(Message::Text(e.to_string().into())).unwrap();
            }
            if i == 0 {
                assert!(ws.read().is_err());
            }
        }
        Ok(())
    });
    app.handle(Input::Endpoint(url))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Responses(Transport::Auto))?;
    app.handle(Input::Compose("start".into()))?;
    app.handle(Input::Send)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.state.caption.is_empty() {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.handle(Input::Compose("redirect".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Send)?;
    drain(&mut app);
    assert_eq!(app.active.card.answer, "Hello\n\nHello 🌊");
    server.join().unwrap()?;
    Ok(())
}

fn edit_review(app: &mut Scratch, text: &str) -> Result<()> {
    app.handle(Input::Review(review::Action::Edit(Action::SelectAll)))?;
    app.handle(Input::Review(review::Action::Edit(Action::Edit(
        Edit::Paste(text.to_owned().into()),
    ))))
}

#[test]
fn sidequest_handoff_waits_for_the_destination_and_preserves_the_review_on_failure() -> Result<()> {
    use review::Action::*;
    let mut app = Scratch::new()?;
    let parent = app.active.call;
    app.handle(Input::Compose("initial".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    app.handle(Input::Review(Open(Target::Entry)))?;
    app.handle(Input::Review(Full))?;
    let child = app.active.call;
    // A recalled image referenced by local edits has gone missing.
    // Loading the destination must fail without changing either call.
    let missing = |app: &mut Scratch, id| -> Result<()> {
        let mut draft = CallView::open(&app.db, id)?;
        draft.setup = true;
        draft.files.push(("image/png".into(), vec![1]));
        app.parked.insert(id, draft.park(1));
        Ok(())
    };
    missing(&mut app, parent)?;
    app.handle(Input::Review(Open(Target::Return)))?;
    edit_review(&mut app, "remember this")?;
    assert!(app.handle(Input::Review(Save)).is_err());
    assert_eq!(app.active.call, child);
    assert_eq!(app.db.run(move |h| h.db.enter(parent))?, child);
    assert!(app.db.run(move |h| h.db.return_summary(child))?.is_none());
    assert!(app.active.review.is_some());
    app.parked.remove(&parent);
    app.handle(Input::Review(Save))?;
    assert_eq!(app.active.call, parent);
    assert_eq!(
        app.db.run(move |h| h.db.return_summary(child))?.as_deref(),
        Some("remember this")
    );
    missing(&mut app, child)?;
    assert!(app.handle(Input::Review(Open(Target::Entry))).is_err());
    assert_eq!(app.active.call, parent);
    assert_eq!(app.db.run(move |h| h.db.enter(parent))?, parent);
    app.parked.remove(&child);
    app.handle(Input::Review(Open(Target::Entry)))?;
    assert_eq!(app.active.call, child);
    assert!(app.active.review.is_none());
    Ok(())
}

#[test]
fn review_entry_pause_reenter_edit_return_and_resend() -> Result<()> {
    use review::Action::*;
    let mut app = Scratch::new()?;
    let parent = app.active.call;
    app.handle(Input::Compose("initial".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    let anchor = app.active.deck[0].assistant;
    app.handle(Input::Review(Open(Target::Entry)))?;
    assert!(app.handle(Input::Review(Save)).is_err());
    edit_review(&mut app, "entry")?;
    app.handle(Input::Review(Save))?;
    let child = app.active.call;
    assert_ne!(child, parent);
    assert_eq!(
        app.db.run(move |h| h.db.context(child, None, 100))?,
        [ContextItem::Entry {
            child,
            summary: "entry".into()
        }]
    );
    app.handle(Input::Compose("inside".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    app.handle(Input::Review(PauseQuest))?;
    assert_eq!(app.active.call, parent);
    app.handle(Input::Review(Open(Target::User)))?;
    edit_review(&mut app, "corrected")?;
    app.handle(Input::Review(Save))?;
    app.handle(Input::Review(Open(Target::Entry)))?;
    assert_eq!(app.active.call, child);
    app.handle(Input::Review(Open(Target::Entry)))?;
    app.handle(Input::Review(Full))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("corrected"));
    assert!(app.active.preview.contains("inside"));
    for text in ["checkpoint", "updated"] {
        app.handle(Input::Review(Open(Target::Return)))?;
        edit_review(&mut app, text)?;
        app.handle(Input::Review(Save))?;
        assert_eq!(app.active.call, parent);
        assert_eq!(app.db.selected(parent)?, Some(anchor));
        let context = app
            .db
            .run(move |h| h.db.context(parent, Some(anchor), 100))?;
        assert_eq!(context.len(), 3);
        assert_eq!(
            context.last(),
            Some(&ContextItem::Checkpoint {
                child,
                summary: text.into()
            })
        );
        if text == "checkpoint" {
            app.handle(Input::Review(Open(Target::Entry)))?;
        }
    }
    app.handle(Input::Review(Open(Target::Reply)))?;
    app.handle(Input::Review(Hide))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(!app.active.preview.contains("updated"));
    app.handle(Input::Review(Open(Target::User)))?;
    edit_review(&mut app, "other")?;
    app.handle(Input::Review(Resend))?;
    drain(&mut app);
    assert_eq!(app.active.card.user, "other");
    assert_eq!(app.active.deck.len(), 1);
    assert!(app.db.message(anchor)?.hidden);
    assert_eq!(app.db.run(move |h| h.db.quest_at(anchor))?, Some(child));
    Ok(())
}
#[test]
fn entry_generation_is_reviewed_and_never_inherits_a_future_message() -> Result<()> {
    use review::Action::*;
    use std::{io::Write, net::TcpListener};
    let mut app = Scratch::new()?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/responses", listener.local_addr()?);
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for status in ["stop", "length"] {
            let (mut conn, _) = listener.accept()?;
            conn.set_read_timeout(Some(Duration::from_secs(5)))?;
            let request = http_request(&mut conn)?;
            let text = request["messages"][1]["content"].as_str().unwrap();
            assert!(text.contains("initial"));
            assert!(!text.contains("future"));
            assert!(request.get("tools").is_none());
            let body=serde_json::json!({"choices":[{"message":{"content":"local draft"},"finish_reason":status}]}).to_string();
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )?;
        }
        Ok(())
    });
    for msg in ["initial", "future"] {
        app.handle(Input::Compose(msg.into()))?;
        app.handle(Input::Send)?;
        drain(&mut app);
    }
    app.handle(Input::Page(-1))?;
    app.handle(Input::Model("test".into()))?;
    app.handle(Input::Endpoint(url))?;
    app.handle(Input::Local)?;
    app.handle(Input::Review(Open(Target::Entry)))?;
    app.handle(Input::Review(Generate))?;
    drain(&mut app);
    app.handle(Input::Review(Save))?;
    let child = app.active.call;
    assert_eq!(
        app.db.run(move |h| h.db.entry(child))?.summary.as_deref(),
        Some("local draft")
    );
    app.handle(Input::Review(Open(Target::Entry)))?;
    edit_review(&mut app, "manual draft")?;
    app.handle(Input::Review(Generate))?;
    drain(&mut app);
    assert!(app.active.status.contains("failed"));
    assert_eq!(
        app.db.run(move |h| h.db.entry(child))?.summary.as_deref(),
        Some("local draft")
    );
    app.handle(Input::Review(Save))?;
    assert_eq!(
        app.db.run(move |h| h.db.entry(child))?.summary.as_deref(),
        Some("manual draft")
    );
    server.join().unwrap()?;
    Ok(())
}

#[test]
fn dropping_socket_keeps_partial_dialogue_without_reissuing_request() -> Result<()> {
    use std::net::TcpListener;
    use tokio_tungstenite::tungstenite::{Message, accept};
    let mut app = Scratch::new()?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/responses", socket.local_addr()?);
    let server = std::thread::spawn(move || -> std::io::Result<TcpListener> {
        let (conn, _) = socket.accept()?;
        conn.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut ws = accept(conn).unwrap();
        ws.read().unwrap();
        for e in response_events(0).into_iter().take(3) {
            ws.send(Message::Text(e.to_string().into())).unwrap();
        }
        drop(ws);
        Ok(socket)
    });
    app.handle(Input::Endpoint(url))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Responses(Transport::Auto))?;
    app.handle(Input::Compose("start".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    let socket = server.join().unwrap()?;
    socket.set_nonblocking(true)?;
    assert_eq!(
        socket.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let id = app.active.deck[0].assistant;
    assert_eq!(app.active.card.answer.trim(), "Hello");
    assert!(app.active.card.label.contains("transport"));
    assert!(app.db.run(move |h| h.db.effects(id))?.is_empty());
    Ok(())
}

#[test]
fn restore_is_explicit_and_stop_recalls_the_unsent_message() -> Result<()> {
    let mut app = Scratch::new()?;
    let first = app.active.draft.content.text();
    app.handle(Input::Edit(Action::SelectAll))?;
    app.handle(Input::Edit(Action::Edit(Edit::Paste(
        "second".to_owned().into(),
    ))))?;
    app.handle(Input::Save)?;
    let second = app.active.plan.revision;
    app.handle(Input::Revision(-1))?;
    assert_eq!(app.active.draft.content.text(), first);
    assert_eq!(app.active.plan.revision, second);
    app.handle(Input::Undo)?;
    assert_eq!(app.active.draft.content.text(), "second");
    app.handle(Input::Revision(1))?;
    app.handle(Input::Revision(-1))?;
    app.handle(Input::Save)?;
    assert!(app.active.plan.revision > second);
    app.handle(Input::Compose("first".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Compose("do not send".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert!(!app.running());
    assert_eq!(app.active.composer.text(), "do not send");
    assert_eq!(app.active.deck.len(), 1);
    Ok(())
}

#[test]
fn restart_restores_live_child_attribution_quiet_controls_and_unsent_input() -> Result<()> {
    use crate::profile::Profile;
    use review::Action::*;
    let dir = tempfile::tempdir()?;
    let profile = Profile::parse(dir.path(), std::iter::empty(), false)?;
    let (parent, child);
    {
        let mut app = Scratch::profile(profile.clone())?;
        assert!(Scratch::profile(profile.clone()).is_err());
        app.handle(Input::Compose("parent user".into()))?;
        assert!(app.handle(Input::Send).is_err());
        assert_eq!(
            app.workspace_page(),
            Some(settings::Page::Setup(prompts::Tab::Model))
        );
        app.handle(Input::ReturnToStage)?;
        assert_eq!(app.composed(), "parent user");
        parent = app.active.call;
        assert!(app.db.selected(parent)?.is_none());
        app.handle(Input::Script(true))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        app.handle(Input::Sound(sound::Control::Mute))?;
        app.handle(Input::CaptionSize(53))?;
        app.handle(Input::Motion(true))?;
        app.handle(Input::Compose("parent draft".into()))?;
        app.handle(Input::Review(Open(Target::Entry)))?;
        app.handle(Input::Review(Full))?;
        child = app.active.call;
        app.handle(Input::Compose("child user".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Compose("child queued".into()))?;
        app.handle(Input::Send)?;
    }
    let mut app = Scratch::profile(profile)?;
    assert_eq!(app.active.call, child);
    assert_eq!(app.size, 53);
    assert!(app.reduced && app.state.muted && !app.state.busy());
    assert_eq!(app.active.composer.text(), "child queued");
    assert!(app.active.card.label.contains("interrupted"));
    assert_eq!(app.active.plan.route.model, "B");
    app.handle(Input::Review(PauseQuest))?;
    assert_eq!(app.active.call, parent);
    assert_eq!(app.active.card.user, "parent user");
    assert_eq!(app.active.composer.text(), "parent draft");
    app.handle(Input::Review(Open(Target::Entry)))?;
    assert_eq!(app.active.call, child);
    Ok(())
}

fn settle_files(app: &mut Scratch) -> Result<()> {
    let then = Instant::now();
    while app.files.running() {
        app.poll()?;
        assert!(then.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}
#[test]
fn files_import_no_implicit_sender_export_without_overwrite_cross_search_and_delete() -> Result<()>
{
    use Input::Files;
    use files::Action::*;
    let mut app = Scratch::new()?;
    let original = app.active.call;
    app.handle(Input::Compose("from scratch".into()))?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.jsonl");
    let export = dir.path().join("saved.jsonl");
    let content = "{\"name\":\"Pat\",\"is_user\":true,\"mes\":\"question\"}\n{\"name\":\"Jules\",\"is_user\":false,\"mes\":\"Hey\"}";
    std::fs::write(&path, content)?;
    app.handle(Files(Drop(path.clone())))?;
    settle_files(&mut app)?;
    let imported = app.active.call;
    assert_ne!(imported, original);
    assert_eq!(app.active.plan.display, "Jules");
    assert_eq!(app.active.card.answer, "Hey");
    assert_eq!(app.active.plan.route.provider, "unconfigured");
    assert!(app.active.draft.content.text().is_empty());
    app.handle(Files(Open))?;
    app.handle(Files(Title("Imported copy".into())))?;
    app.handle(Files(Rename))?;
    app.handle(Files(Prepare))?;
    settle_files(&mut app)?;
    app.handle(Files(Write(path.clone())))?;
    assert!(settle_files(&mut app).is_err());
    assert_eq!(std::fs::read_to_string(&path)?, content);
    app.handle(Files(Prepare))?;
    settle_files(&mut app)?;
    app.handle(Files(Write(export.clone())))?;
    settle_files(&mut app)?;
    assert!(std::fs::read_to_string(&export)?.contains("Jules"));
    app.handle(Files(Select(original)))?;
    assert_eq!(app.active.composer.text(), "from scratch");
    app.handle(Files(Open))?;
    app.handle(Files(Search("question".into())))?;
    app.handle(Files(Find))?;
    settle_files(&mut app)?;
    let hit = app.db.run(|h| Ok(h.db.search("question", None)?[0]))?;
    app.handle(Files(Hit(hit)))?;
    assert_eq!(app.active.title, "Imported copy");
    app.handle(Files(Open))?;
    app.handle(Files(Delete(true)))?;
    app.handle(Files(Cancel))?;
    assert!(app.handle(Files(Confirm)).is_err());
    assert!(app.db.message(hit).is_ok());
    app.handle(Files(Delete(true)))?;
    app.handle(Files(Confirm))?;
    assert!(app.db.message(hit).is_err());
    assert_eq!(app.active.call, original);
    Ok(())
}
#[test]
fn files_drop_cancel_and_recall_attachment() -> Result<()> {
    use Input::Files;
    use files::Action::*;
    let mut app = Scratch::new()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.jsonl");
    let image = dir.path().join("sample.jpg");
    let data = "{\"name\":\"A\",\"is_user\":true,\"mes\":\"hello\"}\n".repeat(30_000);
    std::fs::write(&path, &data)?;
    app.handle(Files(Drop(path)))?;
    app.handle(Files(Cancel))?;
    settle_files(&mut app)?;
    assert_eq!(app.db.run(|h| h.db.calls())?.len(), 1);
    std::fs::write(&image, [0xff, 0xd8, 0xff, 0x11])?;
    app.handle(Input::Compose("initial".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    app.handle(Files(Drop(image)))?;
    settle_files(&mut app)?;
    app.handle(Input::Send)?;
    assert!(app.queued());
    app.handle(Input::Recall)?;
    assert_eq!(app.active.files[0].0, "image/jpeg");
    app.handle(Files(Remove(0)))?;
    app.handle(Input::Stop)?;
    assert!(app.active.files.is_empty());
    Ok(())
}

fn replace_prompt(app: &mut Scratch, s: &str) -> Result<()> {
    app.handle(Input::Edit(Action::SelectAll))?;
    app.handle(Input::Edit(Action::Edit(Edit::Paste(s.to_string().into()))))
}

#[test]
fn prompts_shared_pins_switching_and_retirement_do_not_change_existing_calls() -> Result<()> {
    use Input::Prompt;
    use prompts::Control::*;
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    replace_prompt(&mut app, "one")?;
    app.handle(Prompt(Share))?;
    app.handle(Input::Save)?;
    let one = app.active.plan.revision;
    let pin = app.active.draft.block().unwrap().options.pin.unwrap();
    app.handle(Prompt(Name("Alternate".into())))?;
    app.handle(Prompt(Copy(false)))?;
    let other = app.active.plan.revision;
    assert!(other > one);
    replace_prompt(&mut app, "unpublished")?;
    app.handle(Prompt(Switch(one)))?;
    assert_eq!(app.active.draft.content.text(), "one");
    replace_prompt(&mut app, "two")?;
    assert!(app.handle(Input::Save).is_err());
    app.handle(Prompt(Share))?;
    app.handle(Input::Save)?;
    assert_ne!(app.active.draft.block().unwrap().options.pin.unwrap(), pin);
    app.handle(Prompt(Switch(other)))?;
    assert_eq!(app.active.draft.content.text(), "unpublished");
    assert!(app.handle(Prompt(Update(None))).is_err());
    app.handle(Input::Undo)?;
    assert_eq!(app.active.draft.content.text(), "one");
    app.handle(Prompt(Update(None)))?;
    assert_eq!(app.active.draft.content.text(), "two");
    app.handle(Prompt(Detach))?;
    replace_prompt(&mut app, "private")?;
    app.handle(Input::Save)?;
    assert!(app.active.draft.block().unwrap().options.pin.is_none());
    app.handle(Prompt(Retire(false)))?;
    app.handle(Prompt(Retire(true)))?;
    app.handle(Input::Compose("stay".into()))?;
    assert!(app.handle(Input::Send).is_err());
    assert!(app.db.selected(app.active.call)?.is_none());
    app.handle(Prompt(Switch(one)))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert_eq!(app.active.card.user, "stay");
    Ok(())
}
#[test]
fn preset_variable_choices_copy_edit_and_pin_to_sends() -> Result<()> {
    use Input::Prompt;
    use prompts::Control::*;
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    app.handle(Prompt(Show(prompts::Tab::Variables)))?;
    app.handle(Prompt(Variable("tts.muted".into())))?;
    assert!(app.handle(Prompt(StoreVar(false))).is_err());
    app.handle(Prompt(Variable("room".into())))?;
    app.handle(Prompt(Value("home, alone".into())))?;
    app.handle(Prompt(StoreVar(false)))?;
    app.handle(Prompt(Variable("room".into())))?;
    app.handle(Prompt(Value("旅行中".into())))?;
    app.handle(Prompt(AddChoice))?;
    app.handle(Prompt(UseChoice("room".into(), 1)))?;
    replace_prompt(&mut app, "Setting {{room}}")?;
    app.handle(Input::Save)?;
    let first = app.active.plan.revision;
    app.handle(Prompt(Name("Second".into())))?;
    app.handle(Prompt(Copy(false)))?;
    app.handle(Prompt(ImportVars(first)))?;
    app.handle(Prompt(UseChoice("room_2".into(), 0)))?;
    app.handle(Prompt(EditVar(false, "room_2".into())))?;
    app.handle(Prompt(Variable("other".into())))?;
    app.handle(Prompt(Value("quiet, here".into())))?;
    app.handle(Prompt(StoreVar(false)))?;
    app.handle(Prompt(DropChoice("other".into(), 1)))?;
    app.handle(Input::Undo)?;
    assert_eq!(app.active.doc().variables["other"].values().len(), 2);
    app.handle(Input::Redo)?;
    assert_eq!(
        app.active.doc().variables["other"].values(),
        &["quiet, here"]
    );
    app.handle(Input::Compose("{{other}} / {{room}}".into()))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("Setting 旅行中"));
    assert!(app.active.preview.contains("quiet, here / 旅行中"));
    assert!(!app.active.preview.contains("home, alone"));
    app.handle(Input::Save)?;
    app.handle(Input::Setup)?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert_eq!(app.active.card.user, "quiet, here / 旅行中");
    app.handle(Input::Setup)?;
    replace_prompt(&mut app, "Private work in progress")?;
    app.handle(Input::Setup)?;
    app.handle(Input::Quick(quick::Control::Toggle))?;
    let before = app.active.plan.revision;
    let select = || Input::Quick(quick::Control::SetVariable(before, "room".into(), 0));
    app.handle(select())?;
    assert!(app.handle(select()).is_err());
    assert_eq!(app.active.draft.text(), "Private work in progress");
    let new = app.active.plan.revision;
    let updated = app.db.run(move |h| h.db.inspect(new))?;
    assert_eq!(updated.variables["room"].selected(), 0);
    assert!(!format!("{updated:?}").contains("Private work"));
    app.handle(Input::Compose("{{room}}".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert_eq!(app.active.card.user, "home, alone");
    let saved = app.db.run(move |h| h.db.inspect(first))?;
    assert_eq!(saved.variables.len(), 1);
    assert_eq!(saved.variables["room"].selected(), 1);
    assert_eq!(saved.variables["room"].values(), &["home, alone", "旅行中"]);
    Ok(())
}
#[test]
fn ordered_stack_tags_variant_fallback_undo_and_preview_use_next_draft() -> Result<()> {
    use Input::Prompt;
    use prompts::{Control::*, Field, Flag};
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    app.handle(Prompt(Variable("user".into())))?;
    app.handle(Prompt(Value("Ellis".into())))?;
    app.handle(Prompt(StoreVar(true)))?;
    app.handle(Prompt(Tags("music".into())))?;
    app.handle(Prompt(SaveCall))?;
    replace_prompt(&mut app, "Default")?;
    app.handle(Prompt(NewVariant))?;
    replace_prompt(&mut app, "A specific")?;
    app.handle(Prompt(Variant(None)))?;
    app.handle(Prompt(Add(Kind::Group)))?;
    let group = app.active.draft.selected();
    app.handle(Prompt(Set(Field::Require, "music".into())))?;
    app.handle(Prompt(Add(Kind::Instruction {
        role: h_call::store::Role::System,
        text: "Hello {{user}}".into(),
    })))?;
    app.handle(Prompt(Group(Some(group))))?;
    app.handle(Prompt(Toggle(Flag::Conditional, true)))?;
    app.handle(Prompt(Set(Field::Keywords, "play,continue".into())))?;
    app.handle(Prompt(Move(-1)))?;
    let order = app.active.doc();
    app.handle(Input::Undo)?;
    assert_ne!(order, app.active.doc());
    app.handle(Input::Redo)?;
    assert_eq!(order, app.active.doc());
    app.handle(Input::Save)?;
    app.handle(Input::Compose("play {{user}}".into()))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("A specific"));
    assert!(
        app.active.preview.contains("play Ellis") && app.active.preview.contains("Hello Ellis")
    );
    assert!(app.db.selected(app.active.call)?.is_none());
    app.handle(Input::Script(true))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(app.active.preview.contains("Default"));
    assert!(app.active.status.contains("default"));
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert_eq!(app.active.card.user, "play Ellis");
    let user = app.active.deck[0].user.unwrap();
    assert_eq!(app.db.message(user)?.name, "Ellis");
    Ok(())
}

fn enable_quests(app: &mut Scratch) -> Result<()> {
    use prompts::Control::*;
    app.handle(Input::Prompt(Allow("core/start_sidequest".into(), true)))?;
    app.handle(Input::Prompt(Describe(
        "core/start_sidequest".into(),
        Some("totalMsgs".into()),
        "Planned length".into(),
    )))?;
    app.handle(Input::Save)
}

#[test]
fn ordered_action_waits_for_captions_and_pause_stop_cancels_pending_launch() -> Result<()> {
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    for (stop, block) in [(true, false), (false, true), (false, false)] {
        let (release, wait) = std::sync::mpsc::channel();
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let endpoint = format!("http://{}/responses", listener.local_addr()?);
        let handle = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut c, _) = listener.accept()?;
            c.set_read_timeout(Some(Duration::from_secs(6)))?;
            let body = http_request(&mut c)?;
            assert!(body["tools"].to_string().contains("Planned length"));
            wait.recv_timeout(Duration::from_secs(6)).unwrap();
            let payload=json!({"model":"local","choices":[{"message":{"tool_calls":[
                {"type":"function","id":"announce","function":{"name":"speak","arguments":"{\"text\":\"Let's begin.\"}"}},
                {"type":"function","id":"launch","function":{"name":"start_sidequest","arguments":"{\"name\":\"Focused\",\"totalMsgs\":12}"}},
                {"type":"function","id":"finish","function":{"name":"speak","arguments":"{\"text\":\"Ready?\"}"}}
            ]},"finish_reason":"tool_calls"}]}).to_string();
            write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            )?;
            Ok(())
        });
        let mut app = Scratch::new()?;
        app.handle(Input::Model("local".into()))?;
        app.handle(Input::Endpoint(endpoint))?;
        app.handle(Input::Speak)?;
        enable_quests(&mut app)?;
        app.handle(Input::Compose("Go ahead".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Pause)?;
        release.send(()).unwrap();
        let id = app.active.deck[0].assistant;
        handle.join().unwrap()?;
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let effects = app.db.run(move |h| h.db.effects(id))?;
            if !effects.is_empty() {
                assert_eq!(effects[1].state, "proposed");
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(app.db.run(move |h| h.db.quest_at(id))?.is_none());
        app.handle(Input::HoldDialogue)?;
        app.handle(Input::Pause)?;
        assert!(app.state.dialogue_held && !app.state.paused);
        std::thread::sleep(Duration::from_millis(90));
        app.poll()?;
        assert!(app.state.caption.is_empty());
        assert!(app.db.run(move |h| h.db.quest_at(id))?.is_none());
        if block {
            for blocked in [true, false] {
                app.handle(Input::Prompt(prompts::Control::BlockTool(
                    "core/start_sidequest".into(),
                    blocked,
                )))?;
            }
            let effects = app.db.run(move |h| h.db.effects(id))?;
            assert_eq!(effects[0].state, "proposed");
            assert_eq!(effects[1].state, "skipped");
            assert_eq!(effects[1].result.as_deref(), Some("Permission"));
            assert_eq!(effects[2].state, "skipped");
            app.handle(Input::HoldDialogue)?;
            drain(&mut app);
            assert_eq!(app.db.message(id)?.text, "Let's begin.");
            assert!(app.db.run(move |h| h.db.quest_at(id))?.is_none());
        } else if stop {
            app.handle(Input::Stop)?;
            assert!(!app.state.dialogue_held);
            let effects = app.db.run(move |h| h.db.effects(id))?;
            assert_eq!(effects[1].state, "cancelled");
            assert!(app.db.run(move |h| h.db.quest_at(id))?.is_none());
            assert!(!app.db.message(id)?.text.contains("Ready?"));
        } else {
            app.handle(Input::HoldDialogue)?;
            drain(&mut app);
            let q = app.db.run(move |h| h.db.quest_at(id))?.unwrap();
            assert_eq!(app.active.call, q);
            assert!(app.active.review.is_some());
            assert_eq!(
                app.db.run(move |h| h.db.quest(q))?.unwrap().plan.total,
                Some(12)
            );
            assert_eq!(app.db.message(id)?.text, "Let's begin.\n\nReady?");
            app.handle(Input::Review(review::Action::Full))?;
            app.handle(Input::Review(review::Action::PauseQuest))?;
            app.handle(Input::Replay)?;
            app.handle(Input::Skip)?;
            assert_eq!(app.db.run(|h| h.db.calls())?.len(), 2);
        }
    }
    Ok(())
}

#[test]
fn recovery_round_uses_original_transport_and_only_speaks_new_words() -> Result<()> {
    use serde_json::{Value, json};
    use std::{io::Write, net::TcpListener};
    use tokio_tungstenite::tungstenite::{Message, accept};
    for transport in [Transport::Auto, Transport::HttpJson] {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let endpoint = format!("http://{}/responses", listener.local_addr()?);
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut c, _) = listener.accept()?;
            c.set_read_timeout(Some(Duration::from_secs(8)))?;
            let mut ws = if transport == Transport::Auto {
                Some(accept(c.try_clone()?).unwrap())
            } else {
                None
            };
            for i in 0..2 {
                let body: Value = if let Some(ws) = &mut ws {
                    serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap()
                } else {
                    http_request(&mut c)?
                };
                let wire = body["input"].to_string();
                assert!(wire.contains("Start-here"), "{wire}");
                assert!(
                    !wire.contains("begin") && !wire.contains("New-rule"),
                    "{wire}"
                );
                assert_eq!(body["model"], "original");
                if i == 1 {
                    let wire = body["input"].to_string();
                    for term in [
                        "failed",
                        "skipped",
                        "presented",
                        "Not yet.",
                        "start_sidequest",
                        "protected-item",
                    ] {
                        assert!(wire.contains(term), "{wire}")
                    }
                }
                let item = |id: &str, name: &str, args: Value| json!({"type":"function_call","id":id,"call_id":id,"status":"completed","name":name,"arguments":args.to_string()});
                let payload = json!({"status":"completed","id":format!("r{i}"),"model":"actual","usage":{"total_tokens":90},"output":
                    if i==0{vec![
                        json!({"type":"reasoning","id":"think","encrypted_content":"protected-item","summary":[]}),
                        item("intro","speak",json!({"text":"One."})),
                        item("go","start_sidequest",json!({"name":"Bad\nname"})),
                        item("skip","speak",json!({"text":"Not yet."}))
                    ]}else{vec![item("end","speak",json!({"text":"Correction."}))]}
                });
                if let Some(ws) = &mut ws {
                    ws.send(Message::Text(
                        json!({"type":"response.created","response":{"id":format!("r{i}")}})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                    ws.send(Message::Text(
                        json!({"type":"response.completed","response":payload})
                            .to_string()
                            .into(),
                    ))
                    .unwrap()
                } else {
                    let data = payload.to_string();
                    write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        data.len(),
                        data
                    )?;
                }
            }
            Ok(())
        });
        let mut app = Scratch::new()?;
        app.handle(Input::Model("original".into()))?;
        app.handle(Input::Endpoint(endpoint))?;
        app.handle(Input::Responses(transport))?;
        enable_quests(&mut app)?;
        use prose::Control as Rule;
        app.handle(Input::Prose(Rule::SendPattern(
            "begin|protected-item|Not yet|failed".into(),
        )))?;
        app.handle(Input::Prose(Rule::SendText("Start-here".into())))?;
        app.handle(Input::Prose(Rule::Apply))?;
        app.handle(Input::Compose("begin".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Prose(Rule::SendText("New-rule".into())))?;
        app.handle(Input::Prose(Rule::Apply))?;
        app.handle(Input::Script(false))?;
        let id = app.active.deck[0].assistant;
        drain(&mut app);
        assert_eq!(app.active.card.answer, "One.\n\nCorrection.");
        assert_eq!(app.active.deck.len(), 1);
        assert_eq!(app.db.run(move |h| h.db.provenance(id))?.len(), 2);
        assert_eq!(app.active.plan.route.model, "A");
        assert_eq!(
            app.db
                .run(move |h| h.db.effects(id))?
                .iter()
                .map(|r| r.state.as_str())
                .collect::<Vec<_>>(),
            ["presented", "failed", "skipped", "presented"]
        );
        server.join().unwrap()?;
    }
    Ok(())
}
#[test]
fn connection_authority_is_exact_and_credentials_are_never_part_of_the_profile() -> Result<()> {
    use connections::{Control::*, Field::*};
    let mut app = Scratch::new()?;
    let secret = || {
        Key(sound::Field(crate::secrets::Secret::new(
            "fixture-secret".into(),
        )))
    };
    for change in [
        Set(Provider, "host1".into()),
        Set(Model, "test".into()),
        Set(Destination, "https://example.invalid/chat".into()),
    ] {
        app.connection(change)?;
    }
    assert!(app.connection(Save).is_err());
    app.connection(secret())?;
    app.connection(Set(Frequency, "2.25".into()))?;
    assert!(app.connection(Save).is_err());
    assert!(app.connections.list.is_empty());
    app.connection(Set(Frequency, "-0.25".into()))?;
    app.connection(Save)?;
    assert_eq!(
        app.connections.list[0].generation.frequency_penalty,
        Some(-0.25)
    );
    assert!(app.connection(Apply(0)).is_err()); // Preset is local only.
    assert_eq!(app.active.plan.route.provider, "script");
    app.connection(Set(Model, "test2".into()))?;
    app.connection(Save)?;
    app.connection(Set(Destination, "https://example.invalid/Chat".into()))?;
    assert!(app.connection(Save).is_err());
    app.connection(Set(Destination, "https://example.invalid/chat".into()))?;
    app.connection(Protocol("responses"))?;
    assert!(app.connection(Save).is_err());
    app.connection(secret())?;
    app.connection(Set(Provider, "host2".into()))?;
    assert!(app.connection(Save).is_err());
    app.connection(Set(Destination, "http://example.invalid/chat".into()))?;
    assert!(app.connection(Save).is_err());
    let raw = app.db.run(|h| {
        Ok(h.db
            .preference::<serde_json::Value>("connections")?
            .unwrap()
            .to_string())
    })?;
    assert!(!raw.contains("fixture-secret"));
    assert!(!format!("{:?}", secret()).contains("fixture-secret"));
    app.connection(Forget(0))?;
    app.connection(Confirm(0))?;
    assert_eq!(app.connections.list.len(), 1);
    app.connection(Edit(0))?;
    app.connection(Save)?;
    app.connection(Forget(0))?;
    app.connection(Confirm(0))?;
    assert!(app.connection(Save).is_err());
    Ok(())
}

#[test]
fn authenticated_chat_keeps_prices_and_billed_rejection_without_leaking_a_prefix() -> Result<()> {
    use connections::{Control::*, Field::*};
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/test", listener.local_addr()?);
    let worker = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut conn, _) = listener.accept()?;
        conn.set_read_timeout(Some(Duration::from_secs(5)))?;
        let req = read_request(&mut conn, "/test", Some("fixture-secret"))?;
        assert_eq!(req["model"], "ask");
        assert_eq!(req["stream_options"]["include_usage"], true);
        assert_eq!(req["max_completion_tokens"], 2000);
        assert_eq!(req["temperature"], 0.6);
        assert_eq!(req["frequency_penalty"], -0.3);
        assert_eq!(req["presence_penalty"], 1.2);
        assert!(req.get("tools").is_none());
        assert!(!req.to_string().contains("fixture-secret"));
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
        )?;
        for text in [" Not ", "thi", "s line."] {
            let row = json!({"provider":"actual","model":"model","usage":{"prompt_tokens":300,"completion_tokens":100},"choices":[{"delta":{"content":text}}]});
            write!(conn, "data: {row}\n\n")?;
            conn.flush()?;
            std::thread::sleep(Duration::from_millis(80));
        }
        Ok(())
    });
    let mut app = Scratch::new()?;
    for change in [
        Set(Provider, "mock".into()),
        Set(Destination, url),
        Set(Model, "ask".into()),
        Plain(true),
        Modern(true),
        Usage(true),
        Set(Tokens, "2000".into()),
        Set(Temperature, "0.6".into()),
        Set(Frequency, "-0.3".into()),
        Set(Presence, "1.2".into()),
        Set(InputRate, "2".into()),
        Set(OutputRate, "9".into()),
        Set(Reject, "Not this".into()),
        Key(sound::Field(crate::secrets::Secret::new(
            "fixture-secret".into(),
        ))),
        Save,
        Apply(0),
    ] {
        app.connection(change)?;
    }
    app.handle(Input::Compose("try".into()))?;
    app.handle(Input::Send)?;
    let id = app.active.deck[0].assistant;
    let start = Instant::now();
    while app.running() {
        app.tick();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(app.state.caption.is_empty());
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.join().unwrap()?;
    let q = app
        .db
        .run(move |h| Ok(h.db.provenance(id)?.pop().unwrap()))?;
    assert_eq!(q.provider.as_deref(), Some("actual"));
    assert_eq!(q.plan.route.model, "ask");
    assert_eq!(q.model.as_deref(), Some("model"));
    assert_eq!(q.state, "refused");
    assert!(matches!(
        q.charge,
        Some(h_call::generation::Charge::CalculatedUsd { value: 0.0015, .. })
    ));
    assert!(app.db.message(id)?.text.is_empty());
    Ok(())
}

#[cfg(feature = "media")]
#[test]
fn review_one_inspection_sends_source_once_and_revoking_blocks_an_inflight_tool() -> Result<()> {
    use media::Control::*;
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    for (revoke, reconfigure) in [(false, false), (true, false), (true, true)] {
        let dir = tempfile::tempdir()?;
        let movie = dir.path().join("private.y4m");
        let mut bytes = b"YUV4MPEG2 W32 H18 F2:1 Ip A1:1 C420jpeg\n".to_vec();
        for _ in 0..16 {
            bytes.extend(b"FRAME\n");
            bytes.extend([90u8; 32 * 18 * 3 / 2]);
        }
        std::fs::write(&movie, bytes)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let endpoint = format!("http://{}/responses", listener.local_addr()?);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let handle = std::thread::spawn(move || -> std::io::Result<()> {
            for i in 0..3 {
                let (mut c, _) = listener.accept()?;
                c.set_read_timeout(Some(Duration::from_secs(5)))?;
                let body = http_request(&mut c)?;
                let wire = body["messages"].to_string();
                assert_eq!(
                    body["tools"].to_string().contains("inspect_video_frame"),
                    i == 0
                );
                assert_eq!(
                    wire.contains("data:image/png;base64,iVBOR"),
                    i == 1 && !revoke
                );
                assert!(!wire.contains("private.y4m"));
                if i == 1 && !revoke {
                    assert_eq!(
                        body["messages"].as_array().unwrap().last().unwrap()["role"],
                        "user"
                    );
                    assert!(wire.contains("Video paused"));
                }
                let result = if i == 0 {
                    rx.recv_timeout(Duration::from_secs(3)).unwrap();
                    json!({"message":{"tool_calls":[
                        {"type":"function","id":"mute","function":{"name":"video_controls","arguments":"{\"command\":\"mute\"}"}},
                        {"type":"function","id":"picture","function":{"name":"inspect_video_frame","arguments":"{}"}}
                    ]},"finish_reason":"tool_calls"})
                } else {
                    json!({"message":{"tool_calls":[
                    {"type":"function","id":format!("answer{i}"),"function":{"name":"speak","arguments":"{\"text\":\"Done.\"}"}}
                ]},"finish_reason":"tool_calls"})
                };
                let payload = json!({"model":"local","choices":[result]}).to_string();
                write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                )?;
            }
            Ok(())
        });
        let mut app = Scratch::new()?;
        use connections::{Control, Field};
        for step in [
            Control::Set(Field::Provider, "private".into()),
            Control::Set(Field::Model, "local".into()),
            Control::Set(Field::Destination, endpoint),
            Control::Save,
            Control::Apply(0),
        ] {
            app.connection(step)?;
        }
        for name in ["video_controls", "inspect_video_frame"] {
            app.handle(Input::Prompt(prompts::Control::Allow(
                format!("core/{name}"),
                true,
            )))?;
        }
        app.handle(Input::Save)?;
        app.dropped(movie);
        let deadline = Instant::now() + Duration::from_secs(4);
        while app.state.media.picture.is_none() {
            app.tick();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        app.submitted();
        app.handle(Input::Media(Grant))?;
        app.handle(Input::Compose("Look".into()))?;
        app.handle(Input::Send)?;
        if reconfigure {
            let call = app.active.call;
            let turn = app.state.active.unwrap().0;
            app.db.run(move |h| {
                h.guidance(
                    call,
                    Some(turn),
                    Some(crate::host::Series {
                        remaining: 1,
                        redirect: false,
                    }),
                )
            })?;
            assert!(app.db.snapshot().series.is_some());
            app.connection(Control::Set(Field::Tokens, "1024".into()))?;
            app.connection(Control::Save)?;
            assert!(app.db.snapshot().series.is_none());
            assert!(app.db.snapshot().media.grant.is_none());
        } else if revoke {
            app.handle(Input::Media(Grant))?
        }
        tx.send(()).unwrap();
        drain(&mut app);
        let id = app.active.deck[0].assistant;
        let results = app.db.run(move |h| h.db.effects(id))?;
        assert!(app.state.media.decks[0].muted);
        assert_eq!(app.state.media.decks[0].running, revoke);
        assert_eq!(
            results[1].state,
            if revoke { "failed" } else { "confirmed" }
        );
        assert!(app.state.media.grant.is_none());
        assert!(app.db.run(move |h| h.db.attachments(id))?.is_empty());
        app.handle(Input::Compose("Anything else?".into()))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        handle.join().unwrap()?;
    }
    Ok(())
}

#[test]
#[ignore = "real local package against a simulated model and output"]
fn a_live_plugin_obeys_speech_stop_and_replay_rechecks_its_lease() -> Result<()> {
    use crate::plugins::{Review, fixture};
    use plugins::Control::*;
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let endpoint = format!("http://{}/responses", listener.local_addr()?);
    let (release, paused) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let mut c = fixture_connection(&listener);
        let body = http_request(&mut c)?;
        let tools = body["tools"].to_string();
        assert!(tools.contains("beginSession") && tools.contains("Only a guide"));
        assert!(!tools.contains(r#""name":"play_binaural""#));
        let calls=[
            ("speak",json!({"text":"Starting now."})),
            ("beginSession",json!({"preset":"theta"})),
            ("speak",json!({"text":"Stay with this sound and let the next few breaths find their own pace."})),
            ("stop_binaural",json!({})),
            ("speak",json!({"text":"This must stay offstage."})),
        ].into_iter().enumerate().map(|(i,(name,args))|
            json!({"type":"function","id":format!("step{i}"),"function":{"name":name,"arguments":args.to_string()}})
        ).collect::<Vec<_>>();
        let data=json!({"model":"local","choices":[{"message":{"tool_calls":calls},"finish_reason":"tool_calls"}]}).to_string();
        paused.recv_timeout(Duration::from_secs(6)).unwrap();
        write!(
            c,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            data.len(),
            data
        )?;
        Ok(())
    });
    let mut app = Scratch::new()?;
    let root = app.db.run(|h| Ok(h.plugins.root.clone()))?;
    let package = Review::read(fixture())?.install(&root)?;
    app.db
        .run(move |h| h.plugins.register(&mut h.db, package))?;
    app.handle(Input::Plugin(Open))?;
    app.handle(Input::Plugin(Enable("binaural".into())))?;
    fn advance(
        app: &mut Scratch,
        mut output: Option<&mut crate::output::Fake>,
        done: impl Fn(&Scratch) -> Result<bool>,
    ) -> Result<()> {
        let limit = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(driver) = &mut output {
                driver.write(&mut [0.; 960], 10_000_000);
            }
            app.poll()?;
            if done(app)? {
                return Ok(());
            }
            if Instant::now() >= limit {
                // A failed action can trigger another POST after the one-shot
                // fixture closed. Distinguish that from losing the original reply.
                if let Some(reply) = app.active.deck.first().map(|item| item.assistant) {
                    app.db.run(move |h| {
                        let requests =
                            h.db.provenance(reply)?
                                .into_iter()
                                .map(|q| q.state)
                                .collect::<Vec<_>>();
                        let effects =
                            h.db.effects(reply)?
                                .into_iter()
                                .map(|e| e.state)
                                .collect::<Vec<_>>();
                        eprintln!("requests {requests:?}, effects {effects:?}");
                        Ok(())
                    })?;
                }
                panic!(
                    "Plugin fixture timed out. Problem {:?}",
                    app.state.plugin.problem
                );
            }
            std::thread::sleep(Duration::from_millis(7));
        }
    }
    advance(&mut app, None, |a| Ok(a.state.plugin.manifest.is_some()))?;
    let first = app.state.plugin.activation;
    app.handle(Input::Plugin(Close))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Endpoint(endpoint))?;
    app.handle(Input::Speak)?;
    for name in ["play_binaural", "stop_binaural"] {
        app.handle(Input::Prompt(prompts::Control::Allow(
            format!("binaural/{name}"),
            true,
        )))?;
    }
    app.handle(Input::Prompt(prompts::Control::Describe(
        "binaural/play_binaural".into(),
        None,
        "Only a guide".into(),
    )))?;
    app.handle(Input::Prompt(prompts::Control::ToolName(
        "binaural/play_binaural".into(),
        "beginSession".into(),
    )))?;
    app.handle(Input::Save)?;
    app.handle(Input::Compose("Begin".into()))?;
    app.handle(Input::Send)?;
    let reply = app.active.deck[0].assistant;
    app.handle(Input::Pause)?;
    release.send(()).unwrap();
    // A change while the original request is paused can affect only
    // future offers. Use the prior name to run and the canonical one to repeat.
    app.handle(Input::Prompt(prompts::Control::ToolName(
        "binaural/play_binaural".into(),
        "beginAgain".into(),
    )))?;
    app.handle(Input::Save)?;
    server.join().unwrap()?;
    advance(&mut app, None, |a| {
        let row = a.db.run(move |h| h.db.attribution(reply))?.unwrap();
        if row.state == "running" {
            return Ok(false);
        }
        assert_eq!(row.state, "calls");
        Ok(true)
    })?;
    assert!(app.state.paused);
    assert!(!app.state.plugin.audible);
    let result = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(result.len(), 5);
    assert_eq!(result[1].state, "proposed");
    // Opening the simulated device during setup would let its real idle
    // timeout expire before this paused response can reach the first action.
    let mut output = app.db.run(|h| Ok(h.fake_output()))?;
    app.handle(Input::Pause)?;
    advance(&mut app, Some(&mut output), |a| {
        Ok(a.state.plugin.audible && a.state.caption.contains("Stay"))
    })?;
    let result = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(result[0].state, "presented");
    assert_eq!(result[1].state, "confirmed");
    assert_eq!(result[1].name, "beginSession");
    let call_id = app.active.call;
    assert_eq!(
        app.db.run(move |h| h.repeats(call_id, reply))?[0].tool,
        "play_binaural"
    );
    assert!(
        app.active
            .card
            .answer
            .starts_with(result[0].arguments["text"].as_str().unwrap())
    );
    assert!(app.active.card.answer.contains("\n\nStay"));
    assert_eq!(result[3].state, "proposed");
    let id = result[1].id;
    app.handle(Input::Stop)?;
    app.tick();
    assert!(app.state.plugin.audible);
    let result = app.db.run(move |h| h.db.effects(reply))?;
    assert_eq!(result[1].state, "confirmed");
    assert_eq!(result[3].state, "cancelled");
    assert_eq!(result[4].state, "cancelled");
    let call = app.active.call;
    let msg = app.db.message(reply)?;
    assert!(msg.text.ends_with("own pace."));
    assert!(
        app.db
            .run(|h| Ok(h.observations().values["binaural.status"].contains("137.0")))?
    );
    app.handle(Input::Plugin(Open))?;
    app.handle(Input::Plugin(Reload(first, "binaural".into())))?;
    advance(&mut app, Some(&mut output), |a| {
        Ok(a.state.plugin.manifest.is_some())
    })?;
    let second = app.state.plugin.activation;
    assert_ne!(first, second);
    assert!(!app.state.plugin.audible);
    assert!(app.handle(Input::Plugin(Repeat(first, reply, id))).is_err());
    app.handle(Input::Plugin(Repeat(second, reply, id)))?;
    advance(&mut app, Some(&mut output), |a| Ok(a.state.plugin.audible))?;
    app.handle(Input::Plugin(Off(second)))?;
    app.handle(Input::Plugin(Disable(second)))?;
    assert_eq!(app.db.run(move |h| h.repeats(call, reply))?[0].owner, None);
    assert!(
        app.handle(Input::Plugin(Repeat(second, reply, id)))
            .is_err()
    );
    assert!(
        app.db
            .run(|h| Ok(!h.observations().values.contains_key("binaural.status")))?
    );
    app.handle(Input::Plugin(Close))?;
    app.handle(Input::Replay)?;
    app.tick();
    assert!(!app.state.plugin.audible);
    app.handle(Input::Skip)?;
    Ok(())
}

#[test]
fn urgent_stop_is_sufficient_even_if_the_window_never_sends_a_command() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("one".into()))?;
    app.handle(Input::Send)?;
    let (turn, _) = app.state.active.unwrap();
    let reply = app.state.reply.unwrap();
    app.handle(Input::Compose("two".into()))?;
    app.handle(Input::Send)?;
    // Use the exact shortcut handler without registering keys or
    // accepting real keyboard input. The window deliberately stalls.
    let stops = app.db.stops();
    let sender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        stops.turn();
    });
    std::thread::sleep(Duration::from_millis(500));
    sender.join().unwrap();
    assert!(
        app.db.snapshot().active.is_none(),
        "Stop should have settled while the window was stalled"
    );
    let limit = Instant::now() + Duration::from_secs(3);
    while app.db.snapshot().active.is_some() {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.db.snapshot().returned);
    app.poll()?;
    app.poll()?;
    assert_eq!(app.active.composer.text(), "two");
    assert_eq!(app.active.deck.len(), 1);
    assert_eq!(
        app.db.run(move |e| e.db.provenance(reply))?[0].state,
        "interrupted"
    );
    app.handle(Input::Send)?;
    // A late stop for the old turn cannot silence its successor.
    let active = app.state.active;
    app.db.cancel(turn, app.state.voice_epoch);
    std::thread::sleep(Duration::from_millis(40));
    assert_eq!(app.db.snapshot().active, active);
    app.handle(Input::Stop)?;
    Ok(())
}

#[test]
fn branch_map_previews_then_jumps_keeps_descendants_and_confirms_the_actual_swipe() -> Result<()> {
    use map::Action::*;
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let (a, b, r) = app.db.run(move |h| {
        let entry = |role, text| Line {
            role,
            text,
            name: "Fixture",
            speaker: None,
            stamp: 1,
        };
        h.db.append(call, entry(Role::User, "start"))?;
        let a = h.db.append(call, entry(Role::Assistant, "first"))?;
        h.db.append(call, entry(Role::User, "after"))?;
        let b = h.db.append(call, entry(Role::Assistant, "descendant"))?;
        let r =
            h.db.alternative(a, entry(Role::Assistant, "other"), false)?;
        Ok((a, b, r))
    })?;
    app.refresh(r)?;
    app.handle(Input::Query("first".into()))?;
    open_map(&mut app)?;
    app.navigate(Hit)?;
    assert_eq!(app.db.selected(call)?, Some(r));
    app.navigate(Child)?;
    app.navigate(Parent)?;
    app.navigate(Jump)?;
    assert_eq!(app.db.selected(call)?, Some(a));
    assert_eq!(app.active.deck[1].assistant, b);
    open_map(&mut app)?;
    app.navigate(Sibling(1))?;
    app.handle(Input::Stop)?;
    assert!(!app.editing());
    assert_eq!(app.db.selected(call)?, Some(a));
    open_map(&mut app)?;
    app.navigate(Sibling(1))?;
    app.navigate(Remove)?;
    assert_eq!(app.db.message(r)?.text, "other");
    app.handle(Input::Files(files::Action::Cancel))?;
    app.handle(Input::Files(files::Action::Close))?;
    assert_eq!(app.db.message(r)?.text, "other");
    open_map(&mut app)?;
    app.navigate(Sibling(1))?;
    app.navigate(Remove)?;
    app.handle(Input::Files(files::Action::Confirm))?;
    assert!(app.db.message(r).is_err());
    assert_eq!(app.db.selected(call)?, Some(a));
    assert_eq!(app.active.deck[1].assistant, b);
    let trailing = app.db.run(move |h| {
        h.db.select(call, b)?;
        h.db.append(
            call,
            Line {
                role: Role::User,
                text: "trailing without reply",
                name: "Fixture",
                speaker: None,
                stamp: 2,
            },
        )
    })?;
    app.land(trailing)?;
    assert_eq!(app.db.selected(call)?, Some(trailing));
    assert_eq!(app.active.card.answer, "descendant");
    Ok(())
}

#[test]
fn bounded_continue_resolves_latest_preset_once_per_turn_and_keeps_draft() -> Result<()> {
    use Input::{Prompt, Quick};
    use prompts::{Control::*, Field};
    use quick::Control as Q;
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("Private draft".into()))?;
    app.handle(Quick(Q::Count("2".into())))?;
    app.handle(Quick(Q::Continue(false)))?;
    app.handle(Input::Pause)?;
    assert_eq!(app.state.series.unwrap().remaining, 1);
    assert_eq!(app.active.card.user, "Please continue.");
    app.handle(Quick(Q::Redirect))?;
    app.handle(Prompt(Select(2)))?;
    app.handle(Prompt(Set(Field::Steering, "Pivot, {{user}}.".into())))?;
    app.handle(Input::Save)?;
    app.handle(Input::Pause)?;
    drain(&mut app);
    assert_eq!(app.active.deck.len(), 2);
    assert_eq!(app.active.card.user, "Pivot, You.");
    assert_eq!(app.composed(), "Private draft");
    assert!(app.state.series.is_none());
    app.handle(Quick(Q::Count("12".into())))?;
    app.handle(Quick(Q::Continue(true)))?;
    assert_eq!(app.active.card.user, "Pivot, You.");
    assert!(!app.state.series.unwrap().redirect);
    app.handle(Input::Recall)?;
    assert_eq!(app.composed(), "Please continue. Private draft");
    assert!(app.state.series.is_none());
    app.handle(Quick(Q::Count("5".into())))?;
    app.handle(Quick(Q::Continue(false)))?;
    app.handle(Input::Script(true))?;
    assert!(app.state.series.is_none());
    app.handle(Quick(Q::Continue(false)))?;
    app.handle(Input::Send)?;
    assert!(app.state.series.is_none() && app.queued());
    assert!(app.handle(Quick(Q::Continue(true))).is_err());
    app.handle(Input::Stop)?;
    assert_eq!(app.composed(), "Please continue. Private draft");
    Ok(())
}

#[test]
fn attachments_are_reviewable_and_resend_can_omit_them_without_touching_the_original() -> Result<()>
{
    use Input::{Files, Review};
    use review::Action::*;
    let mut app = Scratch::new()?;
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(4, 7)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .unwrap();
    let bytes = encoded.into_inner();
    app.active.files.push(("image/png".into(), bytes.clone()));
    app.handle(Files(files::Action::Picture(0)))?;
    settle_files(&mut app)?;
    assert!(matches!(app.files.picture, Some((_, 4, 7))));
    app.handle(Files(files::Action::Close))?;
    app.handle(Input::Compose("what's this?".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    let user = app.active.deck[0].user.unwrap();
    let call = app.active.call;
    let id = app.db.run(move |h| Ok(h.db.attachments(user)?[0]))?;
    assert!(
        app.db
            .run(move |h| h.db.read_attached_image(call + 1, user, id))
            .is_err()
    );
    app.handle(Review(Open(Target::User)))?;
    app.handle(Review(Inspect(id)))?;
    settle_files(&mut app)?;
    assert!(matches!(app.files.picture, Some((_, 4, 7))));
    app.handle(Files(files::Action::Close))?;
    app.handle(Review(Resend))?;
    app.handle(Input::Stop)?;
    let second = app.active.deck[0].user.unwrap();
    assert_ne!(second, user);
    assert_eq!(app.db.run(move |h| h.db.attachments(second))?, vec![id]);
    app.handle(Review(Open(Target::User)))?;
    app.handle(Review(Include(false)))?;
    app.handle(Review(Resend))?;
    app.handle(Input::Stop)?;
    let latest = app.active.deck[0].user.unwrap();
    assert_ne!(latest, second);
    assert!(app.db.run(move |h| h.db.attachments(latest))?.is_empty());
    assert_eq!(
        app.db
            .run(move |h| h.db.read_attached_image(call, user, id))?,
        bytes
    );
    Ok(())
}

#[test]
fn newer_revision_in_another_call_does_not_overwrite_a_parked_editor() -> Result<()> {
    use Input::Prompt;
    use prompts::Control::*;
    let mut app = Scratch::new()?;
    let original = app.active.plan.revision;
    let preset = app.active.preset;
    replace_prompt(&mut app, "local unsaved")?;
    app.handle(Input::Edit(Action::SelectAll))?;
    app.handle(Prompt(Name("other".into())))?;
    app.handle(Prompt(Copy(true)))?;
    let new = app
        .db
        .run(move |h| h.db.revise(preset, &document("another call", false)))?;
    app.handle(Prompt(Switch(new)))?;
    assert_eq!(app.active.draft.text(), "another call");
    replace_prompt(&mut app, "new unsaved")?;
    app.handle(Prompt(Switch(original)))?;
    assert_eq!(
        app.active.draft.content.selection().as_deref(),
        Some("local unsaved")
    );
    app.handle(Prompt(Switch(new)))?;
    assert_eq!(app.active.draft.text(), "new unsaved");
    Ok(())
}

#[test]
fn invalid_steer_leaves_the_original_live_turn_and_recall_ticket_untouched() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("hello".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    let before = app.state.active;
    app.active
        .files
        .push(("application/unknown".into(), vec![1]));
    app.handle(Input::Compose("file".into()))?;
    app.handle(Input::Send)?;
    let ticket = app.state.ticket;
    assert!(app.handle(Input::Send).is_err());
    app.poll()?;
    assert!(app.state.paused);
    assert_eq!(app.state.active, before);
    assert_eq!(app.state.ticket, ticket);
    app.handle(Input::Recall)?;
    assert_eq!(app.composed(), "file");
    assert_eq!(app.active.files[0].1, [1]);
    app.handle(Input::Stop)?;
    Ok(())
}

#[test]
fn history_stays_movable_and_repairable_and_ranges_leave_draft_intact() -> Result<()> {
    use Input::Prompt;
    use prompts::{Control::*, Field, Flag};
    let mut app = Scratch::new()?;
    app.handle(Input::Setup)?;
    app.handle(Prompt(Select(2)))?;
    app.handle(Prompt(Move(-1)))?;
    assert_eq!(app.active.doc().blocks[0].id, 2);
    for action in [
        Toggle(Flag::Enabled, false),
        Delete,
        Set(Field::Require, "rare".into()),
        Group(Some(1)),
    ] {
        assert!(app.handle(Prompt(action)).is_err());
    }
    let mut earlier = app.active.doc();
    earlier.blocks[0].require.push("rare".into());
    earlier.blocks[0].enabled = false;
    app.active.draft.open(earlier, Some(2), None);
    assert!(app.handle(Input::Save).is_err());
    app.handle(Prompt(Name("copy".into())))?;
    assert!(app.handle(Prompt(Copy(false))).is_err());
    app.handle(Prompt(RestoreHistory))?;
    app.handle(Prompt(Set(Field::Ranges, "0".into())))?;
    app.handle(Input::Save)?;
    app.handle(Input::Compose("stay".into()))?;
    app.handle(Input::Preview)?;
    wait_report(&mut app)?;
    assert!(
        app.active
            .preview
            .contains("current user message is hidden"),
        "{}",
        app.active.preview
    );
    assert!(app.handle(Input::Send).is_err());
    assert_eq!(app.active.composer.text(), "stay");
    assert_eq!(app.db.selected(app.active.call)?, None);
    app.handle(Prompt(Set(Field::Ranges, String::new())))?;
    app.handle(Input::Save)?;
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    assert_eq!(app.active.card.user, "stay");
    Ok(())
}

#[test]
fn provider_errors_keep_usage_but_cannot_authorize_or_echo_error_payloads() -> Result<()> {
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    for streamed in [false, true] {
        let socket = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}/responses", socket.local_addr()?);
        let worker = std::thread::spawn(move || -> std::io::Result<()> {
            let (mut conn, _) = socket.accept()?;
            conn.set_read_timeout(Some(Duration::from_secs(3)))?;
            http_request(&mut conn)?;
            let receipt = json!({"provider":"fixture","model":"model-a","usage":{"cost":0.12,"total_tokens":23,"message":"error-secret"},"error":{"message":"error-secret"},"choices":[{"message":{"content":"error-secret","tool_calls":[{"id":"1","function":{"name":"speak","arguments":"{\"text\":\"error-secret\"}"}}]},"finish_reason":"tool_calls"}]});
            let (status, kind, body) = if streamed {
                let first = json!({"choices":[{"delta":{"content":"Keep this."}}]});
                (
                    "200 OK",
                    "text/event-stream",
                    format!("data: {first}\n\ndata: {receipt}\n\n"),
                )
            } else {
                (
                    "429 Too Many Requests",
                    "application/json",
                    receipt.to_string(),
                )
            };
            write!(
                conn,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        });
        let mut app = Scratch::new()?;
        app.handle(Input::Endpoint(url))?;
        app.handle(Input::Model("test".into()))?;
        app.handle(Input::Local)?;
        app.handle(Input::Compose("try".into()))?;
        app.handle(Input::Send)?;
        let id = app.active.deck[0].assistant;
        drain(&mut app);
        worker.join().unwrap()?;
        let q = app.db.run(move |h| {
            assert!(h.db.effects(id)?.is_empty());
            assert_eq!(
                h.db.message(id)?.text,
                if streamed { "Keep this." } else { "" }
            );
            Ok(h.db.provenance(id)?.pop().unwrap())
        })?;
        assert_eq!(q.state, "provider");
        assert_eq!(q.provider.as_deref(), Some("fixture"));
        assert_eq!(
            q.usage.as_ref().unwrap(),
            &json!({"cost":0.12,"total_tokens":23})
        );
        assert!(!format!("{q:?}").contains("error-secret"));
        if !streamed {
            assert!(
                app.state.status.contains("HTTP 429"),
                "{}",
                app.state.status
            );
        }
    }
    Ok(())
}

fn prior_replies(app: &mut Scratch) -> Result<(Id, Id)> {
    let call = app.active.call;
    let (a, b) = app.db.run(move |h| {
        let entry = |text| Line {
            role: Role::Assistant,
            text,
            name: "Fixture",
            speaker: None,
            stamp: 1,
        };
        let a =
            h.db.append(call, entry("Yesterday we had plenty of time."))?;
        let b = h.db.append(call, entry("Still there?"))?;
        Ok((a, b))
    })?;
    app.refresh(b)?;
    Ok((a, b))
}

#[test]
fn sending_during_replay_keeps_predecessors_and_requeued_history_in_order() -> Result<()> {
    let mut app = Scratch::new()?;
    let (a, b) = prior_replies(&mut app)?;
    app.handle(Input::Page(-1))?;
    app.handle(Input::Replay)?;
    app.handle(Input::Page(1))?;
    app.handle(Input::Replay)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.state.caption.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        app.poll()?;
    }
    app.handle(Input::Pause)?;
    let before = app.state.caption.clone();
    app.handle(Input::Compose("Speak after these.".into()))?;
    app.handle(Input::Send)?;
    let id = app.state.reply.unwrap();
    assert_eq!(app.state.presenting(), Some(a));
    assert_eq!(app.state.waiting, [a, b]);
    assert_eq!(app.state.caption, before);
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.db.run(move |h| h.db.effects(id))?.is_empty() {
        app.poll()?;
        assert!(app.active.card.answer.is_empty());
        assert!(Instant::now() < deadline, "{}", app.active.status);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.db.message(id)?.text.is_empty());
    assert_eq!(app.db.run(move |h| h.db.effects(id))?[0].state, "proposed");
    app.handle(Input::Page(-1))?;
    app.handle(Input::Replay)?; // Dequeue a predecessor.
    assert_eq!(app.state.waiting, [a]);
    app.handle(Input::Replay)?; // Re-enters at the tail, after the live reply.
    assert_eq!(app.state.waiting, [a, b]);
    app.handle(Input::Page(-1))?;
    app.poll()?;
    assert_eq!(app.active.card.answer, before.as_ref());
    app.handle(Input::Page(2))?;
    app.handle(Input::Skip)?;
    assert_eq!(app.state.presenting(), Some(id));
    assert!(app.state.caption.is_empty());
    assert!(app.state.paused);
    app.handle(Input::Pause)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while app.state.active.is_some() {
        assert!(Instant::now() < deadline, "{}", app.active.status);
        assert_ne!(app.state.replay, Some(b));
        assert!(!app.active.card.answer.contains("Yesterday"));
        app.poll()?;
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.state.replay, Some(b));
    assert_eq!(app.active.card.answer, "I'm here. Take your time.");
    app.handle(Input::Skip)?;
    assert!(!app.running());
    Ok(())
}

#[test]
fn steering_and_stop_behind_replay_preserve_its_hold_and_do_not_copy_its_words() -> Result<()> {
    let mut app = Scratch::new()?;
    let (a, b) = prior_replies(&mut app)?;
    app.handle(Input::Page(-1))?;
    app.handle(Input::Replay)?;
    app.handle(Input::Page(1))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while app.state.caption.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        app.poll()?;
    }
    app.handle(Input::HoldDialogue)?;
    let before = app.state.caption.clone();
    let epoch = app.state.voice_epoch;
    app.handle(Input::Compose("Wait.".into()))?;
    app.handle(Input::Send)?;
    let id = app.state.reply.unwrap();
    app.handle(Input::Compose("Actually...".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Send)?;
    assert_eq!(app.state.reply, Some(id));
    assert_eq!(app.state.replay, Some(a));
    assert_eq!(app.state.caption, before);
    assert!(app.db.message(id)?.text.is_empty());
    app.handle(Input::Stop)?;
    assert_eq!(app.state.replay, Some(a));
    assert_eq!(app.state.caption, before);
    assert_eq!(app.state.voice_epoch, epoch);
    assert!(app.state.dialogue_held);
    assert!(!app.db.message(id)?.text.contains("Yesterday"));
    assert_eq!(app.db.run(move |h| h.db.provenance(id))?.len(), 2);
    assert_eq!(app.db.message(b)?.text, "Still there?");
    app.handle(Input::Skip)?;
    assert!(!app.running());
    assert!(!app.state.dialogue_held);
    Ok(())
}

#[test]
fn summary_instructions_are_separate_from_the_draft_and_cancel_preserves_it() -> Result<()> {
    use review::Action::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let mut app = Scratch::new()?;
    let call = app.active.call;
    prior_replies(&mut app)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/responses", listener.local_addr()?);
    app.handle(Input::Model("summary".into()))?;
    app.handle(Input::Endpoint(url))?;
    app.handle(Input::Local)?;
    app.review(Open(Target::Entry))?;
    app.review(Prompt)?;
    edit_review(&mut app, "Make a small handoff.")?;
    app.review(SavePrompt)?;
    app.review(Cancel)?;
    app.review(Open(Target::Entry))?;
    edit_review(&mut app, "my original")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for i in 0..2 {
            let (mut c, _) = listener.accept()?;
            c.set_read_timeout(Some(Duration::from_secs(5)))?;
            let req = http_request(&mut c)?;
            let system = req["messages"][0]["content"].as_str().unwrap();
            assert!(system.starts_with("Make a small handoff."));
            let transcript = req["messages"][1]["content"].as_str().unwrap();
            assert!(transcript.contains("Still there?"));
            assert!(transcript.contains("0 exchanges"));
            assert!(!req.to_string().contains("my original"));
            assert!(req.get("tools").is_none());
            if i == 0 {
                write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 9999\r\nConnection: close\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"new partial\"}}}}]}}\n\n"
                )?;
                c.flush()?;
                tx.send(()).unwrap();
                assert!(matches!(c.read(&mut [0; 1]), Ok(0) | Err(_)));
            } else {
                let data=serde_json::json!({"model":"actual","usage":{"total_tokens":27},"choices":[{"message":{"content":"a new draft"},"finish_reason":"stop"}]}).to_string();
                write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",
                    data.len()
                )?;
            }
        }
        Ok(())
    });
    app.review(Generate)?;
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    app.poll()?;
    assert!(app.running());
    app.handle(Input::Stop)?;
    assert!(!app.running());
    app.review(Generate)?;
    drain(&mut app);
    app.review(History(None))?;
    app.review(Cancel)?;
    app.review(review::Action::Undo)?;
    app.review(Save)?;
    let child = app.active.call;
    assert_ne!(child, call);
    assert_eq!(
        app.db.run(move |h| h.db.entry(child))?.summary.as_deref(),
        Some("my original")
    );
    let runs = app.db.run(move |h| h.db.summary_receipts(call, None))?;
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].state, "complete");
    assert_eq!(runs[0].usage.as_ref().unwrap()["total_tokens"], 27);
    assert_eq!(runs[1].state, "interrupted");
    assert!(
        app.db
            .run(move |h| h.db.summary_receipts(child, None))?
            .is_empty()
    );
    server.join().unwrap()?;
    Ok(())
}

#[test]
fn a_queued_user_turn_does_not_overtake_replay_behind_the_current_reply() -> Result<()> {
    for replay_first in [true, false] {
        let mut app = Scratch::new()?;
        let (_, old) = prior_replies(&mut app)?;
        app.handle(Input::Compose("One.".into()))?;
        app.handle(Input::Send)?;
        let first = app.state.reply.unwrap();
        app.handle(Input::Pause)?;
        for play in [replay_first, !replay_first] {
            if play {
                app.handle(Input::Page(-1))?;
                app.handle(Input::Replay)?;
                app.handle(Input::Page(1))?;
            } else {
                app.handle(Input::Compose("Next.".into()))?;
                app.handle(Input::Send)?;
            }
        }
        assert!(app.state.ticket.is_some());
        assert_eq!(app.state.waiting, [old]);
        assert_eq!(app.state.presenting(), Some(first));
        app.handle(Input::Pause)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.state.reply == Some(first) {
            assert!(Instant::now() < deadline, "{}", app.active.status);
            std::thread::sleep(Duration::from_millis(5));
            app.poll()?;
        }
        let next = app.state.reply.unwrap();
        assert_eq!(app.state.presenting(), Some(old));
        assert_eq!(app.db.message(first)?.text, "I'm here. Take your time.");
        assert!(app.state.ticket.is_none());
        app.handle(Input::HoldDialogue)?;
        while app.db.run(move |h| h.db.effects(next))?.is_empty() {
            assert!(Instant::now() < deadline);
            app.poll()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.state.replay, Some(old));
        assert!(app.db.message(next)?.text.is_empty());
        app.handle(Input::Skip)?;
        assert_eq!(app.state.presenting(), Some(next));
        app.handle(Input::Stop)?;
        assert!(!app.running());
    }
    Ok(())
}

fn fixture_connection(server: &std::net::TcpListener) -> std::net::TcpStream {
    let deadline = Instant::now() + Duration::from_secs(10);
    server.set_nonblocking(true).unwrap();
    loop {
        match server.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                return socket;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => panic!("fixture did not get its next request: {e:?}"),
        }
    }
}

#[test]
fn responses_upgrade_rejection_before_submission_is_distinct_from_a_lost_reply() -> Result<()> {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    for status in [405, 401, 307, 429] {
        let mut app = Scratch::new()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}/responses", listener.local_addr()?);
        let count = if status == 405 { 2 } else { 1 };
        let worker = std::thread::spawn(move || -> std::io::Result<TcpListener> {
            let mut c = fixture_connection(&listener);
            let mut reader = BufReader::new(&mut c);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut request)?, 0);
                assert!(request.len() < 8192);
            }
            assert!(request.starts_with("GET /responses HTTP/1.1"));
            assert!(request.to_lowercase().contains("upgrade: websocket"));
            assert!(!request.contains("private message"));
            write!(
                c,
                "HTTP/1.1 {status} Upgrade rejected\r\nLocation: /other\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            )?;
            drop(c);
            if status == 405 {
                for i in 0..count {
                    let mut c = fixture_connection(&listener);
                    let b = http_request(&mut c)?;
                    assert_eq!(b["store"], false);
                    assert_eq!(b["stream"], true);
                    assert!(b.get("type").is_none());
                    assert_eq!(b["tools"][0]["name"], "speak");
                    assert!(b.to_string().contains("private message"));
                    if i == 1 {
                        assert_eq!(b["input"][3]["call_id"], "speech-0");
                    }
                    let body = response_events(i)
                        .into_iter()
                        .map(|event| format!("data: {event}\n\n"))
                        .collect::<String>();
                    write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )?;
                }
            }
            Ok(listener)
        });
        app.handle(Input::Endpoint(url))?;
        app.handle(Input::Model("local".into()))?;
        app.handle(Input::Responses(Transport::Auto))?;
        for i in 0..count {
            app.handle(Input::Compose(format!("private message {i}")))?;
            app.handle(Input::Send)?;
            drain(&mut app);
            let id = app.active.deck.last().unwrap().assistant;
            let effects = app.db.run(move |h| h.db.effects(id))?;
            if status == 405 {
                assert_eq!(app.active.card.answer, "Hello 🌊", "{}", app.active.status);
                assert_eq!(effects.len(), 1);
            } else {
                assert!(
                    app.active.status.contains(&format!("HTTP {status}")),
                    "{}",
                    app.active.status
                );
                assert!(effects.is_empty());
            }
        }
        let listener = worker.join().unwrap()?;
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    Ok(())
}

#[test]
fn responses_discards_an_already_closed_idle_socket_before_sending() -> Result<()> {
    use std::net::TcpListener;
    use tokio_tungstenite::tungstenite::{Message, accept};
    let mut app = Scratch::new()?;
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    app.handle(Input::Endpoint(format!(
        "http://{}/responses",
        server.local_addr()?
    )))?;
    app.handle(Input::Model("local".into()))?;
    app.handle(Input::Responses(Transport::Auto))?;
    let worker = std::thread::spawn(move || {
        for i in 0..2 {
            let mut ws = accept(fixture_connection(&server)).unwrap();
            let body: serde_json::Value =
                serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(body["type"], "response.create");
            if i == 1 {
                assert_eq!(body["input"][3]["call_id"], "speech-0");
            }
            for e in response_events(i) {
                ws.send(Message::Text(e.to_string().into())).unwrap();
            }
            ws.close(None).unwrap();
        }
    });
    for i in 0..2 {
        app.handle(Input::Compose(format!("turn {i}")))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        assert_eq!(app.active.card.answer, "Hello 🌊", "{}", app.active.status);
    }
    worker.join().unwrap();
    Ok(())
}

#[test]
fn request_timeouts_preserve_partial_dialogue_and_close_each_transport() -> Result<()> {
    use connections::{Control as C, Field::*};
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    use tokio_tungstenite::tungstenite::{Message, accept};
    for transport in [Transport::Auto, Transport::HttpStream] {
        let mut app = Scratch::new()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let url = format!("http://{}/responses", listener.local_addr()?);
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            let mut c = fixture_connection(&listener);
            let events = response_events(0).into_iter().take(3);
            if transport == Transport::Auto {
                let mut ws = accept(c.try_clone()?).unwrap();
                let body = ws.read().unwrap();
                assert!(!body.to_text().unwrap().contains("timeout_seconds"));
                for e in events {
                    ws.send(Message::Text(e.to_string().into())).unwrap();
                }
            } else {
                let body = http_request(&mut c)?;
                assert!(body.get("timeout_seconds").is_none());
                write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                )?;
                for e in events {
                    write!(c, "data: {e}\r\n\r\n")?;
                }
            }
            // No completion event. The worker must drop this connection.
            match c.read(&mut [0; 1]) {
                Ok(0) => (),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => (),
                other => panic!("request did not close {other:?}"),
            }
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            Ok(())
        });
        for change in [
            C::Set(Provider, "mock".into()),
            C::Protocol("responses"),
            C::Transport(transport),
            C::Set(Model, "local".into()),
            C::Set(Destination, url),
        ] {
            app.connection(change)?;
        }
        for invalid in ["0", "3601"] {
            app.connection(C::Set(Timeout, invalid.into()))?;
            assert!(app.connection(C::Save).is_err());
        }
        app.connection(C::Set(Timeout, "1".into()))?;
        app.connection(C::Save)?;
        app.connection(C::Edit(0))?;
        app.connection(C::Save)?;
        app.connection(C::Apply(0))?;
        app.handle(Input::Compose("start".into()))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        server.join().unwrap()?;
        let id = app.active.deck[0].assistant;
        assert_eq!(app.active.card.answer.trim(), "Hello");
        assert!(
            app.active.card.label.contains("timeout"),
            "{}",
            app.active.card.label
        );
        assert!(app.db.run(move |h| h.db.effects(id))?.is_empty());
        let request = app
            .db
            .run(move |h| Ok(h.db.provenance(id)?.pop().unwrap()))?;
        assert_eq!(request.generation.unwrap().timeout_seconds, Some(1));
    }
    Ok(())
}

#[test]
fn preset_tool_names_keep_literal_arguments_and_reserve_disabled_names() -> Result<()> {
    use crate::tools::{Offer, sidequest, voice_effect};
    use prompts::Control::*;
    use serde_json::json;
    let mut app = Scratch::new()?;
    enable_quests(&mut app)?;
    let original = app.active.plan.revision;
    let key = "core/start_sidequest";
    for invalid in [
        "speak",
        "voice_fx",
        "contains spaces",
        "1_bad",
        "-bad",
        &"x".repeat(65),
    ] {
        app.handle(Input::Prompt(ToolName(key.into(), invalid.into())))?;
        assert!(app.handle(Input::Save).is_err());
        assert_eq!(app.active.plan.revision, original);
    }
    let set = |a: &mut Scratch, key: &str, name: &str| {
        a.handle(Input::Prompt(ToolName(key.into(), name.into())))
    };
    set(&mut app, key, "begin_Focus-1")?;
    set(&mut app, "core/voice_fx", "begin_Focus-1")?;
    assert!(app.handle(Input::Save).is_err());
    app.handle(Input::Prompt(ResetTool("core/voice_fx".into())))?;
    app.handle(Input::Save)?;
    let revised = app.active.plan.revision;
    let doc = app.db.run(move |h| h.db.inspect(revised))?;
    let frozen = Offer::freeze(&doc, true, vec![sidequest(), voice_effect()])?;
    let arg = json!({"name":"Walk","totalMsgs":6});
    assert!(frozen.accepts("begin_Focus-1", &arg));
    assert!(!frozen.accepts("start_sidequest", &arg));
    assert!(!frozen.accepts("begin_Focus-1", &json!({"name":"Walk","totalmsgs":6})));
    assert_eq!(
        frozen.definitions(false)[0]["function"]["name"],
        "begin_Focus-1"
    );
    assert_eq!(frozen.definitions(true)[0]["name"], "begin_Focus-1");
    assert_eq!(frozen.ledger().owners["begin_Focus-1"], crate::tools::QUEST);
    app.handle(Input::Prompt(ResetTool(key.into())))?;
    app.handle(Input::Save)?;
    let latest = Offer::freeze(&app.active.doc(), true, vec![sidequest()])?;
    assert!(latest.accepts("start_sidequest", &arg));
    assert!(!latest.accepts("begin_Focus-1", &arg));
    assert!(frozen.accepts("begin_Focus-1", &arg));
    Ok(())
}

#[test]
fn block_is_profile_wide_and_takes_precedence_over_preset_permissions() -> Result<()> {
    use crate::profile::Profile;
    use prompts::Control::{BlockTool, ToolName};
    let dir = tempfile::tempdir()?;
    let profile = Profile::parse(dir.path(), std::iter::empty(), false)?;
    let key = "core/start_sidequest";
    {
        let mut a = Scratch::profile(profile.clone())?;
        a.handle(Input::Prompt(BlockTool(key.into(), true)))?;
        enable_quests(&mut a)?;
        a.handle(Input::Prompt(ToolName(key.into(), "guidedSession".into())))?;
        a.handle(Input::Save)?;
    }
    let mut app = Scratch::profile(profile)?;
    for blocked in [true, false] {
        if !blocked {
            app.handle(Input::Prompt(BlockTool(key.into(), false)))?;
        }
        app.handle(Input::Script(true))?;
        app.handle(Input::Compose("Hello".into()))?;
        app.handle(Input::Send)?;
        drain(&mut app);
        let reply = app.active.deck[app.active.index].assistant;
        let offered = app.db.run(move |h| h.db.offered_tools(reply))?.unwrap();
        assert_eq!(offered.to_string().contains("guidedSession"), !blocked);
        assert!(offered.to_string().contains("speak"));
    }
    Ok(())
}

#[test]
fn cancelled_find_cannot_switch_calls_or_override_a_new_selection() -> Result<()> {
    let mut app = Scratch::new()?;
    let call = app.active.call;
    let items = app.db.run(move |h| {
        let mut ids = Vec::new();
        for _ in 0..160 {
            let id = h.db.append(
                call,
                Line {
                    role: Role::Assistant,
                    name: "Guide",
                    speaker: None,
                    text: "same words",
                    stamp: 0,
                },
            )?;
            ids.push(id);
        }
        Ok(ids)
    })?;
    app.refresh(items[159])?;
    app.handle(Input::Query("same words".into()))?;
    find_and_wait(&mut app, -1)?;
    assert_eq!(app.active.hit, Some(items[0]));
    assert_eq!(app.active.status, "Match 160 of 160");
    app.toggle_map();
    assert!(app.map.as_ref().is_some_and(map::View::loading));
    app.handle(Input::Stop)?;
    app.poll()?;
    assert!(app.map.is_none());
    open_map(&mut app)?;
    app.navigate(map::Action::Hit)?;
    app.navigate(map::Action::Jump)?;
    assert_eq!(app.active.hit, Some(items[159]));
    open_map(&mut app)?;
    for _ in 0..159 {
        app.navigate(map::Action::Hit)?;
    }
    app.navigate(map::Action::Jump)?;
    assert_eq!(app.active.hit, Some(items[0]));
    find_and_wait(&mut app, 1)?;
    assert_eq!(app.active.hit, Some(items[159]));
    app.handle(Input::Query("same".into()))?;
    app.handle(Input::Find(1))?;
    assert!(app.finder.pending());
    app.handle(Input::Page(-1))?;
    assert!(!app.finder.pending());
    app.poll()?;
    assert_eq!(app.active.index, 158);
    app.handle(Input::Find(-1))?;
    app.handle(Input::NewCall)?;
    assert!(!app.finder.pending());
    assert_ne!(app.active.call, call);
    app.poll()?;
    assert!(app.active.hit.is_none());
    assert!(app.active.deck.is_empty());
    Ok(())
}

#[test]
fn queue_keeps_raw_templates_and_observes_only_its_destination_on_admission() -> Result<()> {
    fn change(app: &mut Scratch, value: &str) -> Result<()> {
        let mut doc = app.active.doc();
        doc.variables.insert("room".into(), value.into());
        app.active.draft.open(doc, Some(1), None);
        app.handle(Input::Save)
    }
    let mut app = Scratch::new()?;
    change(&mut app, "original {{user}}")?;
    app.handle(Input::Compose("hello".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    let id = app.state.reply.unwrap();
    change(&mut app, "second")?;
    let template = "In {{room}} / {{tts.paused}}";
    app.handle(Input::Compose(template.into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Recall)?;
    assert_eq!(app.composed(), template);
    app.handle(Input::Send)?;
    app.handle(Input::Compose("separate draft".into()))?;
    app.handle(Input::Send)?;
    let provenance = app.db.run(move |h| h.db.provenance(id))?;
    assert_eq!(
        provenance.last().unwrap().steer.as_deref(),
        Some("In original {{user}} / true")
    );
    assert_eq!(app.composed(), "separate draft");
    app.handle(Input::Compose(template.into()))?;
    app.handle(Input::Send)?;
    change(&mut app, "automatic {{user}}")?;
    app.handle(Input::Pause)?;
    drain(&mut app);
    assert_eq!(app.active.deck.len(), 2);
    assert_eq!(app.active.card.user, "In automatic {{user}} / false");
    Ok(())
}

#[cfg(feature = "media")]
#[test]
fn model_browses_searches_plays_then_pauses_a_catalog_video() -> Result<()> {
    use connections::{Control, Field};
    use serde_json::json;
    use std::{io::Write, net::TcpListener};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("private-source");
    std::fs::create_dir_all(root.join("Sky"))?;
    let mut bytes = b"YUV4MPEG2 W32 H18 F1:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..16 {
        bytes.extend(b"FRAME\n");
        bytes.extend([90u8; 32 * 18 * 3 / 2]);
    }
    std::fs::write(root.join("Sky").join("Stars.y4m"), bytes)?;
    let socket = TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/responses", socket.local_addr()?);
    let mut app = Scratch::new()?;
    let scan = crate::player::library::scan(root)?;
    app.db.run(move |h| {
        h.configure_media(
            h.player
                .enabled()
                .with(crate::player::Member::Library, true),
        )?;
        h.player.library.replace(&mut h.db, Some(scan))
    })?;
    for c in [
        Control::Set(Field::Provider, "private".into()),
        Control::Set(Field::Model, "local".into()),
        Control::Set(Field::Destination, url),
        Control::Save,
        Control::Apply(0),
    ] {
        app.connection(c)?;
    }
    for key in [
        "official.library/browse_collection",
        "official.library/search_collection",
        "official.library/play_video",
        "core/video_controls",
    ] {
        app.handle(Input::Prompt(prompts::Control::Allow(key.into(), true)))?;
    }
    app.handle(Input::Save)?;
    let handle = std::thread::spawn(move || -> std::io::Result<()> {
        for (i, (name, args, expected)) in [
            ("browse_collection", json!({}), ""),
            ("search_collection", json!({"query":"star"}), "Folder /Sky"),
            ("play_video", json!({"id":1}), "Stars.y4m"),
            (
                "video_controls",
                json!({"command":"pause"}),
                "Playback started",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let mut c = fixture_connection(&socket);
            c.set_read_timeout(Some(Duration::from_secs(5)))?;
            let body = http_request(&mut c)?;
            let wire = body["messages"].to_string();
            assert!(wire.contains(expected), "{wire}");
            assert!(!wire.contains("private-source"));
            assert!(body["tools"].to_string().contains(name));
            assert!(!body["tools"].to_string().contains("play_audio"));
            let payload=json!({"model":"local","choices":[{"message":{"tool_calls":[{"type":"function","id":format!("step{i}"),"function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]}).to_string();
            write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            )?;
        }
        Ok(())
    });
    app.handle(Input::Compose("Find stars and pause the video.".into()))?;
    app.handle(Input::Send)?;
    drain(&mut app);
    assert_eq!(
        app.state.media.decks[0].labels.first().map(String::as_str),
        Some("Stars.y4m"),
        "{}",
        app.active.status
    );
    assert!(!app.state.media.decks[0].running);
    handle.join().unwrap()?;
    Ok(())
}
