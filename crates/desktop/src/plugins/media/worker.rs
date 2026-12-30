//! Each stream gets a cancellable, bounded queue. File playback can block a
//! decoder without blocking the other reader or the call-owner thread.
use super::*;
use h_call::media::Tempo;
use h_stage::decode::{Info, Kind, Reader, Unit};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
};

const MAX_READERS: usize = 12;
static READERS: AtomicUsize = AtomicUsize::new(0);
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        READERS.fetch_sub(1, Ordering::AcqRel);
    }
}
type Status<T> = std::result::Result<T, &'static str>;

pub enum Chunk {
    Info(Info),
    Image(Frame, i64),
    Sound(Vec<[f32; 2]>),
    End,
}
pub(super) struct Request {
    path: PathBuf,
    kind: Kind,
    clock: Timeline,
    rate: u32,
    queued: std::time::Instant,
}

pub(super) enum Task {
    Pending(Request),
    Started {
        input: Receiver<Status<Chunk>>,
        stop: Arc<AtomicBool>,
    },
}
impl Drop for Task {
    fn drop(&mut self) {
        if let Self::Started { stop, .. } = self {
            stop.store(true, Ordering::Release);
        }
    }
}
impl Task {
    /// The controller may receive many seek/offset changes before its next
    /// tick. Only start decoding the final one. Revoking a deck is immediate,
    /// even when an older reader is still unwinding in a codec or a file read.
    pub fn new(path: PathBuf, kind: Kind, clock: Timeline, rate: u32) -> Self {
        Self::Pending(Request {
            path,
            kind,
            clock,
            rate,
            queued: std::time::Instant::now(),
        })
    }
    pub fn poll(&mut self) -> Result<Option<Chunk>> {
        if let Self::Pending(request) = self {
            if READERS
                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                    (n < MAX_READERS).then_some(n + 1)
                })
                .is_err()
            {
                if request.queued.elapsed().as_secs() >= 2 {
                    return Err(Error::Invalid("Media readers busy. Try again."));
                }
                return Ok(None);
            }
            let lease = Lease;
            let Request {
                ref mut path,
                kind,
                clock,
                rate,
                ..
            } = *request;
            let path = std::mem::take(path);
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = stop.clone();
            let (tx, input) = sync_channel(if kind == Kind::Video { 1 } else { 6 });
            std::thread::Builder::new()
                .name(format!("local-{kind:?}"))
                .spawn(move || {
                    let _lease = lease;
                    let result = match kind {
                        Kind::Video => video(&path, clock, &tx, cancel),
                        Kind::Audio => audio(&path, clock, rate, &tx, cancel),
                    };
                    let _ = tx.send(result.map(|()| Chunk::End));
                })?;
            *self = Self::Started { input, stop };
        }
        let Self::Started { input, .. } = self else {
            unreachable!()
        };
        match input.try_recv() {
            Ok(Err(message)) => Err(Error::Invalid(message)),
            Ok(Ok(c)) => Ok(Some(c)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(Error::Invalid("Media reader stopped")),
        }
    }
}

fn send(tx: &SyncSender<Status<Chunk>>, item: Chunk) -> Status<()> {
    tx.send(Ok(item)).map_err(|_| "Cancelled")
}
fn video(
    path: &Path,
    clock: Timeline,
    tx: &SyncSender<Status<Chunk>>,
    cancel: Arc<AtomicBool>,
) -> Status<()> {
    let at = clock.anchor_us;
    let mut r = Reader::open(path, Kind::Video, at, 48_000, cancel)?;
    send(tx, Chunk::Info(r.info))?;
    let mut latest = None;
    while let Some(Unit::Picture(frame, duration)) = r.read()? {
        if frame.pts_us <= at {
            latest = Some((frame, duration));
            continue;
        }
        if let Some((f, d)) = latest.take() {
            send(tx, Chunk::Image(f, d))?
        }
        send(tx, Chunk::Image(frame, duration))?;
    }
    if let Some((f, d)) = latest {
        send(tx, Chunk::Image(f, d))?
    }
    Ok(())
}

fn push(
    tx: &SyncSender<Status<Chunk>>,
    tempo: &mut Tempo,
    pcm: &[[f32; 2]],
    done: bool,
) -> Status<()> {
    tempo.feed(pcm);
    while let Some(block) = tempo.take(done) {
        send(tx, Chunk::Sound(block))?
    }
    Ok(())
}
fn audio(
    path: &Path,
    clock: Timeline,
    rate: u32,
    tx: &SyncSender<Status<Chunk>>,
    cancel: Arc<AtomicBool>,
) -> Status<()> {
    let at = clock.sound(0);
    let mut reader = Reader::open(path, Kind::Audio, at.max(0), rate, cancel.clone())?;
    send(tx, Chunk::Info(reader.info))?;
    let mut tempo = Tempo::new(rate, clock.speed);
    let mut source = 0i64;
    let mut started = false;
    while let Some(Unit::Audio(sound)) = reader.read()? {
        let delta = (i128::from(sound.pts_us) - i128::from(at)) * i128::from(rate);
        let next = (delta / 1_000_000) as i64;
        let drift = next - source;
        // Millisecond timebases produce alternating sample rounding errors.
        // Keep the contiguous sample counter through those tiny differences.
        let adjust = if started && drift.abs() * 1000 < 2 * i64::from(rate) {
            0
        } else {
            drift
        };
        if adjust > i64::from(rate) * 45 {
            return Err("Discontinuous sound timestamps");
        }
        if adjust > 0 {
            let empty = [[0.; 2]; 1024];
            while source < next {
                if cancel.load(Ordering::Acquire) {
                    return Err("Cancelled");
                }
                let n = (next - source).min(1024);
                push(tx, &mut tempo, &empty[..n as usize], false)?;
                source += n;
            }
        }
        let skip = (-adjust).max(0) as usize;
        if skip >= sound.samples.len() {
            continue;
        }
        for chunk in sound.samples[skip..].chunks(2048) {
            push(tx, &mut tempo, chunk, false)?;
            source += chunk.len() as i64;
        }
        started = true;
    }
    push(tx, &mut tempo, &[], true)
}
