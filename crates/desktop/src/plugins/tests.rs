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
    assert_eq!(max(&samples), 0.);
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
    fake.write(&mut samples[..960], 0);
    assert_eq!(max(&samples[..960]), 0.);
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
    fake.write(&mut samples, 0);
    assert_eq!(max(&samples), 0.);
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
