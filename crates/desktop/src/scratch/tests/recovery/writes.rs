//! Deny OS writes to a synthetic Windows WAL. SQLite, the controller,
//! caption lane and UI still run on their normal threads.
use super::*;
use crate::block_writes;

fn until(app: &mut Scratch, check: impl Fn(&Scratch) -> bool) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(6);
    loop {
        app.backups.poll();
        app.poll()?;
        if check(app) {
            return Ok(());
        }
        assert!(
            Instant::now() < end,
            "{:?} {:?} {} {}",
            app.state.active,
            app.state.notice,
            app.active.status,
            app.active.card.answer
        );
        std::thread::sleep(Duration::from_millis(6));
    }
}

fn profile() -> Result<(tempfile::TempDir, Profile, Scratch)> {
    let temp = tempfile::tempdir()?;
    let profile = Profile::parse(temp.path(), std::iter::empty(), false)?;
    let mut app = Scratch::profile(profile.clone())?;
    app.handle(Input::Script(true))?;
    app.handle(Input::Compose("Please continue".into()))?;
    app.handle(Input::Send)?;
    Ok((temp, profile, app))
}

#[test]
fn a_failed_history_move_leaves_the_display_and_commands_on_the_same_reply() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = Profile::parse(temp.path(), std::iter::empty(), false)?;
    let mut app = Scratch::profile(profile.clone())?;
    let (first, last) = prior_replies(&mut app)?;
    let call = app.active.call;
    until(&mut app, |a| !a.backups.running())?;
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    assert!(app.handle(Input::Page(-1)).is_err());
    drop(lock);
    assert_eq!(app.active.deck[app.active.index].assistant, last);
    assert_eq!(app.active.card.answer, "Still there?");
    assert_eq!(app.db.selected(call)?, Some(last));
    app.handle(Input::Page(-1))?;
    assert_eq!(app.active.deck[app.active.index].assistant, first);
    assert_eq!(app.db.selected(call)?, Some(first));
    Ok(())
}

#[test]
fn paging_back_to_a_stopped_reply_keeps_its_own_preview_while_saving() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = Profile::parse(temp.path(), std::iter::empty(), false)?;
    let mut app = Scratch::profile(profile.clone())?;
    prior_replies(&mut app)?;
    app.handle(Input::Script(true))?;
    app.handle(Input::Compose("Please continue".into()))?;
    app.handle(Input::Send)?;
    until(&mut app, |a| {
        !a.state.caption.is_empty() && !a.backups.running()
    })?;
    app.handle(Input::Pause)?;
    let reply = app.state.reply.unwrap();
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    app.handle(Input::Stop)?;
    assert!(app.state.unsaved_reply.is_some());
    let answer = app.active.card.answer.clone();
    drop(lock);
    // Paging writes are possible again before the retry is published.
    app.handle(Input::Page(-1))?;
    assert_eq!(app.active.card.answer, "Still there?");
    app.handle(Input::Page(1))?;
    let card = &app.active.card;
    assert_eq!(card.answer, answer);
    assert_eq!(card.user, "Please continue");
    assert_eq!(card.alternatives[card.position], reply);
    until(&mut app, |a| !a.state.saving)?;
    assert_eq!(app.active.card.answer, answer);
    Ok(())
}

#[test]
fn a_summary_save_retries_only_the_receipt_and_preserves_the_right_draft() -> Result<()> {
    use review::Action::*;
    use std::{io::Write, net::TcpListener};
    for cancel in [false, true] {
        let temp = tempfile::tempdir()?;
        let profile = Profile::parse(temp.path(), std::iter::empty(), false)?;
        let mut app = Scratch::profile(profile.clone())?;
        let call = app.active.call;
        prior_replies(&mut app)?;
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        app.handle(Input::Model("summary".into()))?;
        app.handle(Input::Endpoint(format!(
            "http://{}/responses",
            listener.local_addr()?
        )))?;
        app.handle(Input::Local)?;
        app.review(Open(Target::Entry))?;
        edit_review(&mut app, "original draft")?;
        app.review(Generate)?;
        let mut socket = fixture_connection(&listener);
        http_request(&mut socket)?;
        let delta = serde_json::json!({"model":"actual","usage":{"total_tokens":21,"cost":0.02},"choices":[{"delta":{"content":"new draft"}}]});
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\n"
        )?;
        socket.flush()?;
        until(&mut app, |a| {
            !a.backups.running() && a.active.review.as_ref().unwrap().preview() == Some("new draft")
        })?;
        let lock = block_writes(&profile.path.join("call.sqlite"))?;
        if cancel {
            app.handle(Input::Stop)?;
        } else {
            let done = serde_json::json!({"choices":[{"delta":{},"finish_reason":"stop"}]});
            write!(socket, "data: {done}\n\ndata: [DONE]\n\n")?;
        }
        drop(socket);
        until(&mut app, |a| !a.running())?;
        assert!(app.state.saving && app.poll_interval().is_some());
        assert!(app.review(Generate).is_err());
        drop(lock);
        until(&mut app, |a| !a.state.saving)?;
        let receipts = app.db.run(move |h| h.db.summary_receipts(call, None))?;
        assert_eq!(receipts.len(), 1);
        let receipt = &receipts[0];
        assert_eq!(
            receipt.state,
            if cancel { "interrupted" } else { "complete" }
        );
        assert_eq!(receipt.model.as_deref(), Some("actual"));
        assert_eq!(receipt.usage.as_ref().unwrap()["total_tokens"], 21);
        assert_eq!(
            receipt.charge,
            Some(h_call::generation::Charge::Reported { value: 0.02 })
        );
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        app.review(Save)?;
        let child = app.active.call;
        assert_eq!(
            app.db.run(move |h| h.db.entry(child))?.summary.as_deref(),
            Some(if cancel {
                "original draft"
            } else {
                "new draft"
            })
        );
    }
    Ok(())
}

