use super::*;
use crate::output::Fake;
use h_sdk::{MANIFEST_FILE, PROGRAM_FILE};
use serde_json::json;
use std::{fs, io::Write, thread};

fn wait(rack: &mut Rack, db: &mut Store, out: &mut Output, fake: &mut Fake) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(6);
    while rack.view(&out.controls, false).busy {
        fake.write(&mut [0.; 960], 14_000_000);
        out.poll(fake.1, true)?;
        rack.tick(db, out, fake.1, false)?;
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(2))
    }
    Ok(())
}

// At 48 kHz a revoked owner can leave only a 240-frame taper of
// the last stereo value. It cannot keep oscillating or advance its clock.
fn assert_revoked(out: &Output, fake: &mut Fake) {
    let at = out.controls.pair_samples();
    assert!(!out.controls.has_pair() && !out.controls.pending_pair());
    let mut block = [[1.; 2]; 480];
    fake.write(block.as_flattened_mut(), 0);
    for (i, stereo) in block.iter().enumerate() {
        let remaining = 239usize.saturating_sub(i) as f32 / 239.;
        for c in 0..2 {
            assert!((stereo[c] - block[0][c] * remaining).abs() < 1e-7);
        }
    }
    assert!(block[239..].iter().all(|v| *v == [0.; 2]));
    fake.write(block.as_flattened_mut(), 0);
    assert!(block.iter().all(|v| *v == [0.; 2]));
    assert_eq!(out.controls.pair_samples(), at);
    assert!(!out.controls.has_pair());
}

fn package() -> Package {
    serde_json::from_value(json!({
        "fingerprint": "a".repeat(64),
        "manifest": {
            "format": 1, "sdk_min": 1, "sdk_max": 1,
            "id": "tone", "version": "1", "label": "Tone", "summary": "Test",
            "capabilities": ["stereo_pair"],
            "tools": [
                {"name":"play", "description":"Start", "fields":{}},
                {"name":"stop", "description":"Stop", "fields":{}}
            ],
            "controls": [{"label":"Start", "tool":"play", "args":{}}],
            "stop": {"tool":"stop", "fade_ms": 400}
        }
    }))
    .unwrap()
}

#[test]
fn unreadable_catalog_stays_off_and_intact_until_explicit_reset() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("state.sqlite"))?;
    let root = dir.path().join("plugins");
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let gates = Gates::new();
    db.prefer("plugin_gain.tone", &410)?;
    for damaged in [
        json!(null),
        json!({"installed":{}, "enabled":"missing"}),
        json!({"installed":{"wrong":package()}, "enabled":"wrong"}),
        json!({"installed":{"tone":package()}, "enabled":"tone", "new_format":true}),
    ] {
        db.prefer("plugins", &damaged)?;
        let mut rack = Rack::open(&mut db, root.clone(), &rt, &gates);
        let view = rack.view(&gates, false);
        assert!(view.catalog_unavailable && view.problem.is_some());
        assert!(!rack.polling() && rack.entries().is_empty());
        assert!(rack.register(&mut db, package()).is_err());
        assert!(rack.enable(&mut db, &rt, &gates, "tone").is_err());
        assert!(rack.uninstall(&mut db, "tone", true).is_err());
        assert!(rack.retry_disable(&mut db).is_err());
        assert_eq!(db.preference::<Value>("plugins")?, Some(damaged));
        rack.reset_catalog(&mut db)?;
        assert!(rack.view(&gates, false).problem.is_none());
        assert_eq!(db.preference::<u32>("plugin_gain.tone")?, Some(410));
        rack.register(&mut db, package())?;
        assert!(rack.reset_catalog(&mut db).is_err());
        assert!(Catalog::load(&db)?.enabled.is_none());
    }
    // A list that became readable again must never be discarded.
    db.prefer("plugins", &json!(false))?;
    let mut rack = Rack::open(&mut db, root, &rt, &gates);
    db.prefer(
        "plugins",
        &json!({"installed":{"tone":package()},"enabled":null}),
    )?;
    assert!(rack.reset_catalog(&mut db).is_err());
    assert!(Catalog::load(&db)?.installed.contains_key("tone"));
    Ok(())
}

