use super::*;

fn command() -> std::process::Command {
    let mut ff = std::process::Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        ff.creation_flags(0x0800_0000);
    }
    ff.args(["-hide_banner", "-nostdin", "-v", "error"]);
    ff
}
fn fixture(path: &Path, video: Option<&str>, audio: &str) {
    let mut ff = command();
    if video.is_some() {
        ff.args(["-f", "lavfi", "-i", "color=c=red:s=160x96:r=25"]);
    }
    // All audio samples are silence. No devices, network or application profile.
    ff.args([
        "-f",
        "lavfi",
        "-i",
        "anullsrc=r=44100:cl=stereo",
        "-t",
        "2",
        "-c:a",
        audio,
    ]);
    if let Some(codec) = video {
        ff.args(["-c:v", codec, "-g", "10", "-pix_fmt", "yuv420p"]);
    }
    let status = ff.arg(path).output().unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

#[test]
#[ignore = "requires the pinned Windows FFmpeg CLI on PATH"]
fn local_formats_seek_resample_drain_cancel_and_close() {
    let root = tempfile::tempdir().unwrap();
    for (file, video, audio) in [
        ("α 1.mp4", Some("libopenh264"), "aac"),
        ("two.webm", Some("libvpx-vp9"), "libopus"),
        ("3.wav", None, "pcm_s16le"),
        ("4.mp3", None, "libmp3lame"),
    ] {
        let path = root.path().join(file);
        fixture(&path, video, audio);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut sound = Reader::open(&path, Kind::Audio, 0, 48000, cancel.clone()).unwrap();
        assert_eq!(sound.info.video, video.is_some());
        assert!(sound.info.audio);
        assert!(sound.info.duration_us.unwrap().abs_diff(2_000_000) < 100_000);
        let mut frames = 0usize;
        while let Some(unit) = sound.read().unwrap() {
            let Unit::Audio(b) = unit else { panic!() };
            assert!(
                b.pts_us.abs_diff((frames * 1_000_000 / 48000) as i64) < 40_000,
                "{file} {} at {frames}",
                b.pts_us
            );
            assert!(b.samples.iter().flatten().all(|s| s.abs() < 0.001));
            frames += b.samples.len();
        }
        assert!(frames.abs_diff(96_000) < 2048, "{file} {frames}");
        drop(sound);
        let mut sound = Reader::open(&path, Kind::Audio, 1_500_000, 44100, cancel.clone()).unwrap();
        let Some(Unit::Audio(first)) = sound.read().unwrap() else {
            panic!()
        };
        assert!(first.pts_us <= 1_500_000, "{file} {}", first.pts_us);
        if video.is_some() {
            let mut movie =
                Reader::open(&path, Kind::Video, 1_250_000, 44100, cancel.clone()).unwrap();
            let mut pts = None;
            let mut last = None;
            while let Some(Unit::Picture(pic, duration)) = movie.read().unwrap() {
                assert_eq!((pic.width, pic.height), (160, 96));
                assert!(pic.rgba[0] > 220 && pic.rgba[1] < 24 && pic.rgba[2] < 24);
                assert!((30_000..=50_000).contains(&duration), "{file} {duration}");
                assert!(last.is_none_or(|t| pic.pts_us > t));
                if pic.pts_us <= 1_250_000 {
                    pts = Some(pic.pts_us)
                }
                last = Some(pic.pts_us);
            }
            assert!(pts.unwrap().abs_diff(1_250_000) <= 40_000);
            assert!(last.unwrap() >= 1_900_000);
        }
        cancel.store(true, Ordering::Release);
        assert!(sound.read().is_err());
        drop(sound);
        std::fs::remove_file(path).unwrap();
    }
}
#[test]
fn capture_is_bounded_and_unknown_inputs_never_open_urls() {
    let pic = Frame {
        orientation: Default::default(),
        width: 2048,
        height: 640,
        rgba: vec![128; 2048 * 640 * 4].into(),
        pts_us: 100_000,
    };
    let bytes = snapshot_png(&pic).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&bytes[16..20], &1024u32.to_be_bytes());
    assert_eq!(&bytes[20..24], &320u32.to_be_bytes());
    let mut invalid = pic;
    invalid.width = u32::MAX;
    assert!(snapshot_png(&invalid).is_err());
    assert_eq!(supported(Path::new("invalid.m3u8")), None);
    assert!(
        Reader::open(
            Path::new("https://example.invalid/test.mp4"),
            Kind::Audio,
            0,
            48000,
            Default::default()
        )
        .is_err()
    );
    let root = tempfile::tempdir().unwrap();
    let fake = root.path().join("not a movie.mp4");
    std::fs::write(&fake, b"#EXTM3U\nhttps://example.invalid/file\n").unwrap();
    assert!(Reader::open(&fake, Kind::Video, 0, 48000, Default::default()).is_err());
}

