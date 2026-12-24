//! FFmpeg sees a stream of bytes. Only Rust opens the selected file.
//! Refuse external tracks, network protocols and playlist demuxers.
use super::*;
use std::{
    ffi::{CStr, c_char, c_void},
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(super) fn format(path: &Path) -> Result<(&'static CStr, Kind)> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Missing media extension")?;
    Ok(match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "mov" => (c"mov", Kind::Video),
        "m4a" => (c"mov", Kind::Audio),
        "mkv" | "webm" => (c"matroska", Kind::Video),
        "avi" => (c"avi", Kind::Video),
        "mpg" | "mpeg" => (c"mpeg", Kind::Video),
        "y4m" => (c"yuv4mpegpipe", Kind::Video),
        "wav" => (c"wav", Kind::Audio),
        "mp3" => (c"mp3", Kind::Audio),
        "ogg" | "opus" => (c"ogg", Kind::Audio),
        "aac" => (c"aac", Kind::Audio),
        "flac" => (c"flac", Kind::Audio),
        _ => return Err("Choose a supported local audio or video file"),
    })
}
struct Source {
    file: File,
    len: i64,
    stop: Arc<AtomicBool>,
}
pub(super) struct Input {
    pub format: *mut ff::AVFormatContext,
    io: *mut ff::AVIOContext,
    _source: Box<Source>,
}
unsafe extern "C" fn deny(
    _: *mut ff::AVFormatContext,
    _: *mut *mut ff::AVIOContext,
    _: *const c_char,
    _: i32,
    _: *mut *mut ff::AVDictionary,
) -> i32 {
    -ff::EACCES
}
unsafe extern "C" fn stop(ptr: *mut c_void) -> i32 {
    // Opaque pointer always refers to the box held by the live Input.
    let s = unsafe { &*ptr.cast::<Source>() };
    s.stop.load(Ordering::Acquire) as i32
}
unsafe extern "C" fn read(ptr: *mut c_void, buffer: *mut u8, size: i32) -> i32 {
    let s = unsafe { &*ptr.cast::<Source>() };
    if s.stop.load(Ordering::Acquire) {
        return ff::AVERROR_EXIT;
    }
    if size <= 0 || buffer.is_null() {
        return -ff::EINVAL;
    }
    // AVIO provides exclusive access to size writable bytes. Initialize
    // before passing a slice to Read. File reads cannot cross this thread.
    let out = unsafe {
        buffer.write_bytes(0, size as usize);
        std::slice::from_raw_parts_mut(buffer, size as usize)
    };
    match (&s.file).read(out) {
        Ok(0) => ff::AVERROR_EOF,
        Ok(n) => n as i32,
        Err(_) => -ff::EIO,
    }
}
unsafe extern "C" fn seek(ptr: *mut c_void, pos: i64, mode: i32) -> i64 {
    let s = unsafe { &*ptr.cast::<Source>() };
    if s.stop.load(Ordering::Acquire) {
        return i64::from(ff::AVERROR_EXIT);
    }
    let target = match mode & !ff::AVSEEK_FORCE {
        ff::AVSEEK_SIZE => return s.len,
        0 if pos >= 0 => SeekFrom::Start(pos as u64),
        1 => SeekFrom::Current(pos),
        2 => SeekFrom::End(pos),
        _ => return -i64::from(ff::EINVAL),
    };
    (&s.file)
        .seek(target)
        .map_or(-i64::from(ff::EIO), |n| n as i64)
}
impl Drop for Input {
    fn drop(&mut self) {
        // With custom IO the demuxer never owns the AVIOContext. The
        // buffer can be replaced by FFmpeg so release its current pointer.
        unsafe {
            if !self.format.is_null() {
                if (*self.format).iformat.is_null() {
                    ff::avformat_free_context(self.format);
                } else {
                    ff::avformat_close_input(&mut self.format)
                }
            }
            if !self.io.is_null() {
                ff::av_free((*self.io).buffer.cast());
                (*self.io).buffer = ptr::null_mut();
                ff::avio_context_free(&mut self.io)
            }
        }
    }
}
impl Input {
    pub(super) fn new(path: &Path, stop_flag: Arc<AtomicBool>) -> Result<Self> {
        if !path.is_absolute() || stop_flag.load(Ordering::Acquire) {
            return Err("Local file unavailable");
        }
        #[cfg(windows)]
        {
            use std::path::{Component, Prefix};
            if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
                || path
                    .components()
                    .skip(1)
                    .any(|v| v.as_os_str().to_string_lossy().contains(':'))
            {
                return Err("Choose a local drive");
            }
        }
        let (name, _) = format(path)?;
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("File not found");
        }
        let file = File::open(path).map_err(|_| "Cannot open local file")?;
        let info = file
            .metadata()
            .map_err(|_| "Cannot read file information")?;
        if !info.is_file() || info.len() == 0 || info.len() > 1 << 40 {
            return Err("Invalid media file size");
        }
        let mut source = Box::new(Source {
            file,
            len: info.len() as i64,
            stop: stop_flag,
        });
        let opaque = ptr::from_mut(&mut *source).cast();
        // All pointers stay valid until the format context closes. The
        // demuxer is selected by extension, never by an embedded URL.
        unsafe {
            let demux = ff::av_find_input_format(name.as_ptr());
            if demux.is_null() {
                return Err("Missing demuxer");
            }
            let mut reader = Self {
                format: ff::avformat_alloc_context(),
                io: ptr::null_mut(),
                _source: source,
            };
            if reader.format.is_null() {
                return Err("Cannot allocate demuxer");
            }
            const CAP: i32 = 64 * 1024;
            let buffer = ff::av_malloc(CAP as usize);
            if buffer.is_null() {
                return Err("Cannot allocate media reader");
            }
            reader.io =
                ff::avio_alloc_context(buffer.cast(), CAP, 0, opaque, Some(read), None, Some(seek));
            if reader.io.is_null() {
                ff::av_free(buffer);
                return Err("Cannot initialize media reader");
            }
            (*reader.io).seekable = ff::AVIO_SEEKABLE_NORMAL;
            let ctx = &mut *reader.format;
            ctx.pb = reader.io;
            ctx.flags |= ff::AVFMT_FLAG_CUSTOM_IO;
            ctx.io_open = Some(deny);
            ctx.interrupt_callback = ff::AVIOInterruptCB {
                callback: Some(stop),
                opaque,
            };
            ctx.max_streams = 64;
            ctx.probesize = 8 * 1024 * 1024;
            ctx.max_analyze_duration = 5_000_000;
            ctx.max_probe_packets = 2048;
            check(
                ff::avformat_open_input(&mut reader.format, ptr::null(), demux, ptr::null_mut()),
                "Cannot open media container",
            )?;
            check(
                ff::avformat_find_stream_info(reader.format, ptr::null_mut()),
                "Cannot inspect media streams",
            )?;
            Ok(reader)
        }
    }
}
