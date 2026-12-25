use h_call::{playback::*, prompt::*, store::*};
use serde_json::json;
#[test]
fn verified_snapshot_omits_cache_survives_loss_and_does_not_replace() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("origin.sqlite");
    let snapshot = root.path().join("backup.sqlite");
    let restored = root.path().join("restored.sqlite");
    let mut db = Store::create(&path)?;
    let preset = db.new_preset("one")?;
    let rev = db.revise(
        preset,
        &Preset {
            blocks: vec![Block::new(
                1,
                "history",
                Kind::History {
                    welcome: "hello".into(),
                },
            )],
            ..Default::default()
        },
    )?;
    let call = db.new_call("test")?;
    db.bind(
        call,
        &Plan {
            revision: rev,
            route: Route {
                transport: Transport::Auto,
                websocket: false,
                provider: "local".into(),
                protocol: "chat".into(),
                endpoint: "http://127.0.0.1/".parse().unwrap(),
                model: "model".into(),
            },
            speaker: "char".into(),
            display: "Guide".into(),
        },
    )?;
    let reply = db.append(
        call,
        Line {
            role: Role::Assistant,
            speaker: Some("id"),
            name: "Guide",
            text: "original wording",
            stamp: 1,
        },
    )?;
    let file = db.attach(reply, "image/png", b"fixture")?;
    let child = db.launch(reply, "child")?;
    db.save_entry(child, "Entry")?;
    let state = CallState {
        draft: "unsent".into(),
        tags: ["foo".into()].into(),
        variables: [("a".into(), "b".into())].into(),
        expiry: 10,
    };
    db.save_call_state(call, &state)?;
    db.prefer("active_call", &call)?;
    db.prefer("speech", &true)?;
    db.prefer(
        "voice",
        &json!({
            "enabled": true, "dictation": true, "autoplay": true,
            "aliases":"SQL=sequel","voice":"chosen","cache":false,
            "endpoint":"must not be trusted", "future_authorization":true,
        }),
    )?;
    db.prefer("muted", &true)?;
    db.prefer("caption_hidden", &true)?;
    db.prefer("blocked_tools", &["core/voice_fx"])?;
    db.prefer("summary/1/return", &"Make a short checkpoint.")?;
    db.prefer("connections", &"must not be reauthorized")?;
    let key = Synthesis {
        provider: "elevenlabs".into(),
        model: "example".into(),
        voice: "id".into(),
        parameters: json!({}),
        transformed: "fixture".into(),
        continuity: json!(null),
    };
    db.cache_speech(
        &key,
        &Recording {
            pcm: vec![0; 32],
            alignment: vec![],
        },
        1000,
    )?;
    let mut rules = h_call::rewrite::Rules::default();
    rules.send.pattern = "redact".to_owned();
    rules.send.replacement = "omitted".to_owned();
    rules.show_directions = true;
    rules.save(&mut db)?;
    let reader = db.reader()?;
    assert!(matches!(
        reader.backup(&snapshot, || true),
        Err(Error::Cancelled)
    ));
    assert!(!snapshot.exists());
    reader.backup(&snapshot, || false)?;
    let original = std::fs::read(&snapshot)?;
    Reader::verify_snapshot(&snapshot)?;
    assert_eq!(std::fs::read(&snapshot)?, original);
    assert!(reader.backup(&snapshot, || false).is_err());
    assert!(Reader::restore(&snapshot, &path).is_err());
    assert!(db.cached_speech(&key)?.is_some());
    db.edit(reply, "more recent wording")?;
    assert!(db.delete_call(call, false).is_err());
    db.delete_call(call, true)?;
    assert!(db.calls()?.is_empty());
    drop(db);
    std::fs::remove_file(&path)?;
    Reader::restore(&snapshot, &restored)?;
    let db = Store::reopen(&restored)?;
    assert_eq!(db.search("original", None)?, vec![reply]);
    assert_eq!(db.calls()?.len(), 2);
    assert_eq!(db.enter(call)?, child);
    assert_eq!(db.entry(child)?.summary.as_deref(), Some("Entry"));
    assert_eq!(db.setup(child)?.unwrap().plan.revision, rev);
    assert_eq!(db.attachments(reply)?, vec![file]);
    assert_eq!(db.call_state(call)?, state);
    assert!(db.cached_speech(&key)?.is_none());
    assert_eq!(db.speech_usage()?, (0, 0));
    assert_eq!(h_call::rewrite::Rules::load(&db)?, rules);
    assert_eq!(db.preference::<Id>("active_call")?, Some(call));
    assert_eq!(db.preference::<bool>("speech")?, None);
    assert_eq!(
        db.preference::<serde_json::Value>("voice")?,
        Some(json!({
            "enabled":false,"dictation":false,"autoplay":false,
            "aliases":"SQL=sequel","voice":"chosen","cache":false,
        }))
    );
    assert_eq!(db.preference::<bool>("muted")?, Some(true));
    assert_eq!(db.preference::<bool>("caption_hidden")?, Some(true));
    assert_eq!(
        db.preference::<Vec<String>>("blocked_tools")?.unwrap(),
        ["core/voice_fx"]
    );
    assert_eq!(db.preference::<String>("connections")?, None);
    assert_eq!(
        db.preference::<String>("summary/1/return")?.as_deref(),
        Some("Make a short checkpoint.")
    );
    Ok(())
}
#[test]
fn reject_wrong_or_truncated_backups_without_publishing_a_profile() -> Result<()> {
    let root = tempfile::tempdir()?;
    let bad = root.path().join("invalid");
    let dst = root.path().join("new");
    std::fs::write(&bad, b"SQLite format 3\0")?;
    assert!(Reader::restore(&bad, &dst).is_err());
    assert!(!dst.exists());
    let conn = rusqlite::Connection::open(root.path().join("other"))?;
    conn.execute_batch("CREATE TABLE unrelated(foo);")?;
    drop(conn);
    assert!(Reader::restore(&root.path().join("other"), &dst).is_err());
    assert!(!dst.exists());
    Ok(())
}

