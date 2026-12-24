//! Stereo time scaling for file workers. Make a single overlap decision for
//! both channels. An offset is measured on the source timeline before this
//! stage, never by buffering decoded pictures.
type Stereo = [f32; 2];

pub struct Tempo {
    hop: usize,
    overlap: usize,
    seek: usize,
    speed: u64,
    origin: u64,
    input: Vec<Stereo>,
    tail: Vec<Stereo>,
    cursor: u64,
}
impl Tempo {
    pub fn new(rate: u32, speed: u32) -> Self {
        let ms = rate.clamp(16_000, 192_000) as usize / 1000;
        Self {
            hop: 32 * ms,
            overlap: 8 * ms,
            seek: 5 * ms,
            speed: speed.clamp(500, 2000).into(),
            origin: 0,
            input: vec![],
            tail: vec![],
            cursor: 0,
        }
    }
    pub fn feed(&mut self, pcm: &[Stereo]) {
        self.input.extend_from_slice(pcm)
    }
    fn align(&self, base: usize) -> usize {
        if self.tail.is_empty() {
            return base;
        }
        let mut best = (f64::NEG_INFINITY, base);
        let step = (self.seek / 24).max(1);
        for (width, stride) in [(self.seek, step), (step, 1)] {
            let center = best.1;
            let last =
                (center + width).min(self.input.len().saturating_sub(self.hop + self.overlap));
            for pos in (center.saturating_sub(width)..=last).step_by(stride) {
                let mut dot = 0.;
                let mut power = 1e-12;
                for (a, b) in self
                    .tail
                    .iter()
                    .zip(&self.input[pos..])
                    .step_by(stride.min(6))
                {
                    dot += f64::from(a[0]) * f64::from(b[0]) + f64::from(a[1]) * f64::from(b[1]);
                    power += f64::from(b[0]).powi(2) + f64::from(b[1]).powi(2);
                }
                let score = dot / power.sqrt() - pos.abs_diff(base) as f64 * 1e-6;
                if score > best.0 {
                    best = (score, pos)
                }
            }
            best.0 = f64::NEG_INFINITY;
        }
        best.1
    }
    pub fn take(&mut self, finished: bool) -> Option<Vec<Stereo>> {
        let end = (self.origin + self.input.len() as u64) * 1000;
        if self.cursor >= end {
            return None;
        }
        let base = (self.cursor / 1000 - self.origin) as usize;
        let output = (end - self.cursor).div_ceil(self.speed) as usize;
        if !finished
            && (output <= self.hop || base + self.hop + self.overlap + self.seek > self.input.len())
        {
            return None;
        }
        let n = output.min(self.hop);
        let mut chunk = Vec::with_capacity(n);
        if self.speed == 1000 {
            chunk.extend_from_slice(&self.input[base..base + n]);
        } else {
            let pos = self.align(base);
            for i in 0..n {
                // Cover short final grains with a bounded repeat, tapering
                // the far edge to avoid a held terminal sample.
                let remain = self.input.len() - pos;
                let mut pair = self.input[pos + i % remain];
                if let Some(old) = self.tail.get(i) {
                    let f = i as f32 / self.overlap as f32;
                    pair = [
                        old[0] + f * (pair[0] - old[0]),
                        old[1] + f * (pair[1] - old[1]),
                    ];
                }
                if i >= remain {
                    let taper = (n - i) as f32 / (n - remain).max(1) as f32;
                    pair = [pair[0] * taper, pair[1] * taper];
                }
                chunk.push(pair);
            }
            self.tail.clear();
            if pos + n < self.input.len() {
                self.tail.extend_from_slice(
                    &self.input[pos + n..(pos + n + self.overlap).min(self.input.len())],
                );
            }
        }
        self.cursor = (self.cursor + n as u64 * self.speed).min(end);
        let discard = (self.cursor / 1000 - self.origin).saturating_sub(self.seek as u64) as usize;
        if discard > 0 {
            self.input.drain(..discard);
            self.origin += discard as u64;
        }
        Some(chunk)
    }
}

#[cfg(test)]
#[test]
fn stereo_correlation_never_separates_channels_and_ends_on_time() {
    for speed in [500, 800, 1000, 1150, 2000] {
        let source = (0..24173)
            .map(|i| [(i % 13) as f32 * 0.01, -((i % 13) as f32) * 0.01])
            .collect::<Vec<_>>();
        let mut tempo = Tempo::new(44100, speed);
        let mut out = vec![];
        for chunk in source.chunks(783) {
            tempo.feed(chunk);
            while let Some(b) = tempo.take(false) {
                out.extend(b)
            }
            assert!(tempo.input.len() < 8_000);
        }
        while let Some(b) = tempo.take(true) {
            out.extend(b)
        }
        assert!(out.iter().all(|p| p[0] == -p[1]));
        assert_eq!(out.len(), (source.len() * 1000).div_ceil(speed as usize));
        if speed == 1000 {
            assert_eq!(out, source)
        }
    }
}
