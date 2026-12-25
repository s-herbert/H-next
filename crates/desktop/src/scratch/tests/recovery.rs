//! Start a second test executable with an isolated empty profile, no vault,
//! offline replies and no devices. Exit without any Rust destructor running.
use super::*;
use crate::profile::Profile;
use std::{fs, process::Command};

#[test]
fn interrupted_desktop_returns_queue_only_as_a_draft() -> Result<()> {
    const CHILD: &str = "H_NEXT_QUEUE_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let root = std::env::current_dir()?;
        assert!(
            root.canonicalize()?
                .starts_with(std::env::temp_dir().canonicalize()?)
        );
        fs::create_dir(root.join("queue-proof"))?;
        let profile = Profile::parse(&root.join("queue-proof"), std::iter::empty(), false)?;
        let mut app = Scratch::profile(profile)?;
        app.handle(Input::Script(true))?;
        app.handle(Input::Compose("original".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Pause)?;
        app.handle(Input::Compose("unsent 🌊".into()))?;
        app.active
            .files
            .push(("image/png".into(), b"fixture 1".to_vec()));
        app.active
            .files
            .push(("image/jpeg".into(), b"fixture 2".to_vec()));
        app.handle(Input::Send)?;
        assert!(app.queued());
        // A file staged after queuing is unrelated. Removing it must not
        // remove the first image from the accepted queue.
        app.active
            .files
            .push(("image/png".into(), b"private".to_vec()));
        app.handle(Input::Files(files::Action::Remove(0)))?;
        app.handle(Input::Compose("and some more".into()))?;
        app.persist_composer()?;
        app.handle(Input::CaptionSize(61))?;
        let until = Instant::now() + Duration::from_secs(10);
        while app.backups.running() {
            app.tick();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        fs::write(root.join("ready"), [])?;
        while !root.join("release").is_file() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        std::process::exit(0);
    }
    let temp = tempfile::tempdir()?;
    let mut command = Command::new(std::env::current_exe()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .current_dir(temp.path())
        .args([
            "--exact",
            "scratch::tests::recovery::interrupted_desktop_returns_queue_only_as_a_draft",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .spawn()?;
    let until = Instant::now() + Duration::from_secs(15);
    while !temp.path().join("ready").is_file() {
        assert!(
            child.try_wait()?.is_none(),
            "isolated host exited before initializing"
        );
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    let root = temp.path().join("queue-proof");
    let profile = Profile::parse(&root, std::iter::empty(), false)?;
    assert!(matches!(
        profile.open(),
        Err(Error::Invalid("profile is already open"))
    ));
    fs::write(temp.path().join("release"), [])?;
    assert!(child.wait()?.success());
    let mut app = Scratch::profile(profile.clone())?;
    assert!(!app.queued() && !app.state.busy());
    assert_eq!(app.size, 61);
    assert_eq!(app.active.deck.len(), 1);
    assert_eq!(app.active.card.user, "original");
    assert!(app.active.card.label.contains("interrupted"));
    assert_eq!(app.composed(), "unsent 🌊 and some more");
    assert_eq!(app.active.files.len(), 2);
    assert_eq!(app.active.files[0].1, b"fixture 1");
    assert_eq!(app.active.files[1].1, b"fixture 2");
    app.handle(Input::Files(files::Action::Remove(0)))?;
    drop(app);
    let mut app = Scratch::profile(profile.clone())?;
    assert_eq!(app.active.files.len(), 1);
    assert_eq!(app.active.files[0].1, b"fixture 2");
    assert_eq!(app.composed(), "unsent 🌊 and some more");
    app.handle(Input::Send)?;
    app.handle(Input::Stop)?;
    drop(app);
    let app = Scratch::profile(profile)?;
    assert!(!app.queued() && !app.state.busy());
    assert!(app.composed().is_empty() && app.active.files.is_empty());
    assert_eq!(app.active.deck.len(), 2);
    assert_eq!(app.active.card.user, "unsent 🌊 and some more");
    Ok(())
}

#[test]
fn automatic_and_steered_sends_clear_only_the_submitted_input() -> Result<()> {
    for steer in [false, true] {
        let dir = tempfile::tempdir()?;
        let profile = Profile::parse(dir.path(), std::iter::empty(), false)?;
        let mut app = Scratch::profile(profile.clone())?;
        app.handle(Input::Script(false))?;
        app.handle(Input::Compose("first".into()))?;
        app.handle(Input::Send)?;
        app.handle(Input::Pause)?;
        app.handle(Input::Compose("queued".into()))?;
        app.active.files.push(("image/png".into(), vec![1, 2, 3]));
        app.handle(Input::Send)?;
        app.handle(Input::Compose("later".into()))?;
        app.persist_composer()?;
        if steer {
            app.handle(Input::Send)?;
        }
        app.handle(Input::Pause)?;
        drain(&mut app);
        drop(app);
        let app = Scratch::profile(profile)?;
        assert_eq!(app.composed(), "later");
        assert!(app.active.files.is_empty());
        assert_eq!(app.active.deck.len(), if steer { 1 } else { 2 });
    }
    Ok(())
}

#[test]
fn switching_discards_reloadable_data_but_keeps_drafts_and_exact_selection() -> Result<()> {
    let mut app = Scratch::new()?;
    let first = app.active.call;
    app.handle(Input::Setup)?;
    replace_prompt(&mut app, "editing a private draft")?;
    app.handle(Input::Edit(Action::SelectAll))?;
    app.handle(Input::Setup)?;
    app.handle(Input::Compose("here".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Pause)?;
    app.handle(Input::Compose("queued".into()))?;
    app.active
        .files
        .push(("image/png".into(), vec![0; 256 * 1024]));
    app.handle(Input::Send)?;
    app.active.files.push(("image/png".into(), vec![1, 2, 3]));
    app.handle(Input::Compose("still typing".into()))?;
    app.handle(Input::NewCall)?;
    let parked = app.parked[&first].edits.as_ref().unwrap();
    assert!(parked.deck.capacity() == 0 && parked.card.answer.capacity() == 0);
    assert_eq!(parked.files.len(), 1);
    assert_eq!(parked.files[0].1, [1, 2, 3]);
    let second = app.active.call;
    for i in 0..36 {
        let call = app.active.call;
        let stamp = i * 10;
        let id = app.db.run(move |h| {
            let mut head = 0;
            for turn in 0..2 {
                for role in [Role::User, Role::Assistant] {
                    let body = if role == Role::User {
                        format!("  spaced   {turn}  {}", "ó".repeat(150))
                    } else {
                        "x".repeat(8 * 1024)
                    };
                    let id = h.db.append(
                        call,
                        Line {
                            role,
                            name: "fixture",
                            speaker: None,
                            text: &body,
                            stamp: stamp + turn,
                        },
                    )?;
                    if turn == 0 && role == Role::Assistant {
                        head = id
                    }
                }
            }
            h.db.select(call, head)?;
            Ok(head)
        })?;
        app.refresh(id)?;
        assert_eq!(app.active.index, 0);
        assert_eq!(app.active.card.user.chars().count(), 81);
        app.handle(Input::NewCall)?;
        assert!(app.parked[&call].edits.is_none());
    }
    assert_eq!(app.parked.values().filter(|p| p.edits.is_some()).count(), 1);
    app.handle(Input::Switch)?;
    assert_eq!(app.active.call, first);
    assert_eq!(app.composed(), "queued still typing");
    assert_eq!(
        app.active.draft.content.selection().as_deref(),
        Some("editing a private draft")
    );
    assert_eq!(app.active.files.len(), 2);
    assert_eq!(app.active.files[0].1.len(), 256 * 1024);
    assert_eq!(app.active.files[1].1, [1, 2, 3]);
    assert!(app.active.card.label.contains("interrupted"));
    app.handle(Input::Switch)?;
    assert_eq!(app.active.call, second);
    assert_eq!(app.active.index, 0);
    assert_eq!(app.active.deck.len(), 2);
    assert!(app.active.card.user.starts_with("spaced 0"));
    app.handle(Input::Page(1))?;
    assert!(app.active.card.user.starts_with("spaced 1"));
    Ok(())
}

#[test]
fn recovery_controls_reach_the_paused_turn_behind_a_form() -> Result<()> {
    let mut app = Scratch::new()?;
    app.handle(Input::Compose("a call".into()))?;
    app.handle(Input::Send)?;
    app.handle(Input::Setup)?;
    app.pause_from_recovery();
    assert_eq!(app.recovery_text(), ("", true));
    let reply = app.state.reply.unwrap();
    app.stop_from_recovery();
    drain(&mut app);
    assert_eq!(
        app.db.run(move |h| h.db.provenance(reply))?[0].state,
        "interrupted"
    );
    Ok(())
}

#[cfg(feature = "media")]
#[test]
fn erase_call_with_live_deck_before_returning_to_the_previous_draft() -> Result<()> {
    use files::Action::*;
    let mut app = Scratch::new()?;
    let original = app.active.call;
    app.handle(Input::Compose("private".into()))?;
    app.handle(Input::NewCall)?;
    let remove = app.active.call;
    let dir = tempfile::tempdir()?;
    let movie = dir.path().join("disposable.y4m");
    let mut data = b"YUV4MPEG2 W32 H18 F2:1 Ip A1:1 C420jpeg\n".to_vec();
    for _ in 0..24 {
        data.extend(b"FRAME\n");
        data.extend([90u8; 32 * 18 * 3 / 2]);
    }
    fs::write(&movie, data)?;
    app.dropped(movie);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.state.media.picture.is_none() {
        app.poll()?;
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let epoch = app.state.media.epoch;
    app.handle(Input::Files(Open))?;
    app.handle(Input::Files(Delete(true)))?;
    app.handle(Input::Files(Confirm))?;
    assert_eq!(app.active.call, original);
    assert_eq!(app.active.composer.text(), "private");
    assert!(!app.parked.contains_key(&remove));
    assert!(app.db.run(move |h| h.db.locate(remove)).is_err());
    assert!(app.db.run(move |h| h.valid_frame(remove, epoch)).is_err());
    assert!(!app.state.media.active && app.state.media.picture.is_none());
    Ok(())
}

#[cfg(windows)]
mod writes;
