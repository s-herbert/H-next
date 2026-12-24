use super::*;
use std::mem::MaybeUninit;

/// Display matrix entries use native-endian 16.16 basis vectors. Ignore
/// the origin translation by fitting the oriented rectangle to the stage.
/// Reject perspective and non-orthogonal sources instead of silently
/// showing or sharing a different picture.
fn orientation([a, b, u, c, d, v, _, _, w]: [i32; 9]) -> Result<Orientation> {
    if u != 0 || v != 0 || w <= 0 {
        return Err("Unsupported video perspective");
    }
    let small = |v: i32| v.unsigned_abs() <= 2;
    let (transpose, x, y) = if small(a) && small(d) && !small(b) && !small(c) {
        (true, c, b)
    } else if small(b) && small(c) && !small(a) && !small(d) {
        (false, a, d)
    } else {
        return Err("Unsupported video rotation");
    };
    if x.unsigned_abs().abs_diff(y.unsigned_abs()) > 2 {
        return Err("Unsupported nonuniform video transform");
    }
    Ok(Orientation {
        transpose,
        flipped: [x < 0, y < 0],
    })
}

/// Caller must keep the owning FFmpeg stream or frame alive. The side data
/// is a byte buffer, so no alignment of the matrix is assumed.
unsafe fn matrix(data: *const u8, len: usize) -> Result<Orientation> {
    if data.is_null() || len < std::mem::size_of::<[i32; 9]>() {
        return Err("Invalid video orientation");
    }
    orientation(unsafe { data.cast::<[i32; 9]>().read_unaligned() })
}