#[test]
fn a_checkpoint_then_a_terminal_can_fail_and_retry_without_resending() -> Result<()> {
    let (_temp, profile, mut app) = profile()?;
    let active = app.state.active;
    let id = app.state.reply.unwrap();
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    until(&mut app, |a| {
        a.state.notice.is_some_and(|s| s.contains("checkpoint"))
    })?;
    assert_eq!(app.state.active, active);
    let shown = app.state.caption.clone();
    assert!(!shown.is_empty());
    until(&mut app, |a| a.state.saving)?;
    assert_eq!(app.state.active, active);
    assert!(app.state.caption.starts_with(shown.as_ref()));
    app.handle(Input::HoldDialogue)?;
    assert!(app.state.dialogue_held);
    drop(lock);
    until(&mut app, |a| !a.state.saving)?;
    assert_eq!(app.state.active, active);
    app.handle(Input::HoldDialogue)?;
    until(&mut app, |a| !a.running())?;
    assert_eq!(app.active.card.answer, "What would you like to talk about?");
    drop(app);
    let db = profile.open()?;
    assert_eq!(db.provenance(id)?.len(), 1);
    let speech = db.effects(id)?;
    assert_eq!(speech.len(), 1);
    assert_eq!(speech[0].state, "presented");
    Ok(())
}

