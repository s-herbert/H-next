use super::*;
use crate::output::{Fake, VOICE};
use std::time::{Duration, Instant};

fn advance(
    player: &mut Player,
    out: &mut Output,
    dev: &mut Fake,
    db: &mut Store,
    ms: usize,
    hold: bool,
) -> Result<()> {
    for _ in 0..ms.div_ceil(10) {
        let mut tmp = [0f32; 960];
        dev.write(&mut tmp, 14_000_000);
        assert!(tmp.iter().all(|s| s.is_finite()));
        out.poll(dev.1, true)?;
        player.tick(db, out, dev.1, hold)?;
        for d in player.view(&out.controls).decks {
            assert_eq!(d.error, None);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

#[test]
#[ignore = "test-only FFmpeg fixture with silent samples"]
fn device_synchronizes_separate_decks_and_never_resurrects_a_source() -> Result<()> {
    use Command::*;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("local.mp4");
    fixture(&file)?;
    let mut db = Store::create(&dir.path().join("local.sqlite"))?;
    let call = db.new_call("one")?;
    let other = db.new_call("two")?;
    let mut p = Player::default();
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut dev = Fake::attach(&mut out, 48000);
    p.open(&db, call)?;
    p.change(call, 0, Load(vec![file.clone()], true), &out, 0)?;
    p.change(
        call,
        1,
        Load(vec![file.clone(), file.clone()], true),
        &out,
        0,
    )?;
    p.change(call, 2, Load(vec![file.clone()], true), &out, 0)?;
    advance(&mut p, &mut out, &mut dev, &mut db, 600, false)?;
    let mut live = h_call::prompt::Observations::default();
    p.context(&mut live, false, true);
    assert!(
        live.tags.contains("video-playing")
            && live.tags.contains("listening-playing")
            && live.tags.contains("audio-playing")
    );
    assert_eq!(live.values["video.fullscreen"], "true");
    assert_eq!(live.values["listening.queue"], "local.mp4\nlocal.mp4");
    assert_eq!(live.values["listening.upNext"], "local.mp4");
    assert!(live.values["audio.tracks"].starts_with("1. playing"));
    let mut paused = h_call::prompt::Observations::default();
    p.context(&mut paused, true, false);
    assert_eq!(paused.values["listening.status"], "paused");
    assert!(paused.tags.is_empty());
    let view = p.view(&out.controls);
    let at = view.decks[0].position;
    assert!(at > 0);
    assert!(at.abs_diff(view.picture.unwrap().pts_us) < 45_000);
    assert!(p.current(call, view.epoch));
    // A pending callback may already cover the next picture. The window
    // can select it on time without advancing what the controller reports.
    let mut tested = false;
    for _ in 0..12 {
        let mut draw = p.presentation(&mut out, false);
        let position = draw.decks[0].position;
        if let Some((due, next)) = draw.schedule[0].clone() {
            assert!(due >= dev.1);
            draw.select_picture(due - 1);
            assert!(
                draw.picture
                    .as_ref()
                    .is_some_and(|frame| frame.pts_us < next.pts_us)
            );
            draw.select_picture(due);
            assert_eq!(draw.picture.unwrap().pts_us, next.pts_us);
            assert_eq!(p.view(&out.controls).decks[0].position, position);
            assert!(
                p.presentation(&mut out, true)
                    .schedule
                    .iter()
                    .all(Option::is_none)
            );
            tested = true;
            break;
        }
        advance(&mut p, &mut out, &mut dev, &mut db, 10, false)?;
    }
    assert!(
        tested,
        "expected the device to hold an upcoming picture deadline"
    );
    let at = p.view(&out.controls).decks[0].position;
    p.change(call, 0, Pause, &out, dev.1)?;
    let music = view.decks[1].position;
    advance(&mut p, &mut out, &mut dev, &mut db, 100, false)?;
    assert_eq!(p.view(&out.controls).decks[0].position, at);
    assert!(p.view(&out.controls).decks[1].position > music);
    p.change(call, 0, Seek(1_500_000), &out, dev.1)?;
    assert!(!p.current(call, view.epoch));
    advance(&mut p, &mut out, &mut dev, &mut db, 300, false)?;
    let frame = p.view(&out.controls).picture.unwrap();
    assert!((1_460_000..=1_500_000).contains(&frame.pts_us));
    p.change(call, 0, Offset(-200), &out, dev.1)?;
    p.change(call, 0, Speed(2000), &out, dev.1)?;
    p.change(call, 0, Play, &out, dev.1)?;
    p.change(call, 2, Stop, &out, dev.1)?;
    advance(&mut p, &mut out, &mut dev, &mut db, 400, false)?;
    let held = p.view(&out.controls);
    assert!(held.decks[0].position > 1_550_000);
    assert_eq!(held.decks[2].position, 0);
    out.controls.pause(true);
    advance(&mut p, &mut out, &mut dev, &mut db, 250, true)?;
    let after = p.view(&out.controls);
    assert_eq!(after.decks[1].position, held.decks[1].position);
    assert_eq!(after.decks[0].position, held.decks[0].position);
    out.controls.pause(false);
    for i in 1..=480 {
        assert!(out.device.as_mut().unwrap().port(VOICE).send([0.; 2], i))
    }
    p.change(call, 0, Seek(3_800_000), &out, dev.1)?;
    advance(&mut p, &mut out, &mut dev, &mut db, 450, false)?;
    assert!(p.view(&out.controls).decks[0].done);
    assert_eq!(out.device.as_mut().unwrap().port(VOICE).position(), 480);
    let mut live = h_call::prompt::Observations::default();
    p.context(&mut live, false, false);
    assert!(!live.tags.contains("video-playing"));
    assert!(live.tags.contains("listening-playing"));
    assert!(!live.tags.contains("audio-playing"));
    let vars = live.values;
    assert_eq!(vars["audio.trackCount"], "1");
    assert_eq!(vars["video.source"], "local.mp4");
    assert!(!format!("{vars:?}").contains(&dir.path().to_string_lossy().to_string()));
    p.change(call, 1, Seek(3_870_000), &out, dev.1)?;
    advance(&mut p, &mut out, &mut dev, &mut db, 600, false)?;
    assert_eq!(p.view(&out.controls).decks[1].index, 1);
    assert!(p.view(&out.controls).decks[1].running);
    let previous = p.view(&out.controls).decks[1].position;
    assert!(previous > 0);
    dev.disconnect();
    assert!(out.poll(dev.1, true).is_err());
    p.reprime(&out.controls, dev.1);
    let mut replacement = Fake::attach(&mut out, 44_100);
    replacement.1 = dev.1;
    assert_eq!(p.view(&out.controls).decks[1].position, previous);
    advance(&mut p, &mut out, &mut replacement, &mut db, 300, false)?;
    let next = p.view(&out.controls);
    assert_eq!(next.decks[1].index, 1);
    assert!(next.decks[1].position > previous && next.decks[1].position - previous < 350_000);
    assert!(!next.decks[0].running && !next.decks[2].running);
    replacement.disconnect();
    assert!(out.poll(replacement.1, true).is_err());
    p.lost(&out.controls);
    assert!(!p.needs_device());
    p.leave(&mut db, &out.controls)?;
    p.open(&db, other)?;
    assert!(p.view(&out.controls).decks[0].labels.is_empty());
    assert!(p.change(call, 0, Play, &out, 0).is_err());
    p.leave(&mut db, &out.controls)?;
    p.open(&db, call)?;
    let restored = p.view(&out.controls);
    assert!(!restored.active);
    assert_eq!(restored.decks[0].offset, -200);
    assert_eq!(restored.decks[0].speed, 2000);
    assert_eq!(restored.decks[1].index, 1);
    assert!(restored.picture.is_none());
    db.delete_call(call, true)?;
    assert!(db.playlist(call, 0)?.items.is_empty());
    Ok(())
}

fn fixture(file: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    assert!(
        cmd.args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=s=160x96:r=25",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-c:v",
            "libopenh264",
            "-g",
            "10",
            "-c:a",
            "aac",
            "-t",
            "4"
        ])
        .arg(file)
        .status()?
        .success()
    );
    Ok(())
}

#[test]
#[ignore = "test-only FFmpeg fixture with silent samples"]
fn rapid_seeks_never_reveal_the_previous_picture_or_samples() -> Result<()> {
    use Command::*;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("seek.mp4");
    fixture(&file)?;
    let mut db = Store::create(&dir.path().join("stress.sqlite"))?;
    let call = db.new_call("seeks")?;
    let mut p = Player::default();
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut dev = Fake::attach(&mut out, 48000);
    p.open(&db, call)?;
    p.change(call, 0, Load(vec![file], true), &out, 0)?;
    let mut released = Vec::new();
    let mut ages = Vec::new();
    for i in 0..100_i64 {
        if i > 0 {
            p.change(call, 0, Play, &out, dev.1)?;
        }
        let target = 350_000 + (i * 1_773_173) % 3_000_000;
        let offset = if i % 2 == 0 { 120 } else { -180 };
        let speed = [800, 1000, 1250][i as usize % 3];
        p.change(call, 0, Speed(speed), &out, dev.1)?;
        p.change(call, 0, Offset(offset), &out, dev.1)?;
        // A batch of controller messages can outnumber the reader budget.
        for j in (0..24).rev() {
            let previous = p.view(&out.controls).epoch;
            p.change(call, 0, Seek(target + j * 1000), &out, dev.1)?;
            assert!(!p.current(call, previous));
        }
        let epoch = out.controls.epoch(VIDEO);
        assert_eq!(p.view(&out.controls).epoch, epoch);
        assert!(p.view(&out.controls).picture.is_none());
        assert_eq!(out.device.as_mut().unwrap().port(VIDEO).position(), 0);
        let mut settled = false;
        for _ in 0..100 {
            advance(&mut p, &mut out, &mut dev, &mut db, 10, false)?;
            let view = p.view(&out.controls);
            if let Some(frame) = view.picture {
                assert!(p.current(call, epoch));
                assert!(
                    frame.pts_us > target - 40_000,
                    "stale frame at {}, target {target}",
                    frame.pts_us
                );
                let at = view.decks[0].position;
                assert!(frame.pts_us <= at);
                if at - target > 45_000 && !view.decks[0].waiting {
                    let played = out.device.as_mut().unwrap().port(VIDEO).position();
                    let anchor = Timeline {
                        anchor_us: target,
                        offset_ms: offset,
                        speed,
                    };
                    let sound = anchor.sound(h_call::audio::nanos(played, 48000));
                    ages.push(
                        (frame.pts_us - i64::from(offset) * i64::from(speed)).abs_diff(sound),
                    );
                    released.push(Arc::downgrade(&frame.rgba));
                    settled = true;
                    break;
                }
            }
        }
        assert!(settled, "seek {i} never settled");
        // The ring is often completely full. Require a cut to discard
        // its old samples, including any delayed callback observations.
        assert!(dev.video_queued() > 0);
        p.change(call, 0, Stop, &out, dev.1)?;
        assert!(!p.current(call, epoch));
        assert!(p.view(&out.controls).picture.is_none());
        let mut block = [0_f32; 2880];
        dev.write(&mut block, 14_000_000);
        out.poll(dev.1, true)?;
        // A declick tail may use the previous level for 20 ms. It may
        // neither dequeue old source frames nor advance the new clock.
        assert!(block[1920..].iter().all(|s| *s == 0.));
        assert_eq!(dev.video_span(), (out.controls.epoch(VIDEO), 0, 0));
        assert_eq!(out.device.as_mut().unwrap().port(VIDEO).position(), 0);
    }
    p.leave(&mut db, &out.controls)?;
    let until = Instant::now() + Duration::from_secs(2);
    while released.iter().any(|pic| pic.strong_count() != 0) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(released.iter().all(|pic| pic.strong_count() == 0));
    ages.sort_unstable();
    eprintln!(
        "100 seek/stop cycles, settled offset-adjusted deck error in us · p95 {}, max {}",
        ages[94], ages[99]
    );
    assert!(ages[94] <= 40_000 + 16_667);
    Ok(())
}

#[cfg(windows)]
#[test]
fn an_unsaved_playlist_stays_with_its_call_without_a_retry_every_tick() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lists.sqlite");
    let mut db = Store::create(&path)?;
    let one = db.new_call("one")?;
    let two = db.new_call("two")?;
    let mut p = Player::default();
    let mut out = Output::new(Gates::new(), Instant::now());
    p.open(&db, one)?;
    p.change(one, 1, Command::Volume(750), &out, 0)?;
    let lock = crate::block_writes(&path)?;
    assert!(p.tick(&mut db, &mut out, 0, false).is_err());
    assert!(p.save_pending());
    p.tick(&mut db, &mut out, SECOND / 2, false)?;
    assert!(p.leave(&mut db, &out.controls).is_err());
    assert!(!p.active());
    assert!(p.open(&db, two).is_err());
    drop(lock);
    p.tick(&mut db, &mut out, SECOND, false)?;
    assert!(!p.save_pending());
    p.leave(&mut db, &out.controls)?;
    p.open(&db, two)?;
    assert_ne!(p.view(&out.controls).decks[1].volume, 750);
    assert_eq!(db.playlist(one, 1)?.level, 750);
    Ok(())
}