pub(super) fn stream_orientation(p: &ff::AVCodecParameters) -> Result<Orientation> {
    if p.nb_coded_side_data <= 0 || p.coded_side_data.is_null() {
        return Ok(Orientation::default());
    }
    // p belongs to the open stream until Reader::open returns.
    unsafe {
        let side = ff::av_packet_side_data_get(
            p.coded_side_data,
            p.nb_coded_side_data,
            ff::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        match side.as_ref() {
            Some(value) => matrix(value.data, value.size),
            None => Ok(Orientation::default()),
        }
    }
}

/// Slots stay alive through the worker, stage, snapshot and inspection.
/// Reuse only when the decoder owns the sole reference. Backpressure also
/// applies if a consumer keeps old full-size frames after acknowledgement.
#[derive(Default)]
struct Pool {
    slots: Vec<Arc<[u8]>>,
}
impl Pool {
    fn slot(&mut self, size: usize) -> Result<usize> {
        self.slots.retain(|slot| {
            (slot.len() == size && Arc::weak_count(slot) == 0) || Arc::strong_count(slot) > 1
        });
        let index = if let Some(i) = self
            .slots
            .iter_mut()
            .position(|slot| slot.len() == size && Arc::get_mut(slot).is_some())
        {
            i
        } else {
            let held = self.slots.iter().map(|s| s.len()).sum::<usize>();
            if held + size > 256 * 1024 * 1024 || self.slots.len() >= 12 {
                return Err("Video frame budget exhausted");
            }
            // A zero-filled byte slice is fully initialized.
            let empty = unsafe { Arc::<[u8]>::new_zeroed_slice(size).assume_init() };
            self.slots.push(empty);
            self.slots.len() - 1
        };
        Ok(index)
    }

    /// A window can retain the submitted frame through a long resize. Only
    /// the reader may wait for a slot, and cancellation always wins. Bound
    /// the wait for a consumer that keeps every delivered frame forever.
    fn acquire(&mut self, size: usize, cancel: &AtomicBool) -> Result<&mut Arc<[u8]>> {
        use std::time::{Duration, Instant};
        let mut blocked = None;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err("Cancelled");
            }
            match self.slot(size) {
                Ok(index) => return Ok(&mut self.slots[index]),
                Err(e) => {
                    if blocked.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(2)
                    {
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }
    #[cfg(test)]
    fn reserve(&mut self, size: usize) -> Result<&mut Arc<[u8]>> {
        let index = self.slot(size)?;
        Ok(&mut self.slots[index])
    }
}

pub(super) struct Convert {
    pool: Pool,
    orientation: Orientation,
    rate: i32,
    swr: *mut ff::SwrContext,
    layout: *mut ff::AVChannelLayout,
    input: Option<(i32, i32)>,
    sws: *mut ff::SwsContext,
    frame: *mut ff::AVFrame,
    drained: bool,
}
impl Drop for Convert {
    fn drop(&mut self) {
        // Handles are exclusively owned here and may be null on error.
        unsafe {
            ff::swr_free(&mut self.swr);
            if !self.layout.is_null() {
                ff::av_channel_layout_uninit(self.layout);
                ff::av_free(self.layout.cast());
            }
            ff::sws_free_context(&mut self.sws);
            ff::av_frame_free(&mut self.frame);
        }
    }
}
impl Convert {
    pub(super) fn new(rate: u32, orientation: Orientation) -> Self {
        Self {
            pool: Pool::default(),
            orientation,
            rate: rate as i32,
            swr: ptr::null_mut(),
            input: None,
            layout: ptr::null_mut(),
            sws: ptr::null_mut(),
            frame: ptr::null_mut(),
            drained: false,
        }
    }
    pub(super) fn picture(
        &mut self,
        f: &ff::AVFrame,
        pts_us: i64,
        cancel: &AtomicBool,
    ) -> Result<Frame> {
        if f.width <= 0
            || f.height <= 0
            || f.width > 8192
            || f.height > 8192
            || i64::from(f.width) * i64::from(f.height) > MAX_PIXELS
            || f.data[0].is_null()
        {
            return Err("Unsupported picture dimensions");
        }
        let sar = f.sample_aspect_ratio;
        let aspect = if sar.den > 0 && sar.num > 0 {
            f64::from(sar.num) / f64::from(sar.den)
        } else {
            1.
        };
        let w = (f64::from(f.width) * aspect).round().clamp(1., 8192.) as i32;
        let h = f.height;
        if i64::from(w) * i64::from(h) > MAX_PIXELS {
            return Err("Unsupported display aspect");
        }
        // The software scaler reads FFmpeg-owned planes and writes to a
        // reusable, refcounted RGBA frame. Strip padding when crossing to GPU.
        unsafe {
            let side =
                ff::av_frame_get_side_data(f, ff::AVFrameSideDataType::AV_FRAME_DATA_DISPLAYMATRIX);
            let orientation = match side.as_ref() {
                Some(value) => matrix(value.data, value.size)?,
                None => self.orientation,
            };
            if self.sws.is_null() {
                self.sws = ff::sws_alloc_context();
                self.frame = ff::av_frame_alloc();
            }
            if self.sws.is_null() || self.frame.is_null() {
                return Err("Cannot allocate video scaler");
            }
            if (*self.frame).width != w || (*self.frame).height != h {
                ff::av_frame_unref(self.frame);
                (*self.frame).width = w;
                (*self.frame).height = h;
                (*self.frame).format = ff::AVPixelFormat::AV_PIX_FMT_RGBA as i32;
                (*self.frame).color_range = ff::AVColorRange::AVCOL_RANGE_JPEG;
                (*self.frame).colorspace = ff::AVColorSpace::AVCOL_SPC_RGB;
                check(
                    ff::av_frame_get_buffer(self.frame, 32),
                    "Cannot allocate RGBA plane",
                )?;
            }
            check(
                ff::av_frame_make_writable(self.frame),
                "Cannot reuse video buffer",
            )?;
            check(
                ff::sws_scale_frame(self.sws, self.frame, f),
                "Unsupported video pixel format",
            )?;
            let converted = &*self.frame;
            if converted.data[0].is_null() || converted.linesize[0] < w * 4 {
                return Err("Invalid video stride");
            }
            let pitch = converted.linesize[0] as usize;
            let row = w as usize * 4;
            let bytes = self.pool.acquire(row * h as usize, cancel)?;
            let to = Arc::get_mut(bytes)
                .ok_or("Video buffer in use")?
                .as_mut_ptr();
            for y in 0..h as usize {
                ptr::copy_nonoverlapping(converted.data[0].add(y * pitch), to.add(y * row), row)
            }
            Ok(Frame {
                orientation,
                width: w as u32,
                height: h as u32,
                rgba: bytes.clone(),
                pts_us,
            })
        }
    }
    pub(super) fn sound(
        &mut self,
        f: &ff::AVFrame,
        codec: &ff::AVCodecContext,
        pts: i64,
    ) -> Result<Sound> {
        if !(8_000..=384_000).contains(&f.sample_rate)
            || !(1..=MAX_SAMPLES).contains(&f.nb_samples)
            || !(1..=16).contains(&f.ch_layout.nb_channels)
            || f.extended_data.is_null()
            || codec.sample_fmt as i32 != f.format
        {
            return Err("Unsupported audio format");
        }
        // Do not feed a changed channel layout into a live resampler. A
        // decoder restart must establish a fresh clock and new conversion.
        unsafe {
            if let Some(spec) = self.input {
                if spec != (f.sample_rate, f.format)
                    || ff::av_channel_layout_compare(self.layout, &f.ch_layout) != 0
                {
                    return Err("Audio format changed during playback");
                }
            } else {
                self.layout = ff::av_mallocz(std::mem::size_of::<ff::AVChannelLayout>()).cast();
                if self.layout.is_null() {
                    return Err("Cannot allocate channel layout");
                }
                check(
                    ff::av_channel_layout_copy(self.layout, &f.ch_layout),
                    "Invalid audio channels",
                )?;
                let mut stereo = MaybeUninit::<ff::AVChannelLayout>::uninit();
                ff::av_channel_layout_default(stereo.as_mut_ptr(), 2);
                let status = ff::swr_alloc_set_opts2(
                    &mut self.swr,
                    stereo.as_ptr(),
                    ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
                    self.rate,
                    self.layout,
                    codec.sample_fmt,
                    f.sample_rate,
                    0,
                    ptr::null_mut(),
                );
                ff::av_channel_layout_uninit(stereo.as_mut_ptr());
                check(status, "Cannot allocate audio converter")?;
                check(ff::swr_init(self.swr), "Cannot initialize audio converter")?;
                self.input = Some((f.sample_rate, f.format));
            }
            let delay = ff::swr_get_delay(self.swr, 1_000_000);
            self.audio(
                pts.saturating_sub(delay),
                f.extended_data.cast(),
                f.nb_samples,
            )
        }
    }
    pub(super) fn flush(&mut self, pts: i64) -> Result<Option<Unit>> {
        if self.swr.is_null() || self.drained {
            return Ok(None);
        }
        self.drained = true;
        let delay = unsafe { ff::swr_get_delay(self.swr, 1_000_000) };
        let block = self.audio(pts.saturating_sub(delay), ptr::null(), 0)?;
        Ok((!block.samples.is_empty()).then_some(Unit::Audio(block)))
    }
    fn audio(&mut self, pts_us: i64, data: *const *const u8, count: i32) -> Result<Sound> {
        // The output is one packed stereo float plane. Input planes belong
        // to the frame for the duration of this call or are null to drain.
        unsafe {
            let capacity = ff::swr_get_out_samples(self.swr, count);
            if !(0..=524_288).contains(&capacity) {
                return Err("Oversized audio packet");
            }
            let mut samples = vec![[0f32; 2]; capacity as usize];
            let out = samples.as_mut_ptr().cast::<u8>();
            let n = ff::swr_convert(self.swr, &out, capacity, data, count);
            check(n, "Cannot resample media audio")?;
            samples.truncate(n as usize);
            for sample in samples.iter_mut().flatten() {
                if !sample.is_finite() {
                    *sample = 0.
                }
            }
            Ok(Sound { pts_us, samples })
        }
    }
}

/// Encode just the submitted source frame. No window pixels, overlays, file
/// metadata or microphone data can reach this function.
pub fn snapshot_png(input: &Frame) -> Result<Vec<u8>> {
    let (w, h) = input.display_size();
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h * 4 != input.rgba.len() {
        return Err("Invalid capture dimensions");
    }
    let scale = (w.max(h) as f64 / 1024.).max(1.);
    let width = (w as f64 / scale).round().max(1.) as usize;
    let height = (h as f64 / scale).round().max(1.) as usize;
    // Allocate one RGB frame and a single packet. AV_CODEC_ID_PNG accepts
    // RGB24 with no lookahead. Area averaging avoids sampling only a stripe.
    unsafe {
        let spec = ff::avcodec_find_encoder(ff::AVCodecID::AV_CODEC_ID_PNG);
        let c = Codec::new(spec)?;
        let format = ff::AVPixelFormat::AV_PIX_FMT_RGB24;
        (*c.context).width = width as i32;
        (*c.context).height = height as i32;
        (*c.context).pix_fmt = format;
        (*c.context).time_base = ff::AVRational { num: 1, den: 1 };
        (*c.context).thread_count = 1;
        check(
            ff::avcodec_open2(c.context, spec, ptr::null_mut()),
            "Cannot open PNG encoder",
        )?;
        let f = &mut *c.frame;
        f.width = width as i32;
        f.height = height as i32;
        f.format = format as i32;
        f.pts = 0;
        check(
            ff::av_frame_get_buffer(f, 32),
            "Cannot allocate capture buffer",
        )?;
        if f.data[0].is_null() || f.linesize[0] < width as i32 * 3 {
            return Err("Invalid encoder stride");
        }
        for y in 0..height {
            let row = std::slice::from_raw_parts_mut(
                f.data[0].add(y * f.linesize[0] as usize),
                width * 3,
            );
            for x in 0..width {
                let mut sum = [0u32; 3];
                let mut count = 0;
                for sy in (y * h / height)..((y + 1) * h / height) {
                    for sx in (x * w / width)..((x + 1) * w / width) {
                        let from = 4 * input.source_pixel(sx, sy);
                        for (slot, &byte) in sum.iter_mut().zip(&input.rgba[from..from + 3]) {
                            *slot += u32::from(byte)
                        }
                        count += 1;
                    }
                }
                for (slot, total) in row[3 * x..3 * x + 3].iter_mut().zip(sum) {
                    *slot = (total / count.max(1)) as u8
                }
            }
        }
        check(ff::avcodec_send_frame(c.context, f), "Cannot encode frame")?;
        check(
            ff::avcodec_receive_packet(c.context, c.packet),
            "Cannot read encoded frame",
        )?;
        let packet = &*c.packet;
        if packet.data.is_null() || !(1..=4 * 1024 * 1024).contains(&packet.size) {
            return Err("Invalid PNG output");
        }
        Ok(std::slice::from_raw_parts(packet.data, packet.size as usize).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_frames_cannot_be_reused_or_exceed_the_budget() {
        let mut pool = Pool::default();
        let mut held: Vec<_> = (0..12).map(|_| pool.reserve(32).unwrap().clone()).collect();
        assert!(pool.reserve(32).is_err());
        let addr = held.pop().unwrap().as_ptr();
        assert_eq!(pool.reserve(32).unwrap().as_ptr(), addr);
        assert!(pool.reserve(256 * 1024 * 1024).is_err());
        drop(held);
        pool.reserve(64).unwrap();
        assert_eq!(pool.slots.len(), 1);
    }

    #[test]
    fn backpressure_reuses_a_released_slot_and_respects_cancel() {
        let mut pool = Pool::default();
        let mut held: Vec<_> = (0..12).map(|_| pool.reserve(32).unwrap().clone()).collect();
        let released = held.pop().unwrap();
        let address = released.as_ptr();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                drop(released);
            });
            let slot = pool.acquire(32, &AtomicBool::new(false)).unwrap();
            assert_eq!(address, slot.as_ptr());
            held.push(slot.clone());
        });
        assert_eq!(pool.slots.len(), 12);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(5));
                cancel.store(true, Ordering::Release)
            });
            assert_eq!(pool.acquire(32, &cancel).unwrap_err(), "Cancelled");
        });
    }

    #[test]
    fn reject_ambiguous_transforms() {
        let s = 1 << 16;
        assert!(orientation([s, 0, 0, 1 << 14, s, 0, 0, 0, 1 << 30]).is_err());
        assert!(orientation([s, 0, 0, 0, s, 1, 0, 0, 1 << 30]).is_err());
        assert!(orientation([s, 0, 0, 0, s / 2, 0, 0, 0, 1 << 30]).is_err());
        assert_eq!(
            orientation([-s, 0, 0, 0, s, 0, s, 0, 1 << 30]).unwrap(),
            Orientation {
                transpose: false,
                flipped: [true, false]
            }
        );
    }
}