#[test]
#[ignore = "holds the synthetic Windows WAL for a real ten-second retry interval"]
fn persistent_save_failure_surfaces_the_error_keeps_the_draft_and_recovers() -> Result<()> {
    let (_temp, profile, mut app) = profile()?;
    app.handle(Input::Pause)?;
    until(&mut app, |a| !a.backups.running())?;
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    let requested = Instant::now();
    app.handle(Input::Stop)?;
    until(&mut app, |a| a.state.saving)?;
    assert!(
        app.state
            .storage_status()
            .unwrap()
            .starts_with("Waiting for storage")
    );
    let call = app.active.call;
    let cause = app
        .db
        .run(move |h| h.db.save_composer(call, "blocked"))
        .unwrap_err();
    app.handle(Input::Compose("unsent".into()))?;
    let mut reader = reader::Reader::default();
    reader.start();
    reader.tree(&app, None);
    loop {
        app.tick();
        let alert = app.state.storage_status().expect("dropped the failed save");
        if alert.contains("restart H-next") {
            assert!(requested.elapsed() >= Duration::from_secs(10));
            assert!(alert.contains(&cause.to_string()), "{alert}");
            assert_eq!(app.panel_status(), alert);
            assert!(reader.tree(&app, None).nodes.iter().any(|(_, n)| {
                n.value() == Some(alert) && n.live() == Some(accesskit::Live::Polite)
            }));
            break;
        }
        assert!(requested.elapsed() < Duration::from_secs(14), "{alert}");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(app.handle(Input::Send).is_err());
    assert_eq!(app.composed(), "unsent");
    assert!(!app.running());
    drop(lock);
    // Opening the editor freezes the conversation view. It must not
    // leave the restart warning on screen once the retry succeeds.
    app.handle(Input::Review(review::Action::Open(Target::User)))?;
    assert!(app.active.review.is_some());
    until(&mut app, |a| a.state.storage_status().is_none())?;
    app.handle(Input::Review(review::Action::Cancel))?;
    assert_eq!(app.composed(), "unsent");
    app.handle(Input::Send)?;
    assert!(app.running());
    Ok(())
}

#[test]
fn failed_stop_silences_and_restores_the_ticket_once_before_the_disk_recovers() -> Result<()> {
    for urgent in [false, true] {
        let (_temp, profile, mut app) = profile()?;
        let call = app.active.call;
        let reply = app.state.reply.unwrap();
        app.handle(Input::Compose("unsent".into()))?;
        app.active
            .files
            .push(("image/png".into(), b"fixture".to_vec()));
        app.handle(Input::Send)?;
        app.handle(Input::Compose("draft".into()))?;
        app.persist_composer()?;
        until(&mut app, |a| {
            !a.state.caption.is_empty() && !a.backups.running()
        })?;
        app.handle(Input::Pause)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.db.run(move |h| h.db.effects(reply))?.is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let lock = block_writes(&profile.path.join("call.sqlite"))?;
        let requested = Instant::now();
        if urgent {
            app.db.stops().turn();
        } else {
            app.handle(Input::Stop)?;
        }
        until(&mut app, |a| !a.running() && !a.queued() && a.state.saving)?;
        // Catch multi-second SQLite / Windows VFS retry sleeps. Callback
        // latency itself is tested separately with a deterministic clock.
        assert!(requested.elapsed() < Duration::from_secs(1));
        assert!(!app.state.paused && !app.state.speaking);
        assert_eq!(app.composed(), "unsent draft");
        assert_eq!(app.active.files.len(), 1);
        assert_eq!(app.active.card.answer, "What would you like to talk about?");
        for action in [
            app.handle(Input::Review(review::Action::Open(Target::Reply))),
            app.request_reply_delete(reply),
            app.handle(Input::Replay),
        ] {
            assert!(matches!(
                action,
                Err(Error::Invalid("Wait for this reply to save"))
            ));
        }
        assert!(app.active.review.is_none());
        assert!(app.handle(Input::Send).is_err());
        assert_eq!(app.composed(), "unsent draft");
        drop(lock);
        until(&mut app, |a| !a.state.saving)?;
        assert_eq!(app.active.card.answer, "What would you like to talk about?");
        app.handle(Input::Review(review::Action::Open(Target::Reply)))?;
        assert!(app.active.review.is_some());
        drop(app);
        let db = profile.open()?;
        assert_eq!(db.call_state(call)?.draft, "unsent draft");
        assert_eq!(db.composer_files(call)?.len(), 1);
        assert_eq!(db.effects(reply)?[0].state, "cancelled");
        assert_eq!(db.provenance(reply)?.len(), 1);
    }
    Ok(())
}

#[test]
fn closing_with_a_locked_wal_cannot_revive_an_aborted_turn_or_autosend_its_queue() -> Result<()> {
    let (_temp, profile, mut app) = profile()?;
    let call = app.active.call;
    let reply = app.state.reply.unwrap();
    app.handle(Input::Compose("not sent".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    until(&mut app, |a| !a.backups.running())?;
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    let closing = Instant::now();
    let (stopped, cleared) = app.db.run(|h| {
        let failed = h.leave().is_err();
        Ok((failed, !h.snapshot_busy()))
    })?;
    assert!(stopped && cleared);
    assert!(app.db.snapshot().saving);
    // Keep the failure in place throughout final teardown.
    drop(app);
    assert!(closing.elapsed() < Duration::from_secs(1));
    drop(lock);
    let db = profile.open()?;
    assert_eq!(db.call_state(call)?.draft, "not sent");
    assert!(
        db.effects(reply)?
            .iter()
            .all(|e| e.state != "proposed" && e.state != "dispatched")
    );
    assert_ne!(db.attribution(reply)?.unwrap().state, "running");
    assert_eq!(db.deck(call)?.len(), 1);
    Ok(())
}

#[test]
fn a_failed_steer_returns_unexpanded_text_and_files_once() -> Result<()> {
    let (_temp, profile, mut app) = profile()?;
    let call = app.active.call;
    let reply = app.state.reply.unwrap();
    app.handle(Input::Pause)?;
    app.handle(Input::Compose("Wait {{user}}".into()))?;
    app.active.files.push(("image/png".into(), vec![1, 2, 3]));
    app.handle(Input::Send)?;
    app.handle(Input::Compose("later".into()))?;
    app.persist_composer()?;
    until(&mut app, |a| !a.backups.running())?;
    let lock = block_writes(&profile.path.join("call.sqlite"))?;
    assert!(app.handle(Input::Send).is_err());
    until(&mut app, |a| !a.running() && !a.queued() && a.state.saving)?;
    assert_eq!(app.composed(), "Wait {{user}} later");
    assert_eq!(app.active.files.len(), 1);
    drop(lock);
    until(&mut app, |a| !a.state.saving)?;
    drop(app);
    let db = profile.open()?;
    assert_eq!(db.call_state(call)?.draft, "Wait {{user}} later");
    assert_eq!(db.composer_files(call)?.len(), 1);
    assert_eq!(db.provenance(reply)?.len(), 1);
    Ok(())
}