#[test]
fn failed_enable_keeps_gain_and_permissions_unchanged_and_forget_is_exact() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.sqlite");
    let mut db = Store::create(&path)?;
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut out, 48_000);
    let root = dir.path().join("plugins");
    let mut rack = Rack::open(&mut db, root.clone(), &rt, &out.controls);
    rack.register(&mut db, package())?;
    db.prefer("plugin_gain.tone", &150)?;
    db.prefer("plugin_gain.tones", &670)?;
    db.prefer("plugin_generation", &0)?;
    assert!(rack.enable(&mut db, &rt, &out.controls, "tone").is_err());
    assert_eq!(rack.gain, 1000);
    assert!(!rack.polling() && rack.entries().is_empty());
    assert!(rack.catalog()?.enabled.is_none());
    assert!(Catalog::load(&db)?.enabled.is_none());
    // The callback must keep its old gain too.
    out.device
        .as_mut()
        .unwrap()
        .tune([200., 210.], 0.1, 0, None)?;
    let mut samples = [0.; 4_800];
    fake.write(&mut samples, 0);
    assert!(samples[3_840..].iter().any(|x| x.abs() > 0.09));
    out.controls.revoke_pair();
    rack.uninstall(&mut db, "tone", false)?;
    assert_eq!(db.preference::<u32>("plugin_gain.tone")?, Some(150));
    rack.register(&mut db, package())?;
    rack.uninstall(&mut db, "tone", true)?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    let rack = Rack::open(&mut db, root, &rt, &out.controls);
    assert!(rack.installed().is_empty());
    assert_eq!(db.preference::<u32>("plugin_gain.tone")?, None);
    assert_eq!(db.preference::<u32>("plugin_gain.tones")?, Some(670));
    Ok(())
}

#[test]
fn failed_startup_clears_saved_permission_without_dropping_the_package() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut db = Store::create(&dir.path().join("state.sqlite"))?;
    let rt = tokio::runtime::Builder::new_current_thread().build()?;
    let gates = Gates::new();
    db.prefer(
        "plugins",
        &json!({"installed":{"tone":package()}, "enabled":"tone"}),
    )?;
    db.prefer("plugin_gain.tone", &"invalid")?;
    let rack = Rack::open(&mut db, dir.path().join("plugins"), &rt, &gates);
    assert!(!rack.polling() && rack.view(&gates, false).problem.is_some());
    assert_eq!(rack.installed(), vec![package()]);
    assert!(Catalog::load(&db)?.enabled.is_none());
    Ok(())
}

#[cfg(windows)]
use crate::block_writes;

#[cfg(windows)]
#[test]
#[ignore = "real child and simulated output with a locked disposable SQLite WAL"]
fn write_failure_never_publishes_an_install_or_keeps_a_disabled_worker_alive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.sqlite");
    let root = dir.path().join("plugins");
    let mut db = Store::create(&path)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(1)
        .build()?;
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut out, 48_000);
    let mut rack = Rack::open(&mut db, root.clone(), &rt, &out.controls);
    let pkg = Review::read(fixture())?.install(&root)?;
    let lock = block_writes(&path)?;
    assert!(rack.register(&mut db, pkg.clone()).is_err());
    drop(lock);
    assert!(rack.installed().is_empty() && Catalog::load(&db)?.installed.is_empty());
    rack.register(&mut db, pkg.clone())?;
    rack.enable(&mut db, &rt, &out.controls, "binaural")?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    let owner = rack.current().unwrap();
    rack.set_gain(&mut db, &out.controls, owner, 670)?;
    rack.apply(
        owner,
        "play_binaural",
        json!({"preset":"theta"}),
        None,
        &mut out,
        fake.1,
    )?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    assert!(out.controls.has_pair());
    let action = Action {
        batch: h_call::lane::Batch {
            session: 1,
            turn: 42,
            sequence: 1,
        },
        id: 8,
        activation: owner,
        scene: None,
    };
    rack.apply(
        owner,
        "stop_binaural",
        json!({}),
        Some(action),
        &mut out,
        fake.1,
    )?;
    assert!(out.controls.pending_pair());
    let lock = block_writes(&path)?;
    assert!(rack.set_gain(&mut db, &out.controls, owner, 10).is_err());
    assert_eq!(rack.view(&out.controls, false).gain, 670);
    assert!(rack.disable(&mut db, &out.controls, owner).is_err());
    drop(lock);
    let view = rack.view(&out.controls, false);
    assert!(view.disable_unsaved && view.problem.is_some());
    assert!(rack.current().is_none() && rack.entries().is_empty());
    assert_revoked(&out, &mut fake);
    let events = rack.events();
    assert_eq!(events.revoked, Some(owner));
    assert!(matches!(events.delivery, Some((a, false, _)) if a == action));
    assert!(rack.catalog()?.enabled.is_none());
    assert_eq!(Catalog::load(&db)?.enabled.as_deref(), Some("binaural"));
    rack.retry_disable(&mut db)?;
    assert!(rack.view(&out.controls, false).problem.is_none());
    assert!(Catalog::load(&db)?.enabled.is_none());
    rack.shutdown(&out.controls);
    let lock = block_writes(&path)?;
    assert!(rack.uninstall(&mut db, "binaural", true).is_err());
    drop(lock);
    assert_eq!(rack.installed(), vec![pkg.clone()]);
    assert_eq!(db.preference::<u32>("plugin_gain.binaural")?, Some(670));
    pkg.verify(&root)?;
    drop(db);
    let mut db = Store::reopen(&path)?;
    let rack = Rack::open(&mut db, root, &rt, &out.controls);
    assert!(!rack.polling());
    assert_eq!(rack.installed(), vec![pkg]);
    Ok(())
}