#[test]
fn migrate_v9_cache_and_account_unicode_refresh_eviction_and_clear() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("native.sqlite");
    let conn = rusqlite::Connection::open(&path)?;
    for part in [
        include_str!("../src/store/schema.sql"),
        include_str!("../src/store/v3.sql"),
        include_str!("../src/store/v4.sql"),
        include_str!("../src/store/v5.sql"),
        include_str!("../src/store/v6.sql"),
        include_str!("../src/store/v7.sql"),
        include_str!("../src/store/v8.sql"),
        include_str!("../src/store/v9.sql"),
    ] {
        conn.execute_batch(part)?;
    }
    let mut key = Synthesis {
        provider: "elevenlabs".into(),
        voice: "v".into(),
        model: "m".into(),
        parameters: json!({}),
        transformed: "話そう 😊".into(),
        continuity: json!("continuity"),
    };
    let data = Recording {
        pcm: vec![0; 6400],
        alignment: vec![],
    };
    let identity = serde_json::to_string(&key).unwrap();
    let entry = identity.len() + data.pcm.len() + 2;
    conn.execute(
        "INSERT INTO speech_cache(inputs,pcm,alignment) VALUES(?,?, '[]')",
        rusqlite::params![identity, data.pcm],
    )?;
    drop(conn);
    let mut db = Store::reopen(&path)?;
    assert_eq!(db.speech_usage()?, (1, entry as u64));
    assert_eq!(db.cached_speech(&key)?, Some(data.clone()));
    let old = key.clone();
    for v in ["a", "b", "c", "b", "d"] {
        key.voice = v.into();
        assert!(db.cache_speech(&key, &data, entry * 2)?);
        assert_eq!(db.speech_usage()?, (2, (entry * 2) as u64));
    }
    assert!(db.cached_speech(&old)?.is_none());
    key.voice = "b".into();
    assert!(db.cached_speech(&key)?.is_some());
    assert!(!db.cache_speech(&old, &data, entry - 1)?);
    assert_eq!(db.speech_usage()?, (2, (entry * 2) as u64));
    db.clear_speech_cache()?;
    assert_eq!(db.speech_usage()?, (0, 0));
    Ok(())
}

#[test]
fn reopening_after_a_return_uses_quest_state_even_if_the_window_hadnt_switched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("side.sqlite");
    let mut db = Store::create(&path)?;
    let main = db.new_call("main")?;
    let anchor = |db: &mut Store, text| {
        db.append(
            main,
            Line {
                role: Role::Assistant,
                speaker: Some("speaker"),
                name: "Speaker",
                text,
                stamp: 1,
            },
        )
    };
    let a = anchor(&mut db, "go")?;
    let child = db.launch(a, "child")?;
    db.prefer("active_call", &child)?;
    assert_eq!(db.resume_call()?, Some(child));
    db.transition(child, QuestState::Paused, Some("held"))?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    assert_eq!(db.resume_call()?, Some(main));
    db.transition(child, QuestState::Active, None)?;
    db.transition(child, QuestState::Ended, Some("finished"))?;
    assert_eq!(db.resume_call()?, Some(main));
    let b = anchor(&mut db, "another")?;
    let second = db.launch(b, "second")?;
    assert_eq!(db.resume_call()?, Some(second));
    Ok(())
}