#[test]
fn official_members_retire_independently_and_reopen_silent() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut db = Store::create(&root.path().join("profile.sqlite"))?;
    let call = db.new_call("local")?;
    let mut p = Player::installed(&mut db)?;
    let out = Output::new(Gates::new(), Instant::now());
    p.open(&db, call)?;
    let audio = p.owner(Member::Audio).unwrap();
    let video = p.owner(Member::Video).unwrap();
    assert_ne!(audio, video);
    let file = root.path().join("track.wav");
    p.change(call, 1, Command::Load(vec![file], true), &out, 0)?;
    let no_video = p.enabled().with(Member::Video, false);
    assert_eq!(p.configure(&mut db, &out.controls, no_video)?, [video]);
    assert!(p.view(&out.controls).decks[1].running);
    assert_eq!(p.entries()[0].key(), "core/audio_controls");
    let off = no_video.with(Member::Audio, false);
    assert_eq!(p.configure(&mut db, &out.controls, off)?, [audio]);
    assert!(!p.active() && p.entries().is_empty() && !p.owns(audio));
    assert!(p.change(call, 1, Command::Play, &out, 0).is_err());
    let mut obs = h_call::prompt::Observations::default();
    p.context(&mut obs, false, false);
    assert!(obs.values.is_empty() && obs.tags.is_empty());
    p.leave(&mut db, &out.controls)?;
    let mut p = Player::installed(&mut db)?;
    p.open(&db, call)?;
    assert_eq!(p.enabled(), off);
    assert!(p.view(&out.controls).decks[1].labels.is_empty());
    p.configure(&mut db, &out.controls, no_video)?;
    let state = p.view(&out.controls);
    assert!(!p.owns(audio) && p.owner(Member::Audio).is_some());
    assert_eq!(state.decks[1].labels[0], "track.wav");
    assert!(!state.decks[1].running);
    Ok(())
}

