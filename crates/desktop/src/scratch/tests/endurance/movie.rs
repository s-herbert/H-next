//! Optional simultaneous software decode and native video presentation.
//! Generates a short silent test pattern. No user files or network access.
use super::*;
use crate::player::Command;
use h_call::media::Repeat;

pub(super) struct Movie {
    source: Option<(tempfile::TempDir, std::path::PathBuf)>,
    width: u32,
    height: u32,
    colors: Vec<std::sync::Arc<[u8]>>,
    last: Option<(u64, i64)>,
    pictures: u64,
    loops: u64,
    skipped: u64,
    waiting: u64,
    age: Vec<u64>,
}
impl Movie {
    pub fn generate() -> Result<Self> {
        let spec = std::env::var("H_NEXT_TIMING_VIDEO").unwrap_or_default();
        let (width, height) = match spec.as_str() {
            "1080p60" => (1920, 1080),
            "2160p60" => (3840, 2160),
            "" | "pool" => (1280, 720),
            _ => panic!("Unrecognized test profile"),
        };
        let mut colors = Vec::new();
        let source = if height == 720 {
            colors.extend(
                [22u8, 32, 42].map(|tone| std::sync::Arc::<[u8]>::from(vec![tone; 1280 * 720 * 4])),
            );
            None
        } else {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("bars.mp4");
            let mut encoder = std::process::Command::new("ffmpeg");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                encoder.creation_flags(0x0800_0000);
            }
            let status = encoder
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc2=s={width}x{height}:r=60"),
                    "-t",
                    "6",
                    "-c:v",
                    "mpeg4",
                    "-q:v",
                    "8",
                    "-threads",
                    "6",
                    "-bf",
                    "2",
                    "-g",
                    "60",
                    "-an",
                ])
                .arg(&path)
                .output()?;
            assert!(
                status.status.success(),
                "{}",
                String::from_utf8_lossy(&status.stderr)
            );
            Some((dir, path))
        };
        Ok(Self {
            source,
            width,
            height,
            colors,
            last: None,
            pictures: 0,
            loops: 0,
            skipped: 0,
            waiting: 0,
            age: Vec::new(),
        })
    }
    pub fn viewport(&self) -> (u32, u32) {
        (self.width.max(1920), self.height.max(1080))
    }
    pub fn begin(&self, app: &mut Scratch) -> Result<()> {
        if let Some((_, path)) = &self.source {
            app.media_control(media::Control::Apply(Command::Loop(Repeat::One)))?;
            app.media_control(media::Control::Apply(Command::Load(
                vec![path.clone()],
                true,
            )))?;
        }
        Ok(())
    }
    pub fn sample(&mut self, app: &mut Scratch, start: Instant) {
        if self.source.is_none() {
            let picture = (start.elapsed().as_millis() / 40) as usize;
            app.state.media.picture = Some(h_stage::Frame {
                orientation: Default::default(),
                width: 1280,
                height: 720,
                rgba: self.colors[picture % 3].clone(),
                pts_us: picture as i64 * 40_000,
            });
            return;
        }
        let view = &app.state.media;
        let deck = &view.decks[0];
        assert_eq!(deck.error, None);
        if deck.waiting {
            self.waiting += 1;
        }
        let Some(frame) = &view.picture else { return };
        assert_eq!(frame.display_size(), (self.width, self.height));
        let current = (view.epoch, frame.pts_us);
        if self.last == Some(current) {
            return;
        }
        if let Some((epoch, pts)) = self.last {
            if epoch == view.epoch {
                assert!(frame.pts_us > pts);
                let count = (frame.pts_us - pts + 8_333) * 60 / 1_000_000;
                self.skipped += (count - 1).max(0) as u64;
            } else {
                self.loops += 1;
            }
        }
        self.last = Some(current);
        self.pictures += 1;
        if !deck.waiting
            && let Some((clock, start_ns)) = view.silent_clock
        {
            let when = app.db.display_target();
            let at = clock.video(when.saturating_sub(start_ns));
            self.age.push(at.abs_diff(frame.pts_us) * 1000);
        }
    }
    pub fn finish(&mut self, app: &mut Scratch) -> Result<()> {
        if self.source.is_none() {
            return Ok(());
        }
        app.media_control(media::Control::Apply(Command::Stop))?;
        let mib = self.pictures * u64::from(self.width) * u64::from(self.height) * 4 / (1 << 20);
        eprintln!(
            "{}×{} at 60 fps · {} distinct frames submitted ({mib} MiB RGBA), {} skipped between frames incl. hold, {} loops, {} draws while buffering",
            self.width, self.height, self.pictures, self.skipped, self.loops, self.waiting
        );
        assert!(self.pictures >= 10 && !self.age.is_empty());
        stats(&mut self.age, "Absolute PTS difference at projected draw");
        Ok(())
    }
}
