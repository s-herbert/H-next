//! Narrow feasibility adapter. Trusted, synthetic, one-frame-per-packet
//! YUV4MPEG2 only. This is not a general or untrusted file player.
use super::Picture;
use ffmpeg_sys_next as ff;
use std::{ffi::CString, path::Path, ptr};

struct Decoder {
    input: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    packet: *mut ff::AVPacket,
    frame: *mut ff::AVFrame,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: Decoder exclusively owns each handle, including partially
        // initialized state. These release functions accept null handles.
        unsafe {
            ff::av_frame_free(&mut self.frame);
            ff::av_packet_free(&mut self.packet);
            ff::avcodec_free_context(&mut self.codec);
            ff::avformat_close_input(&mut self.input);
        }
    }
}

fn check(code: i32) -> Result<(), String> {
    if code < 0 {
        Err(format!("FFmpeg returned {code}"))
    } else {
        Ok(())
    }
}

/// Blocking. Call on the decode worker. The frame is copied before release.
pub fn read_fixture(path: &Path, seconds: u32) -> Result<Picture, String> {
    let path = CString::new(
        path.canonicalize()
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("invalid path")?,
    )
    .map_err(|e| e.to_string())?;
    let mut d = Decoder {
        input: ptr::null_mut(),
        codec: ptr::null_mut(),
        packet: ptr::null_mut(),
        frame: ptr::null_mut(),
    };
    // SAFETY: the demuxer is forced, inputs are trusted fixtures, all handles
    // are live until Drop. Decode only one software YUV420P frame at a time.
    unsafe {
        let format = ff::av_find_input_format(c"yuv4mpegpipe".as_ptr());
        if format.is_null() {
            return Err("missing Y4M demuxer".into());
        }
        check(ff::avformat_open_input(
            &mut d.input,
            path.as_ptr(),
            format,
            ptr::null_mut(),
        ))?;
        check(ff::avformat_find_stream_info(d.input, ptr::null_mut()))?;
        if (*d.input).nb_streams != 1 {
            return Err("expected one video stream".into());
        }
        let stream = &**(*d.input).streams;
        let params = &*stream.codecpar;
        if params.codec_id != ff::AVCodecID::AV_CODEC_ID_RAWVIDEO
            || stream.time_base.num != 1
            || stream.time_base.den != 1
            || params.width != 64
            || params.height != 36
        {
            return Err("expected 64x36 raw video at 1 fps".into());
        }
        let decoder = ff::avcodec_find_decoder(params.codec_id);
        if decoder.is_null() {
            return Err("raw decoder unavailable".into());
        }
        d.codec = ff::avcodec_alloc_context3(decoder);
        d.frame = ff::av_frame_alloc();
        d.packet = ff::av_packet_alloc();
        if d.codec.is_null() || d.frame.is_null() || d.packet.is_null() {
            return Err("video allocation failed".into());
        }
        check(ff::avcodec_parameters_to_context(d.codec, params))?;
        check(ff::avcodec_open2(d.codec, decoder, ptr::null_mut()))?;
        check(ff::av_seek_frame(
            d.input,
            0,
            i64::from(seconds),
            ff::AVSEEK_FLAG_BACKWARD,
        ))?;
        ff::avcodec_flush_buffers(d.codec);
        // A backward seek may land before the requested frame.
        for _ in 0..72 {
            check(ff::av_read_frame(d.input, d.packet))?;
            check(ff::avcodec_send_packet(d.codec, d.packet))?;
            ff::av_packet_unref(d.packet);
            check(ff::avcodec_receive_frame(d.codec, d.frame))?;
            if (*d.frame).pts >= i64::from(seconds) {
                break;
            }
            ff::av_frame_unref(d.frame);
        }
        let f = &*d.frame;
        if f.pts != i64::from(seconds)
            || f.width != 64
            || f.height != 36
            || f.format != ff::AVPixelFormat::AV_PIX_FMT_YUV420P as i32
        {
            return Err(format!(
                "wanted {seconds}s, got pts {} format {} size {}x{}",
                f.pts, f.format, f.width, f.height
            ));
        }
        let mut packed = vec![0; 64 * 36 * 3 / 2];
        let mut offset = 0;
        for (i, width) in [64usize, 32, 32].into_iter().enumerate() {
            if f.data[i].is_null() || f.linesize[i] < (width as i32) {
                return Err("invalid plane".into());
            }
            for y in 0..if i == 0 { 36 } else { 18 } {
                let row =
                    std::slice::from_raw_parts(f.data[i].add(y * f.linesize[i] as usize), width);
                packed[offset..offset + width].copy_from_slice(row);
                offset += width;
            }
        }
        Ok(Picture {
            pts_seconds: seconds,
            yuv: packed.into(),
        })
    }
}
