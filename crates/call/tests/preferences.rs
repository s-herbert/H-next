use h_call::store::{Result, Store};

#[test]
fn publishing_a_catalog_and_forgetting_one_setting_roll_back_together() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("profile.sqlite");
    let mut db = Store::create(&path)?;
    db.prefer("plugins", &["a", "b"])?;
    db.prefer("plugin_gain.a", &420)?;
    db.prefer("plugin_gain.ab", &670)?;
    let fault = rusqlite::Connection::open(&path)?;
    fault.execute_batch(
        "CREATE TRIGGER deny_delete BEFORE DELETE ON preference
         WHEN OLD.key='plugin_gain.a' BEGIN SELECT RAISE(ABORT, 'test delete failure'); END;",
    )?;
    assert!(
        db.prefer_and_forget("plugins", &["b"], "plugin_gain.a")
            .is_err()
    );
    assert_eq!(
        db.preference::<Vec<String>>("plugins")?.unwrap(),
        ["a", "b"]
    );
    assert_eq!(db.preference::<u32>("plugin_gain.a")?, Some(420));
    fault.execute_batch(
        "DROP TRIGGER deny_delete;
         CREATE TRIGGER deny_save BEFORE UPDATE ON preference
         WHEN NEW.key='plugins' BEGIN SELECT RAISE(ABORT, 'test save failure'); END;",
    )?;
    assert!(
        db.prefer_and_forget("plugins", &["b"], "plugin_gain.a")
            .is_err()
    );
    assert_eq!(
        db.preference::<Vec<String>>("plugins")?.unwrap(),
        ["a", "b"]
    );
    assert_eq!(db.preference::<u32>("plugin_gain.a")?, Some(420));
    fault.execute_batch("DROP TRIGGER deny_save")?;
    drop(fault);
    db.prefer_and_forget("plugins", &["b"], "plugin_gain.a")?;
    db.prefer_and_forget("plugins", &["b"], "plugin_gain.a")?;
    assert!(db.prefer_and_forget("plugins", &["a"], "plugins").is_err());
    drop(db);
    let db = Store::reopen(&path)?;
    assert_eq!(db.preference::<Vec<String>>("plugins")?.unwrap(), ["b"]);
    assert_eq!(db.preference::<u32>("plugin_gain.a")?, None);
    assert_eq!(db.preference::<u32>("plugin_gain.ab")?, Some(670));
    Ok(())
}
