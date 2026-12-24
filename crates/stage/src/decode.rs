//! File-bound FFmpeg adapter for trusted local media. A reader owns one
//! demuxer, one decoder, its conversion buffers and one file, all on the
//! calling worker thread. Readers never borrow GPU or audio-device handles.
mod convert;
mod io;

use super::{Frame, Orientation};
use ffmpeg_sys_next as ff;
use std::{
    path::Path,
    ptr,
    sync::Arc,
    sync::atomic::{AtomicBool, Ordering},
};

pub use convert::snapshot_png;
type Result<T> = std::result::Result<T, &'static str>;
const US: ff::AVRational = ff::AVRational {
    num: 1,
    den: 1_000_000,
};
const MAX_TIME: i64 = 7 * 24 * 60 * 60 * 1_000_000;
const MAX_PIXELS: i64 = 4096 * 2304;
const MAX_SAMPLES: i32 = 131_072;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub duration_us: Option<i64>,
    pub video: bool,
    pub audio: bool,
}
#[derive(Debug)]
pub struct Sound {
    pub pts_us: i64,
    pub samples: Vec<[f32; 2]>,
}
#[derive(Debug)]
pub enum Unit {
    Picture(Frame, i64),
    Audio(Sound),
}

struct Codec {
    context: *mut ff::AVCodecContext,
    frame: *mut ff::AVFrame,
    packet: *mut ff::AVPacket,
}
impl Drop for Codec {
    fn drop(&mut self) {
        // These destructors accept null pointers during partial construction.
        unsafe {
            ff::av_frame_free(&mut self.frame);
            ff::av_packet_free(&mut self.packet);
            ff::avcodec_free_context(&mut self.context);
        }
    }
}
impl Codec {
    fn new(codec: *const ff::AVCodec) -> Result<Self> {
        if codec.is_null() {
            return Err("Codec unavailable");
        }
        // FFmpeg owns the static codec descriptor. Each allocation here is
        // owned by this wrapper and released even when another one fails.
        let state = unsafe {
            Self {
                context: ff::avcodec_alloc_context3(codec),
                frame: ff::av_frame_alloc(),
                packet: ff::av_packet_alloc(),
            }
        };
        if state.context.is_null() || state.packet.is_null() || state.frame.is_null() {
            return Err("Cannot allocate decoder");
        }
        Ok(state)
    }
}
pub struct Reader {
    input: io::Input,
    codec: Codec,
    stream: i32,
    scale: ff::AVRational,
    start: i64,
    next: i64,
    duration: i64,
    kind: Kind,
    convert: convert::Convert,
    pub info: Info,
    eos: bool,
    cancel: Arc<AtomicBool>,
}
fn check(code: i32, error: &'static str) -> Result<()> {
    if code >= 0 { Ok(()) } else { Err(error) }
}
fn rescale(t: i64, from: ff::AVRational, to: ff::AVRational) -> i64 {
    // Both rationals are positive and validated when the stream opens.
    unsafe { ff::av_rescale_q(t, from, to) }
}
pub fn supported(path: &Path) -> Option<Kind> {
    io::format(path).ok().map(|v| v.1)
}
impl Reader {
    /// Seek once on creation, then decode forward. Construct a fresh reader
    /// for every seek to isolate stale packets, resampler delay and EOF.
    pub fn open(
        path: &Path,
        kind: Kind,
        seek_us: i64,
        rate: u32,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self> {
        if !(0..=MAX_TIME).contains(&seek_us) || !(16_000..=192_000).contains(&rate) {
            return Err("Invalid media position or rate");
        }
        let input = io::Input::new(path, cancel.clone())?;
        // The input owns all streams until closed. Check the stream index,
        // codec data, time base and bounds before creating a decoder.
        unsafe {
            let ctx = input.format;
            let mut video_spec = ptr::null();
            let mut audio_spec = ptr::null();
            let video = ff::av_find_best_stream(
                ctx,
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                &mut video_spec,
                0,
            );
            let audio = ff::av_find_best_stream(
                ctx,
                ff::AVMediaType::AVMEDIA_TYPE_AUDIO,
                -1,
                -1,
                &mut audio_spec,
                0,
            );
            let stream = |i: i32| -> Option<&ff::AVStream> {
                if i < 0 || i as u32 >= (*ctx).nb_streams {
                    return None;
                }
                (*(*ctx).streams.add(i as usize)).as_ref()
            };
            let info = Info {
                video: stream(video)
                    .is_some_and(|s| s.disposition & ff::AV_DISPOSITION_ATTACHED_PIC == 0),
                audio: stream(audio).is_some(),
                duration_us: match (*ctx).duration {
                    t if t > MAX_TIME => {
                        return Err("Media duration exceeds the local player limit");
                    }
                    t if t > 0 => Some(t),
                    _ => None,
                },
            };
            let (index, spec) = match kind {
                Kind::Video if info.video => (video, video_spec),
                Kind::Audio if info.audio => (audio, audio_spec),
                Kind::Video => return Err("No playable video stream"),
                Kind::Audio => return Err("No playable audio stream"),
            };
            let s = stream(index).ok_or("Missing media stream")?;
            let scale = s.time_base;
            if scale.num <= 0 || scale.den <= 0 || s.codecpar.is_null() {
                return Err("Invalid media timing");
            }
            let params = &*s.codecpar;
            if kind == Kind::Video
                && (params.width <= 0
                    || params.height <= 0
                    || i64::from(params.width) * i64::from(params.height) > MAX_PIXELS)
            {
                return Err("Video dimensions exceed the player limit");
            }
            let orientation = if kind == Kind::Video {
                convert::stream_orientation(params)?
            } else {
                Orientation::default()
            };
            let codec = Codec::new(spec)?;
            check(
                ff::avcodec_parameters_to_context(codec.context, params),
                "Invalid codec parameters",
            )?;
            (*codec.context).thread_count = 2;
            (*codec.context).pkt_timebase = scale;
            (*codec.context).max_pixels = MAX_PIXELS;
            (*codec.context).max_samples = i64::from(MAX_SAMPLES);
            check(
                ff::avcodec_open2(codec.context, spec, ptr::null_mut()),
                "Cannot open media decoder",
            )?;
            let start = if (*ctx).start_time == ff::AV_NOPTS_VALUE {
                0
            } else {
                (*ctx).start_time
            };
            let fps = s.avg_frame_rate;
            let before = seek_us
                .saturating_sub(if kind == Kind::Audio { 200_000 } else { 0 })
                .max(0);
            if before > 0 {
                let pts = rescale(start.saturating_add(before), US, scale);
                check(
                    ff::av_seek_frame(ctx, index, pts, ff::AVSEEK_FLAG_BACKWARD),
                    "File cannot seek here",
                )?;
                ff::avcodec_flush_buffers(codec.context);
            }
            let duration = if fps.den > 0 && fps.num > 0 {
                (1_000_000 * i64::from(fps.den) / i64::from(fps.num)).clamp(1, 10_000_000)
            } else {
                33_333
            };
            Ok(Self {
                input,
                codec,
                stream: index,
                scale,
                start,
                next: before,
                duration,
                kind,
                info,
                eos: false,
                cancel,
                convert: convert::Convert::new(rate, orientation),
            })
        }
    }
    /// Drain all frames from each packet and delayed frames at EOF. Decoder
    /// reordering is complete before we interpret presentation timestamps.
    pub fn read(&mut self) -> Result<Option<Unit>> {
        let c = &mut self.codec;
        while !self.cancel.load(Ordering::Acquire) {
            // The worker serializes every operation on these handles. The
            // borrowed frame is copied out before the next receive.
            unsafe {
                let status = ff::avcodec_receive_frame(c.context, c.frame);
                if status == ff::AVERROR_EOF {
                    return self.convert.flush(self.next);
                }
                if status == 0 {
                    let f = &*c.frame;
                    let at = if f.best_effort_timestamp != ff::AV_NOPTS_VALUE {
                        f.best_effort_timestamp
                    } else {
                        f.pts
                    };
                    let pts = if at == ff::AV_NOPTS_VALUE {
                        self.next
                    } else {
                        rescale(at, self.scale, US).saturating_sub(self.start)
                    };
                    if !(-MAX_TIME..=MAX_TIME).contains(&pts) {
                        return Err("Invalid frame timestamp");
                    }
                    match self.kind {
                        Kind::Video => {
                            let duration = if f.duration > 0 {
                                rescale(f.duration, self.scale, US).clamp(1, MAX_TIME)
                            } else {
                                self.duration
                            };
                            self.next = pts.saturating_add(duration);
                            return self
                                .convert
                                .picture(f, pts, &self.cancel)
                                .map(|v| Some(Unit::Picture(v, duration)));
                        }
                        Kind::Audio => {
                            let sound = self.convert.sound(f, &*c.context, pts)?;
                            self.next = pts.saturating_add(
                                i64::from(f.nb_samples) * 1_000_000 / i64::from(f.sample_rate),
                            );
                            if !sound.samples.is_empty() {
                                return Ok(Some(Unit::Audio(sound)));
                            }
                            continue;
                        }
                    }
                }
                if status != -ff::EAGAIN || self.eos {
                    return Err("Media decoder could not drain");
                }
                loop {
                    ff::av_packet_unref(c.packet);
                    if self.cancel.load(Ordering::Acquire) {
                        return Err("Cancelled");
                    }
                    let read = ff::av_read_frame(self.input.format, c.packet);
                    if read == ff::AVERROR_EOF {
                        self.eos = true;
                        check(
                            ff::avcodec_send_packet(c.context, ptr::null()),
                            "Cannot flush decoder",
                        )?;
                        break;
                    }
                    check(read, "Cannot read media packet")?;
                    if (*c.packet).stream_index == self.stream {
                        if !(0..=64 * 1024 * 1024).contains(&(*c.packet).size) {
                            return Err("Oversized packet");
                        }
                        let sent = ff::avcodec_send_packet(c.context, c.packet);
                        ff::av_packet_unref(c.packet);
                        check(sent, "Media packet was rejected")?;
                        break;
                    }
                }
            }
        }
        Err("Cancelled")
    }
}
#[cfg(test)]
mod tests;
