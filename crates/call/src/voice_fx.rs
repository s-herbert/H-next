//! Voice-only processing after source-to-device conversion. A return may
//! ring through an utterance boundary but never advances the speech clock.
//! All storage and filter coefficients are prepared off the callback thread.
use std::f32::consts::TAU;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Preset {
    #[default]
    Off,
    Ethereal,
    Dreamy,
}
impl Preset {
    pub const ALL: [Self; 3] = [Self::Off, Self::Ethereal, Self::Dreamy];
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ethereal => "ethereal",
            Self::Dreamy => "dreamy_stereo_echoes",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Ethereal => "Ethereal",
            Self::Dreamy => "Dreamy stereo echoes",
        }
    }
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == key)
    }
}

struct Delay {
    frames: Vec<f32>,
    index: usize,
    valid: usize,
}
impl Delay {
    fn new(cap: usize) -> Self {
        Self {
            frames: vec![0.; cap],
            index: 0,
            valid: 0,
        }
    }
    fn clear(&mut self) {
        self.valid = 0
    }
    fn get(&self, lag: usize) -> f32 {
        if lag > self.valid || lag == 0 {
            return 0.;
        }
        let index = if self.index >= lag {
            self.index - lag
        } else {
            self.frames.len() + self.index - lag
        };
        self.frames[index]
    }
    fn fractional(&self, lag: f32) -> f32 {
        let i = lag as usize;
        let a = self.get(i);
        a + (self.get(i + 1) - a) * (lag - i as f32)
    }
    fn push(&mut self, x: f32) {
        self.frames[self.index] = x;
        self.valid = (self.valid + 1).min(self.frames.len());
        self.index += 1;
        if self.index == self.frames.len() {
            self.index = 0
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Filter {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}
impl Filter {
    fn normalized(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b: b.map(|x| x / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z: [0.; 2],
        }
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
    fn low_high(rate: f32, hz: f32, high: bool) -> Self {
        let (s, c) = (TAU * (hz / rate).min(0.46)).sin_cos();
        let k = if high { 1. } else { -1. };
        let v = (1. + k * c) * 0.5;
        let a = s * std::f32::consts::FRAC_1_SQRT_2;
        Self::normalized([v, -2. * k * v, v], [1. + a, -2. * c, 1. - a])
    }
    fn bell(rate: f32, hz: f32, db: f32) -> Self {
        let (s, c) = (TAU * (hz / rate).min(0.46)).sin_cos();
        let g = 10f32.powf(db / 40.);
        let a = s / (2. * 0.85);
        Self::normalized(
            [1. + a * g, -2. * c, 1. - a * g],
            [1. + a / g, -2. * c, 1. - a / g],
        )
    }
    fn shelf(rate: f32, hz: f32, db: f32, high: bool) -> Self {
        let (s, c) = (TAU * (hz / rate).min(0.46)).sin_cos();
        let k = if high { 1. } else { -1. };
        let g = 10f32.powf(db / 40.);
        let p = g + 1.;
        let m = g - 1.;
        let w = (2. * g).sqrt() * s;
        Self::normalized(
            [
                g * (p + k * m * c + w),
                -2. * g * (k * m + p * c),
                g * (p + k * m * c - w),
            ],
            [p - k * m * c + w, 2. * (k * m - p * c), p - k * m * c - w],
        )
    }
}
const DELAYS: [f32; 8] = [29.3, 33.7, 41.1, 46.7, 53.3, 59.9, 67.7, 71.9];
#[derive(Clone, Copy)]
struct Mix {
    eq: [Filter; 3],
    send: Filter,
    soft: Filter,
    echo_filter: [Filter; 2],
    high_cut: Filter,
    duck: f32,
    double: f32,
    offset: [f32; 2],
    drift: f32,
    increment: [f32; 2],
    echo: f32,
    tap: [usize; 2],
    feedback: f32,
    pre: usize,
    room: f32,
    reflect: [usize; 6],
    decay: [f32; 8],
    tail: u32,
}
impl Mix {
    fn new(hz: u32, airy: bool) -> Self {
        let rate = hz as f32;
        let ms = rate / 1000.;
        let select = |a: f32, b: f32| if airy { a } else { b };
        let offset = select(21., 29.);
        let speed = select(0.13, 0.17);
        let tap = select(340., 480.);
        let decay = select(4.2, 3.);
        Self {
            eq: [
                Filter::shelf(rate, 210., select(1.5, 1.), false),
                Filter::bell(rate, 3600., select(-2., -2.5)),
                Filter::shelf(rate, 8900., select(1., 0.), true),
            ],
            send: Filter::low_high(rate, 175., true),
            soft: Filter::low_high(rate, 7800., false),
            echo_filter: [Filter::low_high(rate, select(3800., 3200.), false); 2],
            high_cut: Filter::low_high(rate, select(7500., 5800.), false),
            duck: select(0.60, 0.55),
            double: select(0.17, 0.25),
            offset: [ms * offset, ms * (offset + 8.)],
            drift: select(2.6, 4.5) * ms,
            increment: [speed / rate, speed * 1.27 / rate],
            echo: select(0.14, 0.32),
            tap: [tap, tap * 1.375].map(|t| (t * ms).round() as usize),
            feedback: select(0.32, 0.48),
            pre: (select(48., 36.) * ms).round() as usize,
            room: select(0.36, 0.23),
            reflect: [6., 21., 34., 9., 17., 29.].map(|v| (ms * v).round() as usize),
            decay: DELAYS.map(|lag| 0.001f32.powf(lag / (1000. * decay))),
            tail: hz * 6,
        }
    }
}

/// A short feedback delay network gives a fixed amount of work per frame.
/// Resetting a delay forgets its valid region without clearing the allocation.
pub struct Returns {
    mixes: [Mix; 2],
    current: Mix,
    source: Filter,
    high_pass: Filter,
    preset: Preset,
    phase: [f32; 2],
    level: f32,
    smoothing: f32,
    doubles: Delay,
    echoes: [Delay; 2],
    space: Delay,
    early: Delay,
    room: [Delay; 8],
    dark: [f32; 8],
    remaining: u32,
}
impl Returns {
    pub fn new(hz: u32) -> Self {
        let ms = hz as f32 / 1000.;
        let source = Filter::low_high(hz as f32, 68., true);
        let mixes = [Mix::new(hz, true), Mix::new(hz, false)];
        Self {
            current: mixes[0],
            mixes,
            source,
            high_pass: source,
            preset: Preset::Off,
            phase: [0.; 2],
            level: 0.,
            smoothing: 1. - (-TAU * 4. / hz as f32).exp(),
            doubles: Delay::new((ms * 60.) as usize),
            echoes: [500., 700.].map(|t| Delay::new((t * ms) as usize)),
            space: Delay::new((ms * 60.) as usize),
            early: Delay::new((ms * 40.) as usize),
            room: DELAYS.map(|t| Delay::new((t * ms).round() as usize)),
            dark: [0.; 8],
            remaining: 0,
        }
    }
    pub fn reset(&mut self, preset: Preset) {
        self.preset = preset;
        self.current = self.mixes[usize::from(preset == Preset::Dreamy)];
        self.high_pass = self.source;
        self.remaining = 0;
        self.level = 0.;
        self.phase = [0.; 2];
        self.dark = [0.; 8];
        self.doubles.clear();
        for tap in self.echoes.iter_mut().chain(&mut self.room) {
            tap.clear()
        }
        self.space.clear();
        self.early.clear();
    }
    pub fn active(&self) -> bool {
        self.remaining != 0
    }
    pub fn process(&mut self, stereo: [f32; 2]) -> [f32; 2] {
        if self.preset == Preset::Off {
            return stereo;
        }
        let input = (stereo[0] + stereo[1]) * 0.5;
        if input.abs() > 1e-7 {
            self.remaining = self.current.tail
        } else if self.remaining == 0 {
            return [0.; 2];
        } else {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.reset(self.preset);
                return [0.; 2];
            }
        }
        let m = &mut self.current;
        let mut lead = self.high_pass.run(input);
        for filter in &mut m.eq {
            lead = filter.run(lead)
        }
        let send = m.send.run(lead);
        let mut wet = [0.; 2];
        let mut echoes = [0.; 2];
        for i in 0..2 {
            let offset =
                m.offset[i] + m.drift * (self.phase[i] * TAU).sin() * if i == 0 { 1. } else { -1. };
            self.phase[i] = (self.phase[i] + m.increment[i]).fract();
            wet[i] = m.double * self.doubles.fractional(offset);
            echoes[i] = m.echo_filter[i].run(self.echoes[i].get(m.tap[i]));
        }
        self.doubles.push(m.soft.run(send));
        self.echoes[0].push(send + m.feedback * echoes[1]);
        self.echoes[1].push(0.72 * send + m.feedback * echoes[0]);
        let reverb = m.high_cut.run(self.space.get(m.pre));
        self.space
            .push(send + 0.6 * m.echo * (echoes[0] + echoes[1]));
        let mut sum = 0.;
        for (cell, tap) in self.dark.iter_mut().zip(&self.room) {
            *cell += 0.68 * (tap.get(tap.frames.len()) - *cell);
            sum += *cell
        }
        // Orthogonal reflection. The decay is expressed per delay,
        // independent of the negotiated device rate.
        let mut reflections = [0.; 2];
        for (i, tap) in self.room.iter_mut().enumerate() {
            let reflected = self.dark[i] - 0.25 * sum;
            let sign = if i & 2 == 0 { 1. } else { -1. };
            tap.push(0.23 * sign * reverb + m.decay[i] * reflected);
            reflections[i % 2] += if i < 4 { self.dark[i] } else { -self.dark[i] };
        }
        self.level += self.smoothing * (input.abs() - self.level);
        let gain = 1. - m.duck * (20. * self.level).tanh();
        for i in 0..2 {
            let offsets = &m.reflect[(i * 3)..];
            let early = 0.19 * self.early.get(offsets[0]) - 0.15 * self.early.get(offsets[1])
                + 0.12 * self.early.get(offsets[2]);
            wet[i] += m.echo * (0.996 * echoes[i] + 0.094 * echoes[1 - i])
                + m.room * (early + 0.55 * reflections[i]);
            let y = lead + gain * wet[i];
            wet[i] = if y.abs() <= 0.75 {
                y
            } else {
                y.signum() * (0.75 + 0.25 * ((y.abs() - 0.75) * 4.).tanh())
            };
        }
        self.early.push(reverb);
        wet
    }
}

#[test]
fn dry_is_exact_returns_are_stereo_and_reset_forgets_their_history() {
    for rate in [32_000, 44100, 48_000] {
        let mut r = Returns::new(rate);
        assert_eq!(r.process([0.2, 0.3]), [0.2, 0.3]);
        for preset in [Preset::Ethereal, Preset::Dreamy] {
            r.reset(preset);
            let first = r.process([0.5; 2]);
            assert!(first[0] > 0.3 && first[0] == first[1]);
            let mut stereo = false;
            let mut echo = 0f32;
            let tap = r.current.tap[0];
            for i in 1..=rate as usize {
                let v = r.process([0.; 2]);
                assert!(v.iter().all(|x| x.is_finite() && x.abs() <= 1.));
                stereo |= v[0] != v[1];
                if (tap..tap + 16).contains(&i) {
                    echo = echo.max(v[0].abs())
                }
            }
            assert!(stereo && r.active() && echo > 0.002);
            r.reset(preset);
            for _ in 0..rate {
                assert_eq!(r.process([0.; 2]), [0.; 2])
            }
        }
    }
}