#[test]
#[ignore = "build the reviewed package with tools/package-binaurals.ps1 first"]
fn reviewed_bytes_only_no_paths_changed_code_or_duplicate_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("source");
    let root = dir.path().join("plugins");
    fs::create_dir(&source)?;
    let file = source.join(MANIFEST_FILE);
    let meta = fs::read_to_string(fixture())?;
    let binary = source.join(PROGRAM_FILE);
    fs::copy(fixture().with_file_name(PROGRAM_FILE), &binary)?;
    for bad in [
        meta.replacen('{', "{\"exec\":\"../other.exe\",", 1),
        meta.replacen('{', "{\"id\":\"binaural\",", 1),
        meta.replacen("\"binaural\"", "\"../../folder\"", 1),
        meta.replacen(
            "\"baseFreq\":",
            "\"extra\":{},\"extra\":{},\"baseFreq\":",
            1,
        ),
        meta.replace("stop_binaural", "play_binaural"),
    ] {
        fs::write(&file, bad)?;
        assert!(Review::read(file.clone()).is_err())
    }
    let mut v: Value = serde_json::from_str(&meta).unwrap();
    v["sdk_min"] = json!(2);
    v["sdk_max"] = json!(3);
    fs::write(&file, v.to_string())?;
    let review = Review::read(file.clone())?;
    assert!(!review.package.manifest.compatible());
    assert!(review.install(&root).is_err());
    fs::write(&file, &meta)?;
    let review = Review::read(file.clone())?;
    fs::write(&file, format!("{meta}\n"))?;
    assert!(review.install(&root).is_err());
    let review = Review::read(file.clone())?;
    fs::OpenOptions::new()
        .append(true)
        .open(&binary)?
        .write_all(b"x")?;
    assert!(review.install(&root).is_err());
    fs::write(source.join("unexpected.dll"), [1])?;
    assert!(Review::read(file).is_err());
    let p = Review::read(fixture())?.install(&root)?;
    let (exe, lock) = p.verify(&root)?;
    #[cfg(windows)]
    assert!(fs::OpenOptions::new().append(true).open(&exe).is_err());
    drop(lock);
    fs::OpenOptions::new()
        .append(true)
        .open(&exe)?
        .write_all(b"changed")?;
    assert!(p.verify(&root).is_err());
    Ok(())
}