#[test]
fn library_ids_and_ratings_survive_refresh_but_never_retarget_an_old_id() -> Result<()> {
    use serde_json::json;
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("private-root");
    fs::create_dir_all(root.join("Jazz"))?;
    let path = root.join("Jazz").join("Rain song.wav");
    fs::write(&path, "local")?;
    fs::write(root.join("ignored.txt"), "private")?;
    let mut db = Store::create(&tmp.path().join("catalog.sqlite"))?;
    let mut lib = library::Catalog::open(&db)?;
    lib.replace(&mut db, Some(library::scan(root.clone())?))?;
    let id = lib.page("", 0).rows[0].0;
    assert_eq!(lib.resolve(id, false)?, path);
    assert!(lib.resolve(id, true).is_err());
    lib.rate(&mut db, id, 4)?;
    fs::write(root.join("another.mp4"), "video")?;
    lib.replace(&mut db, Some(library::scan(root.clone())?))?;
    let mut lib = library::Catalog::open(&db)?;
    assert_eq!(lib.page("", 0).total, 2);
    let found = lib.query("search_collection", &json!({"query":"rai JAZ"}))?;
    assert!(found.contains(&format!("[{id}] audio Jazz/Rain song.wav (4/5)")));
    assert!(!found.contains("private-root"));
    assert!(
        lib.query("search_collection", &json!({"query":"ain"}))?
            .starts_with("0 results")
    );
    assert!(
        lib.query("list_collection", &json!({"kind":"top_rated"}))?
            .starts_with("1 results")
    );
    assert!(
        lib.query("browse_collection", &json!({"path":".."}))?
            .starts_with("0 results")
    );
    fs::remove_file(path)?;
    assert!(lib.resolve(id, false).is_err());
    lib.replace(&mut db, None)?;
    lib.replace(&mut db, Some(library::scan(root)?))?;
    assert!(lib.resolve(id, true).is_err());
    assert!(lib.page("", 0).rows[0].0 > id);
    Ok(())
}

