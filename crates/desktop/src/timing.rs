//! Optional, content-free timing diagnostics for a single launch. The file
//! is new, local and outside the profile. No instrumentation runs in CPAL.
//! Event fields cannot carry text, file names, provider payloads or samples.
use h_call::{
    lane::Action,
    store::{Error, Result},
};
use serde::Serialize;
use std::{
    collections::{VecDeque, hash_map::RandomState},
    fs::File,
    hash::BuildHasher,
    io::{BufWriter, Write},
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

/// Wall time for stored records and prompt values. Device scheduling
/// and elapsed durations use the monotonic clock instead.
pub(crate) fn stamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

const LIMIT: usize = 64 * 1024 * 1024;
const Q: usize = 4096;

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(crate) enum Event {
    Start {
        version: u8,
        source_hz: u32,
    },
    Request {
        ordered: bool,
    },
    Terminal {
        accepted: bool,
    },
    Voice {
        epoch: u64,
        cached: bool,
    },
    Ready {
        epoch: u64,
    },
    Sealed {
        epoch: u64,
        from: u64,
        frames: u64,
    },
    Span {
        epoch: u64,
        from: u64,
        through: u64,
        output_frame: u64,
        frames: u64,
        rate: u32,
        predicted_ns: u64,
        end_ns: u64,
        unmuted: bool,
        current: bool,
    },
    Draw {
        epoch: u64,
        source: Option<(u64, u64)>,
        estimated: bool,
        refresh_ns: u64,
        draw_ns: u64,
        screen_ns: u64,
    },
    Cut {
        epoch: u64,
    },
    Steer,
    Stop,
    StopTts,
    Skip,
    Hold {
        all: bool,
        dialogue: bool,
    },
    Mute {
        enabled: bool,
    },
    Starved {
        epoch: u64,
        waiting: bool,
    },
    OutputLost,
    OutputRestored,
    OutputUnavailable,
    SpeechFailed,
    Dispatch {
        token: u64,
    },
    Observation {
        token: u64,
        ok: bool,
    },
    End,
}

#[derive(Clone, Copy, Serialize)]
struct Row {
    ns: u64,
    #[serde(flatten)]
    event: Event,
}

struct Sink {
    origin: Instant,
    keys: RandomState,
    tx: mpsc::SyncSender<Row>,
    dropped: Arc<AtomicU64>,
}
impl Sink {
    fn now(&self) -> u64 {
        self.origin.elapsed().as_nanos() as u64
    }
    fn send(&self, event: Event) {
        if self
            .tx
            .try_send(Row {
                ns: self.now(),
                event,
            })
            .is_err()
        {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The controller and window share this one launch-scoped tap. There is
/// no file, writer thread or timing queue unless the user opts in.
#[derive(Default)]
pub(crate) struct Tap(OnceLock<Sink>);
impl Tap {
    pub fn active(&self) -> bool {
        self.0.get().is_some()
    }
    pub fn start(&self, path: &Path, origin: Instant) -> Result<Log> {
        if self.active() {
            return Err(Error::Invalid("Timing log already active"));
        }
        let file = File::create_new(path)?;
        let (tx, rx) = mpsc::sync_channel(Q);
        let dropped = Arc::<AtomicU64>::default();
        let counts = dropped.clone();
        let worker = thread::Builder::new()
            .name("timing-log".into())
            .spawn(move || write(file, rx, counts))?;
        let sink = Sink {
            origin,
            keys: RandomState::new(),
            tx: tx.clone(),
            dropped,
        };
        self.0
            .set(sink)
            .map_err(|_| Error::Invalid("Timing log already active"))?;
        self.record(Event::Start {
            version: 1,
            source_hz: h_call::speech::RATE,
        });
        Ok(Log {
            tx,
            origin,
            worker: Some(worker),
        })
    }
    pub fn record(&self, event: Event) {
        if let Some(s) = self.0.get() {
            s.send(event)
        }
    }
    pub fn action(&self, a: Action, outcome: Option<bool>) {
        if let Some(s) = self.0.get() {
            // Only correlate dispatch and observation within this file.
            let token = s.keys.hash_one((a.batch, a.id));
            s.send(match outcome {
                None => Event::Dispatch { token },
                Some(ok) => Event::Observation { token, ok },
            })
        }
    }
    pub fn draw(&self, epoch: u64, c: &h_call::playback::Cue, draw_ns: u64, refresh_ns: u64) {
        if let Some(s) = self.0.get() {
            let screen_ns = s.now() + refresh_ns / 2;
            s.send(Event::Draw {
                epoch,
                source: c.source,
                estimated: c.estimated,
                refresh_ns,
                draw_ns,
                screen_ns,
            });
        }
    }
}

pub(crate) struct Log {
    tx: mpsc::SyncSender<Row>,
    origin: Instant,
    worker: Option<JoinHandle<std::io::Result<()>>>,
}
impl Log {
    pub fn finish(mut self) -> Result<()> {
        self.close()
    }
    fn close(&mut self) -> Result<()> {
        if let Some(worker) = self.worker.take() {
            // Shutdown is outside the playback loop. A driver can still
            // hold a reference to the gates, so explicitly seal this log.
            let _ = self.tx.send(Row {
                ns: self.origin.elapsed().as_nanos() as u64,
                event: Event::End,
            });
            worker
                .join()
                .map_err(|_| Error::Invalid("Timing writer stopped"))??;
        }
        Ok(())
    }
}
impl Drop for Log {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[derive(Serialize, Default)]
struct Summary {
    dropped: u64,
    capped: bool,
    first_draws: u64,
    measured: u64,
    starvation_events: u64,
    p95_abs_estimate_us: Option<u64>,
    worst_abs_estimate_us: Option<u64>,
}
#[derive(Default)]
struct Stats {
    summary: Summary,
    recent: VecDeque<Event>,
    last: Option<(u64, u64)>,
    errors: Vec<u64>,
}
impl Stats {
    fn add(&mut self, row: Row) {
        match row.event {
            Event::Span { current: true, .. } => {
                if self.recent.len() >= 512 {
                    self.recent.pop_front();
                }
                self.recent.push_back(row.event);
            }
            Event::Starved { waiting: true, .. } => self.summary.starvation_events += 1,
            Event::Draw {
                epoch,
                source: Some((start, _)),
                estimated: false,
                screen_ns,
                ..
            } if self.last != Some((epoch, start)) => {
                self.last = Some((epoch, start));
                self.summary.first_draws += 1;
                for &span in self.recent.iter().rev() {
                    if let Event::Span {
                        epoch: id,
                        from,
                        through,
                        predicted_ns,
                        end_ns,
                        unmuted: true,
                        ..
                    } = span
                        && id == epoch
                        && from <= start
                        && start < through
                    {
                        let elapsed = (end_ns - predicted_ns) as u128 * (start - from) as u128
                            / (through - from) as u128;
                        self.errors
                            .push(screen_ns.abs_diff(predicted_ns + elapsed as u64) / 1000);
                        break;
                    }
                }
            }
            _ => (),
        }
    }
    fn finish(mut self, dropped: u64) -> Summary {
        self.summary.dropped = dropped;
        if !self.errors.is_empty() {
            self.errors.sort_unstable();
            self.summary.measured = self.errors.len() as u64;
            self.summary.p95_abs_estimate_us =
                Some(self.errors[(self.errors.len() * 95).div_ceil(100) - 1]);
            self.summary.worst_abs_estimate_us = self.errors.last().copied();
        }
        self.summary
    }
}
fn write(file: File, rx: mpsc::Receiver<Row>, dropped: Arc<AtomicU64>) -> std::io::Result<()> {
    let mut out = BufWriter::new(file);
    let mut written = 0;
    let mut buf = Vec::<u8>::with_capacity(512);
    let mut stats = Stats::default();
    for row in rx {
        let done = matches!(row.event, Event::End);
        if !stats.summary.capped || done {
            buf.clear();
            serde_json::to_writer(&mut buf, &row)?;
            buf.push(b'\n');
            if written + buf.len() > LIMIT && !done {
                stats.summary.capped = true;
            } else {
                stats.add(row);
                out.write_all(&buf)?;
                written += buf.len();
            }
        }
        if done {
            let summary = stats.finish(dropped.load(Ordering::Relaxed));
            serde_json::to_writer(
                &mut out,
                &serde_json::json!({"event":"summary","timing":summary}),
            )?;
            out.write_all(b"\n")?;
            break;
        }
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_draw_once_per_word_requires_an_unmuted_matching_source_span() {
        let mut stats = Stats::default();
        let span = |epoch, unmuted| Event::Span {
            epoch,
            output_frame: 960,
            frames: 480,
            rate: 48000,
            from: 320,
            through: 640,
            predicted_ns: 15_000_000,
            end_ns: 25_000_000,
            unmuted,
            current: true,
        };
        let draw = |epoch, at, estimated, screen_ns| Event::Draw {
            epoch,
            source: Some((at, 640)),
            estimated,
            refresh_ns: 16_666_667,
            draw_ns: 800_000,
            screen_ns,
        };
        for event in [
            span(3, true),
            draw(3, 480, false, 23_000_000), // +3 ms
            draw(3, 480, false, 39_000_000), // same word
            draw(3, 492, true, 70_000_000),  // interpolated
            draw(3, 640, false, 80_000_000), // beyond submission
            span(4, false),
            draw(4, 480, false, 90_000_000), // muted
            span(5, true),
            draw(5, 320, false, 14_000_000), // -1 ms
        ] {
            stats.add(Row { ns: 0, event });
        }
        let summary = stats.finish(2);
        assert_eq!(summary.first_draws, 4);
        assert_eq!(summary.measured, 2);
        assert_eq!(summary.p95_abs_estimate_us, Some(3000));
        assert_eq!(summary.worst_abs_estimate_us, Some(3000));
        assert_eq!(summary.dropped, 2);
    }

    #[test]
    fn log_requires_an_unused_path_and_finishes_despite_a_live_tap() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.jsonl");
        let tap = Tap::default();
        tap.record(Event::OutputLost);
        assert!(!path.exists());
        let writer = tap.start(&path, Instant::now())?;
        assert!(
            tap.start(&dir.path().join("other"), Instant::now())
                .is_err()
        );
        assert!(!dir.path().join("other").exists());
        tap.record(Event::Skip);
        writer.finish()?;
        let content = std::fs::read_to_string(&path)?;
        let events: Vec<_> = content
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["event"].clone())
            .collect();
        assert_eq!(events, ["start", "skip", "end", "summary"]);
        assert!(Tap::default().start(&path, Instant::now()).is_err());
        assert_eq!(std::fs::read_to_string(path)?, content);
        Ok(())
    }
}
