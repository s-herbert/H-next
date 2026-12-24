use super::*;

// Start with v2 data, including one unfinished turn and a paused sidequest.
// The missing route, block and prompt options must retain safe defaults.
fn old(path: &Path, version: i64) -> Result<()> {
    let db = Connection::open(path)?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(r#"
    INSERT INTO conversation(title) VALUES ('parent'),('child');
    INSERT INTO message(conversation,parent,role,name,body,stamp) VALUES
        (1,NULL,'user','Guest','first',1),
        (1,1,'assistant','Guide','a useful fragment',2),
        (1,2,'user','Guest','discarded',3);
    UPDATE message SET hidden=1 WHERE id=3;
    UPDATE conversation SET selected=2 WHERE id=1;
    INSERT INTO sidequest(main,anchor,child,status) VALUES(1,2,2,'paused');
    INSERT INTO preset(name) VALUES('legacy');
    INSERT INTO revision(preset,document) VALUES(1,'{"local_only":true,"variables":{},"blocks":[{"id":1,"name":"Stack","enabled":true,"kind":{"History":{"welcome":"hello"}},"require":[],"exclude":[]}]}');
    INSERT INTO binding(conversation,revision,route,speaker,display) VALUES(1,1,'{"provider":"local","protocol":"chat","model":"fixture","endpoint":"http://127.0.0.1:9"}','fixture','Guide');
    INSERT INTO turn(reply,revision,route) SELECT 2,1,route FROM binding;
    INSERT INTO request(turn,body) VALUES(1,'a useful fragment');
    INSERT INTO effect(request,external_id,owner,name,arguments,state) VALUES
        (1,'old',3,'first_tool','{"TrackID":9}','dispatched'),
        (1,'next',3,'later_tool','{}','proposed');
    INSERT INTO attachment(mime,bytes) VALUES('image/png',X'00000000');
    INSERT INTO attached(message,attachment) VALUES(1,1);
    "#)?;
    for sql in &MIGRATIONS[..(version - 2) as usize] {
        db.execute_batch(sql)?;
    }
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        version
    );
    Ok(())
}

#[test]
fn every_native_profile_upgrades_with_no_reexecution_or_lost_history() -> Result<()> {
    let root = tempfile::tempdir()?;
    for version in 2..VERSION {
        let path = root.path().join(format!("{version}.sqlite"));
        old(&path, version)?;
        for _ in 0..2 {
            let db = Store::reopen(&path)?;
            assert_eq!(db.selected(1)?, Some(2));
            assert_eq!(db.search("useful", None)?, vec![2]);
            assert!(db.search("discarded", None)?.is_empty());
            assert_eq!(db.attachments(1)?, vec![1]);
            assert_eq!(db.entry(2)?.mode, Inheritance::Full);
            let record = &db.provenance(2)?[0];
            assert_eq!(record.state, "interrupted");
            assert!(record.plan.speaker.is_empty());
            assert_eq!(record.plan.display, "Guide");
            let effects = db.effects(2)?;
            assert_eq!(effects[0].state, "unknown");
            assert_eq!(effects[0].arguments["TrackID"], 9);
            assert_eq!(effects[1].state, "skipped");
            assert_eq!(db.selected_prompts(2)?, None);
            let doc = db.inspect(1)?;
            assert!(doc.character_source.is_none());
            doc.for_route(&db.setup(1)?.unwrap().plan.route)?;
            assert_eq!(db.speech_usage()?, (0, 0));
            assert_eq!(
                db.0.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
                VERSION
            );
        }
    }
    Ok(())
}

#[test]
fn failure_in_a_later_migration_rolls_back_the_whole_upgrade_and_recovery() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("interrupted.sqlite");
    old(&path, 2)?;
    // v4 name collision after v3 has added several columns and tables.
    Connection::open(&path)?.execute_batch("CREATE TABLE shared_prompt(id INTEGER)")?;
    assert!(Store::reopen(&path).is_err());
    let raw = Connection::open(&path)?;
    assert_eq!(
        raw.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        2
    );
    assert!(!raw.table_exists(None, "steer_file")?);
    assert_eq!(
        raw.query_row("SELECT state FROM request", [], |r| r.get::<_, String>(0))?,
        "running"
    );
    assert_eq!(
        raw.query_row("SELECT state FROM effect WHERE id=1", [], |r| r
            .get::<_, String>(0))?,
        "dispatched"
    );
    raw.execute_batch("DROP TABLE shared_prompt")?;
    drop(raw);
    let db = Store::reopen(&path)?;
    assert_eq!(db.effects(2)?[0].state, "unknown");
    Ok(())
}
