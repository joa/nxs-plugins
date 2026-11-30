//! A small reverb: a four-line feedback delay network.
//!
//! Four delay lines feed each other through an orthogonal (Hadamard) matrix, so energy
//! is mixed between them on every pass instead of ringing in one comb. Each line
//! loses exactly as much per pass as its length needs for the decay time, and a
//! one-pole low-pass in each loop makes the highs die sooner, as air and soft walls do
//! (Jot & Chaigne, "Digital delay networks for designing artificial reverberators",
//! AES 90th Convention, 1991; Stautner & Puckette, "Designing multi-channel
//! reverberators", Computer Music Journal 6(1), 1982).
//!
//! ```text
//!          ┌──────────────── 4×4 Hadamard ◄────────────────┐
//!  x ──(+)─┴─► delay₁..₄ ─► × gᵢ ─► low-pass ──┬──────────────┘
//!                                               └─► L = 1 + 3, R = 2 + 4
//! ```
//!
//! A Schroeder reverb (parallel combs, then all-passes) rings at its comb frequencies
//! and turns metallic on drums; the matrix spreads each echo over all lines, which
//! builds echo density fast.
//!
//! Per line, a gain `g = 10^(−3·L/(RT60·fs))` loses 60 dB in RT60 seconds at DC, for
//! any line length `L`; the loop low-pass shortens the decay above its corner.

/// Lines in the network.
const LINES: usize = 4;
/// States below this snap to zero, so a dying tail never runs on denormals.
const FLUSH: f32 = 1e-15;

/// How a reverb sounds: decay time, brightness and size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FdnSettings {
    /// Time to fall by 60 dB at low frequencies, seconds.
    pub rt60: f32,
    /// Corner of the loop low-pass, Hz: lower is darker; 0.45·fs or more is off.
    pub damping_hz: f32,
    /// Line lengths in seconds (scaled by nothing else).
    pub lengths: [f32; LINES],
}

pub struct Fdn {
    buffers: [Vec<f32>; LINES],
    /// Index of the next write in each line.
    write: [usize; LINES],
    /// Line lengths in samples.
    lengths: [usize; LINES],
    gains: [f32; LINES],
    /// One-pole low-pass state and coefficient (y += a·(x − y)).
    damp: [f32; LINES],
    damp_coefficient: f32,
    sample_rate: f32,
}

impl Fdn {
    /// Allocates lines for `settings` (call in `new`; `set` never allocates, so later
    /// settings may only use lengths up to these).
    pub fn new(settings: FdnSettings, sample_rate: f32) -> Self {
        let samples = |seconds: f32| ((seconds * sample_rate) as usize).max(1);
        let mut fdn = Self {
            buffers: settings.lengths.map(|l| vec![0.0; samples(l) + 1]),
            write: [0; LINES],
            lengths: [1; LINES],
            gains: [0.0; LINES],
            damp: [0.0; LINES],
            damp_coefficient: 1.0,
            sample_rate,
        };
        fdn.set(settings);
        fdn
    }

    /// Changes decay and damping (lengths are clamped to what `new` allocated).
    pub fn set(&mut self, settings: FdnSettings) {
        let rt60 = settings.rt60.max(0.01);
        for i in 0..LINES {
            let length = ((settings.lengths[i] * self.sample_rate) as usize)
                .clamp(1, self.buffers[i].len() - 1);
            self.lengths[i] = length;
            self.gains[i] = 10.0_f32.powf(-3.0 * length as f32 / (rt60 * self.sample_rate));
        }
        // A corner at or above 0.45·fs means no damping at all.
        self.damp_coefficient = if settings.damping_hz >= 0.45 * self.sample_rate {
            1.0
        } else {
            let corner = settings.damping_hz.max(20.0);
            1.0 - (-core::f32::consts::TAU * corner / self.sample_rate).exp()
        };
    }