fn encode(ff: &mut std::process::Command) -> Vec<u8> {
    let result = ff.output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    result.stdout
}

#[test]
#[ignore = "requires the pinned Windows FFmpeg CLI on PATH"]
fn rotation_capture_and_variable_timestamps_follow_display_order() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("base.mp4");
    let rotated = root.path().join("rotated.mp4");
    encode(
        command()
            .args([
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=160x96:r=25,drawbox=x=80:y=0:w=80:h=96:color=blue:t=fill",
                "-vf",
                r"select=mod(n+1\,4)",
                "-fps_mode",
                "vfr",
                "-t",
                "1",
                "-c:v",
                "mpeg4",
                "-bf",
                "2",
                "-g",
                "10",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&base),
    );
    encode(
        command()
            .args(["-display_rotation", "90", "-i"])
            .arg(&base)
            .args(["-c", "copy"])
            .arg(&rotated),
    );
    let mut movie = Reader::open(&rotated, Kind::Video, 0, 48000, Default::default()).unwrap();
    let Some(Unit::Picture(first, _)) = movie.read().unwrap() else {
        panic!()
    };
    assert_eq!(first.display_size(), (96, 160));
    let mut pts = vec![first.pts_us];
    let mut storage = None;
    while let Some(Unit::Picture(pic, _)) = movie.read().unwrap() {
        assert!(!Arc::ptr_eq(&first.rgba, &pic.rgba));
        assert_eq!(pic.orientation, first.orientation);
        let addr = pic.rgba.as_ptr();
        assert_eq!(*storage.get_or_insert(addr), addr);
        pts.push(pic.pts_us);
    }
    // The decoder must drain reordered B-frames. A nominal fps cannot recover
    // the gaps where one picture in four was removed.
    assert_eq!(
        pts,
        (0..25)
            .filter(|n| n % 4 != 3)
            .map(|n| n * 40_000)
            .collect::<Vec<_>>()
    );
    let path = root.path().join("shown.png");
    let png = snapshot_png(&first).unwrap();
    assert_eq!(&png[16..20], &96u32.to_be_bytes());
    assert_eq!(&png[20..24], &160u32.to_be_bytes());
    std::fs::write(&path, png).unwrap();
    let bytes = encode(
        command()
            .arg("-i")
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]),
    );
    let patch = |y: usize| -> [u8; 3] {
        let p: usize = (y * 96 + 48) * 3;
        bytes[p..p + 3].try_into().unwrap()
    };
    let top = patch(10);
    let bottom = patch(150);
    assert!(
        top[2] > 220 && top[0] < 24 && bottom[0] > 220 && bottom[2] < 24,
        "{top:?} {bottom:?}"
    );
}

#[test]
#[ignore = "requires the pinned Windows FFmpeg CLI on PATH"]
fn explicit_color_range_distinguishes_limited_and_full_luma() {
    let root = tempfile::tempdir().unwrap();
    for (range, expected) in [("pc", [16_u8, 235]), ("tv", [0, 255])] {
        let path = root.path().join(format!("{range}.mkv"));
        encode(
            command()
                .args([
                    "-f",
                    "lavfi",
                    "-i",
                    // Label before encoding, too. Asking only for a full-range
                    // output would convert the fixture itself to 0 / 255.
                    &format!("nullsrc=s=160x96,geq=lum='if(lt(X,W/2),16,235)':cb=128:cr=128,format=yuv420p,setparams=range={range}:colorspace=bt709"),
                    "-frames:v",
                    "1",
                    "-c:v",
                    "ffv1",
                    "-color_range",
                    range,
                    "-colorspace",
                    "bt709",
                ])
                .arg(&path),
        );
        let mut movie = Reader::open(&path, Kind::Video, 0, 48000, Default::default()).unwrap();
        let Some(Unit::Picture(frame, _)) = movie.read().unwrap() else {
            panic!()
        };
        for (x, value) in [30, 120].into_iter().zip(expected) {
            let offset = 4 * frame.source_pixel(x, 10);
            let sample = &frame.rgba[offset..offset + 3];
            assert!(
                sample.iter().all(|c| c.abs_diff(value) <= 2),
                "{range} {value} {sample:?}"
            );
        }
    }
}