#[test]
fn catalog_audio_preserves_queue_and_rejects_a_replaced_player_or_index() -> Result<()> {
    use crate::tools::Offer;
    use h_call::lane::{Action, Batch};
    use serde_json::json;
    let tmp = tempfile::tempdir()?;
    let mut db = Store::create(&tmp.path().join("test.sqlite"))?;
    let call = db.new_call("music")?;
    let mut p = Player::installed(&mut db)?;
    let mut out = Output::new(Gates::new(), Instant::now());
    let mut dev = Fake::attach(&mut out, 48000);
    p.open(&db, call)?;
    p.configure(&mut db, &out.controls, Enabled::ALL)?;
    let file = tmp.path().join("song.wav");
    let mut wav = b"RIFF".to_vec();
    wav.extend(32_036u32.to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(32000u32.to_le_bytes());
    wav.resize(32044, 0);
    std::fs::write(&file, wav)?;
    p.library
        .replace(&mut db, Some(library::scan(tmp.path().to_owned())?))?;
    p.change(call, 1, Command::Load(vec![file], true), &out, 0)?;
    let action = Action {
        batch: Batch {
            session: 1,
            turn: 1,
            sequence: 1,
        },
        id: 1,
        scene: None,
        activation: p.owner(Member::Library).unwrap(),
    };
    let route = h_call::prompt::Route {
        provider: "local".into(),
        protocol: "chat".into(),
        transport: Default::default(),
        websocket: false,
        endpoint: "http://127.0.0.1:9".parse().unwrap(),
        model: "offline".into(),
    };
    let make_guard = |p: &Player| {
        p.guard(
            Offer {
                tools: Default::default(),
                media: Default::default(),
                ordered: true,
            },
            &route,
        )
        .media
    };
    let mut guard = make_guard(&p);
    let args = json!({"track":"listening","id":1});
    let cmd = ("play_audio", &args);
    assert!(p.apply(&mut guard, action, cmd, &out, 0)?.is_none());
    advance(&mut p, &mut out, &mut dev, &mut db, 500, false)?;
    assert!(p.receipts(&out.controls, dev.1, false)[0].ok);
    let state = p.view(&out.controls);
    assert_eq!(state.decks[1].labels.len(), 2);
    assert_eq!(state.decks[1].index, 1);
    assert!(
        p.library
            .query("list_collection", &json!({"kind":"recently_watched"}))?
            .contains("song.wav")
    );
    p.configure(
        &mut db,
        &out.controls,
        Enabled::ALL.with(Member::Audio, false),
    )?;
    p.configure(&mut db, &out.controls, Enabled::ALL)?;
    assert!(p.apply(&mut guard, action, cmd, &out, dev.1).is_err());
    let mut guard = make_guard(&p);
    p.library
        .replace(&mut db, Some(library::scan(tmp.path().to_owned())?))?;
    assert!(p.apply(&mut guard, action, cmd, &out, dev.1).is_err());
    assert!(!p.active());
    Ok(())
}