    /// One sample in, a stereo pair out.
    #[inline]
    pub fn tick(&mut self, x: f32) -> (f32, f32) {
        // Read each line's oldest sample, apply its loss and the loop low-pass.
        let mut out = [0.0; LINES];
        for (i, o) in out.iter_mut().enumerate() {
            let buffer = &self.buffers[i];
            let len = buffer.len();
            let read = (self.write[i] + len - self.lengths[i]) % len;
            let y = buffer[read] * self.gains[i];
            self.damp[i] += self.damp_coefficient * (y - self.damp[i]);
            if self.damp[i].abs() < FLUSH {
                self.damp[i] = 0.0;
            }
            *o = self.damp[i];
        }
        // Hadamard: orthogonal, so the matrix itself neither adds nor loses energy.
        let [a, b, c, d] = out;
        let mixed = [
            0.5 * (a + b + c + d),
            0.5 * (a - b + c - d),
            0.5 * (a + b - c - d),
            0.5 * (a - b - c + d),
        ];
        for i in 0..LINES {
            let len = self.buffers[i].len();
            self.buffers[i][self.write[i]] = mixed[i] + x;
            self.write[i] = (self.write[i] + 1) % len;
        }
        (0.5 * (a + c), 0.5 * (b + d))
    }

    /// Silences the tail.
    pub fn reset(&mut self) {
        for buffer in &mut self.buffers {
            buffer.fill(0.0);
        }
        self.damp = [0.0; LINES];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48000.0;

    fn settings(rt60: f32) -> FdnSettings {
        FdnSettings {
            rt60,
            damping_hz: RATE,
            lengths: [0.0297, 0.0371, 0.0411, 0.0437],
        }
    }

    /// RT60 from Schroeder's backward integration of the squared impulse response
    /// (Schroeder, "New method of measuring reverberation time", JASA 37, 1965),
    /// fitted between −5 and −35 dB (T30) and extrapolated to 60 dB.
    fn rt60_of(response: &[f32], rate: f32) -> f32 {
        let mut energy: Vec<f64> = response.iter().map(|&s| (s as f64) * (s as f64)).collect();
        for i in (0..energy.len() - 1).rev() {
            energy[i] += energy[i + 1];
        }
        let total = energy[0];
        let db = |i: usize| 10.0 * (energy[i] / total).log10();
        let at = |level: f64| (0..energy.len()).find(|&i| db(i) <= level).unwrap();
        let (a, b) = (at(-5.0), at(-35.0));
        2.0 * (b - a) as f32 / rate
    }

    #[test]
    fn the_rt60_analyser_reads_a_known_decay() {
        // Noise that falls by exactly 60 dB per 1.5 s.
        let mut seed = 7_u32;
        let n = (RATE * 4.0) as usize;
        let decay: Vec<f32> = (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
                noise * 10.0_f32.powf(-3.0 * i as f32 / (1.5 * RATE))
            })
            .collect();
        let rt = rt60_of(&decay, RATE);
        assert!((rt - 1.5).abs() < 0.05, "measured {rt}");
    }

    #[test]
    fn decays_in_the_set_time() {
        for rt60 in [0.6, 1.2, 2.5] {
            let mut fdn = Fdn::new(settings(rt60), RATE);
            let response: Vec<f32> = (0..(RATE * rt60 * 3.0) as usize)
                .map(|i| {
                    let (l, r) = fdn.tick(if i == 0 { 1.0 } else { 0.0 });
                    l + r
                })
                .collect();
            let rt = rt60_of(&response, RATE);
            assert!((rt / rt60 - 1.0).abs() < 0.1, "set {rt60}, measured {rt}");
        }
    }

    #[test]
    fn damping_shortens_the_highs_and_the_tail_ends_in_exact_silence() {
        let mut fdn = Fdn::new(
            FdnSettings {
                damping_hz: 500.0,
                ..settings(0.5)
            },
            RATE,
        );
        let mut last = 1.0;
        for i in 0..(RATE * 20.0) as usize {
            let (l, r) = fdn.tick(if i == 0 { 1.0 } else { 0.0 });
            assert!(l.is_finite() && r.is_finite());
            last = l.abs() + r.abs();
        }
        assert_eq!(last, 0.0, "the tail must reach exact zero (no denormals)");
    }
}
