//! Streaming mono speech. Transpose by sampling the original waveform,
//! change duration with short correlation-aligned overlap-add grains. The
//! rational source cursor always counts original frames, never padding.
use crate::speech::RATE;
use std::f64::consts::PI;

#[derive(Default, Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct Color {
    pub presence: i32,
    pub doubles: u32,
    pub room: u32,
}
struct Space {
    delay: Vec<f32>,
    room: [Vec<f32>; 4],
    n: usize,
    low: f32,
    settings: Color,
}
impl Space {
    fn new(rate: usize, settings: Color) -> Self {
        Self {
            delay: vec![0.; rate / 24],
            room: [31, 37, 43, 47].map(|ms| vec![0.; ms * rate / 1000]),
            n: 0,
            low: 0.,
            settings,
        }
    }
    fn process(&mut self, mut x: f32) -> [f32; 2] {
        let p = self.settings;
        if p == Color::default() {
            return [x, x];
        }
        self.low += 0.18 * (x - self.low);
        x += (x - self.low) * p.presence.clamp(-100, 100) as f32 * 0.006;
        let mut out = [x, x];
        let d = self.delay.len();
        self.delay[self.n % d] = x;
        for (i, f) in out.iter_mut().enumerate() {
            *f += self.delay[(self.n + d * (i + 1) / 4) % d] * p.doubles.min(100) as f32 * 0.005;
        }
        for (i, tap) in self.room.iter_mut().enumerate() {
            let at = self.n % tap.len();
            out[i % 2] += tap[at] * p.room.min(100) as f32 * 0.002;
            tap[at] = x + 0.68 * tap[at];
        }
        self.n += 1;
        out
    }
}