#[test]
#[ignore = "real child using a disposable installed package, no device"]
fn lifecycle_stereo_levels_pause_fade_crash_and_reinstall() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("state.sqlite");
    let mut db = Store::create(&path)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(1)
        .build()?;
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut fake = Fake::attach(&mut out, 48_000);
    let dir = root.path().join("plugins");
    let mut rack = Rack::open(&mut db, dir.clone(), &rt, &out.controls);
    assert!(rack.entries().is_empty());
    let p = Review::read(fixture())?.install(&dir)?;
    rack.register(&mut db, p.clone())?;
    assert!(rack.current().is_none());
    rack.enable(&mut db, &rt, &out.controls, "binaural")?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    let view = rack.view(&out.controls, false);
    assert!(view.problem.is_none(), "{:?}", view.problem);
    let first = view.activation;
    assert_eq!(rack.entries().len(), 2);
    assert!(!view.audible);
    assert!(
        rack.apply(
            first,
            "play_binaural",
            json!({"beatfreq":5}),
            None,
            &mut out,
            fake.1
        )
        .is_err()
    );
    rack.apply(
        first,
        "play_binaural",
        json!({"preset":"theta"}),
        None,
        &mut out,
        fake.1,
    )?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    let mut samples = vec![0.; 48_000 * 2 * 3];
    fake.write(&mut samples, 0);
    let max = |x: &[f32]| x.iter().map(|v| v.abs()).fold(0., f32::max);
    assert!(max(&samples[..2400]) < 0.001);
    assert!((max(&samples[192_000..]) - 0.42 / 32.).abs() < 1e-5);
    let hz = |samples: &[f32], channel| {
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| v[channel])
            .collect::<Vec<f32>>()
            .windows(2)
            .filter(|v| v[0] < 0. && v[1] >= 0.)
            .count()
    };
    assert!((129..=131).contains(&hz(&samples[192_000..], 0)));
    assert!((136..=138).contains(&hz(&samples[192_000..], 1)));
    let before = out.controls.pair_samples();
    rack.hold(&out.controls, first, true)?;
    assert!(rack.view(&out.controls, false).status.contains("paused"));
    assert!(rack.hold(&out.controls, first + 1, false).is_err());
    out.controls.pause(true);
    fake.write(&mut samples, 0);
    assert!(max(&samples[..38_400]) > 0.001);
    assert_eq!(max(&samples[38_400..]), 0.);
    assert_eq!(before, out.controls.pair_samples());
    out.controls.pause(false);
    fake.write(&mut samples[..960], 0);
    assert_eq!(before, out.controls.pair_samples());
    assert_eq!(out.controls.pair_peak(), 0);
    rack.apply(
        first,
        "play_binaural",
        json!({"baseFreq":180,"beatFreq":9,"volume":"med"}),
        None,
        &mut out,
        fake.1,
    )?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    assert!(rack.view(&out.controls, false).held);
    assert_eq!(before, out.controls.pair_samples());
    rack.hold(&out.controls, first, false)?;
    fake.write(&mut samples, 0);
    assert!((179..=181).contains(&hz(&samples[192_000..], 0)));
    assert!((188..=190).contains(&hz(&samples[192_000..], 1)));
    rack.apply(first, "stop_binaural", json!({}), None, &mut out, fake.1)?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    fake.write(&mut samples, 0);
    assert!(max(&samples[32_000..34_000]) > 0.001);
    assert_eq!(max(&samples[38_400..]), 0.);
    assert!(!out.controls.has_pair());
    rack.set_gain(&mut db, &out.controls, first, 670)?;
    rack.apply(
        first,
        "play_binaural",
        json!({"preset":"delta"}),
        None,
        &mut out,
        fake.1,
    )?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    rack.hold(&out.controls, first, true)?;
    assert!(
        rack.apply(first, "stop_binaural", json!({}), None, &mut out, fake.1)?
            .is_some()
    );
    assert!(!out.controls.pair_held() && !out.controls.has_pair());
    assert_revoked(&out, &mut fake);
    rack.apply(
        first,
        "play_binaural",
        json!({"preset":"delta"}),
        None,
        &mut out,
        fake.1,
    )?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    rack.hold(&out.controls, first, true)?;
    rack.current.as_ref().unwrap().worker.crash();
    let until = Instant::now() + Duration::from_secs(2);
    while rack.current().is_some() {
        rack.tick(&mut db, &mut out, fake.1, false)?;
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(4));
    }
    assert_revoked(&out, &mut fake);
    assert_eq!(rack.events().revoked, Some(first));
    assert!(rack.entries().is_empty());
    assert!(rack.view(&out.controls, false).problem.is_some());
    rack.enable(&mut db, &rt, &out.controls, "binaural")?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    let second = rack.current().unwrap();
    assert_ne!(first, second);
    assert!(!out.controls.pair_held());
    assert!(!rack.view(&out.controls, false).audible);
    rack.disable(&mut db, &out.controls, second)?;
    rack.shutdown(&out.controls);
    rack.uninstall(&mut db, "binaural", false)?.remove(&dir)?;
    assert!(rack.installed().is_empty());
    assert!(p.verify(&dir).is_err());
    rack.register(&mut db, Review::read(fixture())?.install(&dir)?)?;
    rack.enable(&mut db, &rt, &out.controls, "binaural")?;
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    assert_eq!(rack.view(&out.controls, false).gain, 670);
    let third = rack.current().unwrap();
    rack.shutdown(&out.controls);
    drop(db);
    let mut db = Store::reopen(&path)?;
    let mut rack = Rack::open(&mut db, dir.clone(), &rt, &out.controls);
    wait(&mut rack, &mut db, &mut out, &mut fake)?;
    assert!(rack.current().unwrap() > third);
    assert!(!rack.view(&out.controls, false).audible);
    rack.shutdown(&out.controls);
    p.remove(&dir)?;
    let mut missing = Rack::open(&mut db, dir, &rt, &out.controls);
    wait(&mut missing, &mut db, &mut out, &mut fake)?;
    assert!(missing.current().is_none() && missing.entries().is_empty());
    assert!(missing.view(&out.controls, false).problem.is_some());
    missing.shutdown(&out.controls);
    Ok(())
}