const RADIUS: usize = 8;
const PHASES: usize = 256;
struct Kernel {
    pitch: u32,
    table: Vec<[f32; RADIUS * 2]>,
}
impl Kernel {
    fn new(rate: u32, pitch: u32) -> Self {
        let cutoff = (rate as f64 * 1000. / (RATE as f64 * pitch as f64)).min(1.);
        let mut table = Vec::with_capacity(PHASES);
        for i in 0..PHASES {
            let mut weights = [0.; RADIUS * 2];
            for (j, w) in weights.iter_mut().enumerate() {
                let x = j as f64 - RADIUS as f64 + 1. - i as f64 / PHASES as f64;
                let a = x * cutoff * PI;
                *w = (if a == 0. { 1. } else { a.sin() / a }
                    * (1. + (x * PI / RADIUS as f64).cos())) as f32;
            }
            let norm = weights.iter().sum::<f32>();
            for w in &mut weights {
                *w /= norm
            }
            table.push(weights);
        }
        Self { pitch, table }
    }
    fn sample(&self, x: &[f32], pos: f64) -> f32 {
        let index = pos as usize;
        if pos.fract() == 0.
            && let Some(&s) = x.get(index)
            && self.table[0][RADIUS - 1] > 0.9999
        {
            return s;
        }
        let w = &self.table[(pos.fract() * PHASES as f64) as usize];
        let mut sum = 0.;
        for (j, a) in w.iter().enumerate() {
            let n = (index + j + 1).saturating_sub(RADIUS);
            // Outside the sealed source the signal is silence. Repeating
            // the last sample can turn a single transient into a DC step.
            if let Some(value) = x.get(n) {
                sum += value * a;
            }
        }
        sum
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub pcm: [f32; 2],
    pub through: u64,
}
pub struct Stretch {
    device: u32,
    cursor: u64,
    offset: u64,
    pcm: Vec<f32>,
    overlap: Vec<f32>,
    kernel: Kernel,
    color: Space,
    bypass: bool,
}
impl Stretch {
    pub fn new(device: u32, color: Color) -> Self {
        assert!((16000..=192000).contains(&device));
        Self {
            device,
            cursor: 0,
            offset: 0,
            pcm: vec![],
            overlap: vec![],
            kernel: Kernel::new(device, 1000),
            color: Space::new(device as usize, color),
            bypass: true,
        }
    }
    pub fn feed(&mut self, pcm: &[u8]) {
        for frame in pcm.as_chunks::<2>().0 {
            self.pcm
                .push(i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.)
        }
    }
    fn best(&self, base: f64, step: f64) -> f64 {
        if self.overlap.is_empty() {
            return base;
        }
        let mut best = (f64::MIN, 0);
        // Coarse decimated correlation, then a full-resolution refinement.
        for (radius, stride) in [(192isize, 8usize), (8, 1)] {
            let center = best.1;
            best.0 = f64::MIN;
            for shift in (center - radius..=center + radius).step_by(stride) {
                let candidate = base + shift as f64;
                if candidate < 0.
                    || (candidate + self.overlap.len() as f64 * step) >= self.pcm.len() as f64
                {
                    continue;
                }
                let mut sum = 0.;
                let mut energy = 1e-9;
                for (i, &y) in self.overlap.iter().enumerate().step_by(stride.min(4)) {
                    let x = self.pcm[(candidate + i as f64 * step) as usize] as f64;
                    sum += x * y as f64;
                    energy += x * x;
                }
                let score = sum / energy.sqrt() - shift.unsigned_abs() as f64 * 1e-6;
                if score > best.0 {
                    best = (score, shift)
                }
            }
        }
        (base + best.1 as f64).max(0.)
    }
    /// At most 32 ms of output per hop. A speed change never retimes
    /// samples that have already entered the device's output queue.
    pub fn render(&mut self, sealed: bool, tempo: u32, pitch: u32) -> Option<Vec<Sample>> {
        let denom = self.device as u64 * 1000;
        let end = (self.offset + self.pcm.len() as u64) * denom;
        if self.cursor >= end {
            return None;
        }
        let pitch = pitch.clamp(700, 1400);
        let tempo = tempo.clamp(500, 2000);
        // At the speed/pitch extremes a fixed 32 ms grain can stray
        // over 40 ms from its cue. Shorten it when the two rates diverge.
        let grain_ms = (12_000 / tempo.abs_diff(pitch).max(1)).clamp(12, 32);
        let hop = (self.device * grain_ms / 1000) as usize;
        let overlap = (self.device * 8 / 1000) as usize;
        let step = RATE as f64 * pitch as f64 / denom as f64;
        let stride = RATE as u64 * tempo as u64;
        let pos = self.cursor as f64 / denom as f64 - self.offset as f64;
        let bypass = tempo == pitch;
        // Centre an overlap-add grain on the same source interval as
        // the turn clock. A direct hop must also retain a real overlap
        // in case a tempo change arrives before the following hop.
        let centre = if self.cursor == 0 {
            pos
        } else {
            pos + hop as f64 * (stride as f64 / denom as f64 - step) * 0.5
        }
        .max(0.);
        let future = hop + overlap;
        let need =
            (centre + future as f64 * step).ceil() as usize + RADIUS + if bypass { 0 } else { 200 };
        if !sealed && (need > self.pcm.len() || self.cursor + hop as u64 * stride >= end) {
            return None;
        }
        if self.kernel.pitch != pitch {
            self.kernel = Kernel::new(self.device, pitch)
        }
        let n = ((end - self.cursor).div_ceil(stride) as usize).min(hop);
        let final_grain = self.cursor + n as u64 * stride >= end;
        let last_start = (self.pcm.len() as f64 - 1. - (n - 1) as f64 * step).max(0.);
        let start = if bypass {
            pos
        } else if final_grain {
            last_start
        } else {
            self.best(centre, step).min(last_start)
        };
        let fade = if final_grain {
            overlap.min(n.saturating_sub(1))
        } else {
            overlap
        };
        let mut frames = Vec::with_capacity(n);
        for i in 0..n {
            let mut x = self.kernel.sample(&self.pcm, start + i as f64 * step);
            if let Some(old) = self.overlap.get(i)
                && !(self.bypass && bypass)
                && i < fade
            {
                x = *old + (x - old) * i as f32 / fade as f32;
            }
            self.cursor = (self.cursor + stride).min(end);
            frames.push(Sample {
                through: self.cursor / denom,
                pcm: self.color.process(x),
            });
        }
        self.bypass = bypass;
        self.overlap.clear();
        if self.cursor < end {
            for i in 0..overlap {
                self.overlap
                    .push(self.kernel.sample(&self.pcm, start + (i + n) as f64 * step));
            }
        }
        let keep = (RATE / 32) as u64;
        let remove = (self.cursor / denom - self.offset).saturating_sub(keep) as usize;
        if remove > 0 {
            self.pcm.drain(..remove);
            self.offset += remove as u64;
        }
        Some(frames)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fractional_rate_end_and_speed_changes_never_count_padding() {
        for hz in [32000, 44100, 48000] {
            for (speed, pitch) in [(1000, 1000), (800, 950), (1250, 1000), (2000, 1300)] {
                let mut stretcher = Stretch::new(hz, Color::default());
                let mut positions = vec![];
                for _ in 0..20 {
                    stretcher.feed(&[0; 3200]);
                    while let Some(block) = stretcher.render(false, speed, pitch) {
                        positions.extend(block.into_iter().map(|s| s.through))
                    }
                }
                while let Some(block) = stretcher.render(true, speed, pitch) {
                    positions.extend(block.into_iter().map(|s| s.through))
                }
                assert!(positions.windows(2).all(|x| x[0] <= x[1]));
                assert_eq!(positions.last(), Some(&32000));
                assert_eq!(positions.len(), (hz * 1000).div_ceil(speed) as usize);
            }
        }
        let mut machine = Stretch::new(48000, Color::default());
        machine.feed(&vec![0; 64000]);
        let mut n = 0;
        let mut last = 0;
        while let Some(chunk) = machine.render(true, if n < 10 { 1000 } else { 1250 }, 1000) {
            assert!(chunk[0].through >= last);
            last = chunk.last().unwrap().through;
            n += 1;
        }
        assert_eq!(last, 32000);
    }
    #[test]
    fn final_input_does_not_turn_into_a_constant_or_disappear_when_retimed() {
        // A non-audible marker on the last real input sample. The grain
        // finishes there even when its pitch and duration differ.
        let mut fixture = vec![0u8; 8192];
        *fixture.last_mut().unwrap() = 64;
        for (tempo, pitch) in [
            (500, 1400),
            (800, 1000),
            (1250, 950),
            (2000, 700),
            (2000, 1000),
        ] {
            let mut machine = Stretch::new(RATE, Color::default());
            machine.feed(&fixture);
            let mut out = Vec::new();
            while let Some(block) = machine.render(true, tempo, pitch) {
                out.extend(block);
            }
            assert_eq!(out.last().unwrap().through, 4096);
            let marked = out.iter().filter(|x| x.pcm[0].abs() > 0.15).count();
            assert!(
                (1..=8).contains(&marked),
                "{tempo} / {pitch} produced {marked} marked samples"
            );
            assert!(
                out.last().unwrap().pcm[0] > 0.15,
                "{tempo} / {pitch} lost the tail"
            );
        }
    }

    #[test]
    fn speed_switches_are_independent_of_stream_packet_cuts() {
        fn convert(step: usize) -> Vec<Sample> {
            let mut fixture = vec![0u8; RATE as usize * 2];
            // Sparse impulses include the first sample beyond the 32 ms
            // direct hop. Its overlap must not depend on TCP framing.
            for i in [
                1031, 1043, 1148, 1601, 2318, 2330, 3207, 5136, 12121, 14201, 31771,
            ] {
                fixture[2 * i + 1] = 23;
            }
            let mut machine = Stretch::new(RATE, Color::default());
            let mut out = vec![];
            let mut count = 0;
            for packet in fixture.chunks(step).chain([&[][..]]) {
                machine.feed(packet);
                loop {
                    let (t, p) = [
                        (1000, 1000),
                        (800, 950),
                        (1250, 1000),
                        (500, 1400),
                        (2000, 700),
                    ][count % 5];
                    let Some(block) = machine.render(packet.is_empty(), t, p) else {
                        break;
                    };
                    out.extend(block);
                    count += 1;
                }
            }
            out
        }
        let whole = convert(RATE as usize * 2);
        let split = convert(2064);
        assert_eq!(whole.len(), split.len());
        for (i, (a, b)) in whole.iter().zip(&split).enumerate() {
            assert_eq!(a.through, b.through);
            assert_eq!(a.pcm, b.pcm, "packetization changed frame {i}");
        }
    }

    #[test]
    fn unity_preserves_samples_and_optional_returns_have_independent_channels() {
        let mut dry = Stretch::new(32000, Color::default());
        let mut fixture = [0; 3200];
        fixture[1] = 64;
        dry.feed(&fixture);
        let out = dry.render(true, 1000, 1000).unwrap();
        assert_eq!(out[0].pcm, [0.5, 0.5]);
        assert!(out[1..].iter().all(|f| f.pcm == [0., 0.]));
        let mut wet = Stretch::new(
            32000,
            Color {
                presence: 10,
                doubles: 50,
                room: 10,
            },
        );
        wet.feed(&fixture);
        let wet = wet.render(true, 1000, 1000).unwrap();
        assert!(wet.iter().any(|f| f.pcm[0] != f.pcm[1]));
    }
}
